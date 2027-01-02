// Run with tests/check-playlist-table.sh in a macOS window session.
import AppKit
import SwiftUI

@main @MainActor
struct PlaylistTableChecks {
    static func descendants(_ view: NSView) -> [NSView] {
        [view] + view.subviews.flatMap(descendants)
    }

    static func pump(_ seconds: Double = 0.2) {
        RunLoop.main.run(until: Date(timeIntervalSinceNow: seconds))
    }

    // An offscreen accessory window cannot take key focus. Supply the same
    // focus and pointer information AppKit uses during native mouse tracking.
    final class TestWindow: NSWindow {
        override var isKeyWindow: Bool { true }
        var pointer = NSPoint.zero
        override var mouseLocationOutsideOfEventStream: NSPoint { pointer }
    }

    // Render uncached headings while the transport is already active. The
    // backend is deliberately unstarted. SACD sidecars need no helper reads.
    static func checkColdThumbnails(in folder: URL, helper: URL) throws {
        let player = Player(backend: Backend(executable: helper), storeURL: folder.appendingPathComponent("cold.json"))
        player.ready = true
        player.transport = Transport(state: "playing", carrier: "DoP", rate: 176400)
        let art = CGContext(data: nil, width: 8, height: 8, bitsPerComponent: 8, bytesPerRow: 0,
                            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
        art.setFillColor(red: 0, green: 1, blue: 0, alpha: 1)
        art.fill(CGRect(x: 0, y: 0, width: 8, height: 8))
        let png = NSBitmapImageRep(cgImage: art.makeImage()!).representation(using: .png, properties: [:])!
        let albums = try (0..<6).map { index -> AlbumGroup in
            let root = folder.appendingPathComponent("Cold-\(index)", isDirectory: true)
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
            try png.write(to: root.appendingPathComponent(["Cover.png", "Suite.png", "Other.png"][index % 3]))
            let track = Recording(path: root.appendingPathComponent("Suite.iso").path, trackNumber: "1",
                                  title: "Movement", artist: "", album: "Album \(index)",
                                  media: MediaInfo(fileType: "SACD", rate: "2822400"))
            return AlbumGroup(tracks: [track])
        }
        let window = TestWindow(contentRect: NSRect(x: -3000, y: 400, width: 34, height: 204),
                                styleMask: [.borderless], backing: .buffered, defer: false)
        let host = NSHostingView(rootView: VStack(spacing: 0) {
            ForEach(albums) { album in
                PlaylistThumbnail(album: album, player: player, revision: 0, canRead: player.canReadPlaylistCovers)
            }
        })
        window.contentView = host
        window.orderFrontRegardless()
        defer { window.orderOut(nil) }
        for _ in 0..<30 {
            pump(0.1)
            let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds)!
            host.cacheDisplay(in: host.bounds, to: rep)
            if (0..<6).allSatisfy({ row in
                guard let c = rep.colorAt(x: rep.pixelsWide / 2, y: (2 * row + 1) * rep.pixelsHigh / 12)?
                    .usingColorSpace(.deviceRGB) else { return false }
                return c.greenComponent > 0.8 && c.redComponent < 0.2 && c.blueComponent < 0.2
            }) { return }
        }
        throw BridgeError.message("Uncached SACD playlist covers failed to render during playback")
    }

    static func main() throws {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        app.appearance = NSAppearance(named: .darkAqua)
        app.finishLaunching()
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        setenv("DSD_PLAYER_LOG_DIR", folder.appendingPathComponent("logs").path, 1)
        let store = folder.appendingPathComponent("test.json")
        let helper = URL(fileURLWithPath: CommandLine.arguments[1])
        try checkColdThumbnails(in: folder, helper: helper)
        let player = Player(backend: Backend(executable: helper), storeURL: store)
        var saved = SavedPlaylists()
        saved.lists.append(Playlist(name: "Copies"))
        for album in 0..<24 {
            for track in 1...6 {
                let path = folder.appendingPathComponent("\(album)/\(track).dsf").path
                let title = String(repeating: "Piano Quintet in A, D.667 – Trout Quintet ", count: track == 1 ? 4 : 1)
                saved.lists[0].tracks.append(Recording(path: path, trackNumber: "\(track)", title: title,
                    artist: "Example", album: "Album \(album)", media: MediaInfo(fileType: "DSF", rate: "2822400",
                    duration: "210"), fullArtistCredit: true))
            }
        }
        try saved.save(to: store)
        let window = TestWindow(contentRect: NSRect(x: -3000, y: 400, width: 1024, height: 644),
                              styleMask: [.borderless], backing: .buffered, defer: false)
        let host = NSHostingView(rootView: PlayerWindow(player: player))
        window.contentView = host
        window.orderFrontRegardless()
        window.setContentSize(NSSize(width: 1024, height: 644))
        for _ in 0..<50 where !player.ready { pump(0.1) }
        pump()
        precondition(player.ready, player.error)
        let table = descendants(host).compactMap { $0 as? PlaylistTable.Table }.first!
        precondition(table.usesAutomaticRowHeights && table.numberOfRows == 24)
        precondition(!table.delegate!.responds(to: #selector(NSTableViewDelegate.tableView(_:isGroupRow:))))
        precondition(table.accessibilityLabel() == "Playlist")
        func mouse(_ type: NSEvent.EventType, _ point: NSPoint) -> NSEvent {
            NSEvent.mouseEvent(with: type, location: point, modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                context: nil, eventNumber: 1, clickCount: 1, pressure: 1)!
        }
        func toggleAll() {
            let point = table.convert(NSPoint(x: table.visibleRect.maxX - 27, y: table.visibleRect.minY - 43), to: nil)
            window.sendEvent(mouse(.leftMouseDown, point))
            window.sendEvent(mouse(.leftMouseUp, point))
            pump()
        }
        func key(_ code: UInt16, _ text: String, flags: NSEvent.ModifierFlags = []) {
            let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags,
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                context: nil, characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: code)!
            table.keyDown(with: event)
            pump()
        }
        func menu(_ index: Int) -> NSMenu? {
            let point = table.convert(NSPoint(x: 60, y: table.rect(ofRow: index).midY), to: nil)
            return table.menu(for: mouse(.rightMouseDown, point))
        }
        func finish() {
            for _ in 0..<50 where player.busy { pump(0.1) }
            pump()
            precondition(!player.busy && player.error.isEmpty, player.error)
        }

        toggleAll()
        precondition(table.numberOfRows == 168 && table.selectedRow == 1)
        let column = table.tableColumns[0]
        let wide = table.rect(ofRow: 1).height
        let width = column.width
        column.width = 280
        pump()
        precondition(table.rect(ofRow: 1).height > wide)
        column.width = width
        pump()
        precondition(table.rect(ofRow: 1).height == wide)
        window.setContentSize(NSSize(width: 760, height: 544))
        pump()
        precondition(table.visibleRect.height < 300 && table.visibleRect.width == column.width)
        window.setContentSize(NSSize(width: 1024, height: 644))
        pump()

        let point = table.convert(NSPoint(x: 80, y: table.rect(ofRow: 2).midY), to: nil)
        window.pointer = point
        precondition(host.hitTest(point) === table)
        app.postEvent(mouse(.leftMouseUp, point), atStart: true)
        table.mouseDown(with: mouse(.leftMouseDown, point))
        pump()
        precondition(table.selectedRow == 2 && player.selectedTracks == [saved.current.tracks[1].id])
        table.scroll(.zero)
        player.selectTracks([saved.current.tracks[0].id])
        pump()
        window.makeFirstResponder(table)
        key(125, "\u{f701}", flags: [.function, .numericPad])
        precondition(table.selectedRow == 2)
        key(125, "\u{f701}", flags: [.shift, .function, .numericPad])
        precondition(player.selectedTracks == Set(saved.current.tracks[1...2].map(\.id)))
        precondition(menu(0) == nil && menu(1)?.item(withTitle: "Play track") != nil)
        let actions = menu(2)!
        precondition(actions.item(withTitle: "Remove 2 tracks from playlist") != nil)
        let destinations = actions.item(withTitle: "Copy to playlist")!.submenu!
        destinations.performActionForItem(at: 1)
        finish()
        precondition(player.saved.lists[1].tracks.count == 2)
        actions.performActionForItem(at: actions.indexOfItem(withTitle: "Add to queue"))
        finish()
        precondition(player.queued.count == 2 && !player.transport.active)
        let selection = player.selectedTracks
        player.moveSelection(1)
        finish()
        precondition(player.selectedTracks == selection && table.selectedRowIndexes == IndexSet(3...4))
        table.scroll(.zero)
        pump()
        let button = descendants(table).compactMap { $0 as? AlbumMenuButton }.first { $0.albumID == player.albums[0].id }!
        NotificationCenter.default.post(name: NSPopUpButton.willPopUpNotification, object: button)
        let albumMenu = button.menu!
        albumMenu.performActionForItem(at: albumMenu.indexOfItem(withTitle: "Sort by Disc and Track"))
        finish()
        precondition(table.selectedRowIndexes == IndexSet(2...3))
        key(51, "\u{7f}")
        finish()
        precondition(table.numberOfRows == 166 && player.recordings.count == 142)
        toggleAll()
        precondition(table.numberOfRows == 24 && player.selectedTracks.isEmpty)
        table.scroll(.zero)
        pump()
        let first = player.albums[0].id
        player.selectAlbum(first)
        key(51, "\u{7f}")
        precondition(player.recordings.count == 142)
        let origin = table.convert(NSPoint(x: 88, y: table.rect(ofRow: 0).midY), to: nil)
        let destination = table.convert(NSPoint(x: 88, y: table.rect(ofRow: 3).minY + 2), to: nil)
        window.pointer = origin
        let title = host.hitTest(origin) as! AlbumDragTitle.TitleView
        title.mouseDown(with: mouse(.leftMouseDown, origin))
        window.pointer = destination
        app.postEvent(mouse(.leftMouseUp, destination), atStart: true)
        title.mouseDragged(with: mouse(.leftMouseDragged, destination))
        finish()
        precondition(player.albums[2].id == first && player.selectedAlbumID == first)
        player.selectPlaylist(saved.lists[1].id)
        finish()
        precondition(table.numberOfRows == 1)
        player.selectPlaylist(saved.selected)
        finish()
        precondition(table.numberOfRows == 24 && player.queued.count == 2)

        table.scrollRowToVisible(16)
        pump()
        let top = table.rows(in: table.visibleRect).location
        precondition(top > 2)
        table.scroll(NSPoint(x: 0, y: table.rect(ofRow: top).minY + 9))
        pump()
        for _ in 0..<4 {
            toggleAll()
            let index = top * 7 - 2
            precondition(table.numberOfRows == 166 && table.rows(in: table.visibleRect).location == index)
            precondition(abs(table.visibleRect.minY - table.rect(ofRow: index).minY - 9) <= 1)
            toggleAll()
            precondition(table.numberOfRows == 24 && table.rows(in: table.visibleRect).location == top)
        }
        table.scroll(.zero)
        pump()
        toggleAll()
        let trackRow = 2
        table.scroll(NSPoint(x: 0, y: table.rect(ofRow: trackRow).minY + 8))
        pump()
        let chevron = table.convert(NSPoint(x: 26, y: table.rect(ofRow: 7).midY), to: nil)
        window.sendEvent(mouse(.leftMouseDown, chevron))
        window.sendEvent(mouse(.leftMouseUp, chevron))
        pump()
        precondition(table.numberOfRows == 160)
        precondition(abs(table.visibleRect.minY - table.rect(ofRow: trackRow).minY - 8) <= 1)
        toggleAll()
        precondition(table.numberOfRows == 24 && table.rows(in: table.visibleRect).location == 0)
        Task { await player.shutdown() }
        pump()
        window.orderOut(nil)
        print("Playlist layout, resizing, editing, queue and scroll checks passed")
    }
}
