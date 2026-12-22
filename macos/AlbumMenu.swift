import AppKit
import SwiftUI

/// Keep one AppKit menu for the entire time the pointer is tracking it.
/// SwiftUI can refresh the enclosing row on every playback tick.
struct AlbumMenu: NSViewRepresentable {
    let player: Player
    let albumID: UUID

    func makeNSView(context: Context) -> AlbumMenuButton {
        AlbumMenuButton(frame: .zero, pullsDown: true)
    }

    func updateNSView(_ button: AlbumMenuButton, context: Context) {
        button.player = player
        button.albumID = albumID
        button.isEnabled = context.environment.isEnabled
    }
}

final class AlbumMenuButton: NSPopUpButton {
    weak var player: Player?
    var albumID: UUID?

    override init(frame: NSRect, pullsDown: Bool) {
        super.init(frame: frame, pullsDown: pullsDown)
        isBordered = false
        contentTintColor = NSColor(Finish.rust)
        setAccessibilityLabel("Album actions")
        addItem(withTitle: "")
        item(at: 0)?.image = NSImage(systemSymbolName: "ellipsis.circle", accessibilityDescription: nil)
        imagePosition = .imageOnly
        autoenablesItems = false
        NotificationCenter.default.addObserver(self, selector: #selector(prepareMenu),
                                               name: NSPopUpButton.willPopUpNotification, object: self)
    }

    required init?(coder: NSCoder) { nil }

    @objc private func prepareMenu() {
        guard let menu else { return }
        // Item zero supplies the pull-down button's icon.
        while menu.numberOfItems > 1 { menu.removeItem(at: 1) }
        guard let player, let albumID else { return }
        let albums = player.albums
        guard let index = albums.firstIndex(where: { $0.id == albumID }) else { return }
        let album = albums[index]
        let source = player.saved.selected
        func add(_ title: String, to parent: NSMenu, enabled: Bool = true, _ run: @escaping () -> Void) {
            let item = parent.addItem(withTitle: title, action: #selector(invoke(_:)), keyEquivalent: "")
            item.target = self
            item.isEnabled = enabled
            item.representedObject = run
        }
        add("Play album", to: menu, enabled: player.hasOutput) { player.playAlbum(album) }
        add("Play album next", to: menu) { player.addToQueue(album.tracks, next: true) }
        add("Add album to queue", to: menu) { player.addToQueue(album.tracks, next: false) }
        let move = menu.addItem(withTitle: "Move Album to Playlist", action: nil, keyEquivalent: "")
        let destinations = NSMenu()
        destinations.autoenablesItems = false
        for list in player.saved.lists where list.id != source {
            let id = list.id
            add(list.name, to: destinations) { player.moveAlbum(album.id, from: source, to: id) }
        }
        move.isEnabled = destinations.numberOfItems > 0
        if move.isEnabled { move.submenu = destinations }
        menu.addItem(.separator())
        add("Sort by Disc and Track", to: menu, enabled: album.tracks.count > 1) { player.sortAlbum(album.id) }
        add("Move album up", to: menu, enabled: index > 0) { player.moveAlbum(album.id, by: -1) }
        add("Move album down", to: menu, enabled: index + 1 < albums.count) { player.moveAlbum(album.id, by: 1) }
        add("Remove album from playlist", to: menu) { player.removeTracks(album.ids) }
    }

    @objc private func invoke(_ item: NSMenuItem) {
        (item.representedObject as? () -> Void)?()
    }
}
