import SwiftUI
import AppKit
import UniformTypeIdentifiers

@MainActor
final class Delegate: NSObject, NSApplicationDelegate {
    let player = Player()
    private var quitting = false
    private lazy var systemPlayback = SystemPlayback(player: player)

    func application(_ application: NSApplication, open urls: [URL]) {
        player.openFiles(urls)
    }

    func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        systemPlayback.dockMenu()
    }
    private lazy var aboutPanel: NSPanel = {
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 360, height: 432),
                            styleMask: [.titled, .closable], backing: .buffered, defer: false)
        panel.title = "About Rust in Peace"
        panel.isReleasedWhenClosed = false
        panel.contentView = NSHostingView(rootView: AboutView())
        panel.center()
        return panel
    }()

    func showAbout() {
        aboutPanel.makeKeyAndOrderFront(nil)
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        signal(SIGPIPE, SIG_IGN)
        systemPlayback.connect()
        NSApp.appearance = NSAppearance(named: .darkAqua)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if !quitting {
            quitting = true
            systemPlayback.disconnect()
            Task {
                if let failure = await player.shutdown() {
                    let alert = NSAlert()
                    alert.messageText = "Could not release the audio output"
                    alert.informativeText = failure
                    alert.runModal()
                }
                sender.reply(toApplicationShouldTerminate: true)
            }
        }
        return .terminateLater
    }
}

#if !PLAYLIST_TABLE_CHECKS
@main
#endif
struct DSDPlayerApp: App {
    @NSApplicationDelegateAdaptor(Delegate.self) private var delegate
    var body: some Scene {
        Window("Rust in Peace", id: "player") {
            PlayerWindow(player: delegate.player)
        }
        .defaultSize(width: 1080, height: 700)
        .commands {
            PlayerCommands(player: delegate.player)
            CommandGroup(replacing: .appInfo) {
                Button("About Rust in Peace") { delegate.showAbout() }
            }
            CommandGroup(after: .help) {
                Button("Copy Playback Diagnostics") {
                    Task { await delegate.player.copyDiagnostics() }
                }
                Button("Show Diagnostic Logs in Finder") {
                    NSWorkspace.shared.open(Backend.logDirectory)
                }
            }
        }
    }
}

private struct AboutView: View {
    private let silver = Color(red: 225/255, green: 227/255, blue: 229/255)
    private var version: String {
        let info = Bundle.main.infoDictionary
        guard let version = info?["CFBundleShortVersionString"] as? String else { return "" }
        guard let build = info?["CFBundleVersion"] as? String else { return "Version \(version)" }
        return "Version \(version) (Build \(build))"
    }

    private let artwork = Bundle.main.url(forResource: "The-Analogue-Within", withExtension: "png")
        .flatMap { NSImage(contentsOf: $0) }

    var body: some View {
        ZStack {
            Color(red: 16/255, green: 18/255, blue: 20/255)
            Image(nsImage: artwork ?? NSApp.applicationIconImage)
                .resizable().interpolation(.high).frame(width: 250, height: 250)
                .position(x: 180, y: 134.5)
                .accessibilityLabel("The Analogue Within")
            Text("Rust in Peace").font(.system(size: 33.5)).tracking(0.125)
                .position(x: 180, y: 273)
            Text("Bit-perfect. World imperfect.").font(.system(size: 14)).tracking(0.375)
                .foregroundStyle(silver.opacity(0.76)).position(x: 180, y: 312.5)
            Rectangle().fill(Color(red: 173/255, green: 114/255, blue: 80/255))
                .frame(width: 36, height: 1.5).position(x: 180, y: 338)
            Text("Native DSD Player for macOS").font(.system(size: 11.5))
                .foregroundStyle(silver.opacity(0.56)).position(x: 180, y: 363.5)
            Text(version).font(.system(size: 11.5)).monospacedDigit()
                .foregroundStyle(silver.opacity(0.72)).position(x: 180, y: 386)
        }
        .foregroundStyle(silver)
        .frame(width: 360, height: 432)
    }
}

private struct DSDModeControl: View {
    @Binding var mode: DSDMode
    let canChange: Bool
    @StateObject private var help = HelpPresentation()

    private final class HelpPresentation: ObservableObject {
        @Published var isPresented = false
    }

    var body: some View {
        HStack(spacing: 6) {
            VStack(alignment: .leading, spacing: 1) {
                Text("DSD mode")
                    .font(.system(size: 12, weight: .medium))
                    .accessibilityHidden(true)
                Button { help.isPresented.toggle() } label: {
                    HStack(spacing: 4) {
                        Text("Experimental")
                        Image(systemName: "exclamationmark.circle").font(.system(size: 12))
                    }
                    .font(.caption).foregroundStyle(Finish.secondary)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("About experimental Native DSD playback")
                .help("Learn how Native DSD works and why it’s experimental")
                .popover(isPresented: $help.isPresented, arrowEdge: .bottom) {
                    NativeDSDHelp()
                }
            }
            Picker("DSD mode", selection: $mode) {
                ForEach(DSDMode.allCases, id: \.self) { option in
                    Text(option.label).tag(option)
                }
            }
            .labelsHidden().pickerStyle(.menu)
            .accessibilityIdentifier("dsd-mode")
            .help(canChange ? "Automatic prefers DoP. Native only requires direct USB support at the recording’s rate." : "Stop playback to change DSD mode.")
            .disabled(!canChange)
        }
        .fixedSize()
    }
}

private struct NativeDSDHelp: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("DSD mode").font(.headline)
            Text("**Automatic** uses DoP first. If the required PCM carrier rate is unavailable through Core Audio, the player tries native USB.")
            Text("**DoP only** requires a DAC that recognizes DoP markers. The PCM rate alone cannot confirm support.")
            Text("**Native only** uses direct USB even when DoP is available. The DAC must accept 32-bit, MSB-first native DSD.")
            Text("Only Automatic can switch methods. If your chosen mode cannot play a recording, playback stops with an error.")
            Finish.rule
            Text("macOS Core Audio does not send raw DSD. For native playback, dsd-rust temporarily takes control of the DAC’s USB interfaces. Both methods preserve the original DSD bits.")
            Text("Native USB is experimental. It may cause interruptions or harsh output. Future macOS updates may prevent direct USB access.")
            Text("Stop playback to change modes.").foregroundStyle(Finish.secondary)
        }
        .font(Finish.value).foregroundStyle(Finish.silver)
        .frame(width: 360).fixedSize(horizontal: false, vertical: true)
        .padding(Finish.inset)
    }
}

private final class PlaylistEditor: ObservableObject {
    @Published var naming = false
    @Published var creating = false
    @Published var playlistName = ""
    @Published var confirmingDelete = false
    @Published var dropTarget = false
    @Published var showingQueue = false
    @Published var reorderingPlaylists = false
    @Published var disclosure = AlbumDisclosure()
}

struct PlayerWindow: View {
    @ObservedObject var player: Player
    private var active: Bool { player.transport.active }
    @StateObject private var editor = PlaylistEditor()
    @StateObject private var pin = PlayingAlbumPin()
    private func dismissButton(_ label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: "xmark")
                .font(.caption.weight(.semibold))
                .frame(width: 24, height: 24)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .help(label)
    }

    private var recording: Recording? {
        player.playingRecording ?? player.selectedIndex.map { player.recordings[$0] }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Button { player.chooseMusic(folder: false) } label: { Label("Add files…", systemImage: "music.note") }
                Button { player.chooseMusic(folder: true) } label: { Label("Add folder…", systemImage: "folder") }
                    .help("Add supported recordings from the selected folders and all subfolders")
                Spacer()
                Picker(player.outputPending ? "Next output" : "Output", selection: Binding(get: { player.selectedDevice }, set: player.selectDevice)) {
                    Text("Choose a device").tag("")
                    if !player.selectedDevice.isEmpty && !player.hasOutput {
                        Text("Saved output unavailable").tag(player.selectedDevice)
                    }
                    ForEach(player.devices) { Text($0.displayName).tag($0.id) }
                }
                .frame(maxWidth: 345)
                .disabled(active)
                DSDModeControl(
                    mode: Binding(get: { player.dsdMode }, set: player.setDSDMode),
                    canChange: player.canChangeDSDMode
                )
                Button { player.refreshDevices() } label: { Image(systemName: "arrow.clockwise") }
                    .accessibilityLabel("Refresh outputs").help("Refresh outputs").disabled(active)
            }.padding(.horizontal, Finish.inset).padding(.vertical, 12).background(Finish.panel).disabled(player.busy)
            Divider()
            HStack(spacing: 0) {
                playlistPane.background(Finish.panel)
                Rectangle().fill(Finish.separator).frame(width: 1)
                detailsPane
            }.disabled(player.busy)
            if !player.error.isEmpty {
                Divider()
                HStack {
                    Image(systemName: "exclamationmark.circle")
                    Text(player.error).lineLimit(3).help(player.error).textSelection(.enabled)
                    Spacer(minLength: 8)
                    dismissButton("Dismiss error") { player.error = "" }
                }
                .foregroundStyle(Color(red: 1, green: 0.58, blue: 0.54)).padding(.horizontal, 12).padding(.vertical, 8)
            }
            Divider()
            VStack(spacing: Finish.gap) {
                SignalPanel(player: player)
                playbackScrubber
                HStack {
                    Group {
                        if let bookmark = player.bookmark, !active {
                            Button("Resume at " + playbackTime(bookmark.elapsed)) { player.resumeSaved() }
                                .disabled(!player.canResume)
                        }
                        Spacer()
                        Menu {
                            ForEach(RepeatMode.allCases, id: \.self) { mode in
                                Button {
                                    player.setRepeat(mode)
                                } label: {
                                    if mode == player.repeatMode { Label(mode.label, systemImage: "checkmark") }
                                    else { Text(mode.label) }
                                }
                            }
                        } label: { Label("Repeat: " + player.repeatMode.label, systemImage: "repeat") }
                        .fixedSize()
                        Button { editor.showingQueue = true } label: { Label("Queue (\(player.queued.count))", systemImage: "list.bullet") }
                        control("Back 5 seconds", "gobackward.5", disabled: !active) { player.command(["SEEK", "-5"]) }
                        control("Forward 5 seconds", "goforward.5", disabled: !active) { player.command(["SEEK", "5"]) }
                        control("Previous track", "backward.end.fill", disabled: !player.canSkip(-1)) { player.skip(-1) }
                        control(player.playLabel, player.playLabel == "Pause" ? "pause.fill" : "play.fill",
                                disabled: !player.canPlay, action: player.togglePlayback)
                    }.disabled(player.busy)
                    control("Stop", "stop.fill", disabled: !player.canStop) { player.command(["STOP"]) }
                        .keyboardShortcut(player.starting ? .cancelAction : nil)
                    control("Next track", "forward.end.fill", disabled: player.busy || !player.canSkip(1)) { player.skip(1) }
                }
            }.padding(.horizontal, Finish.inset).padding(.vertical, 12).background(Finish.panel)
        }
        .frame(minWidth: 760, minHeight: 500)
        .foregroundStyle(Finish.silver)
        .background(Finish.graphite)
        .background(WindowFrame())
        .tint(Finish.rust)
        .preferredColorScheme(.dark)
        .disabled(!player.ready)
        .onDrop(of: [UTType.fileURL.identifier], isTargeted: $editor.dropTarget, perform: player.acceptDrop)
        .overlay {
            if editor.dropTarget { Rectangle().strokeBorder(Color.accentColor, lineWidth: 3).allowsHitTesting(false) }
        }
        .sheet(isPresented: $editor.naming) {
            VStack(alignment: .leading, spacing: 14) {
                Text(editor.creating ? "New playlist" : "Rename playlist").font(.headline)
                TextField("Playlist name", text: $editor.playlistName)
                HStack {
                    Spacer()
                    Button("Cancel") { editor.naming = false }.keyboardShortcut(.cancelAction)
                    Button("Save") { player.namePlaylist(editor.playlistName, create: editor.creating); editor.naming = false }
                        .keyboardShortcut(.defaultAction)
                        .disabled(editor.playlistName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }.padding(20).frame(width: 320)
        }
        .sheet(isPresented: $editor.reorderingPlaylists) {
            PlaylistOrderView(player: player)
        }
        .sheet(isPresented: $editor.showingQueue) {
            QueueView(player: player) { editor.showingQueue = false }
        }
        .alert("Delete “" + player.saved.current.name + "”?", isPresented: $editor.confirmingDelete) {
            Button("Cancel", role: .cancel) {}
            Button("Delete playlist", role: .destructive) { player.deletePlaylist() }
        } message: { Text("Only the playlist is removed. Your audio files stay on disk.") }
        .task { await player.watchOutputs() }
        .task {
            await player.start()
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 250_000_000)
                await player.poll()
            }
        }
    }

    private var playbackScrubber: some View {
        let trackID = player.playingRecording?.id
        return PlaybackScrubber(elapsed: player.transport.elapsed, duration: player.transport.duration,
                                enabled: trackID != nil && player.ready && !player.busy) { seconds in
            if let trackID { player.seek(to: seconds, track: trackID) }
        }.id(trackID)
    }

    private var playlistPane: some View {
        let albums = player.albums
        let playingAlbum = AlbumGroup.playingAlbumID(for: player.playingRecording, in: albums)
        let heading = editor.disclosure.heading(for: playingAlbum, in: albums)
        let visible = editor.disclosure.visibleTracks(player.selectedTracks, in: albums)
        let canEditTracks = !visible.isEmpty && visible == player.selectedTracks
        let canMove = player.selectedAlbumID != nil || canEditTracks
        let expand = editor.disclosure.allCollapsed(albums)
        let action = expand ? "Expand all albums" : "Collapse all albums"
        return VStack(alignment: .leading, spacing: 6) {
            HStack {
                Picker("Playlist", selection: Binding(get: { player.saved.selected }, set: player.selectPlaylist)) {
                    ForEach(player.saved.lists) { Text($0.name).tag($0.id) }
                }
                .labelsHidden().accessibilityLabel("Playlist")
                Menu {
                    Button("New playlist…") { editName(create: true) }
                    Button("Rename playlist…") { editName(create: false) }
                    Button("Reorder Playlists…") { editor.reorderingPlaylists = true }
                        .disabled(player.saved.lists.count < 2)
                    Button("Refresh playlist metadata") { player.refreshPlaylistMetadata() }
                        .disabled(player.recordings.isEmpty)
                    Button("Delete playlist…", role: .destructive) { editor.confirmingDelete = true }
                } label: { Image(systemName: "ellipsis.circle") }
                .menuStyle(.borderlessButton).fixedSize().accessibilityLabel("Manage playlists")
                Spacer(minLength: 4)
                Button {
                    editor.disclosure.setCollapsed(!expand, for: albums)
                    if !expand { player.selectTracks([]) }
                } label: {
                    Image(systemName: expand ? "arrow.up.and.line.horizontal.and.arrow.down"
                                             : "arrow.down.and.line.horizontal.and.arrow.up")
                        .frame(width: 24, height: 24)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.borderless)
                .accessibilityLabel(action).help(action)
                .disabled(albums.isEmpty)
            }.padding([.horizontal, .top])
            HStack {
                CaptionLabel("Playlist")
                Spacer()
                if player.importing {
                    ProgressView().controlSize(.small)
                    Text("Importing recordings…").foregroundStyle(Finish.secondary).font(.caption)
                } else {
                    Text("\(albums.count) albums · \(player.recordings.count) tracks")
                        .foregroundStyle(Finish.secondary).font(.caption).monospacedDigit()
                }
            }.padding(.horizontal, Finish.inset).padding(.top, 5)
            if player.recordings.isEmpty {
                Text("Drop files or folders here to add tracks.").foregroundStyle(.secondary).padding(.horizontal)
            }
            PlaylistTable(player: player, albums: albums, disclosure: editor.disclosure,
                          selected: visible, pin: pin) { album, track in
                if let track {
                    let playing = player.playingRecording?.id == track.id
                    return AnyView(TrackRow(track: track, playing: playing, backend: player.backend)
                        .task(id: player.canRefreshArtists) { await player.refreshVisibleArtist(track) }
                        .playlistRow(background: playing ? Finish.selection : .clear))
                }
                let playing = album.id == playingAlbum
                let selected = player.selectedAlbumID == album.id
                return AnyView(albumHeading(album, playing: playing)
                    .accessibilityHidden(playing && pin.pinned == album.id)
                    .playlistRow(background: selected ? Color(nsColor: .selectedContentBackgroundColor)
                                 : (playing ? Finish.selection : .clear)))
            }
            .onAppear { pin.follow(heading) }
            .onChange(of: heading) { pin.follow($0) }
            .overlay(alignment: .top) {
                if let id = playingAlbum, pin.pinned == id, let album = albums.first(where: { $0.id == id }) {
                    albumHeading(album, playing: true, pinned: true)
                        .padding(.horizontal, Finish.inset)
                        .padding(.vertical, 4)
                        .background(player.selectedAlbumID == id
                                    ? Color(nsColor: .selectedContentBackgroundColor) : Finish.selection)
                        .background(Finish.panel)
                        .overlay(alignment: .bottom) { Finish.rule }
                }
            }
            HStack {
                control("Move up", "arrow.up", disabled: !canMove || !player.canMoveSelection(-1, in: albums)) { player.moveSelection(-1) }
                control("Move down", "arrow.down", disabled: !canMove || !player.canMoveSelection(1, in: albums)) { player.moveSelection(1) }
                control("Remove from playlist", "minus", disabled: !canEditTracks) { player.removeSelection() }
                if visible.count > 1 {
                    Text("\(visible.count) selected").font(.caption).foregroundStyle(.secondary)
                }
            }.padding([.horizontal, .bottom], 8)
        }.frame(minWidth: 280, idealWidth: 335, maxWidth: 370)
    }

    private func albumHeading(_ album: AlbumGroup, playing: Bool, pinned: Bool = false) -> some View {
        let collapsed = editor.disclosure.isCollapsed(album)
        let selected = player.selectedAlbumID == album.id
        let paused = player.transport.state == "paused"
        return HStack(spacing: 6) {
            Button {
                editor.disclosure.setCollapsed(!collapsed, for: [album])
                if !collapsed { player.selectTracks(player.selectedTracks.subtracting(album.ids)) }
            } label: {
                Image(systemName: collapsed ? "chevron.right" : "chevron.down")
                    .font(.caption.weight(.semibold))
                    .frame(width: 20, height: 24)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.borderless)
            .accessibilityLabel((collapsed ? "Expand " : "Collapse ") + album.title)
            .help(collapsed ? "Expand album" : "Collapse album")
            HStack(spacing: 7) {
                PlaylistThumbnail(album: album, player: player, revision: player.tagRevision,
                                  canRead: player.canReadPlaylistCovers)
                    .id(album.tracks.map(\.id)).id(player.tagRevision)
                Text(album.title).font(.system(size: 14, weight: .semibold)).fixedSize(horizontal: false, vertical: true)
                if playing {
                    Image(systemName: paused ? "pause.fill" : "speaker.wave.2.fill")
                        .foregroundStyle(Finish.rust)
                        .accessibilityLabel(paused ? "Paused" : "Now playing")
                }
            }
                .frame(maxWidth: .infinity, minHeight: 24, alignment: .leading)
                .contentShape(Rectangle())
                .overlay {
                    AlbumDragTitle(player: player, album: album, disclosure: editor.disclosure,
                                   pin: pin, pinned: pinned)
                        .accessibilityHidden(true)
                }
                .help("Click to select, drag to reorder, or double-click to play this album.")
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(selected ? [.isHeader, .isSelected] : .isHeader)
                .accessibilityAction(named: "Select album") { player.selectAlbum(album.id) }
                .accessibilityAction(named: "Play album") { player.playAlbum(album) }
            AlbumMenu(player: player, albumID: album.id)
                .frame(width: 34, height: 24)
        }
        .padding(.vertical, 3)
        .modifier(RowHover())
    }

    private var detailsPane: some View {
        GeometryReader { area in
            let cover = min(245, max(112, area.size.width * 0.32))
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    if let recording {
                        HStack(alignment: .top, spacing: 20) {
                            ArtworkView(recording: recording, backend: player.backend) { id, image in
                                player.onArtwork?(id, image)
                            }
                                .id("\(recording.id)-\(player.tagRevision)").frame(width: cover, height: cover)
                            VStack(alignment: .leading, spacing: 9) {
                                CaptionLabel(active ? "Now playing" : "Selected recording")
                                Text(recording.title).font(area.size.width < 550 ? .title2.weight(.semibold) : Finish.title)
                                    .fixedSize(horizontal: false, vertical: true)
                                if !recording.artist.isEmpty {
                                    Text(recording.artist).font(.system(size: 16, weight: .medium))
                                }
                                if !recording.album.isEmpty {
                                    Text(recording.album).foregroundStyle(Finish.secondary)
                                }
                            }.textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                        }
                        if active {
                            HStack {
                                Image(systemName: "waveform").foregroundStyle(Finish.rust)
                                Text(player.transport.format)
                                Spacer()
                                Text("Queue \(player.transport.index + 1) of \(player.queued.count)").monospacedDigit()
                            }.foregroundStyle(Finish.secondary)
                            let other = player.transport.warnings.other
                            if !other.isEmpty { Text(other).foregroundStyle(.orange) }
                            if let underrun = player.visibleUnderrun {
                                HStack(alignment: .firstTextBaseline) {
                                    Text(underrun)
                                    Spacer(minLength: 8)
                                    dismissButton("Dismiss buffer underrun warning") { player.dismissUnderrun() }
                                }
                                .foregroundStyle(.orange)
                            }
                        }
                        Finish.rule
                        RecordingDetails(player: player, track: recording).id(recording.id)
                    } else {
                        VStack(spacing: 12) {
                            Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 128, height: 128).accessibilityHidden(true)
                            Text("Open a recording").font(Finish.title)
                            Text("Drop files or folders here. Subfolders are included.").foregroundStyle(Finish.secondary)
                        }.frame(maxWidth: .infinity, minHeight: max(210, area.size.height - 60))
                    }
                }.padding(area.size.width < 550 ? 18 : 26).frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private func editName(create: Bool) {
        editor.creating = create
        editor.playlistName = create ? "" : player.saved.current.name
        editor.naming = true
    }

    private func control(_ label: String, _ symbol: String, disabled: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) { Image(systemName: symbol) }
            .buttonStyle(DeckButton(primary: symbol == "play.fill" || symbol == "pause.fill"))
            .disabled(disabled).help(label).accessibilityLabel(label)
    }

}

private final class ScrubPreview: ObservableObject {
    @Published var time: Double?
}

private struct PlaybackScrubber: View {
    let elapsed: Double
    let duration: Double
    let enabled: Bool
    let seek: (Double) -> Void
    @StateObject private var preview = ScrubPreview()

    var body: some View {
        HStack {
            Text(playbackTime(preview.time ?? elapsed))
                .frame(width: 52, alignment: .trailing)
            PlaybackSlider(elapsed: elapsed, duration: duration, enabled: enabled) { seconds in
                preview.time = seconds
            } seek: { seconds in
                preview.time = nil
                seek(seconds)
            }.frame(maxWidth: .infinity).frame(height: 22)
            Text(playbackTime(duration))
                .frame(width: 52, alignment: .leading)
        }.monospacedDigit().font(.caption).foregroundStyle(.secondary)
    }
}

private final class ScrubSlider: NSSlider {
    private(set) var scrubbing = false
    var onRelease: ((Double) -> Void)?

    override func mouseDown(with event: NSEvent) {
        guard isEnabled else { return }
        scrubbing = true
        super.mouseDown(with: event)
        scrubbing = false
        onRelease?(doubleValue)
    }
}

private struct PlaybackSlider: NSViewRepresentable {
    let elapsed: Double
    let duration: Double
    let enabled: Bool
    let preview: (Double) -> Void
    let seek: (Double) -> Void

    final class Coordinator: NSObject {
        var preview: (Double) -> Void
        var seek: (Double) -> Void

        init(preview: @escaping (Double) -> Void, seek: @escaping (Double) -> Void) {
            self.preview = preview
            self.seek = seek
        }

        @objc func sliderChanged(_ slider: ScrubSlider) {
            if slider.scrubbing {
                preview(slider.doubleValue)
            } else {
                seek(slider.doubleValue)
            }
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(preview: preview, seek: seek) }

    func makeNSView(context: Context) -> ScrubSlider {
        let slider = ScrubSlider(frame: .zero)
        slider.isContinuous = true
        slider.trackFillColor = NSColor(Finish.rust)
        slider.target = context.coordinator
        slider.action = #selector(Coordinator.sliderChanged(_:))
        slider.setAccessibilityLabel("Playback position")
        return slider
    }

    func updateNSView(_ slider: ScrubSlider, context: Context) {
        context.coordinator.preview = preview
        context.coordinator.seek = seek
        slider.onRelease = seek
        guard !slider.scrubbing else { return }
        let length = duration.isFinite ? max(0, duration) : 0
        slider.isEnabled = enabled && length > 0
        slider.maxValue = length > 0 ? length : 1
        slider.doubleValue = elapsed.isFinite ? min(max(0, elapsed), length) : 0
        slider.setAccessibilityValueDescription(playbackTime(slider.doubleValue))
    }
}

private final class TrackRowMedia: ObservableObject {
    @Published var info: MediaInfo?
}

private struct RowHover: ViewModifier {
    @StateObject private var hover = HoverState()
    func body(content: Content) -> some View {
        content.background(RoundedRectangle(cornerRadius: Finish.radius).fill(hover.active ? Finish.hover : .clear))
            .onHover { hover.active = $0 }
    }
}

private struct TrackRow: View {
    let track: Recording
    let playing: Bool
    let backend: Backend
    @StateObject private var loaded = TrackRowMedia()

    private var media: MediaInfo? {
        track.media?.durationSeconds == nil ? loaded.info ?? track.media : track.media
    }

    private var details: String {
        return ["Disc \(track.discIndex)", track.trackIndex.map { "Track \($0)" },
                media?.fileType ?? track.fallbackFileType, media?.sampleRateLabel]
            .compactMap { $0 }.joined(separator: " · ")
    }

    var body: some View {
        HStack(alignment: .top, spacing: 6) {
            if playing {
                Image(systemName: "speaker.wave.2.fill").foregroundStyle(Finish.rust).accessibilityLabel("Now playing")
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(track.title).font(.system(size: 13, weight: playing ? .semibold : .regular)).fixedSize(horizontal: false, vertical: true)
                let credit = [track.metadata?.composer.nonempty, track.artist.nonempty].compactMap { $0 }
                if !credit.isEmpty {
                    Text(credit.joined(separator: " · ")).font(.caption).foregroundStyle(.secondary)
                }
                HStack(spacing: 6) {
                    Text(details).help("Source sample rate")
                    Spacer(minLength: 0)
                    if let duration = media?.durationLabel {
                        Text(duration).fixedSize().help("Track duration")
                            .accessibilityLabel("Duration \(duration)")
                    }
                }.font(.caption).foregroundStyle(.secondary).monospacedDigit()
            }
        }.frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, 5)
            .contentShape(Rectangle()).modifier(RowHover())
            .task(id: track.id) {
                guard track.media?.durationSeconds == nil, loaded.info == nil, !Task.isCancelled else { return }
                let info = await MediaInfo.read(track, through: backend)
                if !Task.isCancelled { loaded.info = info }
            }
    }
}

private final class PlaylistOrderDraft: ObservableObject {
    @Published var lists: [Playlist]
    @Published var selection: UUID?
    @Published var saveError = ""

    init(_ saved: SavedPlaylists) {
        lists = saved.lists
        selection = saved.selected
    }

    var ids: [UUID] { lists.map(\.id) }
}

private struct PlaylistOrderView: View {
    @ObservedObject var player: Player
    @Environment(\.dismiss) private var dismiss
    @StateObject private var draft: PlaylistOrderDraft

    init(player: Player) {
        self.player = player
        _draft = StateObject(wrappedValue: PlaylistOrderDraft(player.saved))
    }

    var body: some View {
        let index = draft.lists.firstIndex { $0.id == draft.selection }
        VStack(alignment: .leading, spacing: 12) {
            Text("Reorder Playlists").font(.title3.bold())
            Text("Drag playlists or select one and use Up and Down.")
                .foregroundStyle(Finish.secondary)
            List(selection: $draft.selection) {
                ForEach(draft.lists) { list in
                    HStack {
                        Text(list.name).lineLimit(1).help(list.name)
                        Spacer()
                        Text(list.tracks.count == 1 ? "1 track" : "\(list.tracks.count) tracks")
                            .font(.caption).monospacedDigit().foregroundStyle(.secondary)
                    }
                    .contentShape(Rectangle())
                    .tag(list.id)
                }
                .onMove { indices, destination in
                    draft.lists.move(fromOffsets: indices, toOffset: destination)
                }
            }
            if !draft.saveError.isEmpty { Text(draft.saveError).foregroundStyle(.red) }
            HStack {
                Button("Up") {
                    if let index, index > 0 { draft.lists.swapAt(index, index - 1) }
                }.disabled((index ?? 0) == 0)
                Button("Down") {
                    if let index, index + 1 < draft.lists.count { draft.lists.swapAt(index, index + 1) }
                }.disabled(index.map { $0 + 1 >= draft.lists.count } ?? true)
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Save") {
                    do {
                        try player.reorderPlaylists(draft.ids)
                        dismiss()
                    } catch { draft.saveError = error.localizedDescription }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(!player.ready || player.busy || draft.ids == player.saved.lists.map(\.id))
            }
        }.padding(20).frame(width: 440, height: 390).background(Finish.graphite).preferredColorScheme(.dark)
    }
}

private final class QueueSelection: ObservableObject {
    @Published var track: UUID?
}

private struct QueueView: View {
    @ObservedObject var player: Player
    let close: () -> Void
    @StateObject private var selection = QueueSelection()

    private var index: Int? { player.queued.firstIndex { $0.id == selection.track } }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Playback queue").font(.title3.bold())
            Text(player.queuedList.flatMap { id in player.saved.lists.first { $0.id == id }?.name }.map { "Linked to " + $0 } ?? "Independent queue")
                .foregroundStyle(Finish.secondary)
            if player.queued.isEmpty {
                Text("Add tracks or albums from a playlist.").foregroundStyle(.secondary)
            }
            List(player.queued, selection: $selection.track) { track in
                TrackRow(track: track, playing: player.playingRecording?.id == track.id, backend: player.backend)
                    .task(id: player.canRefreshArtists) { await player.refreshVisibleArtist(track) }
                    .tag(track.id)
                    .onTapGesture(count: 2) { player.playQueued(track.id) }
            }
            HStack {
                Group {
                    Button("Play") {
                        if let track = selection.track ?? player.queued.first?.id { player.playQueued(track) }
                    }.disabled(player.queued.isEmpty || !player.hasOutput)
                    Button("Up") { if let track = selection.track { player.moveQueued(track, by: -1) } }
                        .disabled((index ?? 0) == 0)
                    Button("Down") { if let track = selection.track { player.moveQueued(track, by: 1) } }
                        .disabled(index.map { $0 + 1 >= player.queued.count } ?? true)
                    Button("Remove") { if let track = selection.track { player.removeQueued(track) } }
                        .disabled(index == nil)
                    Button("Clear queue") { player.clearQueue() }.disabled(player.queued.isEmpty)
                }.disabled(player.busy)
                Spacer()
                Button("Done", action: close).keyboardShortcut(.cancelAction)
            }
        }.padding(20).frame(width: 565, height: 410).background(Finish.graphite).preferredColorScheme(.dark)
    }
}
