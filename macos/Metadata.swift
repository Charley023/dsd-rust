import AppKit
import SwiftUI
import UniformTypeIdentifiers

typealias TagValues = [String: String]

struct TagSnapshot {
    var values: TagValues
    var stamp = ""
    var locked = Set<String>()

    static let sections = [
        ("Recording", ["Title", "Artist", "Album", "Album artist", "Disc", "Track"]),
        ("Composition", ["Composer", "Arranger", "Work", "Movement", "Movement number"]),
        ("Performance", ["Conductor", "Orchestra", "Soloist"]),
        ("Publication", ["Date", "Recording date", "Release date", "Genre", "Label", "Catalogue number",
                         "ISRC", "Copyright", "Comments"])
    ]
    static let shared: Set<String> = ["Album", "Album artist", "Composer", "Arranger", "Work", "Conductor",
        "Orchestra", "Soloist", "Date", "Recording date", "Release date", "Genre", "Label",
        "Catalogue number", "Copyright", "Front cover"]

    @MainActor static func read(_ track: Recording, backend: Backend) async throws -> Self {
        if track.isDiscImage { return Self(values: track.tagValues) }
        let reply = try await backend.request(["DSF_TAGS", track.path])
        guard reply.count >= 2, reply[0] == "DSF_TAGS", (reply.count - 2).isMultiple(of: 3) else {
            throw BridgeError.message("Unexpected response while reading tags.")
        }
        var snapshot = Self(values: [:], stamp: reply[1])
        for i in stride(from: 2, to: reply.count, by: 3) {
            let key = reply[i]
            snapshot.values[key] = reply[i+1]
            if !reply[i+2].isEmpty || key.hasPrefix("Other · ") { snapshot.locked.insert(key) }
        }
        return snapshot
    }
}

extension Recording {
    var isDiscImage: Bool { fallbackFileType == "ISO" && !trackNumber.isEmpty }
    var canEditTags: Bool { isDiscImage || (fallbackFileType == "DSF" && trackNumber.isEmpty) }
    // Never use the editable display number as a SACD address.
    var tagIdentity: String { trackNumber + ":" + path }
    var tagValues: TagValues {
        var result = extraTags ?? [:]
        result["Title"] = title
        result["Artist"] = artist
        result["Album"] = album
        if let m = metadata {
            for (key, value) in zip(ClassicalMetadata.keys,
                [m.albumArtist, m.composer, m.conductor, m.orchestra, m.soloist, m.work, m.movement,
                 m.movementNumber, m.disc, m.track, m.date, m.genre]) {
                result[key] = value
            }
        }
        return result
    }

    func applying(_ edits: TagValues) -> Self {
        let tags = tagValues.merging(edits) { _, changed in changed }
        let fields = ClassicalMetadata.keys.map { tags[$0] ?? "" }
        let extra = tags.filter { !ClassicalMetadata.keys.contains($0.key) &&
            !["Title", "Artist", "Album", "Front cover"].contains($0.key) && !$0.value.isEmpty }
        return Recording(id: id, path: path, trackNumber: trackNumber,
                         title: tags["Title"]?.nonempty ?? sourceURL.lastPathComponent,
                         artist: tags["Artist"] ?? "", album: tags["Album"] ?? "",
                         metadata: ClassicalMetadata(fields[...]), media: media,
                         extraTags: extra.isEmpty ? nil : extra)
    }

    var technicalRows: [(String, String)] {
        var rows = [("Format", media?.fileType ?? fallbackFileType ?? ""),
                    ("Sample rate", media?.sampleRateLabel ?? ""), ("Duration", media?.durationLabel ?? "")]
        if !trackNumber.isEmpty { rows.append(("Source track", trackNumber)) }
        rows.append(("File", path))
        return rows.filter { !$0.1.isEmpty }
    }
}

extension ClassicalMetadata {
    static let keys = ["Album artist", "Composer", "Conductor", "Orchestra", "Soloist", "Work",
                       "Movement", "Movement number", "Disc", "Track", "Date", "Genre"]
}

extension SavedPlaylists {
    func withLocalEdits(_ track: Recording) -> Recording {
        guard track.isDiscImage, let edits = discEdits?[track.tagIdentity] else { return track }
        return track.applying(edits)
    }
}

private final class MetadataPresentation: ObservableObject {
    @Published var editing = false
    @Published var embedded: TagSnapshot?
    @Published var expanded = false
    @Published var fileInfo: [(String, String)] = []
}

struct RecordingDetails: View {
    @ObservedObject var player: Player
    let track: Recording
    @StateObject private var form = MetadataPresentation()

    private var rows: [(String, String)] {
        var rows = track.metadata?.details ?? []
        let tags = form.embedded?.values ?? track.extraTags ?? [:]
        for key in ["Arranger", "Recording date", "Release date", "Label", "Catalogue number", "ISRC", "Copyright", "Comments"] {
            if let value = tags[key]?.nonempty { rows.append((key, value)) }
        }
        return rows
    }

    var body: some View {
        HStack {
            CaptionLabel("Recording details")
            if track.canEditTags {
                Button { form.editing = true } label: {
                    Image(systemName: "pencil").frame(width: 24, height: 24).contentShape(Rectangle())
                }
                .buttonStyle(.plain).foregroundStyle(Finish.rust)
                .accessibilityLabel("Edit metadata")
                .disabled(player.transport.active || !player.ready)
                .help(player.transport.active ? "Stop playback to edit metadata" : "Edit metadata")
            }
        }
        .sheet(isPresented: $form.editing) {
            MetadataEditor(player: player, track: track)
        }
        .task(id: player.tagRevision) {
            guard track.fallbackFileType == "DSF", track.trackNumber.isEmpty else { return }
            do {
                try await Task.sleep(nanoseconds: 200_000_000)
                let snapshot = try await TagSnapshot.read(track, backend: player.backend)
                if !Task.isCancelled { form.embedded = snapshot }
            } catch { if !Task.isCancelled { form.embedded = nil } }
        }
        if !rows.isEmpty { RecordingFields(rows: rows) }
        DisclosureGroup("File information and other tags", isExpanded: $form.expanded) {
            VStack(alignment: .leading, spacing: 10) {
                RecordingFields(rows: track.technicalRows + form.fileInfo)
                if let tags = form.embedded?.values {
                    ForEach(tags.keys.sorted().filter { $0.hasPrefix("Custom · ") || $0.hasPrefix("Other · ") || $0 == "Front cover" }, id: \.self) { key in
                        VStack(alignment: .leading, spacing: 3) {
                            Text(key).foregroundStyle(Finish.secondary)
                            Text(tags[key] ?? "").textSelection(.enabled)
                        }
                    }
                }
            }.padding(.top, 10)
        }.font(Finish.value)
        .task(id: form.expanded ? player.tagRevision : nil) {
            guard form.expanded else { return }
            form.fileInfo = []
            guard let reply = try? await player.backend.request(["FILE_INFO", track.path, track.trackNumber]),
                  reply.count == 3, reply[0] == "FILE_INFO", let size = Int64(reply[2]) else { return }
            form.fileInfo = [("Channels", reply[1]), ("File size", ByteCountFormatter.string(fromByteCount: size, countStyle: .file))]
        }
    }
}

private final class MetadataDraft: ObservableObject {
    @Published var source: TagSnapshot?
    @Published var draft = TagValues()
    @Published var failure = ""
    @Published var saving = false
    @Published var status = ""
    @Published var album = false
    @Published var confirm = false
    @Published var reset = false
    @Published var imageURL: URL?
    @Published var removeCover = false
}

private struct MetadataEditor: View {
    @ObservedObject var player: Player
    let track: Recording
    @StateObject private var form = MetadataDraft()
    @Environment(\.dismiss) private var dismiss

    private var count: Int { player.editTargets(track).count }
    private var confirmationTitle: String {
        if form.reset { return "Restore this track from the SACD image?" }
        if track.isDiscImage { return "Update \(count) local tracks?" }
        return form.album ? "Replace \(count) DSF files?" : "Replace \(track.sourceURL.lastPathComponent)?"
    }
    private var confirmationText: String {
        if form.reset { return "This removes your local corrections for this track." }
        var lines = changes.keys.sorted().map { key in
            guard let value = changes[key], !value.isEmpty else { return "Remove " + key }
            if key == "Front cover" { return "Front cover · " + URL(fileURLWithPath: value).lastPathComponent }
            return key + " · " + String(value.prefix(90)) + (value.count > 90 ? "…" : "")
        }
        if !track.isDiscImage {
            lines.append("\nEach original is replaced after verification. Keep a backup.")
            if form.album { lines.append("Earlier files remain saved if a later file fails.") }
        }
        return lines.joined(separator: "\n")
    }
    private var changes: TagValues {
        guard let source = form.source else { return [:] }
        var changed = form.draft.filter { $0.value != (source.values[$0.key] ?? "") }
        if let imageURL = form.imageURL { changed["Front cover"] = imageURL.path }
        if form.removeCover { changed["Front cover"] = "" }
        return changed
    }

    private func section(_ title: String, _ keys: [String]) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            CaptionLabel(title)
            ForEach(keys, id: \.self) { key in
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text(key).foregroundStyle(Finish.secondary)
                        .frame(width: 135, alignment: .trailing).lineLimit(2).help(key)
                    if form.source?.locked.contains(key) == true {
                        Text(form.draft[key] ?? "").textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                            .help("Multiple values or a read-only tag")
                    } else {
                        TextField("", text: Binding(get: { form.draft[key] ?? "" }, set: { form.draft[key] = $0 }), axis: .vertical)
                            .lineLimit(1...4).textFieldStyle(.roundedBorder).accessibilityLabel(key)
                            .disabled(form.album && !TagSnapshot.shared.contains(key))
                    }
                }
            }
        }
    }

    private func chooseCover() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.jpeg, .png]
        panel.allowsMultipleSelection = false
        guard panel.runModal() == .OK, let url = panel.url else { return }
        guard let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, size <= 8 * 1024 * 1024,
              let image = CGImageSourceCreateWithURL(url as CFURL, nil),
              CGImageSourceCreateThumbnailAtIndex(image, 0, [kCGImageSourceCreateThumbnailFromImageAlways: true,
                  kCGImageSourceThumbnailMaxPixelSize: 128] as CFDictionary) != nil else {
            form.failure = "Choose a readable JPEG or PNG up to 8 MiB."
            return
        }
        form.failure = ""
        form.imageURL = url
        form.removeCover = false
    }

    private var artwork: some View {
        VStack(alignment: .leading, spacing: 8) {
            CaptionLabel("Embedded front cover")
            HStack {
                if let imageURL = form.imageURL, let preview = NSImage(contentsOf: imageURL) {
                    Image(nsImage: preview).resizable().scaledToFit().frame(width: 56, height: 56)
                }
                Text(form.removeCover ? "Remove on save" : form.imageURL?.lastPathComponent ?? form.draft["Front cover"] ?? "None")
                    .foregroundStyle(Finish.secondary).lineLimit(2)
                Spacer()
                Button("Choose…", action: chooseCover)
                if form.imageURL != nil || form.removeCover {
                    Button("Undo") { form.imageURL = nil; form.removeCover = false }
                } else if form.draft["Front cover"] != nil {
                    Button("Remove") { form.removeCover = true }
                }
            }.disabled(form.source?.locked.contains("Front cover") == true)
            Text("Folder artwork is separate and remains unchanged.").font(.caption).foregroundStyle(.secondary)
        }
    }

    private func save() {
        guard let source = form.source else { return }
        form.saving = true
        form.failure = ""
        form.status = "Checking metadata…"
        Task {
            defer { form.saving = false }
            do {
                try await player.saveTags(track, snapshot: source, edits: changes, album: form.album, reset: form.reset) { n, total in
                    form.status = "Writing and verifying file \(n) of \(total)…"
                }
                dismiss()
            } catch {
                form.failure = error.localizedDescription
                form.reset = false
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Edit metadata").font(.title2.bold())
            Text(track.isDiscImage ? "\(track.sourceURL.lastPathComponent) · Track \(track.trackNumber)" :
                    track.sourceURL.lastPathComponent).lineLimit(1).truncationMode(.middle).help(track.path)
            Label(track.isDiscImage ? "Saved in Rust in Peace. The SACD image stays unchanged." :
                    "Saves directly to DSF after verifying the audio byte for byte.",
                  systemImage: track.isDiscImage ? "opticaldisc" : "doc").foregroundStyle(Finish.secondary)
            Finish.rule
            if let source = form.source {
                ScrollView {
                    VStack(alignment: .leading, spacing: 20) {
                        ForEach(TagSnapshot.sections, id: \.0) { title, keys in section(title, keys) }
                        if !track.isDiscImage { artwork }
                        let extra = source.values.keys.sorted().filter { $0.hasPrefix("Custom · ") || $0.hasPrefix("Other · ") }
                        if !extra.isEmpty { section("Other tags", extra) }
                    }.padding(.vertical, 6).padding(.trailing, 12)
                }.disabled(form.saving)
                if count > 1 {
                    Toggle("Apply changed fields to all \(count) \(track.isDiscImage ? "tracks" : "DSF files") in this album", isOn: $form.album)
                        .disabled(form.saving || !Set(changes.keys).isSubset(of: TagSnapshot.shared))
                        .help("Only shared fields can be changed across the album. Per-track edits disable this option.")
                }
            } else if form.failure.isEmpty { ProgressView() }
            if !form.failure.isEmpty { Text(form.failure).foregroundStyle(.orange).textSelection(.enabled) }
            Finish.rule
            HStack {
                if form.saving {
                    ProgressView().controlSize(.small)
                    Text(form.status).foregroundStyle(Finish.secondary)
                } else if track.isDiscImage && player.saved.discEdits?[track.tagIdentity] != nil && !form.album {
                    Button("Restore original metadata") { form.reset = true; form.confirm = true }
                } else if !changes.isEmpty {
                    Button("Revert changes") { form.draft = form.source?.values ?? [:]; form.imageURL = nil; form.removeCover = false; form.failure = "" }
                }
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction).disabled(form.saving)
                Button(track.isDiscImage ? "Save" : "Save to DSF…") {
                    form.reset = false
                    if track.isDiscImage && !form.album { save() } else { form.confirm = true }
                }.keyboardShortcut(.defaultAction)
                    .disabled(form.saving || changes.isEmpty || player.busy || player.transport.active)
            }
        }
        .padding(22).frame(width: 610, height: form.source == nil ? 280 : 610)
        .background(Finish.graphite).preferredColorScheme(.dark)
        .interactiveDismissDisabled(form.saving || !changes.isEmpty)
        .alert(confirmationTitle, isPresented: $form.confirm) {
            Button("Cancel", role: .cancel) { form.reset = false }
            Button(form.reset ? "Restore" : "Save", action: save)
        } message: {
            Text(confirmationText)
        }
        .task {
            do {
                let snapshot = try await TagSnapshot.read(track, backend: player.backend)
                form.draft = snapshot.values
                form.source = snapshot
            } catch { form.failure = error.localizedDescription }
        }
    }
}
