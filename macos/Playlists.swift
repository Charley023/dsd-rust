import Foundation

struct Recording: Identifiable, Codable, Equatable {
    var id = UUID()
    let path: String
    let trackNumber: String
    let title: String
    var artist: String
    let album: String
    var metadata: ClassicalMetadata?
    var media: MediaInfo?
    var extraTags: TagValues?
    // Older playlist snapshots cached only the first artist in a DSF text frame.
    var fullArtistCredit: Bool?
    var sourceURL: URL { URL(fileURLWithPath: path) }

    func copyForQueue() -> Self {
        var copy = self
        copy.id = UUID()
        return copy
    }

    private func number(_ tag: String?) -> Int? {
        guard let first = tag?.split(separator: "/").first,
              let value = Int(first.trimmingCharacters(in: .whitespaces)), value > 0 else { return nil }
        return value
    }

    var discIndex: Int { number(metadata?.disc) ?? folderDisc ?? 1 }
    var trackIndex: Int? { number(metadata?.track) ?? number(trackNumber) }

    var fallbackFileType: String? { sourceURL.pathExtension.uppercased().nonempty }

    fileprivate var albumKey: AlbumKey {
        let ext = sourceURL.pathExtension.lowercased()
        if ext == "iso" || ext == "cue" {
            return AlbumKey(location: path, title: "", artist: "")
        }
        let folder = albumFolder
        return AlbumKey(location: folder.path, title: album, artist: metadata?.albumArtist ?? "")
    }

    var albumFolder: URL {
        let folder = sourceURL.deletingLastPathComponent()
        return !album.isEmpty && folderDisc != nil ? folder.deletingLastPathComponent() : folder
    }

    private var folderDisc: Int? {
        let name = sourceURL.deletingLastPathComponent().lastPathComponent
        guard name.range(of: #"^(cd|disc|disk)[ ._-]*[0-9]+$"#, options: [.regularExpression, .caseInsensitive]) != nil else { return nil }
        return Int(String(name.reversed().prefix { $0.isASCII && $0.isNumber }.reversed()))
    }

    fileprivate var albumOrder: (Int, Int) {
        (discIndex, trackIndex ?? Int.max)
    }

    fileprivate var albumTitle: String {
        if let title = album.nonempty { return title }
        if ["cue", "iso"].contains(sourceURL.pathExtension.lowercased()) {
            return sourceURL.deletingPathExtension().lastPathComponent
        }
        return sourceURL.deletingLastPathComponent().lastPathComponent
    }
}

struct MediaInfo: Codable, Equatable {
    let fileType: String
    let sampleRateHz: UInt32?
    let durationSeconds: Double?

    init?(fileType: String, rate: String, duration: String = "") {
        guard !fileType.isEmpty, let sampleRateHz = UInt32(rate), sampleRateHz > 0 else { return nil }
        self.fileType = fileType
        self.sampleRateHz = sampleRateHz
        durationSeconds = Double(duration).flatMap { $0.isFinite && $0 > 0 ? $0 : nil }
    }

    var durationLabel: String? {
        durationSeconds.map(playbackTime)
    }

    var sampleRateLabel: String? {
        guard let sampleRateHz else { return nil }
        if ["DSF", "DSDIFF", "SACD"].contains(fileType) {
            // DSD256 is commonly displayed as 11.2 MHz. Keep the exact rate for playback info.
            let mhz = sampleRateHz == 11_289_600 ? 11.2 : Double(sampleRateHz) / 1_000_000
            return mhz.formatted(.number.precision(.fractionLength(1))) + " MHz"
        }
        return (Double(sampleRateHz) / 1000).formatted(.number.precision(.fractionLength(0...3))) + " kHz"
    }

    static func read(_ track: Recording, through backend: Backend) async -> Self? {
        guard let reply = try? await backend.request(["MEDIA_INFO", track.path, track.trackNumber]),
              reply.count == 4, reply[0] == "MEDIA_INFO" else { return nil }
        return Self(fileType: reply[1], rate: reply[2], duration: reply[3])
    }
}

struct ClassicalMetadata: Codable, Equatable {
    let albumArtist: String
    let composer: String
    let conductor: String
    let orchestra: String
    let soloist: String
    let work: String
    let movement: String
    let movementNumber: String
    let disc: String
    let track: String
    let date: String
    let genre: String

    init(_ fields: ArraySlice<String>) {
        let start = fields.startIndex
        albumArtist = fields[start]
        composer = fields[start + 1]
        conductor = fields[start + 2]
        orchestra = fields[start + 3]
        soloist = fields[start + 4]
        work = fields[start + 5]
        movement = fields[start + 6]
        movementNumber = fields[start + 7]
        disc = fields[start + 8]
        track = fields[start + 9]
        date = fields[start + 10]
        genre = fields[start + 11]
    }

    var details: [(String, String)] {
        let movementDetail = movement.isEmpty ? movementNumber : [movementNumber, movement]
            .filter { !$0.isEmpty }.joined(separator: ". ")
        return [
            ("Album artist", albumArtist), ("Composer", composer), ("Conductor", conductor),
            ("Orchestra", orchestra), ("Soloist", soloist), ("Work", work), ("Movement", movementDetail),
            ("Disc", disc), ("Track", track), ("Date", date), ("Genre", genre)
        ].filter { !$0.1.isEmpty }
    }
}

extension String {
    var nonempty: String? { isEmpty ? nil : self }
}

private struct AlbumKey: Hashable {
    let location: String
    let title: String
    let artist: String
}

struct EditorPosition {
    let index: Int
    let count: Int
    let previous: UUID?
    let next: UUID?

    init(_ track: Recording, in albums: [AlbumGroup]) {
        // Use ordered occurrences, not editable track numbers or the wider credit batch scope.
        let items = albums.first { $0.ids.contains(track.id) }?.tracks.filter(\.canEditTags) ?? [track]
        let i = items.firstIndex { $0.id == track.id } ?? 0
        index = i
        count = items.count
        previous = i > 0 ? items[i - 1].id : nil
        next = i + 1 < items.count ? items[i + 1].id : nil
    }
}

struct AlbumGroup: Identifiable {
    var tracks: [Recording]
    var id: UUID { tracks[0].id }
    var title: String { tracks[0].albumTitle }
    var ids: Set<UUID> { Set(tracks.map(\.id)) }

    static func playingAlbumID(for recording: Recording?, in albums: [Self]) -> UUID? {
        guard let recording else { return nil }
        // Linked queues preserve the exact occurrence, even for repeated albums.
        if let exact = albums.first(where: { $0.tracks.contains { $0.id == recording.id } }) {
            return exact.id
        }
        // Play Next and Add to Queue make new occurrences. Only mark a section
        // when the file and its CUE/SACD track identify one unambiguous album.
        var match: UUID?
        for album in albums where album.tracks.contains(where: {
            $0.path == recording.path && $0.trackNumber == recording.trackNumber
        }) {
            guard match == nil else { return nil }
            match = album.id
        }
        return match
    }

    var sortedTracks: [Recording] {
        tracks.enumerated().sorted {
            let left = $0.element.albumOrder
            let right = $1.element.albumOrder
            return left == right ? $0.offset < $1.offset : left < right
        }.map(\.element)
    }

    static func importing(_ additions: [Recording], into existing: [Recording]) -> [Recording] {
        var albums = group(existing)
        var positions: [AlbumKey: Int] = [:]
        for (index, album) in albums.enumerated() {
            positions[album.tracks[0].albumKey] = index
        }
        var edited: Set<Int> = []
        for track in additions {
            if let i = positions[track.albumKey] {
                albums[i].tracks.append(track)
                edited.insert(i)
            } else {
                let i = albums.count
                positions[track.albumKey] = i
                albums.append(Self(tracks: [track]))
                edited.insert(i)
            }
        }
        return albums.enumerated().flatMap { edited.contains($0.offset) ? $0.element.sortedTracks : $0.element.tracks }
    }

    static func group(_ tracks: [Recording]) -> [Self] {
        var groups: [Self] = []
        var previous: AlbumKey?
        for track in tracks {
            let key = track.albumKey
            if previous == key {
                groups[groups.count - 1].tracks.append(track)
            } else {
                groups.append(Self(tracks: [track]))
                previous = key
            }
        }
        return groups
    }
}

/// Window-local visibility follows track occurrences, even for albums with identical titles.
struct AlbumDisclosure: Equatable {
    private var expanded: Set<UUID> = []

    struct Heading: Equatable {
        let id: UUID
        let row: Int
    }

    func heading(for id: UUID?, in albums: [AlbumGroup]) -> Heading? {
        guard let id else { return nil }
        var row = 0
        for album in albums {
            if album.id == id { return Heading(id: id, row: row) }
            row += 1 + (isCollapsed(album) ? 0 : album.tracks.count)
        }
        return nil
    }

    func isCollapsed(_ album: AlbumGroup) -> Bool {
        !album.tracks.contains { expanded.contains($0.id) }
    }

    // A restored or automatically followed track can be inside a closed section.
    func visibleTracks(_ selection: Set<UUID>, in albums: [AlbumGroup]) -> Set<UUID> {
        guard !selection.isEmpty, !expanded.isEmpty else { return [] }
        var visible = selection
        for album in albums where isCollapsed(album) {
            visible.subtract(album.tracks.lazy.map(\.id))
        }
        return visible
    }

    func allCollapsed(_ albums: [AlbumGroup]) -> Bool {
        !albums.isEmpty && albums.allSatisfy(isCollapsed)
    }

    mutating func setCollapsed(_ collapsed: Bool, for albums: [AlbumGroup]) {
        for album in albums {
            if collapsed {
                expanded.subtract(album.tracks.lazy.map(\.id))
            } else {
                expanded.formUnion(album.tracks.lazy.map(\.id))
            }
        }
    }
}

enum RepeatMode: String, CaseIterable, Codable {
    case off, track, queue

    var label: String {
        switch self {
        case .off: return "Off"
        case .track: return "Track"
        case .queue: return "Queue"
        }
    }
}

struct Bookmark: Codable {
    let track: UUID
    let elapsed: Double
}

enum DSDMode: String, Codable, CaseIterable {
    case automatic
    case dopOnly = "dop-only"
    case nativeOnly = "native-only"

    var label: String {
        switch self {
        case .automatic: return "Automatic"
        case .dopOnly: return "DoP only"
        case .nativeOnly: return "Native only"
        }
    }
}

struct PlaybackMemory: Codable {
    var output = ""
    var allowNativeDSD: Bool? // Retain the old toggle for earlier builds.
    var dsdMode: DSDMode?
    var resolvedDSDMode: DSDMode {
        dsdMode ?? (allowNativeDSD == false ? .dopOnly : .automatic)
    }
    var repeatMode: RepeatMode = .off
    var selection: UUID?
    var queue: [Recording] = []
    var linkedPlaylist: UUID?
    var bookmark: Bookmark?
}

struct Playlist: Identifiable, Codable {
    var id = UUID()
    var name: String
    var tracks: [Recording] = []
}

struct SavedPlaylists: Codable {
    var lists: [Playlist]
    var selected: UUID
    var playback: PlaybackMemory?
    var discEdits: [String: TagValues]?

    init() {
        let first = Playlist(name: "My Playlist")
        lists = [first]
        selected = first.id
    }

    var current: Playlist { lists.first { $0.id == selected }! }

    // The helper addresses queue positions. Equal paths alone cannot identify
    // repeated occurrences of the same movement.
    func matchingPlaylist(_ id: UUID?, for queue: [Recording]) -> UUID? {
        guard let id, let playlist = lists.first(where: { $0.id == id }),
              playlist.tracks.elementsEqual(queue, by: {
                  $0.id == $1.id && $0.path == $1.path && $0.trackNumber == $1.trackNumber
              }) else { return nil }
        return id
    }

    static func read(from url: URL) throws -> Self {
        let data: Data
        do { data = try Data(contentsOf: url) }
        catch let error as CocoaError where error.code == .fileReadNoSuchFile { return Self() }
        let saved = try JSONDecoder().decode(Self.self, from: data)
        guard saved.lists.contains(where: { $0.id == saved.selected }),
              Set(saved.lists.map(\.id)).count == saved.lists.count,
              saved.lists.allSatisfy({ Set($0.tracks.map(\.id)).count == $0.tracks.count }) else {
            throw BridgeError.message("The saved playlists contain invalid entries.")
        }
        var validated = saved
        if let memory = saved.playback {
            if Set(memory.queue.map(\.id)).count != memory.queue.count {
                validated.playback = nil
            } else {
                validated.playback?.linkedPlaylist = saved.matchingPlaylist(memory.linkedPlaylist, for: memory.queue)
            }
        }
        return validated
    }

    func save(to url: URL) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try JSONEncoder().encode(self).write(to: url, options: .atomic)
    }
}
