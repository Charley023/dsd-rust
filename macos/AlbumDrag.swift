import AppKit
import SwiftUI

/// Keep the original rows and scroll position intact. Only publish changes
/// when the playing heading crosses the top edge of the playlist.
@MainActor final class PlayingAlbumPin: NSObject, ObservableObject {
    @Published private(set) var pinned: UUID?
    private(set) weak var table: NSTableView?
    private var heading: AlbumDisclosure.Heading?
    private var pending = false

    func attach(_ table: NSTableView) {
        guard self.table !== table, let clip = table.enclosingScrollView?.contentView else { return }
        self.table = table
        let center = NotificationCenter.default
        center.removeObserver(self)
        clip.postsBoundsChangedNotifications = true
        table.postsFrameChangedNotifications = true
        center.addObserver(self, selector: #selector(geometryChanged(_:)), name: NSView.boundsDidChangeNotification, object: clip)
        center.addObserver(self, selector: #selector(geometryChanged(_:)), name: NSView.frameDidChangeNotification, object: table)
        scheduleUpdate()
    }

    func follow(_ heading: AlbumDisclosure.Heading?) {
        self.heading = heading
        scheduleUpdate()
    }

    @objc private func geometryChanged(_ notification: Notification) {
        if heading != nil { scheduleUpdate() }
    }

    private func scheduleUpdate() {
        guard !pending else { return }
        pending = true
        DispatchQueue.main.async { [weak self] in self?.update() }
    }

    private func update() {
        pending = false
        var next: UUID?
        if let table, let heading, heading.row < table.numberOfRows,
           table.visibleRect.minY > table.rect(ofRow: heading.row).minY {
            next = heading.id
        }
        if pinned != next { pinned = next }
    }
}

/// Only the title handles local drags. The chevron, menu and track rows stay independent.
struct AlbumDragTitle: NSViewRepresentable {
    let player: Player
    let album: AlbumGroup
    let disclosure: AlbumDisclosure
    let pin: PlayingAlbumPin
    let pinned: Bool

    func makeNSView(context: Context) -> TitleView { TitleView() }
    func updateNSView(_ view: TitleView, context: Context) { view.title = self }

    final class TitleView: NSView {
        var title: AlbumDragTitle?
        private var origin: NSPoint?

        override func scrollWheel(with event: NSEvent) {
            if let title, title.pinned, let scroll = title.pin.table?.enclosingScrollView {
                scroll.scrollWheel(with: event)
            } else {
                super.scrollWheel(with: event)
            }
        }

        // Keep the initial press when a title click or drag also activates the window.
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
        override var mouseDownCanMoveWindow: Bool { false }

        override func mouseDown(with event: NSEvent) {
            origin = event.locationInWindow
        }

        override func mouseUp(with event: NSEvent) {
            defer { origin = nil }
            guard origin != nil, let title, !title.player.busy,
                  bounds.contains(convert(event.locationInWindow, from: nil)) else { return }
            if event.clickCount == 1 {
                title.player.selectAlbum(title.album.id)
            } else if event.clickCount == 2 {
                title.player.playAlbum(title.album)
            }
        }

        override func mouseDragged(with event: NSEvent) {
            guard let origin, hypot(event.locationInWindow.x - origin.x, event.locationInWindow.y - origin.y) >= 4,
                  let title, !title.player.busy,
                  let scroll = enclosingScrollView ?? title.pin.table?.enclosingScrollView,
                  let table = scroll.documentView as? NSTableView, let host = window?.contentView else { return }
            self.origin = nil
            let albums = title.player.albums
            guard albums.count > 1 else { return }
            var headings = [Int]()
            var rows = 0
            for group in albums {
                headings.append(rows)
                rows += 1 + (title.disclosure.isCollapsed(group) ? 0 : group.tracks.count)
            }
            guard rows == table.numberOfRows else { return }
            let drag = AlbumDrag(table: table, host: host, headings: headings, rowCount: rows)
            if let index = drag.track(event, in: scroll, name: title.album.title),
               title.player.albums.map(\.id) == albums.map(\.id) {
                title.player.moveAlbum(title.album.id, beforeIndex: index)
            }
        }
    }
}

/// Follow the pointer in window coordinates so scrolling can recycle the original row.
/// Only mouse-up inside the playlist commits a move. No files enter the drag pasteboard.
@MainActor
private struct AlbumDrag {
    let table: NSTableView
    let host: NSView
    let headings: [Int]
    let rowCount: Int

    private func insertion(at y: CGFloat) -> (index: Int, edge: CGFloat) {
        // The upper half of a heading inserts before it. Its tracks belong to the
        // lower half, so a drop can never split the album or reorder its tracks.
        var low = 0, high = headings.count
        while low < high {
            let mid = (low + high) / 2
            if table.rect(ofRow: headings[mid]).midY > y { high = mid }
            else { low = mid + 1 }
        }
        let edge = low == headings.count ? table.rect(ofRow: rowCount - 1).maxY : table.rect(ofRow: headings[low]).minY
        return (low, edge)
    }

    func track(_ initial: NSEvent, in scroll: NSScrollView, name: String) -> Int? {
        let line = NSBox()
        line.boxType = .custom
        line.borderWidth = 0
        line.fillColor = .controlAccentColor
        let label = NSTextField(labelWithString: name)
        label.font = .boldSystemFont(ofSize: NSFont.systemFontSize)
        label.lineBreakMode = .byTruncatingTail
        label.alignment = .center
        label.wantsLayer = true
        label.layer?.backgroundColor = NSColor(white: 0.22, alpha: 0.96).cgColor
        label.layer?.cornerRadius = 5
        host.addSubview(line)
        host.addSubview(label)
        NSCursor.closedHand.push()
        defer {
            NSCursor.pop()
            line.removeFromSuperview()
            label.removeFromSuperview()
        }

        var event = initial
        while let window = host.window, window.isKeyWindow, table.window === window, table.numberOfRows == rowCount {
            let viewport = host.convert(scroll.bounds, from: scroll)
            let cursor = host.convert(event.locationInWindow, from: nil)
            let inside = viewport.contains(cursor)
            let y = table.convert(event.locationInWindow, from: nil).y
            let target = insertion(at: y)
            if event.type == .leftMouseUp { return inside ? target.index : nil }

            line.isHidden = !inside
            label.isHidden = !inside
            let boundary = host.convert(NSPoint(x: 0, y: target.edge), from: table).y
            let lineY = min(viewport.maxY - 2, max(viewport.minY, boundary - 1))
            line.frame = NSRect(x: viewport.minX + 8, y: lineY, width: viewport.width - 16, height: 2)
            let labelY = lineY > cursor.y ? cursor.y - 26 : cursor.y + 6
            label.frame = NSRect(x: viewport.minX + 24, y: labelY, width: viewport.width - 48, height: 20)

            let visible = table.visibleRect
            let dy: CGFloat = y < visible.minY + 20 ? -10 : (y > visible.maxY - 20 ? 10 : 0)
            let scrolling = inside && dy != 0
            if let next = window.nextEvent(matching: [.leftMouseUp, .leftMouseDragged, .keyDown],
                                           until: Date(timeIntervalSinceNow: scrolling ? 0.04 : 0.25),
                                           inMode: .eventTracking, dequeue: true) {
                if next.type == .keyDown {
                    if next.charactersIgnoringModifiers != "\u{1b}" { NSApp.postEvent(next, atStart: true) }
                    return nil
                }
                event = next
            } else {
                guard NSEvent.pressedMouseButtons & 1 != 0 else { return nil }
                if scrolling { table.scroll(NSPoint(x: visible.minX, y: visible.minY + dy)) }
            }
        }
        return nil
    }
}
