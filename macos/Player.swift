import AppKit
import SwiftUI
import UniformTypeIdentifiers

struct OutputDevice: Identifiable {
    let id: String
    let name: String
}

struct Transport {
    var state = "stopped"
    var index = 0
    var elapsed = 0.0
    var duration = 0.0
    var format = ""
    var device = ""
    var carrier = ""
    var rate = 0
    var sampleEncoding = ""
    var warning = ""
    var active: Bool { state != "stopped" }
}

@MainActor
final class Player: ObservableObject {
    let backend: Backend
    private let storeURL: URL
    init(backend: Backend = Backend(executable: Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/dsd-rust")),
         storeURL: URL = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("DSD Player/playlists.json")) {
        self.backend = backend
        self.storeURL = storeURL
    }

    @Published private(set) var saved = SavedPlaylists()
    var recordings: [Recording] { saved.current.tracks }
    @Published private(set) var queuedList: UUID?
    private(set) var queued: [Recording] = []
    var showingQueue: Bool { queuedList == saved.selected }
    var playingRecording: Recording? {
        guard transport.active, queued.indices.contains(transport.index) else { return nil }
        return queued[transport.index]
    }
    @Published private(set) var repeatMode: RepeatMode = .off
    @Published private(set) var bookmark: Bookmark?
    private var queueInstalled = false
    private var operation: Task<Void, Never>?
    private var lastSave = Date.distantPast
    private var revision = 0
    var hasOutput: Bool { devices.contains { $0.id == selectedDevice } }
    var canStop: Bool { ready && (starting || (transport.active && !busy)) }
    var transportLabel: String {
        if starting { return "Starting…" }
        return busy ? "Working…" : transport.state.capitalized
    }
    var canResume: Bool { !transport.active && hasOutput && bookmark != nil }
    var albums: [AlbumGroup] { AlbumGroup.group(recordings) }

    func selectDevice(_ uid: String) {
        guard !transport.active, uid != selectedDevice else { return }
        selectedDevice = uid
        saveProgress()
    }

    func selectTrack(_ id: UUID?) {
        selection = id
        saveProgress()
    }

    @discardableResult
    func shutdown() async -> String? {
        ready = false
        revision += 1
        let interruptedStart = starting
        operation?.cancel()
        await operation?.value
        if !interruptedStart, transport.active, let status = try? await backend.request(["STATUS"]) {
            try? apply(status)
        }
        saveProgress()
        return await backend.shutdown()
    }
    @Published var devices: [OutputDevice] = []
    @Published var selectedDevice = ""
    @Published var selection: UUID?
    @Published var transport = Transport()
    @Published var error = ""
    @Published private(set) var starting = false
    @Published var busy = false
    @Published var ready = false
    private var polling = false
    private var started = false
    private var loadedPlaylists = false

    func start() async {
        guard !started else { return }
        started = true
        do {
            guard try await backend.request(["HELLO", "1"]) == ["READY", "1"] else {
                throw BridgeError.message("Incompatible playback process.")
            }
            saved = try SavedPlaylists.read(from: storeURL)
            loadedPlaylists = true
            if let memory = saved.playback {
                selectedDevice = memory.output
                repeatMode = memory.repeatMode
                queued = memory.queue
                queuedList = saved.lists.contains { $0.id == memory.linkedPlaylist } ? memory.linkedPlaylist : nil
                if let resume = memory.bookmark, resume.elapsed.isFinite, resume.elapsed >= 0,
                   queued.contains(where: { $0.id == resume.track }) { bookmark = resume }
                selection = recordings.first { $0.id == memory.selection }?.id
            }
            selection = selection ?? recordings.first?.id
            ready = true
            try await updateDevices()
        } catch { self.error = error.localizedDescription }
    }

    private func updateDevices() async throws {
        let fields = try await backend.request(["DEVICES"])
        guard fields.first == "DEVICES", fields.count % 2 == 1 else { throw invalidReply }
        devices = stride(from: 1, to: fields.count, by: 2).map { OutputDevice(id: fields[$0], name: fields[$0+1]) }
    }

    private var invalidReply: BridgeError { .message("Unexpected response from the playback process.") }

    func perform(_ operation: @escaping @MainActor () async throws -> Void) {
        guard ready, !busy else { return }
        revision += 1
        busy = true
        error = ""
        self.operation = Task {
            defer { busy = false; self.operation = nil }
            do { try await operation() }
            catch is CancellationError {}
            catch { self.error = error.localizedDescription }
        }
    }

    func copyDiagnostics() async {
        do {
            let fields = try await backend.request(["DIAGNOSTICS"])
            guard fields.starts(with: ["DIAGNOSTICS", "1"]), fields.count.isMultiple(of: 2) else { throw invalidReply }
            let report = stride(from: 2, to: fields.count, by: 2).map {
                "\(fields[$0]) = \(fields[$0 + 1])"
            }.joined(separator: "\n")
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(report, forType: .string)
        } catch { self.error = error.localizedDescription }
    }

    func refreshDevices() { perform { try await self.updateDevices() } }

    func revealInFinder(_ recording: Recording) {
        perform {
            let reply = try await self.backend.request(["SOURCE", recording.path, recording.trackNumber])
            guard reply.count == 2, reply[0] == "SOURCE" else { throw self.invalidReply }
            let url = URL(fileURLWithPath: reply[1])
            guard FileManager.default.fileExists(atPath: url.path) else {
                throw BridgeError.message("File unavailable: \(url.lastPathComponent)")
            }
            NSWorkspace.shared.activateFileViewerSelecting([url])
        }
    }

    func chooseMusic(folder: Bool) {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = folder
        panel.canChooseFiles = !folder
        panel.allowsMultipleSelection = true
        if !folder {
            panel.allowedContentTypes = ["dsf", "dff", "flac", "iso", "cue"].compactMap { UTType(filenameExtension: $0) }
        }
        panel.prompt = "Add"
        guard panel.runModal() == .OK else { return }
        add(paths: panel.urls.map(\.path))
    }

    func add(paths: [String]) {
        perform { try await self.append(paths) }
    }

    func acceptDrop(_ providers: [NSItemProvider]) -> Bool {
        let type = UTType.fileURL.identifier
        let files = providers.filter { $0.hasItemConformingToTypeIdentifier(type) }
        guard ready, !busy, !files.isEmpty else { return false }
        // Request the data while the drop callback still holds Finder's access.
        let transfers = files.map { provider in
            AsyncThrowingStream<Data, Error> { stream in
                provider.loadDataRepresentation(forTypeIdentifier: type) { data, error in
                    if let data {
                        stream.yield(data)
                        stream.finish()
                    } else {
                        stream.finish(throwing: error ?? BridgeError.message("Could not read the dropped file."))
                    }
                }
            }
        }
        perform {
            var paths: [String] = []
            for transfer in transfers {
                var iterator = transfer.makeAsyncIterator()
                guard let data = try await iterator.next(),
                      let url = URL(dataRepresentation: data, relativeTo: nil), url.isFileURL else {
                    throw BridgeError.message("Drag files or folders from Finder.")
                }
                paths.append(url.path)
            }
            try await self.append(paths)
        }
        return true
    }

    private func append(_ paths: [String]) async throws {
        let fields = try await backend.request(["IMPORT_DETAIL"] + paths)
        let additions = try decodeRecordings(fields)
        try await replaceTracks(AlbumGroup.importing(additions, into: recordings))
    }

    private func decodeRecordings(_ fields: [String]) throws -> [Recording] {
        let width = 19
        guard fields.first == "RATE_DETAIL", (fields.count - 1).isMultiple(of: width) else { throw invalidReply }
        return stride(from: 1, to: fields.count, by: width).map {
            Recording(path: fields[$0], trackNumber: fields[$0 + 1], title: fields[$0 + 2],
                      artist: fields[$0 + 3], album: fields[$0 + 4],
                      metadata: ClassicalMetadata(fields[($0 + 5)..<($0 + 17)]),
                      media: MediaInfo(fileType: fields[$0 + 17], rate: fields[$0 + 18]))
        }
    }

    func refreshPlaylistMetadata() {
        perform {
            let tracks = self.recordings
            let fields = ["DETAILS"] + tracks.flatMap { [$0.path, $0.trackNumber] }
            var refreshed = try self.decodeRecordings(await self.backend.request(fields))
            guard refreshed.count == tracks.count else { throw self.invalidReply }
            for i in tracks.indices {
                refreshed[i].id = tracks[i].id
            }
            try await self.replaceTracks(refreshed)
        }
    }

    private func memory(selection: UUID?) -> PlaybackMemory {
        PlaybackMemory(output: selectedDevice, repeatMode: repeatMode, selection: selection,
                       queue: queued, linkedPlaylist: queuedList, bookmark: bookmark)
    }

    private func saveProgress() {
        guard loadedPlaylists else { return }
        var snapshot = saved
        snapshot.playback = memory(selection: selection)
        do {
            try snapshot.save(to: storeURL)
            lastSave = .now
        } catch {
            self.error = error.localizedDescription
        }
    }

    private func commit(_ next: SavedPlaylists) throws {
        let selected = next.current.tracks.first { $0.id == selection }?.id ?? next.current.tracks.first?.id
        var snapshot = next
        snapshot.playback = memory(selection: selected)
        try snapshot.save(to: storeURL)
        saved = snapshot
        selection = selected
    }

    func selectPlaylist(_ id: UUID) {
        perform {
            var next = self.saved
            guard next.lists.contains(where: { $0.id == id }) else { return }
            next.selected = id
            try self.commit(next)
        }
    }

    func namePlaylist(_ name: String, create: Bool) {
        let title = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty else { return }
        perform {
            var next = self.saved
            if create {
                let list = Playlist(name: title)
                next.lists.append(list)
                next.selected = list.id
            } else if let i = next.lists.firstIndex(where: { $0.id == next.selected }) {
                next.lists[i].name = title
            }
            try self.commit(next)
        }
    }

    func deletePlaylist() {
        perform {
            let deletedQueue = self.showingQueue
            var next = self.saved
            next.lists.removeAll { $0.id == self.saved.selected }
            if let first = next.lists.first { next.selected = first.id }
            else { next = SavedPlaylists() }
            try self.commit(next)
            if deletedQueue { try await self.setQueue([], list: nil) }
        }
    }

    func moveSelection(_ direction: Int) {
        guard let i = recordings.firstIndex(where: { $0.id == selection }),
              recordings.indices.contains(i + direction) else { return }
        var tracks = recordings
        tracks.swapAt(i, i + direction)
        perform { try await self.replaceTracks(tracks) }
    }

    func removeSelection() {
        guard let selection else { return }
        let tracks = recordings.filter { $0.id != selection }
        perform { try await self.replaceTracks(tracks) }
    }

    private func replaceTracks(_ tracks: [Recording]) async throws {
        var next = saved
        guard let i = next.lists.firstIndex(where: { $0.id == next.selected }) else { return }
        next.lists[i].tracks = tracks
        try commit(next)
        if showingQueue { try await setQueue(tracks, list: next.selected) }
    }

    func removeAlbum(_ album: AlbumGroup) {
        let ids = album.ids
        perform { try await self.replaceTracks(self.recordings.filter { !ids.contains($0.id) }) }
    }

    func sortAlbum(_ id: UUID) {
        perform {
            var groups = self.albums
            guard let index = groups.firstIndex(where: { $0.id == id }) else { return }
            groups[index].tracks = groups[index].sortedTracks
            try await self.replaceTracks(groups.flatMap(\.tracks))
        }
    }

    func moveAlbum(_ id: UUID, by direction: Int) {
        var groups = albums
        guard let i = groups.firstIndex(where: { $0.id == id }), groups.indices.contains(i + direction) else { return }
        groups.swapAt(i, i + direction)
        let reordered = groups.flatMap(\.tracks)
        perform { try await self.replaceTracks(reordered) }
    }

    func copyAlbum(_ album: AlbumGroup, to playlist: UUID) {
        perform {
            if playlist == self.saved.selected {
                try await self.replaceTracks(self.recordings + album.tracks.map { $0.copyForQueue() })
                return
            }
            var next = self.saved
            guard let i = next.lists.firstIndex(where: { $0.id == playlist }) else { return }
            next.lists[i].tracks.append(contentsOf: album.tracks.map { $0.copyForQueue() })
            try self.commit(next)
            if self.queuedList == playlist { try await self.setQueue(next.lists[i].tracks, list: playlist) }
        }
    }

    private func setQueue(_ tracks: [Recording], list: UUID?) async throws {
        let previous = queueInstalled ? queued : []
        let old = Dictionary(uniqueKeysWithValues: previous.enumerated().map { ($0.element.id, String($0.offset)) })
        let fields = ["QUEUE"] + tracks.flatMap { [$0.path, $0.trackNumber, old[$0.id] ?? ""] }
        let oldPlaying = playingRecording?.id
        let status = try await backend.request(fields)
        queued = tracks
        queuedList = list
        queueInstalled = true
        if let bookmark, !queued.contains(where: { $0.id == bookmark.track }) { self.bookmark = nil }
        try apply(status, followTrack: false)
        if showingQueue, let playing = playingRecording?.id, playing != oldPlaying { selection = playing }
        saveProgress()
    }

    func play(_ id: UUID) {
        guard let index = recordings.firstIndex(where: { $0.id == id }), hasOutput else { return }
        selection = id
        perform {
            if !self.showingQueue || !self.queueInstalled {
                try await self.setQueue(self.recordings, list: self.saved.selected)
            }
            try await self.playIndex(index)
        }
    }

    func playAlbum(_ album: AlbumGroup, startingAt trackID: UUID? = nil) {
        guard hasOutput, let start = trackID ?? album.tracks.first?.id,
              let index = album.tracks.firstIndex(where: { $0.id == start }) else { return }
        let tracks = Array(album.tracks[index...])
        perform {
            if let trackID { self.selection = trackID }
            try await self.setQueue(tracks, list: nil)
            try await self.playIndex(0)
        }
    }

    func playQueued(_ id: UUID) {
        guard hasOutput, let index = queued.firstIndex(where: { $0.id == id }) else { return }
        perform { try await self.playIndex(index) }
    }

    func resumeSaved() {
        guard canResume, let bookmark,
              let index = queued.firstIndex(where: { $0.id == bookmark.track }) else { return }
        perform { try await self.playIndex(index, seconds: bookmark.elapsed) }
    }

    private func playIndex(_ index: Int, seconds: Double = 0) async throws {
        try Task.checkCancellation()
        starting = true
        defer { starting = false }
        do {
            if !queueInstalled { try await setQueue(queued, list: queuedList) }
            _ = try await backend.request(["REPEAT", repeatMode.rawValue])
            try Task.checkCancellation()
            var reply = try await backend.request(["START", selectedDevice, String(index), String(seconds)])
            while reply == ["PENDING"] {
                try await Task.sleep(nanoseconds: 20_000_000)
                reply = try await backend.request(["START_STATUS"])
            }
            try Task.checkCancellation()
            try apply(reply)
            saveProgress()
        } catch is CancellationError {
            // Quit owns final teardown and keeps the last bookmark.
            if ready {
                try await sendTransport(["STOP"])
                if error.isEmpty { bookmark = nil; saveProgress() }
            }
            throw CancellationError()
        } catch {
            transport = Transport()
            throw error
        }
    }

    func addToQueue(_ tracks: [Recording], next: Bool) {
        let additions = tracks.map { $0.copyForQueue() }
        guard !additions.isEmpty else { return }
        perform {
            if next && self.transport.active {
                let reply = try await self.backend.request(["NEXT"] + additions.flatMap { [$0.path, $0.trackNumber] })
                guard reply.count == 14, reply[0] == "INSERTED", let index = Int(reply[1]),
                      (0...self.queued.count).contains(index) else { throw self.invalidReply }
                self.queued.insert(contentsOf: additions, at: index)
                self.queuedList = nil
                try self.apply(Array(reply.dropFirst(2)))
                self.saveProgress()
            } else {
                let tracks = next ? additions + self.queued : self.queued + additions
                try await self.setQueue(tracks, list: nil)
            }
        }
    }

    func moveQueued(_ id: UUID, by direction: Int) {
        guard let index = queued.firstIndex(where: { $0.id == id }), queued.indices.contains(index + direction) else { return }
        var next = queued
        next.swapAt(index, index + direction)
        perform { try await self.setQueue(next, list: nil) }
    }

    func removeQueued(_ id: UUID) {
        perform { try await self.setQueue(self.queued.filter { $0.id != id }, list: nil) }
    }

    func clearQueue() {
        perform { try await self.setQueue([], list: nil) }
    }

    func setRepeat(_ mode: RepeatMode) {
        perform {
            try self.apply(await self.backend.request(["REPEAT", mode.rawValue]))
            self.repeatMode = mode
            self.saveProgress()
        }
    }

    private func stepTarget(_ delta: Int) -> Int? {
        if transport.active {
            let target = transport.index + delta
            if queued.indices.contains(target) { return target }
            if repeatMode == .queue, queued.count > 1 { return delta > 0 ? 0 : queued.count - 1 }
        } else if let index = recordings.firstIndex(where: { $0.id == selection }),
                  recordings.indices.contains(index + delta) { return index + delta }
        return nil
    }

    func canSkip(_ delta: Int) -> Bool { stepTarget(delta) != nil }

    func skip(_ delta: Int) {
        guard let index = stepTarget(delta) else { return }
        if transport.active {
            perform { try await self.playIndex(index) }
        } else {
            selectTrack(recordings[index].id)
        }
    }

    private func markPosition() {
        if let playing = playingRecording {
            bookmark = Bookmark(track: playing.id, elapsed: transport.elapsed)
        }
    }

    private func sendTransport(_ fields: [String]) async throws {
        do {
            try apply(await backend.request(fields))
            saveProgress()
        } catch {
            transport = Transport()
            throw error
        }
    }

    func command(_ fields: [String]) {
        if fields == ["STOP"], starting {
            operation?.cancel()
            return
        }
        perform { try await self.sendTransport(fields) }
    }

    func seek(to seconds: Double, track: UUID) {
        guard playingRecording?.id == track, seconds.isFinite,
              transport.duration.isFinite, transport.duration > 0 else { return }
        let target = min(max(0, seconds), transport.duration)
        command(["SEEK_AT", String(transport.index), String(target)])
    }

    func poll() async {
        guard ready, !busy, !polling, transport.active else { return }
        let before = revision
        polling = true
        defer { polling = false }
        do {
            let status = try await backend.request(["STATUS"])
            if revision == before {
                let oldTrack = playingRecording?.id
                try apply(status)
                if oldTrack != playingRecording?.id || Date.now.timeIntervalSince(lastSave) >= 5 {
                    saveProgress()
                }
            }
        } catch {
            if revision == before { self.error = error.localizedDescription; transport = Transport() }
        }
    }

    private func apply(_ fields: [String], followTrack: Bool = true) throws {
        guard fields.count == 12, fields[0] == "STATUS", let index = Int(fields[2]),
              let elapsed = Double(fields[3]), let duration = Double(fields[4]), let rate = Int(fields[8]) else {
            throw invalidReply
        }
        if followTrack, showingQueue, fields[1] != "stopped", queued.indices.contains(index),
           (!transport.active || transport.index != index) {
            selection = queued[index].id
        }
        let wasActive = transport.active
        transport = Transport(state: fields[1], index: index, elapsed: elapsed, duration: duration,
                              format: fields[5], device: fields[6], carrier: fields[7], rate: rate,
                              sampleEncoding: fields[10], warning: fields[11])
        if transport.active { markPosition() }
        else if wasActive && fields[9].isEmpty { bookmark = nil }
        if !fields[9].isEmpty { error = fields[9] }
    }
}
