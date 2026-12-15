import SwiftUI
import MediaPlayer

struct PlayerCommands: Commands {
    @ObservedObject var player: Player

    var body: some Commands {
        CommandGroup(replacing: .newItem) {
            Button("Add Files…") { player.chooseMusic(folder: false) }.keyboardShortcut("o")
                .disabled(!player.ready || player.busy)
            Button("Add Folder…") { player.chooseMusic(folder: true) }.keyboardShortcut("o", modifiers: [.command, .shift])
                .disabled(!player.ready || player.busy)
        }
        CommandMenu("Playback") {
            Button(player.playLabel) { player.togglePlayback() }
                .keyboardShortcut(.space, modifiers: []).disabled(!player.canPlay)
            Button("Stop") { player.command(["STOP"]) }.keyboardShortcut(".").disabled(!player.canStop)
            Divider()
            Button("Previous Track") { player.skip(-1) }
                .keyboardShortcut(.leftArrow).disabled(player.busy || !player.canSkip(-1))
            Button("Next Track") { player.skip(1) }
                .keyboardShortcut(.rightArrow).disabled(player.busy || !player.canSkip(1))
            Button("Back 5 Seconds") { player.command(["SEEK", "-5"]) }
                .keyboardShortcut(.leftArrow, modifiers: [.command, .option])
                .disabled(player.busy || !player.transport.active)
            Button("Forward 5 Seconds") { player.command(["SEEK", "5"]) }
                .keyboardShortcut(.rightArrow, modifiers: [.command, .option])
                .disabled(player.busy || !player.transport.active)
            Divider()
            Button(player.inspectorOpen ? "Hide Signal Path" : "Show Signal Path") { player.inspectorOpen.toggle() }
                .keyboardShortcut("i")
        }
    }
}

@MainActor
final class PlaybackActivity {
    private var token: NSObjectProtocol?
    var active: Bool { token != nil }

    func update(playing: Bool) {
        if playing && token == nil {
            token = ProcessInfo.processInfo.beginActivity(options: [.idleSystemSleepDisabled],
                                                        reason: "Playing a recording")
        } else if !playing, let token {
            ProcessInfo.processInfo.endActivity(token)
            self.token = nil
        }
    }
}

enum MediaAction {
    case play, pause, toggle, previous, next, stop, seek(Double)

    // A delayed command must never start an idle player or affect another track.
    @MainActor func dispatch(to player: Player, occurrence: UUID) {
        guard player.ready, !player.busy, player.playingRecording?.id == occurrence else { return }
        switch self {
        case .play where player.transport.state == "paused", .pause where player.transport.state == "playing", .toggle:
            player.togglePlayback()
        case .previous: player.skip(-1)
        case .next: player.skip(1)
        case .stop: player.command(["STOP"])
        case .seek(let seconds): player.seek(to: seconds, track: occurrence)
        default: break
        }
    }
}

@MainActor
final class SystemPlayback: NSObject {
    private let player: Player
    private let activity = PlaybackActivity()
    private var targets: [(MPRemoteCommand, Any)] = []
    private var occurrence: UUID?
    private var cover: (UUID, MPMediaItemArtwork)?
    private var published: (state: String, elapsed: Double, time: TimeInterval)?
    private var sleeping = false
    private var playlistKeys: Any?
    private struct CommandState: Equatable {
        let playing, next, previous, seek: Bool
    }
    private var enabledCommands: CommandState?

    init(player: Player) { self.player = player }

    func connect() {
        // NSTableView can consume Space before the Playback menu sees it.
        // Leave text editors, sheets, modified keys and other apps alone.
        playlistKeys = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self, event.charactersIgnoringModifiers == " ",
                  event.modifierFlags.intersection([.command, .option, .control, .shift]).isEmpty,
                  let window = event.window, window.sheetParent == nil, window.attachedSheet == nil,
                  window.firstResponder is NSTableView else { return event }
            if !event.isARepeat { self.player.togglePlayback() }
            return nil
        }
        player.onTransportChange = { [weak self] in self?.update() }
        player.onArtwork = { [weak self] id, image in
            guard let self else { return }
            self.cover = image.map {
                let image = NSImage(cgImage: $0, size: .zero)
                return (id, MPMediaItemArtwork(boundsSize: image.size) { _ in image })
            }
            if id == self.occurrence { self.update(force: true) }
        }
        let center = NSWorkspace.shared.notificationCenter
        center.addObserver(self, selector: #selector(willSleep), name: NSWorkspace.willSleepNotification, object: nil)
        center.addObserver(self, selector: #selector(didWake), name: NSWorkspace.didWakeNotification, object: nil)
    }

    func disconnect() {
        if let playlistKeys { NSEvent.removeMonitor(playlistKeys) }
        playlistKeys = nil
        NSWorkspace.shared.notificationCenter.removeObserver(self)
        player.onTransportChange = nil
        player.onArtwork = nil
        clear()
    }

    @objc private func willSleep() {
        sleeping = true
        clear()
        player.stopForSleep()
    }

    @objc private func didWake() { sleeping = false }

    private func removeTargets() {
        for (command, target) in targets {
            command.removeTarget(target)
            command.isEnabled = false
        }
        targets.removeAll()
        enabledCommands = nil
    }

    private func clear() {
        activity.update(playing: false)
        guard occurrence != nil else { return }
        removeTargets()
        occurrence = nil
        published = nil
        let center = MPNowPlayingInfoCenter.default()
        center.playbackState = .stopped
        center.nowPlayingInfo = nil
    }

    private func listen(_ command: MPRemoteCommand, _ action: MediaAction, for id: UUID) {
        let token = command.addTarget { [weak self] event in
            let request = (event as? MPChangePlaybackPositionCommandEvent).map { MediaAction.seek($0.positionTime) } ?? action
            Task { @MainActor in
                guard let self, self.occurrence == id else { return }
                request.dispatch(to: self.player, occurrence: id)
            }
            return .success
        }
        targets.append((command, token))
    }

    private func update(force: Bool = false) {
        guard !sleeping, !player.starting, let track = player.playingRecording else { clear(); return }
        let stream = player.transport
        let playing = stream.state == "playing"
        activity.update(playing: playing)
        let enabled = CommandState(playing: playing, next: player.canSkip(1), previous: player.canSkip(-1),
                                   seek: stream.duration > 0)
        if enabled != enabledCommands || occurrence != track.id {
            configureCommands(track.id, enabled: enabled)
        }
        let now = ProcessInfo.processInfo.systemUptime
        // Let macOS advance its clock. Correct it on a seek, state change or drift.
        if !force, !player.seeking, let published, published.state == stream.state {
            let expected = published.elapsed + (playing ? now - published.time : 0)
            if abs(expected - stream.elapsed) < 0.75 { return }
        }
        let center = MPNowPlayingInfoCenter.default()
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: track.title, MPMediaItemPropertyArtist: track.artist,
            MPMediaItemPropertyAlbumTitle: track.album, MPMediaItemPropertyPlaybackDuration: stream.duration,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: stream.elapsed,
            MPNowPlayingInfoPropertyPlaybackRate: playing ? 1.0 : 0.0
        ]
        if let cover, cover.0 == track.id { info[MPMediaItemPropertyArtwork] = cover.1 }
        center.nowPlayingInfo = info
        center.playbackState = playing ? .playing : .paused
        published = (stream.state, stream.elapsed, now)
    }

    private func configureCommands(_ id: UUID, enabled: CommandState) {
        let remote = MPRemoteCommandCenter.shared()
        if occurrence != id {
            removeTargets()
            occurrence = id
            published = nil
            listen(remote.playCommand, .play, for: id)
            listen(remote.pauseCommand, .pause, for: id)
            listen(remote.togglePlayPauseCommand, .toggle, for: id)
            listen(remote.stopCommand, .stop, for: id)
            listen(remote.previousTrackCommand, .previous, for: id)
            listen(remote.nextTrackCommand, .next, for: id)
            listen(remote.changePlaybackPositionCommand, .seek(.nan), for: id)
            remote.togglePlayPauseCommand.isEnabled = true
            remote.stopCommand.isEnabled = true
        }
        remote.playCommand.isEnabled = !enabled.playing
        remote.pauseCommand.isEnabled = enabled.playing
        remote.nextTrackCommand.isEnabled = enabled.next
        remote.previousTrackCommand.isEnabled = enabled.previous
        remote.changePlaybackPositionCommand.isEnabled = enabled.seek
        enabledCommands = enabled
    }

    func dockMenu() -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        func add(_ title: String, _ action: Selector, _ enabled: Bool) {
            let item = menu.addItem(withTitle: title, action: action, keyEquivalent: "")
            item.target = self
            item.isEnabled = enabled
        }
        add(player.playLabel, #selector(toggle), player.canPlay)
        add("Stop", #selector(stopPlayback), player.canStop)
        add("Previous Track", #selector(previous), !player.busy && player.canSkip(-1))
        add("Next Track", #selector(next), !player.busy && player.canSkip(1))
        return menu
    }

    @objc private func toggle() { player.togglePlayback() }
    @objc private func stopPlayback() { player.command(["STOP"]) }
    @objc private func previous() { player.skip(-1) }
    @objc private func next() { player.skip(1) }
}
