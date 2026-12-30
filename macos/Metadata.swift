import AppKit
import SwiftUI
import UniformTypeIdentifiers

typealias TagValues = [String: String]

struct TagSnapshot {
    var values: TagValues
    var stamp = ""
    var locked = Set<String>()
    struct Credit {
        let label: String
        let value: String
    }
    var credits = [String: [Credit]]()
    static let artistFields: Set<String> = ["Artist", "Album artist"]

    func conflicting(_ key: String) -> Bool {
        Set(credits[key, default: []].map(\.value)).count > 1
    }

    static let sections = [
        ("Recording", ["Title", "Artist", "Album", "Album artist", "Disc", "Track"]),
        ("Composition", ["Composer", "Arranger", "Work", "Movement", "Movement number"]),
        ("Performance", ["Conductor", "Orchestra", "Soloist"]),
        ("Publication", ["Date", "Recording date", "Release date", "Genre", "Label", "Catalogue number",
                         "ISRC", "Copyright", "Comments"])
    ]
    static let shared: Set<String> = ["Artist", "Album", "Album artist", "Composer", "Arranger", "Work", "Conductor",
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
            if artistFields.contains(key), reply[i+2].hasPrefix("credit:") {
                let label = String(reply[i+2].dropFirst("credit:".count))
                let value = reply[i+1]
                snapshot.credits[key, default: []].append(Credit(label: label, value: value))
                if snapshot.values[key] == nil { snapshot.values[key] = value }
                continue
            }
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
        .task(id: player.canRefreshArtists) { await player.refreshVisibleArtist(track) }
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
    @Published var resolved = Set<String>()
    @Published var reuse = Set<String>()

    func load(_ snapshot: TagSnapshot) {
        source = snapshot
        draft = snapshot.values
        resolved = []
        reuse = []
        imageURL = nil
        removeCover = false
        failure = ""
    }

    func setCredit(_ key: String, _ text: String) {
        draft[key] = text
        if source?.conflicting(key) == true { resolved.insert(key) }
    }
    @Published var confirm = false
    @Published var destination: UUID?
    @Published var reset = false
    @Published var imageURL: URL?
    @Published var removeCover = false
}

// Preserve the distinction between one literal name and several credited
// performers. Punctuation in a name never acts as a separator.
private struct ArtistRows: View {
    @ObservedObject var form: MetadataDraft
    let field: String
    private var names: [String] { (form.draft[field] ?? "").components(separatedBy: "\0") }
    private var copies: [TagSnapshot.Credit] { form.source?.credits[field] ?? [] }

    private func update(_ edit: (inout [String]) -> Void) {
        var items = names
        edit(&items)
        form.draft[field] = items.joined(separator: "\0")
    }

    private func binding(_ index: Int) -> Binding<String> {
        Binding(get: { names.indices.contains(index) ? names[index] : "" }, set: { value in
            update { if $0.indices.contains(index) { $0[index] = value } }
        })
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(names.indices, id: \.self) { i in
                HStack(spacing: 6) {
                    TextField("", text: binding(i), axis: .vertical)
                        .lineLimit(1...4).textFieldStyle(.roundedBorder)
                        .accessibilityLabel("\(field) \(i+1)")
                    if names.count > 1 {
                        Button { update { $0.remove(at: i) } } label: { Image(systemName: "minus.circle") }
                            .help("Remove this name").accessibilityLabel("Remove \(field) \(i+1)")
                    }
                    if i == names.count - 1 {
                        Button { update { $0.append("") } } label: { Image(systemName: "plus.circle") }
                            .disabled(names.last?.isEmpty == true)
                            .help("Add another name").accessibilityLabel("Add another \(field.lowercased())")
                    }
                }.buttonStyle(.borderless)
            }
            if field == "Album artist", let artist = form.draft["Artist"], !artist.isEmpty {
                Button("Copy from Artist") { form.setCredit(field, artist) }
                    .buttonStyle(.link).font(.caption)
            }
            if form.source?.conflicting(field) == true {
                Text("Tags disagree. Choose a value or edit above to synchronize them.").foregroundStyle(.orange)
                ForEach(copies.indices, id: \.self) { index in
                    let copy = copies[index]
                    HStack {
                        Text(copy.label + " · " + copy.value.replacingOccurrences(of: "\0", with: " • "))
                        Spacer()
                        Button("Use") { form.setCredit(field, copy.value) }.controlSize(.small)
                    }
                }
            } else if copies.count > 1 {
                Text(copies.count == 2 ? "Edits update both matching tags." : "Edits update all \(copies.count) matching tags.")
                    .font(.caption).foregroundStyle(Finish.secondary)
            }
            if form.album, let value = form.draft[field], !value.isEmpty, value == form.source?.values[field],
               !form.resolved.contains(field), form.source?.conflicting(field) == false {
                Toggle("Use this value across the album", isOn: Binding(
                    get: { form.reuse.contains(field) },
                    set: { if $0 { form.reuse.insert(field) } else { form.reuse.remove(field) } }))
                    .controlSize(.small)
            }
        }.font(Finish.value)
    }
}

// Keep the editor independent of the playback queue and the selection behind the sheet.
private final class MetadataCursor: ObservableObject {
    @Published var current: UUID?
}

private struct MetadataEditor: View {
    @ObservedObject var player: Player
    let track: Recording
    @StateObject private var cursor = MetadataCursor()

    var body: some View {
        let current = player.recordings.first { $0.id == (cursor.current ?? track.id) } ?? track
        TrackMetadataForm(player: player, track: current, position: player.editorPosition(current)) { id in
            cursor.current = id
        }
        .id(current.id)
    }
}

private struct TrackMetadataForm: View {
    @ObservedObject var player: Player
    let track: Recording
    let position: EditorPosition
    let move: (UUID) -> Void
    @StateObject private var form = MetadataDraft()
    @Environment(\.dismiss) private var dismiss

    private var targets: [Recording] {
        player.editTargets(track, matchingCredits: Set(changes.keys).isSubset(of: TagSnapshot.artistFields))
    }
    private var count: Int { targets.count }
    private var includesVariants: Bool { count > player.editTargets(track).count }
    private var confirmationTitle: String {
        if form.reset { return "Restore this track from the SACD image?" }
        if form.destination != nil {
            if form.album { return "Save changes to \(count) tracks before moving?" }
            return track.isDiscImage ? "Save local changes before moving?" : "Save changes to this DSF before moving?"
        }
        if track.isDiscImage { return "Update \(count) local tracks?" }
        return form.album ? "Update \(count) DSF files?" : "Replace \(track.sourceURL.lastPathComponent)?"
    }
    private var confirmationText: String {
        if form.reset { return "This removes your local corrections for this track." }
        var lines = changes.keys.sorted().map { key in
            guard let value = changes[key], !value.isEmpty else { return "Remove " + key }
            if key == "Front cover" { return "Front cover · " + URL(fileURLWithPath: value).lastPathComponent }
            let display = value.replacingOccurrences(of: "\0", with: " • ")
            return key + " · " + String(display.prefix(90)) + (display.count > 90 ? "…" : "")
        }
        if !track.isDiscImage {
            if !TagSnapshot.artistFields.isDisjoint(with: changes.keys) {
                lines.append("All copies of each changed artist field will match.")
                if form.album && includesVariants {
                    lines.append("Includes tracks with different album artists in \(track.albumFolder.lastPathComponent).")
                }
            }
            lines.append("\nEach original is replaced after verification. Keep a backup.")
            if form.album { lines.append("Earlier files remain saved if a later file fails.") }
        }
        return lines.joined(separator: "\n")
    }
    private var changes: TagValues {
        guard let source = form.source else { return [:] }
        var changed = form.draft.filter { $0.value != (source.values[$0.key] ?? "") }
        for key in TagSnapshot.artistFields where !track.isDiscImage {
            let text = form.draft[key] ?? ""
            let cleaned = text.components(separatedBy: "\0").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty }.joined(separator: "\0")
            let reuse = form.album && form.reuse.contains(key)
            let edited = changed[key] != nil && cleaned != (source.values[key] ?? "")
            changed[key] = edited || form.resolved.contains(key) || reuse ? cleaned : nil
        }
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
                    if !track.isDiscImage && TagSnapshot.artistFields.contains(key) {
                        ArtistRows(form: form, field: key)
                    } else if form.source?.locked.contains(key) == true {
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

    private func navigate(to id: UUID) {
        guard !form.saving else { return }
        if changes.isEmpty {
            move(id)
        } else {
            form.reset = false
            form.destination = id
            form.confirm = true
        }
    }

    private func navigationButton(_ title: String, _ symbol: String, _ target: UUID?) -> some View {
        Button {
            if let target { navigate(to: target) }
        } label: {
            Image(systemName: symbol).font(.system(size: 12, weight: .semibold))
                .frame(width: 24, height: 20)
        }
        .accessibilityLabel(title).help(title)
        .disabled(target == nil || form.saving || player.busy)
    }

    private func save() {
        guard let source = form.source else { return }
        let destination = form.destination
        form.destination = nil
        form.saving = true
        form.failure = ""
        form.status = "Checking metadata…"
        Task {
            defer { form.saving = false }
            do {
                try await player.saveTags(track, snapshot: source, edits: changes, album: form.album, reset: form.reset) { n, total in
                    form.status = "Writing and verifying file \(n) of \(total)…"
                }
                // An album or album-artist change can split the section during the save.
                let current = player.editorPosition(track)
                if let destination, destination == current.previous || destination == current.next {
                    move(destination)
                } else {
                    dismiss()
                }
            } catch {
                form.failure = error.localizedDescription
                form.reset = false
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 9) {
                Text("Edit metadata").font(.title2.bold())
                Spacer()
                navigationButton("Previous track in album", "chevron.left", position.previous)
                Text("\(position.index + 1) of \(position.count)")
                    .font(.callout.monospacedDigit()).foregroundStyle(Finish.secondary)
                navigationButton("Next track in album", "chevron.right", position.next)
            }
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
                if count > 1 || form.album {
                    Toggle("Apply changed fields to all \(count) \(track.isDiscImage ? "tracks" : "DSF files") in this album", isOn: $form.album)
                        .disabled(form.saving || !Set(changes.keys).isSubset(of: TagSnapshot.shared))
                        .help("Only shared fields can be changed across the album. Per-track edits disable this option.")
                    if count < 2 {
                        Text("Only this track matches. Turn off album editing to save it.").font(.caption).foregroundStyle(.orange)
                    } else if includesVariants {
                        Text("Includes different album artists with the same album title and folder.")
                            .font(.caption).foregroundStyle(Finish.secondary)
                    }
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
                    Button("Revert changes") { if let source = form.source { form.load(source) } }
                }
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction).disabled(form.saving)
                Button(track.isDiscImage ? "Save" : "Save to DSF…") {
                    form.reset = false
                    if track.isDiscImage && !form.album { save() } else { form.confirm = true }
                }.keyboardShortcut(.defaultAction)
                    .disabled(form.saving || changes.isEmpty || player.busy || player.transport.active || (form.album && count < 2))
            }
        }
        .padding(22).frame(width: 610, height: 610)
        .background(Finish.graphite).preferredColorScheme(.dark)
        .interactiveDismissDisabled(form.saving || !changes.isEmpty)
        .alert(confirmationTitle, isPresented: $form.confirm) {
            Button(form.destination == nil ? "Cancel" : "Keep editing", role: .cancel) {
                form.reset = false
                form.destination = nil
            }
            if let destination = form.destination {
                Button("Discard and move", role: .destructive) { move(destination) }
            }
            Button(form.reset ? "Restore" : (form.destination == nil ? "Save" : "Save and move"), action: save)
                .disabled(form.album && count < 2)
        } message: {
            Text(confirmationText)
        }
        .task {
            do {
                let snapshot = try await TagSnapshot.read(track, backend: player.backend)
                try Task.checkCancellation()
                form.load(snapshot)
            } catch is CancellationError {
            } catch { form.failure = error.localizedDescription }
        }
    }
}
