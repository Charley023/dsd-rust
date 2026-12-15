import AppKit
import ImageIO
import SwiftUI

enum AlbumArtwork {
    private static let sidecarNames = ["cover", "folder", "front", "artwork", "album"]
    private static let suffixes: Set<String> = ["jpg", "jpeg", "png", "tif", "tiff", "heic", "webp"]
    private static let thumbnailOptions = [
        kCGImageSourceCreateThumbnailFromImageAlways: true,
        kCGImageSourceCreateThumbnailWithTransform: true,
        kCGImageSourceThumbnailMaxPixelSize: 512
    ] as CFDictionary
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

    private static func thumbnail(_ source: CGImageSource) -> CGImage? {
        CGImageSourceCreateThumbnailAtIndex(source, 0, thumbnailOptions)
    }

    static func localCover(for sources: [URL]) -> CGImage? {
        var visited = Set<URL>()
        for source in sources {
            let folder = source.deletingLastPathComponent()
            guard visited.insert(folder).inserted else { continue }
            let files = (try? FileManager.default.contentsOfDirectory(at: folder,
                includingPropertiesForKeys: [.isRegularFileKey, .fileSizeKey], options: .skipsHiddenFiles)) ?? []
            let images = files.filter { suffixes.contains($0.pathExtension.lowercased()) }
                .sorted { $0.lastPathComponent < $1.lastPathComponent }
            // A filename matching the source wins over shared cover names.
            let stems = sources.filter { $0.deletingLastPathComponent() == folder }
                .map { $0.deletingPathExtension().lastPathComponent.lowercased() } + sidecarNames
            let named = stems.flatMap { stem in
                images.filter { $0.deletingPathExtension().lastPathComponent.lowercased() == stem }
            }
            for url in named + (images.count == 1 ? images : []) {
                guard let info = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]),
                      info.isRegularFile == true, let size = info.fileSize, size <= maxFileBytes,
                      let image = CGImageSourceCreateWithURL(url as CFURL, nil),
                      let thumbnail = thumbnail(image) else { continue }
                return thumbnail
            }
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
