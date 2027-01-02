import AppKit
import ImageIO
import SwiftUI

enum AlbumArtwork {
    private static let sidecarNames = ["cover", "folder", "front", "artwork", "album"]
    private static let suffixes: Set<String> = ["jpg", "jpeg", "png", "tif", "tiff", "heic", "webp"]
    private static func thumbnail(_ source: CGImageSource, pixels: Int = 512) -> CGImage? {
        let options = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: pixels
        ] as CFDictionary
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options)
    }
    private static let maxFileBytes = 24 * 1024 * 1024

    static func load(_ recording: Recording, through backend: Backend) async -> CGImage? {
        let response = try? await backend.request(["ARTWORK", recording.path, recording.trackNumber])
        guard !Task.isCancelled else { return nil }
        let source = response?.count == 3 && response?[0] == "ARTWORK" ? response : nil
        return await Task.detached(priority: .utility) {
            if let hex = source?[2], let data = decode(hex),
               let image = CGImageSourceCreateWithData(data as CFData, nil),
               let thumbnail = thumbnail(image) {
                return thumbnail
            }
            var urls = [recording.sourceURL, source.map { URL(fileURLWithPath: $0[1]) } ?? recording.sourceURL]
            if recording.albumFolder != recording.sourceURL.deletingLastPathComponent() {
                urls.append(recording.albumFolder.appendingPathComponent(recording.album))
            }
            return localCover(for: urls)
        }.value
    }

    private struct FolderImages {
        let images: [URL]

        init(_ folder: URL) {
            let files = (try? FileManager.default.contentsOfDirectory(at: folder,
                includingPropertiesForKeys: [.isRegularFileKey, .fileSizeKey], options: .skipsHiddenFiles)) ?? []
            images = files.filter { suffixes.contains($0.pathExtension.lowercased()) }
                .sorted { $0.lastPathComponent < $1.lastPathComponent }
        }

        func cover(named stems: [String], singleFallback: Bool = false, pixels: Int = 512) -> CGImage? {
            let named = stems.flatMap { stem in
                images.filter { $0.deletingPathExtension().lastPathComponent.lowercased() == stem.lowercased() }
            }
            for url in named + (singleFallback && images.count == 1 ? images : []) {
                guard let info = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]),
                      info.isRegularFile == true, let size = info.fileSize, size <= maxFileBytes,
                      let image = CGImageSourceCreateWithURL(url as CFURL, nil),
                      let thumbnail = thumbnail(image, pixels: pixels) else { continue }
                return thumbnail
            }
            return nil
        }
    }

    // Nonisolated so directory reads, sorting and decoding stay off the UI actor.
    static func playlistCover(_ album: AlbumGroup, through player: Player) async throws -> CGImage? {
        try Task.checkCancellation()
        guard let first = album.tracks.first else { return nil }
        let pixels = 80
        let root = first.albumFolder
        let shared = FolderImages(root)
        if let image = shared.cover(named: sidecarNames + [first.album], pixels: pixels) { return image }

        var folders = [root: shared]
        var seen = Set<URL>()
        for track in album.sortedTracks {
            try Task.checkCancellation()
            // ISO tracks share one source. CUE tracks can point to different files.
            let url = track.sourceURL
            let cue = url.pathExtension.lowercased() == "cue"
            guard cue || seen.insert(url).inserted else { continue }
            var sources = [url]
            // The SACD reader has no embedded picture. Resolve its sidecars
            // directly, without opening a disc image on the playback helper.
            if track.media?.fileType != "SACD" && url.pathExtension.lowercased() != "iso" {
                let response = try await player.playlistCovers.embedded(track, player: player)
                guard response.count == 3, response[0] == "ARTWORK" else { continue }
                if let data = decode(response[2]), let source = CGImageSourceCreateWithData(data as CFData, nil),
                   let image = thumbnail(source, pixels: pixels) { return image }
                if cue { sources.append(URL(fileURLWithPath: response[1])) }
            }
            for source in sources {
                let folder = source.deletingLastPathComponent()
                if folders[folder] == nil { folders[folder] = FolderImages(folder) }
                let names = [source.deletingPathExtension().lastPathComponent] + (folder == root ? [] : sidecarNames)
                if let image = folders[folder]?.cover(named: names, pixels: pixels) { return image }
            }
        }
        // An unlabelled image might belong to a later track. Never let it
        // outrank an embedded cover or a filename match.
        return shared.cover(named: [], singleFallback: true, pixels: pixels)
    }

    static func localCover(for sources: [URL]) -> CGImage? {
        var visited = Set<URL>()
        for source in sources {
            let folder = source.deletingLastPathComponent()
            guard visited.insert(folder).inserted else { continue }
            // A filename matching the source wins over shared cover names.
            let stems = sources.filter { $0.deletingLastPathComponent() == folder }
                .map { $0.deletingPathExtension().lastPathComponent } + sidecarNames
            if let image = FolderImages(folder).cover(named: stems, singleFallback: true) { return image }
        }
        return nil
    }

    private static func decode(_ hex: String) -> Data? {
        guard !hex.isEmpty, hex.utf8.count.isMultiple(of: 2) else { return nil }
        var data = Data(capacity: hex.utf8.count / 2)
        var bytes = hex.utf8.makeIterator()
        while let a = bytes.next(), let b = bytes.next() {
            guard let high = digit(a), let low = digit(b) else { return nil }
            data.append(high << 4 | low)
        }
        return data
    }

    private static func digit(_ byte: UInt8) -> UInt8? {
        switch byte {
        case 48...57: return byte - 48
        case 97...102: return byte - 87
        default: return nil
        }
    }
}

private final class CoverImage: ObservableObject {
    @Published var image: CGImage?
}

struct ArtworkView: View {
    let recording: Recording
    let backend: Backend
    let onLoad: (UUID, CGImage?) -> Void
    @StateObject private var cover = CoverImage()

    var body: some View {
        ZStack {
            if let image = cover.image {
                Image(decorative: image, scale: 1).resizable().scaledToFit()
                    .accessibilityLabel("Album artwork")
            } else {
                Image(systemName: "opticaldisc").font(.largeTitle).foregroundStyle(.secondary)
                    .accessibilityHidden(true)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Finish.steel)
        .clipShape(RoundedRectangle(cornerRadius: Finish.radius))
        .task {
            try? await Task.sleep(nanoseconds: 120_000_000)
            guard !Task.isCancelled else { return }
            let image = await AlbumArtwork.load(recording, through: backend)
            if !Task.isCancelled {
                cover.image = image
                onLoad(recording.id, image)
            }
        }
    }
}

// Serialize individual helper requests so a coverless album yields after
// each track. Folder images and SACD sidecars never need a turn.
@MainActor final class PlaylistCovers {
    private final class Result {
        let image: CGImage?
        init(_ image: CGImage?) { self.image = image }
    }
    private let cache = NSCache<NSArray, Result>()
    private var loading = false
    private var waiting = [CheckedContinuation<Void, Never>]()

    init() { cache.countLimit = 256 }

    fileprivate func embedded(_ track: Recording, player: Player) async throws -> [String] {
        if loading {
            await withCheckedContinuation { waiting.append($0) }
        }
        loading = true
        defer {
            if waiting.isEmpty { loading = false }
            else { waiting.removeFirst().resume() }
        }
        try Task.checkCancellation()
        guard player.canReadPlaylistCovers else { throw CancellationError() }
        if player.transport.active { try await Task.sleep(nanoseconds: 100_000_000) }
        guard player.canReadPlaylistCovers else { throw CancellationError() }
        return try await player.backend.request(["ARTWORK", track.path, track.trackNumber])
    }

    func image(for album: AlbumGroup, revision: Int, player: Player) async throws -> CGImage? {
        let key = [revision, album.tracks.map(\.id)] as NSArray
        if let hit = cache.object(forKey: key) { return hit.image }
        guard player.canReadPlaylistCovers else { throw CancellationError() }
        try await Task.sleep(nanoseconds: 200_000_000)
        try Task.checkCancellation()
        guard player.canReadPlaylistCovers else { throw CancellationError() }
        if let hit = cache.object(forKey: key) { return hit.image }
        let image = try await AlbumArtwork.playlistCover(album, through: player)
        try Task.checkCancellation()
        cache.setObject(Result(image), forKey: key)
        return image
    }
}

struct PlaylistThumbnail: View {
    let album: AlbumGroup
    let player: Player
    let revision: Int
    let canRead: Bool
    @StateObject private var cover = CoverImage()

    var body: some View {
        ZStack {
            if let image = cover.image {
                Image(decorative: image, scale: 1).resizable().scaledToFill()
            } else {
                Image(systemName: "opticaldisc").font(.system(size: 17)).foregroundStyle(Finish.secondary)
            }
        }
        .frame(width: 34, height: 34)
        .background(Finish.steel)
        .clipShape(RoundedRectangle(cornerRadius: 4))
        .overlay(RoundedRectangle(cornerRadius: 4).strokeBorder(Finish.separator))
        .accessibilityHidden(true)
        .task(id: canRead) {
            guard cover.image == nil else { return }
            let loaded = try? await player.playlistCovers.image(for: album, revision: revision, player: player)
            if !Task.isCancelled { cover.image = loaded }
        }
    }
}
