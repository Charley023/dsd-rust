import Foundation

struct Recording: Identifiable, Codable {
    var id = UUID()
    let path: String
    let trackNumber: String
    let title: String
    let artist: String
    let album: String
    var metadata: ClassicalMetadata?
    var sourceURL: URL { URL(fileURLWithPath: path) }

    func copyForQueue() -> Self {
        var copy = self
        copy.id = UUID()
        return copy
    }

    var trackLabel: String? {
        let track = metadata?.track.nonempty ?? trackNumber.nonempty
        guard let track else { return nil }
        if let disc = metadata?.disc.split(separator: "/").first { return "\(disc).\(track)" }
        return track
    }

    fileprivate var sourceAlbumKey: AlbumKey {
        let ext = sourceURL.pathExtension.lowercased()
        if ext == "iso" || ext == "cue" {
            return .container(path)
        }
        return .folder(path: albumFolder.path, title: album.albumTag, artist: metadata?.albumArtist.albumTag ?? "")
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

    fileprivate var albumOrder: (Int, Int, Int) {
        func number(_ tag: String?) -> Int? { tag?.split(separator: "/").first.flatMap { Int($0) } }
        return (number(metadata?.disc) ?? folderDisc ?? 1,
                number(metadata?.track) ?? Int(trackNumber) ?? Int.max,
                number(metadata?.movementNumber) ?? Int.max)
    }

    fileprivate var albumTitle: String {
        if let title = album.nonempty { return title }
        if ["cue", "iso"].contains(sourceURL.pathExtension.lowercased()) {
            return sourceURL.deletingPathExtension().lastPathComponent
        }
        return sourceURL.deletingLastPathComponent().lastPathComponent
    }
}

struct ClassicalMetadata: Codable {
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
    fileprivate var albumTag: String { trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
}

private enum AlbumKey: Hashable {
    case container(String)
    case folder(path: String, title: String, artist: String)
    case tagged(title: String, artist: String)

    static func forTracks(_ tracks: [Recording]) -> [Self] {
        let sourceKeys = tracks.map(\.sourceAlbumKey)
        var performers: [Self: Set<String>] = [:]
        for (track, key) in zip(tracks, sourceKeys) {
            if let artist = track.artist.albumTag.nonempty {
                performers[key, default: []].insert(artist)
            }
        }
        return sourceKeys.map { key in
            guard case .folder(_, let title, let albumArtist) = key, !title.isEmpty else { return key }
            if !albumArtist.isEmpty { return .tagged(title: title, artist: albumArtist) }
            // A compilation with multiple performers and no album artist keeps its folder identity.
            if let artists = performers[key], artists.count == 1, let artist = artists.first {
                return .tagged(title: title, artist: artist)
            }
            return key
        }
    }
}

struct AlbumGroup: Identifiable {
    var tracks: [Recording]
    var id: UUID { tracks[0].id }
    var title: String { tracks[0].albumTitle }
    var ids: Set<UUID> { Set(tracks.map(\.id)) }

    static func orderImport(_ tracks: [Recording]) -> [Recording] {
        var positions: [AlbumKey: Int] = [:]
        var albums: [[Recording]] = []
        for (track, key) in zip(tracks, AlbumKey.forTracks(tracks)) {
            if let i = positions[key] {
                albums[i].append(track)
            } else {
                positions[key] = albums.count
                albums.append([track])
            }
        }
        return albums.flatMap { album in
            album.enumerated().sorted {
                let left = $0.element.albumOrder
                let right = $1.element.albumOrder
                return left == right ? $0.offset < $1.offset : left < right
            }.map(\.element)
        }
    }

    static func group(_ tracks: [Recording]) -> [Self] {
        var groups: [Self] = []
        var previous: AlbumKey?
        for (track, key) in zip(tracks, AlbumKey.forTracks(tracks)) {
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

struct PlaybackMemory: Codable {
    var output = ""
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

    init() {
        let first = Playlist(name: "My Playlist")
        lists = [first]
        selected = first.id
    }

    var current: Playlist { lists.first { $0.id == selected }! }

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
        if let queue = saved.playback?.queue, Set(queue.map(\.id)).count != queue.count {
            validated.playback = nil
        }
        return validated
    }

    func save(to url: URL) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try JSONEncoder().encode(self).write(to: url, options: .atomic)
    }
}
