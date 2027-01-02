import SwiftUI

func playbackTime(_ seconds: Double) -> String {
    let n = Int(seconds.isFinite ? min(max(0, seconds), 1_000_000_000) : 0)
    return String(format: "%d:%02d", n / 60, n % 60)
}

// Only a coherent worker snapshot can describe a live path. The selected
// device and cached playlist tags never determine the active carrier.
struct SignalPath {
    let stream: Transport
    let cue: Bool

    static func details(_ fields: [String], outputUID: String = "", minimumStream: UInt64 = 0) -> [String: String] {
        guard fields.count >= 14, fields.count.isMultiple(of: 2),
              fields[0] == "STATUS", ["playing", "paused"].contains(fields[1]),
              fields[12] == "DIAGNOSTICS", fields[13] == "1" else { return [:] }
        var result = [String: String]()
        for i in stride(from: 14, to: fields.count, by: 2) {
            let key = fields[i]
            guard !key.isEmpty, result.updateValue(fields[i + 1], forKey: key) == nil else { return [:] }
        }
        guard result["state"] == fields[1], result["queue_index"] == fields[2],
              result["carrier"] == fields[7], result["carrier_hz"] == fields[8],
              result["device"] == fields[6], let hz = UInt32(fields[8]), hz > 0,
              let id = UInt64(result["stream_id"] ?? ""), id > 0, id >= minimumStream else { return [:] }
        if let uid = result["requested_uid"], !outputUID.isEmpty, uid != outputUID { return [:] }
        if let encoding = result["encoding"], encoding != fields[10] { return [:] }
        if let error = result["error"], error != fields[9] { return [:] }
        for key in ["exclusive", "mixing_disabled"] {
            if let text = result[key], !["true", "false"].contains(text) { return [:] }
        }
        for key in ["track_frames", "queue_frames", "queued_frames", "underrun_frames", "continuous_transitions",
                    "buffer_frames", "claim_attempts", "claim_polls"] {
            if let text = result[key], UInt64(text) == nil { return [:] }
        }
        func number(_ key: String) -> UInt32? { result[key].flatMap(UInt32.init) }
        for key in ["source_hz", "source_bits", "carrier_bits", "storage_bits", "channels", "output_channels"] {
            if result[key] != nil && (number(key) ?? 0) == 0 { return [:] }
        }
        if let a = number("channels"), let b = number("output_channels"), a > b { return [:] }
        let native = fields[7] == "native DSD"
        let pcm = fields[7] == "PCM"
        if let kind = result["source_encoding"], kind != (pcm ? "PCM" : "DSD") { return [:] }
        if let container = result["source_container"],
           !(pcm ? ["FLAC"] : ["DSF", "DSDIFF", "SACD"]).contains(container) { return [:] }
        let width: UInt64 = pcm ? 1 : native ? 32 : 16
        if let rate = number("source_hz"), UInt64(rate) != UInt64(hz) * width { return [:] }
        if let bits = number("source_bits"), pcm ? bits > 24 : bits != 1 { return [:] }
        let carrierBits: UInt32? = pcm ? number("source_bits") : native ? 32 : 24
        if let bits = number("carrier_bits"), bits != carrierBits { return [:] }
        if let size = number("storage_bits") {
            guard [8, 16, 24, 32].contains(size), size >= (carrierBits ?? 0),
                  !(native || fields[10] == "float32") || size == 32 else { return [:] }
        }
        if native {
            if result["exclusive"] == "false" || result["mixing_disabled"] == "false" { return [:] }
            if let ms = result["claim_ms"], !(Double(ms).map { $0.isFinite && $0 >= 0 } ?? false) { return [:] }
            for key in ["usb_control", "usb_stream", "usb_alt"] {
                if let text = result[key], UInt8(text) == nil { return [:] }
            }
            for key in ["usb_out", "usb_feedback"] {
                if let text = result[key] {
                    guard text.hasPrefix("0x"), let endpoint = UInt8(text.dropFirst(2), radix: 16),
                          (endpoint & 0x80 != 0) == (key == "usb_feedback") else { return [:] }
                }
            }
            if let usb = result["usb_id"] {
                let parts = usb.split(separator: ":", omittingEmptySubsequences: false)
                guard parts.count == 2, parts.allSatisfy({ $0.count == 4 && UInt16($0, radix: 16) != nil }) else { return [:] }
            }
        } else if result.keys.contains(where: { $0.hasPrefix("usb_") || $0.hasPrefix("claim_") }) {
            return [:]
        }
        return result
    }

    private var data: [String: String] { stream.detail }
    private func value(_ key: String, _ unit: String = "") -> String {
        guard let field = data[key], !field.isEmpty else { return "Unavailable" }
        return field + unit
    }
    private func flag(_ key: String) -> String {
        switch data[key] {
        case "true": return "Yes"
        case "false": return "No"
        default: return "Unknown"
        }
    }
    var mode: String {
        switch stream.carrier {
        case "native DSD": return "Raw native DSD"
        case "DoP": return "DSD over PCM (DoP)"
        case "PCM": return "PCM"
        default: return "Unavailable"
        }
    }
    var link: String {
        switch stream.carrier {
        case "native DSD": return "Direct USB"
        case "DoP", "PCM": return "Core Audio"
        default: return "Unavailable"
        }
    }
    var packing: String {
        switch stream.carrier {
        case "native DSD": return "32 DSD bits per channel, MSB first"
        case "DoP": return "16 DSD bits + alternating 0x05 / 0xFA marker"
        case "PCM": return "Source samples left-aligned in 24-bit words"
        default: return "Unavailable"
        }
    }
    var decoding: String {
        switch data["source_container"] {
        case "FLAC": return "Lossless FLAC decoding to PCM"
        case "DSF", "DSDIFF": return "Uncompressed DSD"
        case "SACD": return "Raw DSD or lossless DST decoding · sector type unavailable"
        default: return "Compression unavailable"
        }
    }
    var integrity: String {
        guard stream.active else { return "No active playback" }
        guard stream.warning.isEmpty, data["underrun_frames"] == "0",
              stream.sampleEncoding == "integer", data["mixing_disabled"] == "true",
              link != "Unavailable" else { return "Transmission integrity unverified" }
        return "No audio processing in the player"
    }
    var access: String {
        if stream.carrier == "native DSD" {
            return data["exclusive"] == "true" ? "USB interfaces held exclusively" : "Exclusive access unconfirmed"
        }
        let mixing = data["mixing_disabled"] == "true" ? "Mixing switch off" : "Mixing switch unconfirmed"
        return "Exclusive access  " + flag("exclusive") + " · " + mixing
    }
    var destination: String {
        // The next selected output can differ from the one that started this stream.
        OutputDevice(id: data["requested_uid"] ?? stream.outputUID, name: stream.device).displayName
    }
    var stages: [(String, String)] {
        let source = (cue ? "CUE → " : "") + value("source_container")
        let depth = value("source_bits", "-bit") + " " + value("source_encoding")
        let channels = value("channels", " ch")
        let normalize = data["source_encoding"] == "DSD" ? "DSD bit order normalized as needed. " : ""
        let rate = stream.rate > 0 ? "\(stream.rate) Hz" : "Rate unavailable"
        let word = value("storage_bits", "-bit") + " " + stream.sampleEncoding
        return [
            ("01   Source recording", "\(source) · \(depth) · \(value("source_hz", " Hz")) · \(channels) · \(playbackTime(stream.duration))\n\(decoding)"),
            ("02   Rust playback engine", normalize + "Channels interleaved in source order. No resampling, DSD ↔ PCM conversion, DSP, software volume or downmix."),
            ("03   Transport encoding", "\(mode) · \(rate) \(stream.carrier == "native DSD" ? "word rate" : "frame rate")\n\(packing) · \(word) · \(value("output_channels", " ch"))"),
            ("04   Output interface", "\(link) · \(access)"),
            ("05   Hardware destination", "\(destination) · \(stream.carrier) · \(rate)")
        ]
    }

    var metrics: [(String, String)] {
        var rows = [("Stream ID", value("stream_id")), ("Requested output UID", value("requested_uid")),
                    ("Track position", value("track_frames", " frames")),
                    (stream.carrier == "native DSD" ? "Ring + USB in flight" : "Queued audio", value("queued_frames", " frames")),
                    ("Ring capacity", value("queue_frames", " frames")),
                    ("Underrun silence", value("underrun_frames", " frames")),
                    ("Continuous joins", value("continuous_transitions"))]
        if stream.carrier == "DoP" || stream.carrier == "native DSD" {
            rows.append(("DAC decoding", "Not measured by the player"))
        }
        if stream.carrier == "native DSD" {
            rows += [("USB vendor / product", value("usb_id")),
                     ("Original USB claim", value("claim_ms", " ms") + " · attempts " + value("claim_attempts") + " · final polls " + value("claim_polls")),
                     ("Control / stream / alt", [value("usb_control"), value("usb_stream"), value("usb_alt")].joined(separator: " / ")),
                     ("Output endpoint", value("usb_out")), ("Feedback descriptor", value("usb_feedback"))]
        } else {
            rows.append(("Device buffer", value("buffer_frames", " frames")))
        }
        return rows
    }
}

struct SignalPanel: View {
    @ObservedObject var player: Player
    @AppStorage("showSignalPath") private var savedDisclosure = false
    private var preference: String {
        player.devices.first { $0.id == player.selectedDevice }?.displayName ?? "No output selected"
    }

    var body: some View {
        let stream = player.transport
        let live = stream.active && !player.starting
        let path = SignalPath(stream: stream, cue: player.playingRecording?.fallbackFileType == "CUE")
        let summary = live ? [stream.format, stream.carrier, "\(stream.rate) Hz", path.destination].joined(separator: "  ·  ") : "Selected  ·  " + preference
        VStack(spacing: 8) {
            Button { player.inspectorOpen.toggle() } label: {
                HStack(spacing: 12) {
                    Image(systemName: "waveform").foregroundStyle(Finish.rust)
                    Text(player.transportLabel).font(.headline).fixedSize()
                    Text(summary).foregroundStyle(Finish.secondary).lineLimit(1).help(summary)
                    Spacer(minLength: 0)
                    Text("Signal path").fixedSize()
                    Image(systemName: player.inspectorOpen ? "chevron.down" : "chevron.up").font(.caption)
                }.frame(minHeight: 22).contentShape(Rectangle())
            }.onAppear { player.inspectorOpen = savedDisclosure }
                .onChange(of: player.inspectorOpen) { savedDisclosure = $0 }
                .buttonStyle(.plain).help(player.inspectorOpen ? "Collapse signal path" : "Expand signal path")
            if player.inspectorOpen {
                ScrollView {
                    VStack(alignment: .leading, spacing: 12) {
                        if live {
                            Text(path.integrity).font(.headline)
                            if !stream.warning.isEmpty { Text(stream.warning).foregroundStyle(.orange) }
                            RecordingFields(rows: path.stages)
                            Text("Selected output  ·  " + preference)
                            Text("The path ends at the output interface. Software tests and runtime counters cannot verify DAC lock or physical output.").foregroundStyle(Finish.secondary)
                            Finish.rule
                            DisclosureGroup("Engineering diagnostics") {
                                VStack(alignment: .leading, spacing: 10) {
                                    RecordingFields(rows: path.metrics)
                                    Text("A join keeps the same stream. Opening a new stream changes its ID and resets both joins and underrun frames.").foregroundStyle(Finish.secondary)
                                }.padding(.vertical, 10)
                            }
                        } else if player.starting {
                            Text("Preparing the recording and requesting output. Acquisition pending.")
                        } else {
                            Text("No active playback").font(.headline)
                            if let failure = player.lastFailure {
                                Text("Last playback failure  ·  " + failure).textSelection(.enabled)
                                Text("Output release unconfirmed.").foregroundStyle(Finish.secondary)
                            } else {
                                Text(player.transportLabel == "Stopped" ? "Stream closed · no release error reported." :
                                     "The selected device has not been acquired.").foregroundStyle(Finish.secondary)
                            }
                        }
                    }.padding(14).frame(maxWidth: .infinity, alignment: .leading)
                }.frame(height: live ? 172 : 85).background(Finish.graphite)
                    .clipShape(RoundedRectangle(cornerRadius: Finish.radius))
            }
        }
    }
}
