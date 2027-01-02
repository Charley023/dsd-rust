import AppKit
import CoreAudio
import SwiftUI
import UniformTypeIdentifiers

struct OutputDevice: Identifiable, Equatable {
    let id: String
    let name: String

    // Some USB outputs advertise an interface role instead of a product name.
    // Recognize only the known UID shape. Keep serial and location out of labels.
    var displayName: String {
        let generic = ["primary play interface", "usb audio device", "usb audio", "usb dac"]
        guard generic.contains(name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()) else {
            return name
        }
        let fields = id.split(separator: ":", omittingEmptySubsequences: false)
        guard fields.count == 5, fields[0] == "AppleUSBAudioEngine",
              !fields[3].isEmpty, UInt(fields[4]) != nil else { return name }
        let vendor = fields[1].trimmingCharacters(in: .whitespacesAndNewlines)
        let product = fields[2].trimmingCharacters(in: .whitespacesAndNewlines)
        guard !vendor.isEmpty, !product.isEmpty, !generic.contains(product.lowercased()) else { return name }
        return product.lowercased().hasPrefix(vendor.lowercased()) ? product : "\(vendor) \(product)"
    }
}

struct Transport {
    var state = "stopped"
    var index = 0
    var elapsed = 0.0
    var duration = 0.0
    var format = ""
    var device = ""
    var outputUID = ""
    var carrier = ""
    var rate = 0
    var sampleEncoding = ""
    var warning = ""
    var detail = [String: String]()
    var active: Bool { state != "stopped" }

    static func snapshot(_ fields: [String], count: Int, outputUID: String, minimumStream: UInt64) -> Transport? {
        guard fields.count >= 12, fields[0] == "STATUS", let index = Int(fields[2]), index >= 0,
              let elapsed = Double(fields[3]), elapsed.isFinite, elapsed >= 0,
              let duration = Double(fields[4]), duration.isFinite, elapsed <= duration,
              let rate = UInt32(fields[8]) else { return nil }
        switch fields[1] {
        case "stopped":
            guard elapsed == 0, duration == 0, rate == 0, fields[5].isEmpty,
                  fields[6].isEmpty, fields[7].isEmpty, fields[10].isEmpty else { return nil }
        case "playing", "paused":
            guard index < count, duration > 0, rate > 0, !fields[5].isEmpty, !fields[6].isEmpty,
                  ["native DSD", "DoP", "PCM"].contains(fields[7]),
                  (fields[7] == "PCM") == fields[5].hasPrefix("PCM"),
                  fields[10] == "integer" || (fields[7] != "native DSD" && fields[10] == "float32")
            else { return nil }
        default: return nil
        }
        let detail = SignalPath.details(fields, outputUID: outputUID, minimumStream: minimumStream)
        return Transport(state: fields[1], index: index, elapsed: elapsed, duration: duration,
                              format: fields[5], device: fields[6], outputUID: outputUID,
                              carrier: fields[7], rate: Int(rate),
                              sampleEncoding: fields[10], warning: fields[11],
                              detail: detail)
    }

    // STATUS combines the volume warning and a trailing underrun message.
    // Keep the full worker text intact for Signal Path and integrity checks.
    var warnings: (other: String, underrun: String?) {
        guard let marker = warning.range(of: "Buffer underrun: ") else { return (warning, nil) }
        let other = warning[..<marker.lowerBound].trimmingCharacters(in: .whitespaces)
        return (other, String(warning[marker.lowerBound...]))
    }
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

    @Published private(set) var saved = SavedPlaylists() {
        didSet {
            if oldValue.selected != saved.selected || oldValue.current.tracks != recordings {
                albums = AlbumGroup.group(recordings)
            }
        }
    }
    @Published private(set) var tagRevision = 0
    private var requestedArtists = Set<String>()
    private var artistRead: Task<Void, Never>?
    let playlistCovers = PlaylistCovers()
    var canReadPlaylistCovers: Bool { ready && !busy && !starting }
    var canRefreshArtists: Bool { canReadPlaylistCovers && !transport.active }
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
    // Keep periodic saves in order with edits, Stop and Quit.
    private let writes = DispatchQueue(label: "dsd-rust.playlist-writes", qos: .utility)
    private var lastSave = Date.distantPast
    private var revision = 0
    private var receivedOutputs = false
    private var outputRefresh: Task<Void, Never>?
    private var playbackOutput = ""
    private var returningOutput: (id: String, until: ContinuousClock.Instant)?
    var outputPending: Bool { transport.active && playbackOutput != selectedDevice }
    var hasOutput: Bool { devices.contains { $0.id == selectedDevice } }
    var canStop: Bool { ready && !stopping && (starting || transport.active) }
    private var stopping = false
    var transportLabel: String {
        if starting { return "Starting…" }
        if seeking { return "Seeking…" }
        if !transport.active, let failure = lastFailure {
            return failure.localizedCaseInsensitiveContains("disconnected") ? "Disconnected" : "Playback failed"
        }
        return transport.active || attempted ? transport.state.capitalized : "Idle"
    }
    var canResume: Bool { !transport.active && hasOutput && bookmark != nil }
    private(set) var albums: [AlbumGroup] = []

    @Published private(set) var dsdMode: DSDMode = .automatic
    var canChangeDSDMode: Bool { ready && !busy && !starting && !transport.active }

    func setDSDMode(_ mode: DSDMode) {
        guard canChangeDSDMode, mode != dsdMode else { return }
        dsdMode = mode
        saveProgress()
    }

    func selectDevice(_ uid: String) {
        guard !transport.active, uid != selectedDevice else { return }
        selectedDevice = uid
        saveProgress()
    }

    @Published private(set) var selectedTracks: Set<UUID> = []
    // A heading targets a whole section for reordering. Its first track supplies
    // idle details and Play, but is never a track selection for Delete.
    @Published private(set) var selectedAlbumID: UUID?
    var selectedIndex: Int? {
        recordings.firstIndex { $0.id == selectedAlbumID || selectedTracks.contains($0.id) }
    }
    var selection: UUID? {
        get { selectedIndex.map { recordings[$0].id } }
        set {
            selectedAlbumID = nil
            selectedTracks = newValue.map { [$0] } ?? []
        }
    }

    func selectAlbum(_ id: UUID) {
        guard selectedAlbumID != id, albums.contains(where: { $0.id == id }) else { return }
        selectedTracks = []
        selectedAlbumID = id
        saveProgress()
    }

    func selectTracks(_ ids: Set<UUID>) {
        guard ids != selectedTracks else { return }
        selectedAlbumID = nil
        selectedTracks = ids
        saveProgress()
    }

    @discardableResult
    func shutdown() async -> String? {
        ready = false
        outputRefresh?.cancel()
        revision += 1
        let capture = !busy && transport.active
        cancelOperation()
        let result = await backend.finish(captureStatus: capture)
        if let status = result.status { try? apply(status) }
        saveProgress()
        return result.failure
    }
    @Published var inspectorOpen = false
    @Published private(set) var lastFailure: String?
    @Published private(set) var seeking = false
    private var attempted = false
    @Published var devices: [OutputDevice] = []
    @Published var selectedDevice = ""
    var onTransportChange: (() -> Void)?
    var onArtwork: ((UUID, CGImage?) -> Void)?
    // Rust assigns increasing stream IDs for the lifetime of this helper.
    private var latestStream: UInt64 = 0
    private var lastStreamID: String?
    @Published private var dismissedUnderrun: String?
    @Published var transport = Transport() {
        didSet {
            // Ordinary polls omit the ID. Keep it across those polls and gapless joins.
            let id = transport.detail["stream_id"]
            let newStream = !transport.active || starting || transport.outputUID != oldValue.outputUID
                || transport.carrier != oldValue.carrier || transport.rate != oldValue.rate
                || (id != nil && lastStreamID != nil && id != lastStreamID)
            if newStream || id != nil { lastStreamID = id }
            if let dismissedUnderrun, newStream || transport.warnings.underrun != dismissedUnderrun {
                self.dismissedUnderrun = nil
            }
            onTransportChange?()
        }
    }

    var visibleUnderrun: String? {
        guard transport.active, dismissedUnderrun == nil else { return nil }
        return transport.warnings.underrun
    }

    func dismissUnderrun() {
        if let visibleUnderrun { dismissedUnderrun = visibleUnderrun }
    }

    @Published var error = ""
    @Published private(set) var starting = false { didSet { onTransportChange?() } }
    @Published var busy = false
    @Published private(set) var importing = false
    @Published var ready = false
    private var polling = false
    private var started = false
    private var loadedPlaylists = false

    func start() async {
        guard !started else { return }
        started = true
        defer { drainFinderFiles() }
        do {
            guard try await backend.request(["HELLO", "1"]) == ["READY", "1"] else {
                throw BridgeError.message("Incompatible playback process.")
            }
            saved = try SavedPlaylists.read(from: storeURL)
            loadedPlaylists = true
            if let memory = saved.playback {
                selectedDevice = memory.output
                dsdMode = memory.resolvedDSDMode
                repeatMode = memory.repeatMode
                queued = memory.queue
                queuedList = memory.linkedPlaylist
                if let resume = memory.bookmark, resume.elapsed.isFinite, resume.elapsed >= 0,
                   queued.contains(where: { $0.id == resume.track }) { bookmark = resume }
                selection = recordings.first { $0.id == memory.selection }?.id
            }
            selection = selection ?? recordings.first?.id
            ready = true
            try await updateDevices()
        } catch { self.error = error.localizedDescription }
    }

    // These notifications only trigger a read of the helper's output list.
    // Rust retains ownership of all device configuration and playback.
    func watchOutputs() async {
        let system = AudioObjectID(kAudioObjectSystemObject)
        let (events, continuation) = AsyncStream<Void>.makeStream(bufferingPolicy: .bufferingNewest(1))
        let listener: AudioObjectPropertyListenerBlock = { _, _ in continuation.yield(()) }
        var registered: [AudioObjectPropertyAddress] = []
        for selector in [kAudioHardwarePropertyDevices, kAudioHardwarePropertyDefaultOutputDevice] {
            var address = AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal,
                                                     mElement: kAudioObjectPropertyElementMain)
            if AudioObjectAddPropertyListenerBlock(system, &address, .main, listener) == noErr {
                registered.append(address)
            }
        }
        defer {
            for var address in registered {
                AudioObjectRemovePropertyListenerBlock(system, &address, .main, listener)
            }
            continuation.finish()
        }
        if registered.count < 2 {
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 2_000_000_000)
                if !Task.isCancelled { scheduleOutputRefresh() }
            }
            return
        }
        for await _ in events { scheduleOutputRefresh() }
    }

    private func scheduleOutputRefresh() {
        guard ready else { return }
        outputRefresh?.cancel()
        outputRefresh = Task {
            do {
                // Newly enumerated devices can appear before their output streams are ready.
                for delay: UInt64 in [250_000_000, 1_000_000_000] {
                    try await Task.sleep(nanoseconds: delay)
                    while busy { try await Task.sleep(nanoseconds: 100_000_000) }
                    try await updateDevices()
                }
            } catch is CancellationError {
            } catch { self.error = error.localizedDescription }
        }
    }

    func updateDevices() async throws {
        let fields = try await backend.request(["OUTPUTS"])
        try Task.checkCancellation()
        guard ready else { return }
        guard fields.first == "OUTPUTS", fields.count >= 2, fields.count.isMultiple(of: 2) else { throw invalidReply }
        let systemDefault = fields[1]
        var outputs = stride(from: 2, to: fields.count, by: 2).map { OutputDevice(id: fields[$0], name: fields[$0+1]) }
        // A native claim temporarily removes this exact UID from Core Audio.
        if transport.active, transport.carrier == "native DSD",
           let held = devices.first(where: { $0.id == playbackOutput }),
           !outputs.contains(where: { $0.id == held.id }) {
            outputs.append(held)
        }
        var previous = Set(devices.map(\.id))
        // A normal USB handback can span several snapshots. Its return should
        // never override a different output connected during playback.
        if let returningOutput {
            if ContinuousClock.now < returningOutput.until { previous.insert(returningOutput.id) }
            if outputs.contains(where: { $0.id == returningOutput.id }) || ContinuousClock.now >= returningOutput.until {
                self.returningOutput = nil
            }
        }
        let added = receivedOutputs ? outputs.filter { !previous.contains($0.id) } : []
        receivedOutputs = true
        if outputs != devices { devices = outputs }
        let next: String
        if let connected = added.first(where: { $0.id == systemDefault }) ?? added.last {
            next = connected.id
        } else if !hasOutput {
            next = outputs.contains { $0.id == systemDefault } ? systemDefault : ""
        } else {
            return
        }
        if next != selectedDevice {
            selectedDevice = next
            saveProgress()
        }
    }

    private var invalidReply: BridgeError { .message("Unexpected response from the playback process.") }

    private func cancelOperation() {
        operation?.cancel()
        operation = nil
        starting = false
        seeking = false
        busy = false
        stopPending = false
    }

    func perform(_ operation: @escaping @MainActor () async throws -> Void) {
        guard ready, !busy else { return }
        revision += 1
        busy = true
        error = ""
        self.operation = Task {
            do {
                try Task.checkCancellation()
                try await operation()
            } catch is CancellationError {}
            catch { if !Task.isCancelled { self.error = error.localizedDescription } }
            guard !Task.isCancelled else { return }
            busy = false
            self.operation = nil
            let stop = stopPending
            stopPending = false
            if stop && transport.active { command(["STOP"]) }
            else { drainFinderFiles() }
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

    nonisolated static let supportedExtensions = ["dsf", "dff", "flac", "iso", "cue"]
    private var finderFiles = [URL]()
    private var stopPending = false

    func openFiles(_ urls: [URL]) {
        finderFiles += urls
        drainFinderFiles()
    }

    private func drainFinderFiles() {
        guard ready, !busy, !finderFiles.isEmpty else { return }
        let files = finderFiles
        finderFiles = []
        perform {
            let paths = try await Task.detached(priority: .userInitiated) {
                let invalid = BridgeError.message("Choose DSF, DFF, FLAC, CUE or SACD image files.")
                let paths = try files.compactMap { url -> String? in
                    let ext = url.pathExtension.lowercased()
                    guard url.isFileURL, Player.supportedExtensions.contains(ext) else { throw invalid }
                    do {
                        guard try url.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile == true else {
                            throw invalid
                        }
                    } catch let error as CocoaError where files.count > 1 && ["dsf", "iso"].contains(ext) {
                        // A missing Finder entry must not veto the other recordings.
                        if error.code == .fileReadNoSuchFile || error.code == .fileReadNoPermission { return nil }
                        throw error
                    }
                    return url.path
                }
                guard !paths.isEmpty else { throw invalid }
                return paths
            }.value
            try Task.checkCancellation()
            try await self.append(paths)
        }
    }

    func stopForSleep() {
        if canStop { command(["STOP"]) }
        else if busy { stopPending = true }
    }

    var canPlay: Bool { ready && !busy && (transport.active || (selection != nil && hasOutput)) }
    var playLabel: String { transport.active ? (transport.state == "paused" ? "Resume" : "Pause") : "Play" }

    func togglePlayback() {
        guard canPlay else { return }
        if transport.active { command(["PAUSE"]) }
        else if let selection { play(selection) }
    }

    func chooseMusic(folder: Bool) {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = folder
        panel.canChooseFiles = !folder
        panel.allowsMultipleSelection = true
        if !folder {
            panel.allowedContentTypes = Self.supportedExtensions.compactMap { UTType(filenameExtension: $0) }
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
            try Task.checkCancellation()
            try await self.append(paths)
        }
        return true
    }

    private func append(_ paths: [String]) async throws {
        importing = true
        defer { importing = false }
        let fields = try await backend.request(["IMPORT_MEDIA"] + paths)
        let additions = try decodeRecordings(fields)
        try await replaceTracks(AlbumGroup.importing(additions, into: recordings))
    }

    private func decodeRecordings(_ fields: [String], applyingEdits: Bool = true) throws -> [Recording] {
        let width = 20
        guard fields.first == "MEDIA_DETAIL", (fields.count - 1).isMultiple(of: width) else { throw invalidReply }
        return stride(from: 1, to: fields.count, by: width).map {
            var raw = Recording(path: fields[$0], trackNumber: fields[$0 + 1], title: fields[$0 + 2],
                      artist: fields[$0 + 3], album: fields[$0 + 4],
                      metadata: ClassicalMetadata(fields[($0 + 5)..<($0 + 17)]),
                      media: MediaInfo(fileType: fields[$0 + 17], rate: fields[$0 + 18],
                                       duration: fields[$0 + 19]))
            if raw.fallbackFileType == "DSF" { raw.fullArtistCredit = true }
            return applyingEdits ? saved.withLocalEdits(raw) : raw
        }
    }

    func refreshPlaylistMetadata() {
        perform {
            let tracks = self.recordings
            let fields = ["DETAILS_MEDIA"] + tracks.flatMap { [$0.path, $0.trackNumber] }
            var refreshed = try self.decodeRecordings(await self.backend.request(fields))
            guard refreshed.count == tracks.count else { throw self.invalidReply }
            for i in tracks.indices {
                refreshed[i].id = tracks[i].id
            }
            try await self.replaceTracks(refreshed)
            self.tagRevision += 1
        }
    }

    private func memory(selection: UUID?) -> PlaybackMemory {
        PlaybackMemory(output: selectedDevice, allowNativeDSD: dsdMode != .dopOnly, dsdMode: dsdMode,
                       repeatMode: repeatMode, selection: selection,
                       queue: queued, linkedPlaylist: queuedList, bookmark: bookmark)
    }

    // Only one poll can be outstanding. Suspend it during encoding and the
    // atomic write while allowing the main actor to keep handling input.
    private func savePolledProgress() async {
        guard loadedPlaylists else { return }
        var snapshot = saved
        snapshot.playback = memory(selection: selection)
        let started = Date.now
        do {
            try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, Error>) in
                writes.async { [snapshot, storeURL] in
                    done.resume(with: Result { try snapshot.save(to: storeURL) })
                }
            }
            lastSave = max(lastSave, started)
        } catch {
            if lastSave < started { self.error = error.localizedDescription }
        }
    }

    private func saveProgress() {
        guard loadedPlaylists else { return }
        var snapshot = saved
        snapshot.playback = memory(selection: selection)
        do {
            try writes.sync { try snapshot.save(to: storeURL) }
            lastSave = .now
        } catch {
            self.error = error.localizedDescription
        }
    }

    private func commit(_ next: SavedPlaylists, selectFirstIfEmpty: Bool = true) throws {
        let tracks = next.current.tracks
        var remaining = selectedTracks.intersection(tracks.map(\.id))
        let heading = selectedAlbumID.flatMap { id in
            next.selected == saved.selected && AlbumGroup.group(tracks).contains { $0.id == id } ? id : nil
        }
        if selectFirstIfEmpty, heading == nil, remaining.isEmpty, let first = tracks.first { remaining.insert(first.id) }
        let selected = heading ?? tracks.first { remaining.contains($0.id) }?.id
        var snapshot = next
        snapshot.playback = memory(selection: selected)
        // Persist the last acknowledged queue independently while an edit is
        // pending. Only a successful QUEUE response can establish the new link.
        let link = next.matchingPlaylist(queuedList, for: queued)
        snapshot.playback?.linkedPlaylist = link
        try writes.sync { try snapshot.save(to: storeURL) }
        queuedList = link
        saved = snapshot
        selectedAlbumID = heading
        selectedTracks = remaining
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

    func reorderPlaylists(_ order: [UUID]) throws {
        guard ready, !busy else { throw BridgeError.message("Wait for the current operation to finish, then try again.") }
        let current = saved.lists.map(\.id)
        guard order != current else { return }
        guard order.count == current.count, Set(order) == Set(current) else {
            throw BridgeError.message("The playlists changed. Cancel and reopen Reorder Playlists.")
        }
        // Use the live contents, even if files arrived while the sheet was open.
        let lists = Dictionary(uniqueKeysWithValues: saved.lists.map { ($0.id, $0) })
        var next = saved
        next.lists = order.compactMap { lists[$0] }
        try commit(next, selectFirstIfEmpty: false)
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

    func canMoveSelection(_ direction: Int, in groups: [AlbumGroup]) -> Bool {
        if let id = selectedAlbumID {
            guard let index = groups.firstIndex(where: { $0.id == id }) else { return false }
            return groups.indices.contains(index + direction)
        }
        return canMoveTracks(direction)
    }

    private func canMoveTracks(_ direction: Int) -> Bool {
        let tracks = recordings
        return tracks.indices.contains { index in
            let neighbor = index + direction
            return selectedTracks.contains(tracks[index].id) && tracks.indices.contains(neighbor)
                && !selectedTracks.contains(tracks[neighbor].id)
        }
    }

    func moveSelection(_ direction: Int) {
        if let id = selectedAlbumID {
            moveAlbum(id, by: direction)
            return
        }
        guard canMoveTracks(direction) else { return }
        var tracks = recordings
        // Move each selected run one place, preserving the order within it.
        let indices = direction < 0 ? Array(tracks.indices) : Array(tracks.indices.reversed())
        for index in indices where selectedTracks.contains(tracks[index].id) {
            let neighbor = index + direction
            if tracks.indices.contains(neighbor), !selectedTracks.contains(tracks[neighbor].id) {
                tracks.swapAt(index, neighbor)
            }
        }
        perform { try await self.replaceTracks(tracks) }
    }

    func removeSelection() {
        removeTracks(selectedTracks)
    }

    func removeTracks(_ ids: Set<UUID>) {
        guard !ids.isEmpty else { return }
        let tracks = recordings.filter { !ids.contains($0.id) }
        perform { try await self.replaceTracks(tracks) }
    }

    private func replaceTracks(_ tracks: [Recording], selectFirstIfEmpty: Bool = true) async throws {
        var next = saved
        guard let i = next.lists.firstIndex(where: { $0.id == next.selected }) else { return }
        let wasLinked = showingQueue
        next.lists[i].tracks = tracks
        try commit(next, selectFirstIfEmpty: selectFirstIfEmpty)
        if wasLinked { try await setQueue(tracks, list: next.selected) }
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
        let groups = albums
        guard let i = groups.firstIndex(where: { $0.id == id }), groups.indices.contains(i + direction) else { return }
        moveAlbum(id, beforeIndex: direction < 0 ? i - 1 : i + 2)
    }

    // The insertion boundary is measured before the source album is removed.
    func moveAlbum(_ id: UUID, beforeIndex destination: Int) {
        var groups = albums
        guard let source = groups.firstIndex(where: { $0.id == id }),
              (0...groups.count).contains(destination),
              destination != source, destination != source + 1 else { return }
        groups.move(fromOffsets: IndexSet(integer: source), toOffset: destination)
        let reordered = groups.flatMap(\.tracks)
        perform { try await self.replaceTracks(reordered, selectFirstIfEmpty: false) }
    }

    func moveAlbum(_ id: UUID, from source: UUID, to destination: UUID) {
        guard saved.selected == source, source != destination,
              let from = saved.lists.firstIndex(where: { $0.id == source }),
              let to = saved.lists.firstIndex(where: { $0.id == destination }),
              let album = albums.first(where: { $0.id == id }) else { return }
        perform {
            var next = self.saved
            let moved = album.ids
            next.lists[from].tracks.removeAll { moved.contains($0.id) }
            // Older stores require unique occurrence IDs only within each playlist.
            let existing = Set(next.lists[to].tracks.map(\.id))
            next.lists[to].tracks += album.tracks.map { existing.contains($0.id) ? $0.copyForQueue() : $0 }

            let linked = self.queuedList
            let current = self.playingRecording?.id ?? self.bookmark?.track
            try self.commit(next)
            // Keep the acknowledged queue independent if moving the current
            // recording would otherwise stop playback or discard its bookmark.
            if linked == source, current.map(moved.contains) != true {
                try await self.setQueue(next.lists[from].tracks, list: source)
            } else if linked == destination {
                try await self.setQueue(next.lists[to].tracks, list: destination)
            }
        }
    }

    func copyTracks(_ tracks: [Recording], to playlist: UUID) {
        perform {
            if playlist == self.saved.selected {
                try await self.replaceTracks(self.recordings + tracks.map { $0.copyForQueue() })
                return
            }
            var next = self.saved
            guard let i = next.lists.firstIndex(where: { $0.id == playlist }) else { return }
            next.lists[i].tracks.append(contentsOf: tracks.map { $0.copyForQueue() })
            let wasLinked = self.queuedList == playlist
            try self.commit(next)
            if wasLinked { try await self.setQueue(next.lists[i].tracks, list: playlist) }
        }
    }

    private var followsPlayingTrack: Bool {
        showingQueue && selectedAlbumID == nil && selectedTracks.count <= 1
    }

    private func setQueue(_ tracks: [Recording], list: UUID?) async throws {
        let previous = queueInstalled ? queued : []
        let old = Dictionary(uniqueKeysWithValues: previous.enumerated().map { ($0.element.id, String($0.offset)) })
        let fields = ["QUEUE"] + tracks.flatMap { [$0.path, $0.trackNumber, old[$0.id] ?? ""] }
        let oldPlaying = playingRecording?.id
        // A lost acknowledgement makes the helper's indices uncertain.
        // The next explicit play must install a complete queue in that case.
        queueInstalled = false
        let status = try await backend.request(fields)
        try apply(status, source: .queue(tracks, list))
        if followsPlayingTrack, let playing = playingRecording?.id, playing != oldPlaying { selection = playing }
        saveProgress()
    }

    func play(_ id: UUID) {
        guard recordings.contains(where: { $0.id == id }), hasOutput else { return }
        selection = id
        perform {
            if !self.queueInstalled || !self.showingQueue ||
                self.saved.matchingPlaylist(self.queuedList, for: self.queued) == nil {
                try await self.setQueue(self.recordings, list: self.saved.selected)
            }
            guard let index = self.queued.firstIndex(where: { $0.id == id }) else { throw self.invalidReply }
            try await self.playIndex(index)
        }
    }

    func playAlbum(_ album: AlbumGroup, startingAt trackID: UUID? = nil) {
        guard hasOutput, let start = trackID ?? album.tracks.first?.id,
              let index = album.tracks.firstIndex(where: { $0.id == start }) else { return }
        let tracks = Array(album.tracks[index...])
        perform {
            if let trackID { self.selection = trackID }
            if self.transport.active, self.transport.carrier == "native DSD", !self.outputPending {
                try await self.playIndex(0, replacingAlbum: tracks)
            } else {
                try await self.setQueue(tracks, list: nil)
                try await self.playIndex(0)
            }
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

    private func playIndex(_ index: Int, seconds: Double = 0, replacingAlbum: [Recording]? = nil) async throws {
        try Task.checkCancellation()
        guard !stopPending else { return }
        attempted = true
        starting = true
        defer { if !Task.isCancelled { starting = false } }
        do {
            var reply: [String]
            if let tracks = replacingAlbum {
                // The current worker already has the repeat mode. Replace the
                // album and start its first entry without an intervening Stop.
                // Until STATUS confirms the change, cancellation or a lost
                // reply must force the next play to reinstall the saved queue.
                queueInstalled = false
                let entries = tracks.flatMap { [$0.path, $0.trackNumber] }
                reply = try await backend.request(["START_QUEUE", playbackOutput] + entries)
            } else {
                if !queueInstalled { try await setQueue(queued, list: queuedList) }
                _ = try await backend.request(["REPEAT", repeatMode.rawValue])
                try Task.checkCancellation()
                playbackOutput = selectedDevice
                var request = ["START", playbackOutput, String(index), String(seconds)]
                if dsdMode != .automatic { request.append(dsdMode.rawValue) }
                reply = try await backend.request(request)
            }
            while reply == ["PENDING"] {
                try await Task.sleep(nanoseconds: 20_000_000)
                reply = try await backend.request(["START_STATUS"])
            }
            try Task.checkCancellation()
            try apply(reply, source: replacingAlbum.map { .queue($0, nil) } ?? .transport)
            saveProgress()
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            lastFailure = error.localizedDescription
            transport = Transport()
            throw error
        }
    }

    func addToQueue(_ tracks: [Recording], next: Bool) {
        let additions = tracks.map { $0.copyForQueue() }
        guard !additions.isEmpty else { return }
        perform {
            if next && self.transport.active {
                self.queueInstalled = false
                let reply = try await self.backend.request(["NEXT"] + additions.flatMap { [$0.path, $0.trackNumber] })
                guard reply.count == 14, reply[0] == "INSERTED", let index = Int(reply[1]),
                      (0...self.queued.count).contains(index) else {
                    self.transport = Transport()
                    throw self.invalidReply
                }
                var proposed = self.queued
                proposed.insert(contentsOf: additions, at: index)
                try self.apply(Array(reply.dropFirst(2)), source: .queue(proposed, nil))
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
            try self.apply(await self.backend.request(["REPEAT", mode.rawValue]), source: .repeatMode)
            self.repeatMode = mode
            self.onTransportChange?()
            self.saveProgress()
        }
    }

    private func stepTarget(_ delta: Int) -> Int? {
        if transport.active {
            let target = transport.index + delta
            if queued.indices.contains(target) { return target }
            if repeatMode == .queue, queued.count > 1 { return delta > 0 ? 0 : queued.count - 1 }
        } else if let index = selectedIndex,
                  recordings.indices.contains(index + delta) { return index + delta }
        return nil
    }

    func canSkip(_ delta: Int) -> Bool { stepTarget(delta) != nil }

    func skip(_ delta: Int) {
        guard let index = stepTarget(delta) else { return }
        if transport.active {
            perform { try await self.playIndex(index) }
        } else {
            selectTracks([recordings[index].id])
        }
    }

    private func markPosition() {
        if let playing = playingRecording {
            bookmark = Bookmark(track: playing.id, elapsed: transport.elapsed)
        }
    }

    private func sendTransport(_ fields: [String]) async throws {
        do {
            seeking = fields.first?.hasPrefix("SEEK") == true
            defer { if !Task.isCancelled { seeking = false } }
            try apply(await backend.request(fields))
            saveProgress()
        } catch is CancellationError { throw CancellationError() }
        catch {
            lastFailure = error.localizedDescription
            transport = Transport()
            throw error
        }
    }

    func command(_ fields: [String]) {
        if fields == ["STOP"] {
            guard ready, !stopping else { return }
            let interruptedStart = starting
            cancelOperation()
            stopping = true
            perform {
                defer { self.stopping = false }
                try await self.sendTransport(fields)
                if interruptedStart && self.error.isEmpty { self.bookmark = nil; self.saveProgress() }
            }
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
            let status = try await backend.request([inspectorOpen ? "STATUS_DETAIL" : "STATUS"])
            if revision == before {
                let oldTrack = playingRecording?.id
                try apply(status)
                if oldTrack != playingRecording?.id || Date.now.timeIntervalSince(lastSave) >= 5 {
                    await savePolledProgress()
                }
            }
        } catch {
            if revision == before { self.error = error.localizedDescription; lastFailure = self.error; transport = Transport() }
        }
    }

    private enum StatusSource { case transport, queue([Recording], UUID?), repeatMode }

    private func apply(_ fields: [String], source: StatusSource = .transport) throws {
        // Validate against the proposed queue before publishing any part of an edit.
        let count: Int
        if case let .queue(tracks, _) = source { count = tracks.count }
        else { count = queued.count }
        guard let snapshot = Transport.snapshot(fields, count: count, outputUID: playbackOutput,
                                                 minimumStream: latestStream) else {
            // The worker may already have applied an edit. Never pair its
            // new occurrence with our unacknowledged queue or old readings.
            transport = Transport()
            throw invalidReply
        }
        let index = snapshot.index
        if let id = snapshot.detail["stream_id"].flatMap(UInt64.init) { latestStream = id }
        if case let .queue(tracks, list) = source {
            queued = tracks
            queuedList = list
            queueInstalled = true
            if let bookmark, !tracks.contains(where: { $0.id == bookmark.track }) { self.bookmark = nil }
        } else if followsPlayingTrack, fields[1] != "stopped", queued.indices.contains(index),
           (!transport.active || transport.index != index) {
            selection = queued[index].id
        }
        let wasActive = transport.active
        let wasNative = transport.carrier == "native DSD"
        transport = snapshot
        if wasNative && !transport.active {
            if fields[9].isEmpty && playbackOutput != selectedDevice {
                returningOutput = (playbackOutput, .now + .seconds(3))
            }
            scheduleOutputRefresh()
        }
        if transport.active { markPosition() }
        else if wasActive && fields[9].isEmpty { bookmark = nil }
        // Idle QUEUE and REPEAT snapshots retain the previous attempt's error.
        // A fresh start or an edit that stops live playback can report a new one.
        let reportError: Bool
        switch source {
        case .transport: reportError = true
        case .queue, .repeatMode: reportError = wasActive || transport.active
        }
        if !fields[9].isEmpty && reportError {
            error = fields[9]
            lastFailure = error
        } else if transport.active || wasActive {
            lastFailure = nil
        }
    }
}

extension Player {
    func editorPosition(_ track: Recording) -> EditorPosition {
        EditorPosition(track, in: albums)
    }

    // Only visible pre-migration DSF entries are eligible. One passive read at a
    // time keeps playback commands from queuing behind an entire album.
    func refreshVisibleArtist(_ track: Recording) async {
        guard canRefreshArtists, track.fallbackFileType == "DSF", track.trackNumber.isEmpty,
              track.fullArtistCredit != true else { return }
        try? await Task.sleep(nanoseconds: 180_000_000)
        guard canRefreshArtists, !Task.isCancelled else { return }
        requestedArtists.insert(track.path)
        // Scrolling the first row out of view must not cancel the other rows' reads.
        if artistRead == nil {
            artistRead = Task { await self.readArtistBatch() }
        }
        await artistRead?.value
    }

    private func readArtistBatch() async {
        defer { artistRead = nil; requestedArtists.removeAll() }
        var refreshed = [String: String]()
        while canRefreshArtists, !Task.isCancelled, let path = requestedArtists.popFirst() {
            guard refreshed[path] == nil,
                  let reply = try? await backend.request(["DSF_ARTIST", path]),
                  reply.count == 2, reply[0] == "DSF_ARTIST" else { continue }
            refreshed[path] = reply[1]
        }
        guard canRefreshArtists, !refreshed.isEmpty else { return }
        func update(_ item: Recording) -> Recording {
            guard item.trackNumber.isEmpty, item.fullArtistCredit != true,
                  let artist = refreshed[item.path] else { return item }
            var result = item
            result.artist = artist
            result.fullArtistCredit = true
            return result
        }
        var snapshot = saved
        for i in snapshot.lists.indices {
            snapshot.lists[i].tracks = snapshot.lists[i].tracks.map(update)
        }
        queued = queued.map(update)
        snapshot.playback = memory(selection: selection)
        saved = snapshot
        saveProgress()
    }

    func editTargets(_ track: Recording, matchingCredits: Bool = false) -> [Recording] {
        // Inconsistent album artist tags can split a single release into several headings.
        // Only artist-only edits may span headings, within this playlist and album folder.
        let group: [Recording]
        if matchingCredits, !track.isDiscImage, !track.album.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            group = recordings.filter { $0.album == track.album && $0.albumFolder == track.albumFolder }
        } else {
            group = albums.first { $0.ids.contains(track.id) }?.tracks ?? [track]
        }
        var seen = Set<String>()
        return group.filter {
            $0.canEditTags && $0.isDiscImage == track.isDiscImage && seen.insert($0.tagIdentity).inserted
        }
    }

    private func commitTags(_ updated: [String: Recording], to next: SavedPlaylists) throws {
        func replace(_ item: Recording) -> Recording {
            guard var replacement = updated[item.tagIdentity] else { return item }
            replacement.id = item.id
            return replacement
        }
        var snapshot = next
        for i in snapshot.lists.indices {
            snapshot.lists[i].tracks = snapshot.lists[i].tracks.map(replace)
        }
        let previous = queued
        queued = queued.map(replace)
        do {
            try commit(snapshot, selectFirstIfEmpty: false)
            tagRevision += 1
        } catch {
            queued = previous
            throw error
        }
    }

    func saveTags(_ track: Recording, snapshot: TagSnapshot, edits: TagValues, album: Bool = false,
                  reset: Bool = false, progress: (Int, Int) -> Void = { _, _ in }) async throws {
        guard ready, !busy, !transport.active, !starting, track.canEditTags else {
            throw BridgeError.message("Stop playback and wait for other operations to finish.")
        }
        guard !album || (!reset && Set(edits.keys).isSubset(of: TagSnapshot.shared)),
              reset ? track.isDiscImage : !edits.isEmpty else { throw invalidReply }
        busy = true
        defer { busy = false; drainFinderFiles() }
        let creditsOnly = Set(edits.keys).isSubset(of: TagSnapshot.artistFields)
        let targets = album ? editTargets(track, matchingCredits: creditsOnly) : [track]
        guard targets.contains(where: { $0.tagIdentity == track.tagIdentity }) else { throw invalidReply }
        if track.isDiscImage {
            var next = saved
            var updated = [String: Recording]()
            for item in targets {
                let key = item.tagIdentity
                if reset {
                    let raw = try await backend.request(["DETAILS_MEDIA", item.path, item.trackNumber])
                    guard let original = try decodeRecordings(raw, applyingEdits: false).first,
                          original.tagIdentity == key else { throw invalidReply }
                    next.discEdits?[key] = nil
                    updated[key] = original
                } else {
                    if next.discEdits == nil { next.discEdits = [:] }
                    next.discEdits?[key, default: [:]].merge(edits) { _, new in new }
                    updated[key] = item.applying(edits)
                }
            }
            try commitTags(updated, to: next)
            return
        }

        // Preflight the complete selection, then verify and replace one file at a time.
        var pending = [(Recording, TagSnapshot)]()
        for item in targets {
            let current = try await TagSnapshot.read(item, backend: backend)
            if item.tagIdentity == track.tagIdentity && current.stamp != snapshot.stamp {
                throw BridgeError.message("The file changed. Reopen the editor before saving.")
            }
            guard current.locked.isDisjoint(with: edits.keys) else {
                throw BridgeError.message("A field has multiple values in \(item.sourceURL.lastPathComponent). No files changed.")
            }
            pending.append((item, current))
        }
        let changes = edits.keys.sorted().flatMap { [$0, edits[$0]!] }
        var completed = 0
        do {
            for (item, current) in pending {
                guard ready else { throw CancellationError() }
                progress(completed + 1, targets.count)
                let matches = creditsOnly && edits.allSatisfy { key, value in
                    current.values[key] == value && !current.conflicting(key)
                }
                if !matches {
                    let reply = try await backend.request(["SAVE_DSF", item.path, current.stamp] + changes)
                    guard reply == ["DSF_SAVED"] else { throw invalidReply }
                }
                completed += 1
                let raw = try await backend.request(["DETAILS_MEDIA", item.path, item.trackNumber])
                guard let refreshed = try decodeRecordings(raw).first, refreshed.tagIdentity == item.tagIdentity else {
                    throw invalidReply
                }
                try commitTags([item.tagIdentity: refreshed], to: saved)
            }
        } catch {
            guard completed > 0 else { throw error }
            throw BridgeError.message("Saved \(completed) of \(targets.count) files. Refresh playlist metadata before retrying. \(error.localizedDescription)")
        }
    }
}
