import AppKit
import SwiftUI

extension View {
    func playlistRow(background: Color) -> some View {
        padding(.vertical, 4)
            .overlay(alignment: .bottom) { Finish.rule }
            .padding(.horizontal, Finish.inset)
            .background(background)
            .foregroundStyle(Finish.silver)
            .tint(Finish.rust)
    }
}

/// AppKit owns the viewport, selection and row measurement. SwiftUI owns the row contents.
struct PlaylistTable: NSViewRepresentable {
    let player: Player
    let albums: [AlbumGroup]
    let disclosure: AlbumDisclosure
    let selected: Set<UUID>
    let pin: PlayingAlbumPin
    let draw: (AlbumGroup, Recording?) -> AnyView

    // A heading and its first track share a UUID but are distinct rows.
    enum Key: Hashable {
        case album(UUID)
        case track(UUID)
    }

    struct Row {
        let key: Key
        let album: Int
        let track: Int?

        var trackID: UUID? {
            if case let .track(id) = key { return id }
            return nil
        }
    }

    private var rows: [Row] {
        var result = [Row]()
        for (index, album) in albums.enumerated() {
            result.append(Row(key: .album(album.id), album: index, track: nil))
            if !disclosure.isCollapsed(album) {
                for (offset, track) in album.tracks.enumerated() {
                    result.append(Row(key: .track(track.id), album: index, track: offset))
                }
            }
        }
        return result
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 335, height: 350))
        let table = Table(frame: scroll.bounds)
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("playlist"))
        column.minWidth = 160
        column.width = scroll.bounds.width
        column.resizingMask = .autoresizingMask
        table.addTableColumn(column)
        table.headerView = nil
        table.style = .plain
        table.intercellSpacing = .zero
        table.backgroundColor = NSColor(Finish.panel)
        table.allowsMultipleSelection = true
        table.setAccessibilityLabel("Playlist")
        table.target = context.coordinator
        table.doubleAction = #selector(Coordinator.play(_:))
        // See docs/PLAYLIST_LAYOUT.md. Both the order here and the absence of
        // the optional group-row callback matter during batch insertion.
        table.delegate = context.coordinator
        table.dataSource = context.coordinator
        table.usesAutomaticRowHeights = true
        scroll.hasVerticalScroller = true
        scroll.documentView = table
        pin.attach(table)
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let table = scroll.documentView as? Table else { return }
        table.isEnabled = context.environment.isEnabled
        context.coordinator.apply(self, to: table)
    }

    final class Table: NSTableView {
        // Hosted track labels have no controls. Send their clicks to AppKit for
        // range selection, double-click playback and contextual menus. Heading
        // controls continue to receive their own mouse events.
        override func hitTest(_ point: NSPoint) -> NSView? {
            guard let hit = super.hitTest(point) else { return nil }
            let index = row(at: convert(point, from: superview))
            return (delegate as? Coordinator)?.isTrack(index) == true ? self : hit
        }

        override func keyDown(with event: NSEvent) {
            if event.keyCode == 51 || event.keyCode == 117 {
                guard isEnabled, let source = delegate as? Coordinator else { return }
                source.removeSelection(in: self)
            } else {
                super.keyDown(with: event)
            }
        }

        override func menu(for event: NSEvent) -> NSMenu? {
            guard isEnabled, let source = delegate as? Coordinator else { return nil }
            return source.menu(for: row(at: convert(event.locationInWindow, from: nil)), in: self)
        }
    }

    @MainActor final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate {
        private var snapshot: PlaylistTable
        private var rows: [Row]
        private var syncing = false
        private var resizePending = false
        // Elapsed time changes four times a second. Keep those ticks out of
        // AppKit updates while still noticing tag edits with unchanged IDs.
        private struct Presentation: Equatable {
            let playlist: UUID
            let recordings: [Recording]
            let revision: Int
            let selectedAlbum: UUID?
            let playing: UUID?
            let paused: Bool
            let canReadCovers: Bool
            let canRefreshArtists: Bool
            let enabled: Bool
            let pinned: UUID?
        }
        private var presentation: Presentation?
        private let cellID = NSUserInterfaceItemIdentifier("playlistCell")

        init(_ initial: PlaylistTable) {
            snapshot = initial
            rows = initial.rows
        }

        func numberOfRows(in tableView: NSTableView) -> Int { rows.count }

        private func content(_ row: Row, width: CGFloat, enabled: Bool) -> AnyView {
            let album = snapshot.albums[row.album]
            let track = row.track.map { album.tracks[$0] }
            return AnyView(snapshot.draw(album, track)
                .id(row.key)
                .frame(width: width, alignment: .leading)
                .fixedSize(horizontal: false, vertical: true)
                .disabled(!enabled))
        }

        func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
            guard let column, rows.indices.contains(row) else { return nil }
            let root = content(rows[row], width: column.width, enabled: tableView.isEnabled)
            if let host = tableView.makeView(withIdentifier: cellID, owner: nil) as? NSHostingView<AnyView> {
                host.rootView = root
                return host
            }
            let host = NSHostingView(rootView: root)
            host.identifier = cellID
            return host
        }

        private func refresh(_ table: NSTableView) {
            let width = table.tableColumns[0].width
            table.enumerateAvailableRowViews { view, index in
                guard self.rows.indices.contains(index),
                      let host = view.view(atColumn: 0) as? NSHostingView<AnyView> else { return }
                host.rootView = self.content(self.rows[index], width: width, enabled: table.isEnabled)
            }
        }

        func tableViewColumnDidResize(_ notification: Notification) {
            guard !resizePending, let table = notification.object as? NSTableView else { return }
            // Invalidate wrapped heights outside AppKit's column layout callback.
            resizePending = true
            DispatchQueue.main.async { [weak self, weak table] in
                guard let self, let table else { return }
                self.resizePending = false
                self.refresh(table)
                table.noteHeightOfRows(withIndexesChanged: IndexSet(self.rows.indices))
            }
        }

        func apply(_ next: PlaylistTable, to table: NSTableView) {
            let player = next.player
            let state = Presentation(playlist: player.saved.selected, recordings: player.recordings,
                                     revision: player.tagRevision, selectedAlbum: player.selectedAlbumID,
                                     playing: player.playingRecording?.id, paused: player.transport.state == "paused",
                                     canReadCovers: player.canReadPlaylistCovers, canRefreshArtists: player.canRefreshArtists,
                                     enabled: table.isEnabled, pinned: next.pin.pinned)
            let redraw = presentation != state || snapshot.disclosure != next.disclosure
            guard redraw || snapshot.selected != next.selected else { return }
            syncing = true
            defer { syncing = false }
            let updated = redraw ? next.rows : rows
            let switched = presentation != nil && presentation?.playlist != state.playlist
            let changed = switched || !rows.elementsEqual(updated, by: { $0.key == $1.key })
            let old = rows
            let previous = snapshot.albums
            let top = changed ? table.rows(in: table.visibleRect).location : NSNotFound
            let offset = old.indices.contains(top) ? table.visibleRect.minY - table.rect(ofRow: top).minY : 0
            snapshot = next
            presentation = state
            rows = updated
            if changed {
                updateRows(from: old, switched: switched, in: table)
            }
            if redraw { refresh(table) }
            let selection = IndexSet(rows.indices.filter { rows[$0].trackID.map(next.selected.contains) == true })
            if table.selectedRowIndexes != selection {
                table.selectRowIndexes(selection, byExtendingSelection: false)
            }
            guard changed, !rows.isEmpty else { return }
            if switched {
                table.scrollRowToVisible(0)
            } else if old.indices.contains(top) {
                let anchor = old[top]
                let album = previous[anchor.album].id
                if let index = rows.firstIndex(where: { $0.key == anchor.key }) {
                    let rect = table.rect(ofRow: index)
                    table.scroll(NSPoint(x: 0, y: rect.minY + min(offset, max(0, rect.height - 1))))
                } else if let index = rows.firstIndex(where: { $0.key == .album(album) }) {
                    table.scroll(NSPoint(x: 0, y: table.rect(ofRow: index).minY))
                }
            }
        }

        private func updateRows(from old: [Row], switched: Bool, in table: NSTableView) {
            let before = Set(old.map(\.key))
            let after = Set(rows.map(\.key))
            // Reordering can move whole sections. Disclosure only inserts/removes
            // rows and preserves the order of every retained occurrence.
            guard !switched, old.lazy.map(\.key).filter(after.contains)
                .elementsEqual(rows.lazy.map(\.key).filter(before.contains)) else {
                table.reloadData()
                return
            }
            let removed = IndexSet(old.indices.filter { !after.contains(old[$0].key) })
            let inserted = IndexSet(rows.indices.filter { !before.contains(rows[$0].key) })
            table.beginUpdates()
            if !removed.isEmpty { table.removeRows(at: removed, withAnimation: []) }
            if !inserted.isEmpty { table.insertRows(at: inserted, withAnimation: []) }
            table.endUpdates()
        }

        func isTrack(_ row: Int) -> Bool {
            rows.indices.contains(row) && rows[row].track != nil
        }

        func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool { isTrack(row) }

        private func selection(in table: NSTableView) -> Set<UUID> {
            Set(table.selectedRowIndexes.compactMap { rows.indices.contains($0) ? rows[$0].trackID : nil })
        }

        func tableViewSelectionDidChange(_ notification: Notification) {
            guard !syncing, let table = notification.object as? NSTableView else { return }
            snapshot.player.selectTracks(selection(in: table))
        }

        func removeSelection(in table: NSTableView) {
            let ids = selection(in: table)
            guard !ids.isEmpty, ids == snapshot.player.selectedTracks else { return }
            snapshot.player.removeSelection()
        }

        @objc func play(_ table: NSTableView) {
            guard table.isEnabled, rows.indices.contains(table.clickedRow) else { return }
            let row = rows[table.clickedRow]
            if let id = row.trackID { snapshot.player.playAlbum(snapshot.albums[row.album], startingAt: id) }
        }

        func menu(for index: Int, in table: NSTableView) -> NSMenu? {
            guard rows.indices.contains(index), let id = rows[index].trackID else { return nil }
            let ids = table.isRowSelected(index) ? selection(in: table) : [id]
            let player = snapshot.player
            let tracks = player.recordings.filter { ids.contains($0.id) }
            guard let first = tracks.first else { return nil }
            let menu = NSMenu()
            menu.autoenablesItems = false
            func add(_ title: String, to parent: NSMenu, enabled: Bool = true, _ run: @escaping () -> Void) {
                let item = parent.addItem(withTitle: title, action: #selector(invoke(_:)), keyEquivalent: "")
                item.target = self
                item.isEnabled = enabled
                item.representedObject = run
            }
            if tracks.count == 1 {
                add("Play track", to: menu, enabled: player.hasOutput) { player.play(first.id) }
            }
            add("Play next", to: menu) { player.addToQueue(tracks, next: true) }
            add("Add to queue", to: menu) { player.addToQueue(tracks, next: false) }
            let destinations = NSMenu()
            for list in player.saved.lists {
                add(list.name, to: destinations) { player.copyTracks(tracks, to: list.id) }
            }
            menu.addItem(withTitle: "Copy to playlist", action: nil, keyEquivalent: "").submenu = destinations
            if tracks.count == 1 {
                add("Reveal in Finder", to: menu) { player.revealInFinder(first) }
            }
            menu.addItem(.separator())
            let title = tracks.count == 1 ? "Remove track from playlist" : "Remove \(tracks.count) tracks from playlist"
            add(title, to: menu) { player.removeTracks(ids) }
            return menu
        }

        @objc private func invoke(_ item: NSMenuItem) {
            (item.representedObject as? () -> Void)?()
        }
    }
}
