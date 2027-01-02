// Run with tests/check-playlists.sh after building the app.
import AppKit
import Foundation
import ImageIO

@main
struct PlaylistChecks {
    @MainActor static func main() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let logs = folder.appendingPathComponent("logs")
        setenv("DSD_PLAYER_LOG_DIR", logs.path, 1)
        precondition(Backend.logDirectory.path == logs.path)
        let store = folder.appendingPathComponent("saved/playlists.json")
        let helper = URL(fileURLWithPath: CommandLine.arguments[1])
        func player() -> Player { Player(backend: Backend(executable: helper), storeURL: store) }

        func finish(_ model: Player) async throws {
            for _ in 0..<1000 {
                if !model.busy {
                    if !model.error.isEmpty { throw BridgeError.message(model.error) }
                    return
                }
                try await Task.sleep(nanoseconds: 10_000_000)
            }
            throw BridgeError.message("Timed out waiting for the playlist edit.")
        }

        let sleep = PlaybackActivity()
        sleep.update(playing: true)
        sleep.update(playing: true)
        precondition(sleep.active)
        sleep.update(playing: false)
        precondition(!sleep.active)
        let model = player()
        await model.start()
        let side = folder.appendingPathComponent("100% side.dsf")
        // Two ticks of genuine tagless stereo DSF. No playback command is issued.
        var dsf = Data()
        func number<T: FixedWidthInteger>(_ n: T) {
            withUnsafeBytes(of: n.littleEndian) { dsf.append(contentsOf: $0) }
        }
        dsf.append(Data("DSD ".utf8))
        for n in [28,0,0] { number(UInt64(n)) }
        dsf.append(Data("fmt ".utf8))
        number(UInt64(52))
        for n in [1,0,2,2,2822400,1] { number(UInt32(n)) }
        number(UInt64(75264))
        number(UInt32(4096))
        number(UInt32(0))
        dsf.append(Data("data".utf8))
        number(UInt64(24576 + 12))
        dsf.append(Data(repeating: 0x69, count: 24576))
        try dsf.write(to: side)
        try await checkMetadata(in: folder, helper: helper, dsf: dsf)
        try await checkArtistCredits(in: folder, helper: helper, dsf: dsf)
        let cue = folder.appendingPathComponent("楽章.cue")
        try """
        FILE "100% side.dsf" WAVE
          TRACK 01 AUDIO
            INDEX 01 00:00:00
          TRACK 02 AUDIO
            INDEX 01 00:00:01
        """.write(to: cue, atomically: true, encoding: .utf8)
        let first = model.saved.selected
        let single = folder.appendingPathComponent("Encore.dsf")
        try dsf.write(to: single)
        let finder = Player(backend: Backend(executable: helper), storeURL: folder.appendingPathComponent("finder.json"))
        finder.openFiles([single])
        await finder.start()
        finder.openFiles([cue])
        try await finish(finder)
        precondition(finder.recordings.map(\.trackNumber) == ["", "1", "2"] && !finder.transport.active)
        finder.openFiles([folder])
        for _ in 0..<100 where finder.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(!finder.error.isEmpty && finder.recordings.count == 3 && !finder.transport.active)
        let broken = folder.appendingPathComponent("corrupt.iso")
        try Data("invalid".utf8).write(to: broken)
        let bad = folder.appendingPathComponent("bad.dsf")
        try Data("invalid".utf8).write(to: bad)
        finder.add(paths: [bad.path, single.path, broken.path])
        try await finish(finder)
        precondition(finder.recordings.count == 4 && finder.recordings.allSatisfy { $0.media != nil })
        precondition(finder.albums.flatMap(\.tracks) == finder.recordings)
        let before = finder.recordings.map(\.id)
        finder.add(paths: [bad.path, broken.path])
        for _ in 0..<200 where finder.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(!finder.error.isEmpty && finder.recordings.map(\.id) == before && !finder.transport.active)
        finder.openFiles([folder.appendingPathComponent("vanished.dsf"), single])
        for _ in 0..<200 where finder.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        let mixedFinder = finder.recordings.count == 5 && !finder.transport.active
        precondition(finder.albums.flatMap(\.tracks) == finder.recordings)
        await finder.shutdown()
        if !mixedFinder { print("Missing Finder source discarded the valid recording"); exit(1) }

        // A parent containing only folders must work through the Finder drop path.
        let tree = folder.appendingPathComponent("Collection", isDirectory: true)
        let nested = tree.appendingPathComponent("作品/Disc 1/DSD", isDirectory: true)
        let sibling = tree.appendingPathComponent("Other album", isDirectory: true)
        for dir in [nested, sibling] {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        }
        let deep = nested.appendingPathComponent("01.DSF")
        try dsf.write(to: deep)
        try dsf.write(to: sibling.appendingPathComponent("02.dsf"))
        try Data("notes".utf8).write(to: tree.appendingPathComponent("Notes.txt"))
        try Data("broken".utf8).write(to: nested.appendingPathComponent("bad.iso"))
        let drop = Player(backend: Backend(executable: helper), storeURL: folder.appendingPathComponent("tree.json"))
        await drop.start()
        let sources = [tree, nested, deep].map { NSItemProvider(object: $0 as NSURL) }
        precondition(drop.acceptDrop(sources))
        try await finish(drop)
        precondition(drop.recordings.count == 2 && drop.albums.count == 2)
        precondition(Set(drop.recordings.map { $0.sourceURL.lastPathComponent }) == ["01.DSF", "02.dsf"])
        precondition(drop.queued.isEmpty && !drop.transport.active && !drop.importing)
        let empty = tree.appendingPathComponent("Empty", isDirectory: true)
        try FileManager.default.createDirectory(at: empty, withIntermediateDirectories: true)
        let oldIDs = drop.recordings.map(\.id)
        drop.add(paths: [empty.path])
        for _ in 0..<200 where drop.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(!drop.importing && drop.error.contains("No supported tracks") && drop.recordings.map(\.id) == oldIDs)
        await drop.shutdown()
        print("Nested folder drop, overlap, empty selection and silent import checks passed")

        let providers = [cue, single].map { NSItemProvider(object: $0 as NSURL) }
        precondition(model.acceptDrop(providers))
        try await finish(model)
        precondition(model.recordings.map(\.trackNumber) == ["1", "2", ""])
        precondition(model.albums.map { $0.tracks.count } == [2, 1])
        let cueSource = try await model.backend.request(["SOURCE", model.recordings[0].path, "1"])
        precondition(cueSource.count == 2 && cueSource[0] == "SOURCE")
        precondition(URL(fileURLWithPath: cueSource[1]).resolvingSymlinksInPath() == side.resolvingSymlinksInPath())
        let fileSource = try await model.backend.request(["SOURCE", model.recordings[2].path, ""])
        precondition(fileSource.count == 2 && fileSource[0] == "SOURCE")
        precondition(URL(fileURLWithPath: fileSource[1]).resolvingSymlinksInPath() == single.resolvingSymlinksInPath())
        let discSource = try await model.backend.request(["SOURCE", "/library/Ciaccona.iso", "2"])
        precondition(discSource == ["SOURCE", "/library/Ciaccona.iso"])
        let disc = model.albums[0]
        model.moveAlbum(disc.id, by: 1)
        try await finish(model)
        precondition(model.recordings.map(\.trackNumber) == ["", "1", "2"])
        model.moveAlbum(disc.id, by: -1)
        try await finish(model)
        let original = model.recordings.map(\.id)
        model.selectTracks([original[0], original[2]])
        model.moveSelection(-1)
        try await finish(model)
        precondition(model.recordings.map(\.id) == [original[0], original[2], original[1]])
        precondition(model.selectedTracks == Set([original[0], original[2]]))
        model.moveSelection(1)
        try await finish(model)
        precondition(model.recordings.map(\.id) == [original[1], original[0], original[2]])
        model.selection = original[1]
        model.moveSelection(1)
        try await finish(model)
        model.moveSelection(-1)
        try await finish(model)
        precondition(model.recordings.map(\.trackNumber) == ["2", "1", ""])
        model.sortAlbum(model.albums[0].id)
        try await finish(model)
        precondition(model.recordings.map(\.id) == original)
        model.removeSelection()
        try await finish(model)
        precondition(model.recordings.map(\.id) == [original[0], original[2]])
        model.namePlaylist("Second", create: true)
        try await finish(model)
        let second = model.saved.selected
        model.add(paths: [single.path])
        try await finish(model)
        model.add(paths: [single.path])
        try await finish(model)
        precondition(Set(model.recordings.map(\.id)).count == 2)
        // Playlist names may repeat. Reordering must use identities, preserve
        // an empty selection and survive a restart without rebuilding the queue.
        let duplicateName = model.saved.current.name
        model.namePlaylist(duplicateName, create: true)
        try await finish(model)
        let third = model.saved.selected
        model.selectPlaylist(second)
        try await finish(model)
        model.selectTracks([])
        let beforeOrder = model.recordings.map(\.id)
        try model.reorderPlaylists([third, first, second])
        precondition(model.saved.selected == second && model.selectedTracks.isEmpty)
        precondition(model.recordings.map(\.id) == beforeOrder)
        precondition(model.saved.lists[0].tracks.isEmpty)
        for invalid in [[third, first], [third, third, second], [third, first, UUID()]] {
            do {
                try model.reorderPlaylists(invalid)
                preconditionFailure("An invalid playlist order was accepted.")
            } catch is BridgeError {}
        }
        precondition(tryRead(store).lists.map(\.id) == [third, first, second])
        model.namePlaylist("Encore", create: false)
        try await finish(model)
        model.selectPlaylist(first)
        try await finish(model)
        await model.backend.shutdown()

        let restored = player()
        await restored.start()
        precondition(restored.ready && restored.saved.selected == first)
        precondition(restored.saved.lists.map(\.id) == [third, first, second])
        restored.selectPlaylist(third)
        try await finish(restored)
        restored.deletePlaylist()
        try await finish(restored)
        precondition(restored.recordings.map(\.id) == [original[0], original[2]])
        restored.selectPlaylist(second)
        try await finish(restored)
        precondition(restored.saved.current.name == "Encore" && restored.recordings.count == 2)
        restored.deletePlaylist()
        try await finish(restored)
        precondition(restored.saved.lists.count == 1 && restored.saved.selected == first)
        precondition(FileManager.default.fileExists(atPath: single.path))
        restored.addToQueue(restored.recordings, next: false)
        try await finish(restored)
        let oldQueue = restored.queued.map(\.id)
        restored.addToQueue([restored.recordings[0]], next: true)
        try await finish(restored)
        let inserted = restored.queued[0].id
        precondition(!oldQueue.contains(inserted))
        restored.moveQueued(inserted, by: 1)
        try await finish(restored)
        precondition(restored.queued.map(\.id) == [oldQueue[0], inserted, oldQueue[1]])
        restored.setRepeat(.queue)
        try await finish(restored)
        await restored.shutdown()

        let cold = player()
        await cold.start()
        precondition(cold.repeatMode == .queue && !cold.transport.active)
        precondition(cold.queued.map(\.id) == [oldQueue[0], inserted, oldQueue[1]])
        cold.removeQueued(inserted)
        try await finish(cold)
        precondition(cold.queued.map(\.id) == oldQueue)
        cold.clearQueue()
        try await finish(cold)
        precondition(cold.queued.isEmpty && cold.recordings.count == 2)
        let originals = cold.recordings
        cold.copyTracks(originals, to: cold.saved.selected)
        try await finish(cold)
        let copies = Array(cold.recordings.suffix(2))
        cold.selectTracks([originals[0].id, copies[0].id])
        cold.removeSelection()
        try await finish(cold)
        precondition(cold.recordings.map(\.id) == [originals[1].id, copies[1].id])
        precondition(tryRead(store).current.tracks.map(\.id) == cold.recordings.map(\.id))
        precondition(FileManager.default.fileExists(atPath: side.path))
        precondition(FileManager.default.fileExists(atPath: cue.path))
        await cold.shutdown()

        // Distinct folders may have the same album title. Preserve manual order and duplicate occurrences.
        let a = Recording(path: "/a/2.dsf", trackNumber: "2", title: "Second", artist: "", album: "Suite")
        let b = Recording(path: "/a/1.dsf", trackNumber: "1", title: "First", artist: "", album: "Suite")
        let c = Recording(path: "/b/1.dsf", trackNumber: "1", title: "First", artist: "", album: "Suite")
        let d = Recording(path: "/c/1.dsf", trackNumber: "1", title: "First", artist: "", album: "Suite")
        let duplicate = b.copyForQueue()
        let sections = AlbumGroup.group([a, b, duplicate, c, d])
        precondition(AlbumGroup.playingAlbumID(for: nil, in: sections) == nil)
        precondition(AlbumGroup.playingAlbumID(for: duplicate, in: sections) == a.id)
        precondition(AlbumGroup.playingAlbumID(for: b.copyForQueue(), in: sections) == a.id)
        precondition(AlbumGroup.playingAlbumID(for: c.copyForQueue(), in: sections) == c.id)
        let repeated = AlbumGroup.group([a, b, c, duplicate])
        precondition(AlbumGroup.playingAlbumID(for: duplicate, in: repeated) == duplicate.id)
        precondition(AlbumGroup.playingAlbumID(for: b.copyForQueue(), in: repeated) == nil)
        let movement = Recording(path: "/side.cue", trackNumber: "1", title: "First", artist: "", album: "Suite")
        let other = Recording(path: "/side.cue", trackNumber: "2", title: "Second", artist: "", album: "Suite")
        precondition(AlbumGroup.playingAlbumID(for: other, in: AlbumGroup.group([movement])) == nil)
        var collection = SavedPlaylists()
        collection.lists[0].tracks = [a, b, duplicate, c, d]
        try collection.save(to: store)
        let drag = player()
        await drag.start()
        drag.selectTracks([b.id, c.id])
        drag.addToQueue([c, b], next: false)
        try await finish(drag)
        let independent = drag.queued.map(\.id)
        // Selecting a heading can never delete a hidden track. Arrows move
        // whole sections, including identically titled ones, without playback.
        drag.selectAlbum(a.id)
        precondition(drag.selectedTracks.isEmpty && drag.selectedAlbumID == a.id)
        drag.removeSelection()
        precondition(!drag.busy && !drag.canMoveSelection(-1, in: drag.albums))
        drag.moveSelection(1)
        try await finish(drag)
        precondition(drag.recordings.map(\.id) == [c.id, a.id, b.id, duplicate.id, d.id])
        precondition(drag.selectedAlbumID == a.id && drag.selection == a.id)
        drag.moveSelection(-1)
        try await finish(drag)
        precondition(drag.queued.map(\.id) == independent && !drag.transport.active)
        drag.selectTracks([b.id, c.id])
        precondition(drag.selectedAlbumID == nil)
        drag.moveAlbum(a.id, beforeIndex: 3)
        try await finish(drag)
        precondition(drag.recordings.map(\.id) == [c.id, d.id, a.id, b.id, duplicate.id])
        precondition(drag.selectedTracks == [b.id, c.id] && drag.queued.map(\.id) == independent)
        drag.selectTracks([])
        drag.moveAlbum(a.id, beforeIndex: 1)
        try await finish(drag)
        precondition(drag.selectedTracks.isEmpty && drag.albums.map(\.id) == [c.id, a.id, d.id])
        for index in [-1, 1, 2, 4] {
            drag.moveAlbum(a.id, beforeIndex: index)
            precondition(!drag.busy)
        }
        drag.moveAlbum(UUID(), beforeIndex: 0)
        precondition(!drag.busy)
        await drag.shutdown()
        let reordered = player()
        await reordered.start()
        precondition(reordered.recordings.map(\.id) == [c.id, a.id, b.id, duplicate.id, d.id])
        precondition(reordered.queued.map(\.id) == independent && !reordered.transport.active)
        await reordered.shutdown()

        let clean = try FileManager.default.contentsOfDirectory(atPath: logs.path)
        precondition(clean.isEmpty)
        try await checkHelperCrash(in: folder)
        let missing = Backend(executable: folder.appendingPathComponent("missing-helper"))
        let failed = try? await missing.request(["HELLO", "1"])
        let launchLogs = try FileManager.default.contentsOfDirectory(atPath: logs.path)
        precondition(failed == nil && launchLogs.contains { $0.hasSuffix("-launch.log") })
        try await checkColdResume(in: folder)
        try checkArtworkAndAlbumOrder(in: folder)
        checkOutputNames()
        checkUnderrunDismissal(player())
        try checkSampleRateLabels()
        let timed = Player(backend: Backend(executable: helper), storeURL: folder.appendingPathComponent("duration.json"))
        await timed.start()
        let flac = folder.appendingPathComponent("Moderato.flac")
        // FLAC STREAMINFO with 195.5 seconds of stereo 24-bit audio at 96 kHz.
        var header = Data([0x66, 0x4c, 0x61, 0x43, 0x80, 0, 0, 34, 16, 0, 16, 0, 0, 0, 0, 0, 0, 0])
        let packed: UInt64 = (96_000 << 44) | (1 << 41) | (23 << 36) | 18_768_000
        header.append(contentsOf: withUnsafeBytes(of: packed.bigEndian, Array.init))
        header.append(Data(count: 16))
        try header.write(to: flac)
        timed.openFiles([flac])
        try await finish(timed)
        let imported = timed.recordings[0]
        precondition(imported.media?.durationLabel == "3:15")
        let read = await MediaInfo.read(imported, through: timed.backend)
        precondition(read?.durationSeconds == 195.5)
        let oldRevision = timed.tagRevision
        timed.refreshPlaylistMetadata()
        try await finish(timed)
        precondition(timed.tagRevision > oldRevision)
        precondition(timed.recordings[0].id == imported.id && timed.recordings[0].media?.durationSeconds == 195.5)
        await timed.shutdown()
        try FileManager.default.removeItem(at: flac)
        let offline = Player(backend: Backend(executable: helper), storeURL: folder.appendingPathComponent("duration.json"))
        await offline.start()
        precondition(offline.recordings[0].media?.durationLabel == "3:15" && !offline.transport.active)
        await offline.shutdown()
        print("Playlist, artwork, playback-state and crash log checks passed")
    }

    private static func checkHelperCrash(in folder: URL) async throws {
        let script = folder.appendingPathComponent("crash-helper")
        try """
        #!/bin/sh
        read request
        umask 077
        echo "synthetic playback snapshot" > "$DSD_PLAYER_LOG_DIR/session-$$.pending"
        kill -KILL $$
        """.write(to: script, atomically: true, encoding: .utf8)
        let files = FileManager.default
        try files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: script.path)
        let backend = Backend(executable: script)
        let reply = try? await backend.request(["HELLO", "1"])
        precondition(reply == nil)
        for _ in 0..<200 {
            let entries = try files.contentsOfDirectory(at: Backend.logDirectory, includingPropertiesForKeys: nil)
            if entries.count == 1, let log = entries.first, log.pathExtension == "log" {
                let text = try String(contentsOf: log, encoding: .utf8)
                precondition(text.contains("helper signal-9") && text.contains("synthetic playback snapshot"))
                let failure = await backend.shutdown()
                guard failure != nil else { throw BridgeError.message("Dead helper cannot confirm release") }
                return
            }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        throw BridgeError.message("The terminated helper did not leave a report.")
    }

    @MainActor
    private static func checkUnderrunDismissal(_ player: Player) {
        let volume = "Device volume is 80%. Software volume may alter the stream."
        let message = "Buffer underrun: 333394 carrier frames of silence during this stream."
        var stream = Transport(state: "playing", index: 11, device: "DAC", carrier: "native DSD",
                               rate: 705600, warning: message,
                               detail: ["stream_id": "7", "underrun_frames": "333394"])
        player.transport = stream
        player.error = "Independent error"
        precondition(player.visibleUnderrun == message)
        player.dismissUnderrun()
        precondition(player.visibleUnderrun == nil && player.error == "Independent error")
        let signal = SignalPath(stream: player.transport, cue: false)
        precondition(signal.stream.warning == message && signal.integrity == "Transmission integrity unverified")
        precondition(signal.metrics.contains { $0.0 == "Underrun silence" && $0.1 == "333394 frames" })

        // Ordinary polls omit details. A join or pause keeps the stream.
        stream.detail = [:]
        stream.index = 12
        stream.state = "paused"
        stream.warning = volume + " " + message
        player.transport = stream
        precondition(player.visibleUnderrun == nil && player.transport.warnings.other == volume)
        stream.state = "playing"
        stream.detail = ["stream_id": "7"]
        player.transport = stream
        precondition(player.visibleUnderrun == nil)
        stream.detail = ["stream_id": "8"]
        player.transport = stream
        precondition(player.visibleUnderrun == message)
        player.dismissUnderrun()
        stream.warning = message.replacingOccurrences(of: "333394", with: "333395")
        player.transport = stream
        precondition(player.visibleUnderrun == stream.warning)
        player.dismissUnderrun()
        player.transport = Transport()
        player.transport = stream
        precondition(player.visibleUnderrun == stream.warning)
        stream.warning = volume
        player.transport = stream
        precondition(player.visibleUnderrun == nil && player.transport.warnings.other == volume)
    }

    @MainActor private static func checkArtistCredits(in folder: URL, helper: URL, dsf: Data) async throws {
        let store = folder.appendingPathComponent("credits.json")
        let names = "Marco Ferraguto\0Salvatore Fortunato"
        func frame(_ type: String, _ content: String) -> Data {
            let payload = Data([0]) + Data(content.utf8) + Data([0])
            precondition(payload.count < 128)
            return Data(type.utf8) + Data([0, 0, 0, UInt8(payload.count), 0, 0]) + payload
        }
        var saved = SavedPlaylists()
        for i in 1...5 {
            let path = folder.appendingPathComponent("Atmosfere-\(i).dsf")
            let credit = i == 1 ? "M. Ferraguto - Salvatore Fortunato" : "M. Ferraguto S. Fortunato"
            let alias = i == 5 ? "Other spelling" : credit
            let body = frame("TALB", "Atmosfere") + frame("TPE1", names) + frame("TPE2", credit)
                + frame("TXXX", "Album Artist\0" + alias) + frame("TCOM", "Composer \(i)")
            var file = dsf
            withUnsafeBytes(of: UInt64(dsf.count).littleEndian) { file.replaceSubrange(20..<28, with: $0) }
            file.append(Data("ID3".utf8))
            file.append(Data([3, 0, 0, 0, 0, UInt8(body.count >> 7), UInt8(body.count & 127)]))
            file.append(body)
            withUnsafeBytes(of: UInt64(file.count).littleEndian) { file.replaceSubrange(12..<20, with: $0) }
            try file.write(to: path)
            saved.lists[0].tracks.append(Recording(path: path.path, trackNumber: "", title: "Track \(i)",
                artist: "Marco Ferraguto", album: "Atmosfere").applying(["Album artist": credit]))
        }
        let other = Recording(path: folder.appendingPathComponent("Other/1.dsf").path, trackNumber: "",
                              title: "Elsewhere", artist: "", album: "Atmosfere")
        saved.lists[0].tracks.append(other)
        saved.lists[0].tracks.append(Recording(path: folder.appendingPathComponent("missing.dsf").path,
            trackNumber: "", title: "Different album", artist: "", album: "Other"))
        let copies = saved.lists[0].tracks.prefix(5).map { $0.copyForQueue() }
        saved.lists.append(Playlist(name: "Other playlist", tracks: copies))
        saved.playback = PlaybackMemory(selection: saved.lists[0].tracks[1].id, queue: copies,
                                        bookmark: Bookmark(track: copies[2].id, elapsed: 2))
        try saved.save(to: store)
        let player = Player(backend: Backend(executable: helper), storeURL: store)
        await player.start()
        let second = player.recordings[1]
        let solo = player.editorPosition(player.recordings[0])
        precondition(solo.count == 1 && solo.previous == nil && solo.next == nil)
        let firstInGroup = player.editorPosition(second)
        precondition(firstInGroup.index == 0 && firstInGroup.previous == nil && firstInGroup.next == player.recordings[2].id)
        precondition(player.editorPosition(player.recordings[4]).next == nil)
        let originalBytes = try Data(contentsOf: second.sourceURL)
        await player.refreshVisibleArtist(second)
        let refreshed = try SavedPlaylists.read(from: store)
        let both = "Marco Ferraguto • Salvatore Fortunato"
        precondition(player.recordings[1].artist == both && player.recordings[1].fullArtistCredit == true)
        precondition(refreshed.lists[1].tracks[1].artist == both && player.queued[1].artist == both)
        precondition(refreshed.playback?.queue[1].artist == both && player.queued.map(\.id) == copies.map(\.id))
        precondition(player.bookmark?.track == copies[2].id && player.selection == second.id)
        precondition(player.recordings[0].fullArtistCredit == nil && !player.transport.active)
        let afterRefresh = try Data(contentsOf: second.sourceURL)
        precondition(originalBytes == afterRefresh)
        precondition(player.editTargets(second).count == 4)
        precondition(player.editTargets(second, matchingCredits: true).count == 5)
        let snapshot = try await TagSnapshot.read(second, backend: player.backend)
        precondition(snapshot.values["Artist"] == names && snapshot.locked.isEmpty)
        precondition(snapshot.credits["Album artist"]?.count == 2 && !snapshot.conflicting("Album artist"))
        let conflict = try await TagSnapshot.read(player.recordings[4], backend: player.backend)
        precondition(conflict.conflicting("Album artist"))
        let revised = "Marco Ferraguto\0Salvatore Fortunato\0Guest • 100%"
        try await player.saveTags(second, snapshot: snapshot, edits: ["Artist": revised, "Album artist": names], album: true)
        precondition(player.albums.first?.tracks.count == 5)
        for i in 0..<5 {
            let pos = player.editorPosition(player.recordings[i])
            precondition(pos.index == i && pos.count == 5)
            precondition(pos.previous == (i == 0 ? nil : player.recordings[i - 1].id))
            precondition(pos.next == (i == 4 ? nil : player.recordings[i + 1].id))
        }
        print("Album editor boundaries and cached DSF artist migration passed")
        for (i, item) in player.recordings.prefix(5).enumerated() {
            let snapshot = try await TagSnapshot.read(item, backend: player.backend)
            precondition(snapshot.values["Artist"] == revised && snapshot.values["Album artist"] == names)
            precondition(snapshot.credits["Album artist"]?.count == 2 && !snapshot.conflicting("Album artist"))
            precondition(item.artist == "Marco Ferraguto • Salvatore Fortunato • Guest • 100%")
            precondition(item.metadata?.albumArtist == "Marco Ferraguto • Salvatore Fortunato")
            precondition(item.metadata?.composer == "Composer \(i+1)")
            let file = try Data(contentsOf: item.sourceURL)
            precondition(file[28..<dsf.count] == dsf[28...])
        }
        await player.shutdown()
        print("Five-track DSF artist reconciliation and separate album boundaries passed")
    }

    @MainActor private static func checkMetadata(in folder: URL, helper: URL, dsf: Data) async throws {
        let store = folder.appendingPathComponent("tag-test.json")
        let one = folder.appendingPathComponent("tag1.dsf")
        let two = folder.appendingPathComponent("tag2.dsf")
        let image = folder.appendingPathComponent("disc.iso")
        let isoBytes = Data("An image which must stay untouched".utf8)
        try isoBytes.write(to: image)
        try dsf.write(to: one)
        try dsf.write(to: two)
        let first = Recording(path: one.path, trackNumber: "", title: "One", artist: "", album: "")
        let second = Recording(path: two.path, trackNumber: "", title: "Two", artist: "", album: "")
        let disc1 = Recording(path: image.path, trackNumber: "1", title: "Allegro", artist: "", album: "Suite")
        let disc2 = Recording(path: image.path, trackNumber: "2", title: "Adagio", artist: "", album: "Suite")
        var saved = SavedPlaylists()
        saved.lists[0].tracks = [first, second, disc1, disc2]
        saved.lists.append(Playlist(name: "Copy", tracks: [first.copyForQueue(), disc1.copyForQueue()]))
        saved.playback = PlaybackMemory(selection: first.id, queue: [first.copyForQueue(), disc1.copyForQueue()])
        try saved.save(to: store)
        let player = Player(backend: Backend(executable: helper), storeURL: store)
        await player.start()
        let info = try await player.backend.request(["FILE_INFO", one.path, ""])
        precondition(info == ["FILE_INFO", "2", String(dsf.count)])
        let original = try await TagSnapshot.read(first, backend: player.backend)
        let ids = player.queued.map(\.id)
        try await player.saveTags(first, snapshot: original, edits: ["Composer": "Schubert", "Album": "歌集"], album: true)
        precondition(player.recordings.prefix(2).allSatisfy { $0.album == "歌集" && $0.metadata?.composer == "Schubert" })
        precondition(player.saved.lists[1].tracks.first?.album == "歌集")
        precondition(player.queued.first?.album == "歌集" && player.queued.map(\.id) == ids)
        do {
            try await player.saveTags(first, snapshot: original, edits: ["Title": "Stale"])
            preconditionFailure("A stale tag editor overwrote a newer save")
        } catch { precondition(error.localizedDescription.contains("changed")) }
        let edited = try await TagSnapshot.read(first, backend: player.backend)
        let cover = folder.appendingPathComponent("test-cover.png")
        let png = Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")!
        try png.write(to: cover)
        try await player.saveTags(first, snapshot: edited, edits: [
            "Title": "Lob der Thränen", "Arranger": "Mertz", "Comments": "100%\tA\nB", "Front cover": cover.path])
        let result = try await TagSnapshot.read(first, backend: player.backend)
        precondition(result.values["Title"] == "Lob der Thränen" && result.values["Comments"] == "100%\tA\nB")
        precondition(result.values["Arranger"] == "Mertz" && result.values["Front cover"] != nil)
        let art = try await player.backend.request(["ARTWORK", first.path, ""])
        precondition(art.last == png.map { String(format: "%02x", $0) }.joined())
        try await checkPlaylistCovers(player, folder: folder, tagged: one, blank: two)
        for file in [one, two] {
            let updated = try Data(contentsOf: file)
            precondition(updated[28..<dsf.count] == dsf[28...])
        }
        let firstDisc = player.editorPosition(disc1)
        let lastDisc = player.editorPosition(disc2)
        precondition(firstDisc.previous == nil && firstDisc.next == disc2.id)
        precondition(lastDisc.previous == disc1.id && lastDisc.next == nil)
        let local = try await TagSnapshot.read(disc1, backend: player.backend)
        try await player.saveTags(disc1, snapshot: local, edits: ["Title": "I", "Track": "9", "Arranger": "Test"])
        precondition(player.recordings[2].trackNumber == "1" && player.recordings[2].trackIndex == 9)
        precondition(player.recordings[3].title == "Adagio" && player.queued[1].title == "I")
        precondition(!player.transport.active && !player.busy)
        await player.shutdown()
        let reloaded = try SavedPlaylists.read(from: store)
        precondition(reloaded.withLocalEdits(disc1).extraTags?["Arranger"] == "Test")
        precondition(reloaded.withLocalEdits(disc2).title == "Adagio")
        precondition(reloaded.lists[1].tracks[1].title == "I" && reloaded.playback?.queue[1].title == "I")
        let unchanged = try Data(contentsOf: image)
        precondition(unchanged == isoBytes)
        print("Metadata editing, DSF audio, embedded artwork, stale saves, album, queue and local ISO checks passed")
    }

    private static func checkOutputNames() {
        let generic = "Primary Play Interface"
        let uid = "AppleUSBAudioEngine:iBasso:iBasso DC-Elite:example:1"
        let other = "AppleUSBAudioEngine:Other:Other DAC:example:1"
        let dac = OutputDevice(id: uid, name: generic)
        precondition(dac.displayName == "iBasso DC-Elite" && dac.id == uid && dac.name == generic)
        precondition(OutputDevice(id: other, name: generic).displayName == "Other DAC")
        precondition(OutputDevice(id: "AppleUSBAudioEngine:iBasso:iBasso DC-Elite Pro:x:1",
                                  name: generic).displayName == "iBasso DC-Elite Pro")
        precondition(OutputDevice(id: "AppleUSBAudioEngine:Acme:Studio 2:port:3",
                                  name: " USB Audio Device ").displayName == "Acme Studio 2")
        for invalid in ["other:Acme:Studio:port:1", "AppleUSBAudioEngine:Acme::port:1",
                        "AppleUSBAudioEngine:Acme:Studio:port", "AppleUSBAudioEngine:Acme:Studio:port:x",
                        "AppleUSBAudioEngine:Acme:Primary Play Interface:port:1",
                        "AppleUSBAudioEngine:Acme:Studio:port:extra:1"] {
            precondition(OutputDevice(id: invalid, name: generic).displayName == generic)
        }
        precondition(OutputDevice(id: uid, name: "My DAC").displayName == "My DAC")
        precondition(OutputDevice(id: "ru7", name: "Cayin RU7 Playback").displayName == "Cayin RU7 Playback")

        // Plain STATUS uses the UID captured at START. A detailed worker
        // snapshot takes precedence and still carries the raw interface name.
        var stream = Transport(state: "playing", device: generic, outputUID: uid, carrier: "DoP", rate: 705600)
        let live = SignalPath(stream: stream, cue: false)
        precondition(live.destination == dac.displayName && live.stages.last!.1.hasPrefix("iBasso DC-Elite · DoP"))
        stream.detail = ["requested_uid": other, "device": generic]
        precondition(SignalPath(stream: stream, cue: false).destination == "Other DAC")
        stream.detail["requested_uid"] = uid
        precondition(SignalPath(stream: stream, cue: false).destination == dac.displayName)
        precondition(stream.device == generic && stream.detail["device"] == generic)
    }

    private static func checkSampleRateLabels() throws {
        let decimal = FloatingPointFormatStyle<Double>.number.precision(.fractionLength(1))
        let dsd256 = MediaInfo(fileType: "DSF", rate: "11289600")
        let dsd64 = MediaInfo(fileType: "SACD", rate: "2822400")
        precondition(dsd256?.sampleRateLabel == 11.2.formatted(decimal) + " MHz")
        precondition(dsd64?.sampleRateLabel == 2.8.formatted(decimal) + " MHz")
        precondition(MediaInfo(fileType: "FLAC", rate: "96000")?.sampleRateLabel == "96 kHz")
        let old = Data(#"{"fileType":"DSF","bitsPerSecond":22579200}"#.utf8)
        let legacy = try JSONDecoder().decode(MediaInfo.self, from: old)
        precondition(legacy.fileType == "DSF" && legacy.sampleRateHz == nil && legacy.durationLabel == nil)
        let previous = Data(#"{"fileType":"DSF","sampleRateHz":22579200}"#.utf8)
        let saved = try JSONDecoder().decode(MediaInfo.self, from: previous)
        precondition(saved.sampleRateHz == 22_579_200 && saved.durationLabel == nil)
        for unknown in ["", "0", "-1", "inf", "NaN"] {
            precondition(MediaInfo(fileType: "DSF", rate: "22579200", duration: unknown)?.durationLabel == nil)
        }
    }

    @MainActor private static func checkAlbumMove(in folder: URL, spy: URL, log: URL,
                                                  saved: SavedPlaylists) async throws {
        let store = folder.appendingPathComponent("album-move.json")
        let source = saved.selected
        let tracks = saved.current.tracks
        let other = Playlist(name: "Concerts", tracks: [tracks[0].copyForQueue()])
        var initial = saved
        initial.lists.append(other)
        try initial.save(to: store)
        let player = Player(backend: Backend(executable: spy), storeURL: store)
        await player.start()
        func settle(_ player: Player) async throws {
            for _ in 0..<200 where player.busy { try await Task.sleep(nanoseconds: 10_000_000) }
            precondition(!player.busy)
        }
        let first = tracks[0].id
        player.moveAlbum(first, from: source, to: source)
        player.moveAlbum(first, from: source, to: UUID())
        player.moveAlbum(UUID(), from: source, to: other.id)
        precondition(!player.busy)

        player.play(first)
        try await settle(player)
        let commands = try Data(contentsOf: log)
        player.selectAlbum(first)
        try player.reorderPlaylists([other.id, source])
        let moved = tryRead(store)
        precondition(moved.selected == source && player.selectedAlbumID == first)
        precondition(moved.playback?.linkedPlaylist == source && player.playingRecording?.id == first)
        precondition(moved.playback?.queue.map(\.id) == tracks.map(\.id))
        precondition(moved.playback?.bookmark?.track == first)
        try player.reorderPlaylists([source, other.id])
        let unchanged = try Data(contentsOf: log)
        precondition(commands == unchanged)
        player.selectTracks([first])
        let button = AlbumMenuButton(frame: .zero, pullsDown: true)
        button.player = player
        button.albumID = first
        NotificationCenter.default.post(name: NSPopUpButton.willPopUpNotification, object: button)
        let move = button.menu!.item(withTitle: "Move Album to Playlist")!
        precondition(move.isEnabled && move.submenu?.items.map(\.title) == [other.name])
        for _ in 0..<4 {
            await player.poll()
            precondition(button.menu?.item(withTitle: move.title) === move)
        }
        let before = try Data(contentsOf: log)
        move.submenu!.performActionForItem(at: 0)
        try await settle(player)
        let snapshot = tryRead(store)
        precondition(snapshot.selected == source && snapshot.current.tracks.map(\.id) == [tracks[3].id])
        precondition(snapshot.lists[1].tracks.map(\.id) == [other.tracks[0].id] + tracks.prefix(3).map(\.id))
        precondition(player.selection == tracks[3].id && player.playingRecording?.id == first)
        let after = try Data(contentsOf: log)
        precondition(before == after && player.queuedList == nil && snapshot.playback?.bookmark?.track == first)
        precondition(snapshot.playback?.queue.map(\.id) == tracks.map(\.id))
        await player.shutdown()

        // Edits to either end of a linked queue must reach the worker.
        try initial.save(to: store)
        let linked = Player(backend: Backend(executable: spy), storeURL: store)
        await linked.start()
        linked.moveAlbum(tracks[3].id, from: source, to: other.id)
        try await settle(linked)
        precondition(linked.showingQueue && linked.queued.map(\.id) == tracks.prefix(3).map(\.id))
        linked.selectPlaylist(other.id)
        try await settle(linked)
        linked.moveAlbum(tracks[3].id, from: other.id, to: source)
        try await settle(linked)
        precondition(linked.queuedList == source && linked.queued.map(\.id) == tracks.map(\.id))
        try FileManager.default.removeItem(at: store)
        try FileManager.default.createDirectory(at: store, withIntermediateDirectories: false)
        do {
            try linked.reorderPlaylists([other.id, source])
            preconditionFailure("Saving to a directory should fail.")
        } catch {
            precondition(linked.saved.lists.map(\.id) == [source, other.id])
        }
        linked.moveAlbum(other.tracks[0].id, from: other.id, to: source)
        try await settle(linked)
        precondition(!linked.error.isEmpty && linked.recordings.count == 1 && linked.queued.count == 4)
        precondition(linked.saved.lists[0].tracks.count == 4)
        try FileManager.default.removeItem(at: store)
        await linked.shutdown()
    }

    @MainActor private static func checkNativePreference(in folder: URL, spy: URL, log: URL,
                                                        saved: SavedPlaylists) async throws {
        let store = folder.appendingPathComponent("native-preference.json")
        var legacy = saved
        for (value, expected): (Bool?, DSDMode) in [(nil, .automatic), (true, .automatic), (false, .dopOnly)] {
            legacy.playback?.allowNativeDSD = value
            try legacy.save(to: store)
            let memory = tryRead(store).playback
            precondition(memory?.dsdMode == nil && memory?.resolvedDSDMode == expected)
        }
        let player = Player(backend: Backend(executable: spy), storeURL: store)
        await player.start()
        precondition(player.dsdMode == .dopOnly && player.canResume)
        func settle() async throws {
            for _ in 0..<200 where player.busy { try await Task.sleep(nanoseconds: 10_000_000) }
            precondition(!player.busy && player.error.isEmpty, player.error)
        }
        player.resumeSaved()
        player.setDSDMode(.nativeOnly)
        precondition(player.dsdMode == .dopOnly)
        try await settle()
        let commands = try String(contentsOf: log, encoding: .utf8)
        precondition(commands.contains("START\tTest Output\t0\t27.25\tdop-only\n"))
        precondition(player.transport.active && player.transport.carrier == "DoP")
        player.setDSDMode(.automatic)
        precondition(player.dsdMode == .dopOnly)
        player.command(["STOP"])
        try await settle()
        let before = try Data(contentsOf: log)
        player.setDSDMode(.nativeOnly)
        let after = try Data(contentsOf: log)
        precondition(before == after && tryRead(store).playback?.dsdMode == .nativeOnly)
        let first = player.recordings[0].id
        player.play(first)
        try await settle()
        let native = try String(contentsOf: log, encoding: .utf8)
        precondition(native.contains("START\tTest Output\t0\t0.0\tnative-only\n"))
        precondition(player.transport.carrier == "native DSD")
        player.command(["PAUSE"])
        try await settle()
        player.setDSDMode(.dopOnly)
        precondition(player.transport.state == "paused" && player.dsdMode == .nativeOnly)
        player.command(["STOP"])
        try await settle()
        await player.shutdown()

        let reopened = Player(backend: Backend(executable: spy), storeURL: store)
        let oldLog = try Data(contentsOf: log)
        await reopened.start()
        let newLog = try Data(contentsOf: log)
        precondition(String(decoding: newLog.dropFirst(oldLog.count), as: UTF8.self) == "HELLO\t1\nOUTPUTS\n")
        precondition(reopened.dsdMode == .nativeOnly && !reopened.transport.active)
        reopened.setDSDMode(.automatic)
        precondition(tryRead(store).playback?.dsdMode == .automatic)
        reopened.setDSDMode(.dopOnly)
        precondition(tryRead(store).playback?.allowNativeDSD == false)
        await reopened.shutdown()
        print("DSD mode migration, silent restoration, transport commands and playback locks passed")
    }

    @MainActor private static func checkRejectedQueue(in folder: URL, spy: URL, log: URL,
                                                       saved: SavedPlaylists) async throws {
        let store = folder.appendingPathComponent("rejection.json")
        let reject = folder.appendingPathComponent("reject-queue")
        var initial = saved
        let a = saved.current.tracks[0], b = saved.current.tracks[1], duplicate = b.copyForQueue()
        initial.lists[0].tracks = [a, b, duplicate]
        initial.playback?.queue = [a, b, duplicate]
        try initial.save(to: store)
        let player = Player(backend: Backend(executable: spy), storeURL: store)
        await player.start()
        func settle() async throws {
            for _ in 0..<200 where player.busy { try await Task.sleep(nanoseconds: 10_000_000) }
            precondition(!player.busy)
        }
        player.play(a.id)
        try await settle()
        precondition(player.playingRecording?.id == a.id && player.showingQueue)

        // A failed atomic save must leave both the playlist and worker untouched.
        let before = try Data(contentsOf: log)
        try FileManager.default.removeItem(at: store)
        try FileManager.default.createDirectory(at: store, withIntermediateDirectories: false)
        player.removeTracks([a.id])
        try await settle()
        let after = try Data(contentsOf: log)
        precondition(!player.error.isEmpty && player.showingQueue && player.recordings.first?.id == a.id && before == after)
        try FileManager.default.removeItem(at: store)
        try initial.save(to: store)

        try Data().write(to: reject)
        player.removeTracks([a.id])
        try await settle()
        precondition(player.error.contains("rejected queue"))
        let detached = !player.showingQueue && player.queued.first?.id == a.id
        // Inspect the bytes before the legacy reader can repair a stale link.
        var snapshot = try JSONDecoder().decode(SavedPlaylists.self, from: Data(contentsOf: store))
        player.play(b.id)
        try await settle()
        let rejected = try String(contentsOf: log, encoding: .utf8)
        precondition(player.error.contains("rejected queue") && rejected.split(separator: "\n").last?.hasPrefix("QUEUE\t") == true)
        try FileManager.default.removeItem(at: reject)
        player.play(b.id)
        try await settle()
        let commands = try String(contentsOf: log, encoding: .utf8)
        let queues = commands.split(separator: "\n").filter { $0.hasPrefix("QUEUE\t") }
        precondition(queues.count == 4 && queues.last == "QUEUE\t/music/next.dsf\t\t\t/music/next.dsf\t\t")
        precondition(commands.hasSuffix("REPEAT\ttrack\nSTART\tTest Output\t0\t0.0\nSTART_STATUS\n"))
        precondition(player.playingRecording?.id == b.id)
        precondition(detached && snapshot.playback?.linkedPlaylist == nil)
        precondition(snapshot.current.tracks.map(\.id) == [b.id, duplicate.id])
        precondition(snapshot.playback?.queue.first?.id == a.id && snapshot.playback?.bookmark?.track == a.id)
        precondition(player.showingQueue && tryRead(store).playback?.linkedPlaylist == initial.selected)
        await player.shutdown()

        // A legacy link can be stale even when every path still matches.
        snapshot.playback?.queue = [duplicate, b]
        snapshot.playback?.linkedPlaylist = snapshot.selected
        try snapshot.save(to: store)
        let restored = Player(backend: Backend(executable: spy), storeURL: store)
        await restored.start()
        precondition(!restored.showingQueue && restored.queued.first?.id == duplicate.id)
        restored.play(b.id)
        for _ in 0..<200 where restored.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(restored.showingQueue && restored.playingRecording?.id == b.id)
        await restored.shutdown()
    }

    @MainActor private static func checkInterrupts(in folder: URL, saved: SavedPlaylists) async throws {
        let spy = folder.appendingPathComponent("interrupt")
        // The helper cannot finish a seek until the frontend sends Stop or Quit.
        // Supply both replies in ONE write to exercise pipe framing.
        try #"""
        #!/bin/bash
        while IFS= read -r line; do
            case "$line" in
                HELLO*) printf 'READY\t1\n' ;;
                OUTPUTS*) printf 'OUTPUTS\tTest Output\tTest Output\tTest Output\n' ;;
                SEEK_AT*)
                    touch "$(dirname "$0")/entered"
                    if ! IFS= read -r -t 1 control; then
                        printf 'ERROR\ttimeout\n'
                        continue
                    fi
                    case "$control" in
                        STOP) printf 'STATUS\tplaying\t0\t98\t120\tDSD256\tTest Output\tnative DSD\t352800\t\tinteger\t\nSTATUS\tstopped\t0\t0\t0\t\t\t\t0\tcleanup failed\t\t\n' ;;
                        QUIT) printf 'ERROR\tinterrupted\nERROR\tcleanup failed\n'; exit ;;
                        *) printf 'ERROR\twrong command\nERROR\twrong reply\n' ;;
                    esac ;;
                QUIT) printf 'BYE\n'; exit ;;
                *) printf 'STATUS\tstopped\t0\t0\t0\t\t\t\t0\t\t\t\n' ;;
            esac
        done
        """#.write(to: spy, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: spy.path)
        let entered = folder.appendingPathComponent("entered")
        let store = folder.appendingPathComponent("interrupt.json")
        var failures = [String]()
        for quit in [false,true] {
            try saved.save(to: store)
            let model = Player(backend: Backend(executable: spy), storeURL: store)
            await model.start()
            model.transport = Transport(state: quit ? "paused" : "playing")
            model.command(["SEEK_AT","0","98"])
            for _ in 0..<200 where !FileManager.default.fileExists(atPath: entered.path) {
                try await Task.sleep(nanoseconds: 5_000_000)
            }
            try FileManager.default.removeItem(at: entered)
            let start = ContinuousClock.now
            let enabled = model.canStop
            var failure: String?
            if quit { failure = await model.shutdown() }
            else {
                model.command(["STOP"])
                for _ in 0..<400 where model.busy { try await Task.sleep(nanoseconds: 5_000_000) }
                failure = model.lastFailure
                await model.shutdown()
            }
            let elapsed = start.duration(to: .now)
            print("pending seek quit=\(quit) \(elapsed)")
            if !enabled || failure != "cleanup failed" || elapsed >= .milliseconds(800) ||
                model.busy || model.bookmark?.elapsed == 98 || (!quit && model.transport.active) {
                failures.append("quit=\(quit) \(elapsed) \(failure ?? "nil")")
            }
        }
        if !failures.isEmpty { throw BridgeError.message("Blocked transport: \(failures)") }
    }

    @MainActor private static func checkReplies(in folder: URL, spy: URL, saved: SavedPlaylists) async throws {
        let store = folder.appendingPathComponent("replies.json")
        try saved.save(to: store)
        let model = Player(backend: Backend(executable: spy), storeURL: store)
        await model.start()
        let reply = folder.appendingPathComponent("reply")
        defer { try? FileManager.default.removeItem(at: reply) }
        let base = ["STATUS","playing","0","27.25","120","DSD256","Test Output","native DSD","352800","","integer",""]
        let detail = ["DIAGNOSTICS","1","state","playing","queue_index","0","carrier","native DSD","device","Test Output",
                      "carrier_hz","352800","stream_id","7","source_container","DSF","source_hz","11289600","exclusive","true",
                      "source_bits","1","source_encoding","DSD","encoding","integer","channels","2","output_channels","2"]
        func send(_ fields: [String]) throws {
            try (fields.joined(separator: "\t")+"\n").write(to: reply, atomically: true, encoding: .utf8)
        }
        func settle() async throws {
            for _ in 0..<200 where model.busy { try await Task.sleep(nanoseconds: 10_000_000) }
            precondition(!model.busy)
        }
        var failures = [String]()
        let ids = model.queued.map(\.id)
        for (i, value) in [(1,"buffering"),(2,"-1"),(2,"4"),(3,"NaN"),(3,"-1"),(3,"121"),
                           (4,"inf"),(4,"0"),(4,"-3"),(5,""),(6,""),(7,"other"),(8,"-1"),(8,"0"),(10,"float32")] {
            var invalid = base
            invalid[i] = value
            model.error = ""
            model.transport = Transport(state: "playing")
            try send(invalid)
            await model.poll()
            if model.transport.active || model.error.isEmpty || model.bookmark?.elapsed != 27.25 ||
                model.bookmark?.track != ids[0] { failures.append("status field \(i) = \(value)") }
        }
        model.inspectorOpen = true
        model.transport = Transport(state: "playing")
        try send(base + detail)
        await model.poll()
        precondition(model.transport.detail["stream_id"] == "7")
        let warnings = "Device volume is 90%. Buffer underrun: 9 carrier frames of silence during this stream."
        var warned = base
        warned[11] = warnings
        let corrupt = [detail + ["stream_id","7"], detail + ["claim_ms","NaN"], detail + ["queued_frames","-1"],
                       detail + ["carrier_bits","16"],detail + ["storage_bits","24"],detail + ["state"],
                       detail + ["unknown"], detail + ["usb_out","bad"]]
        var variants = corrupt
        for (key, value) in [("queue_index","1"),("source_hz","123"),("stream_id","6"),("source_bits","24"),
                             ("encoding","float32"),("source_encoding","PCM"),("exclusive","false"),("output_channels","1")] {
            var d = detail
            d[d.firstIndex(of:key)!+1] = value
            variants.append(d)
        }
        for (i, d) in variants.enumerated() {
            try send(warned + d)
            await model.poll()
            let path = SignalPath(stream: model.transport, cue:false)
            if !model.transport.active || !model.transport.detail.isEmpty || path.access.contains("held exclusively")
                || model.transport.warning != warnings { failures.append("diagnostic \(i)") }
        }
        for (format, carrier, rate, encoding, kind, hz, bits) in [
            ("DSD256 (11.2896 MHz), 2 ch", "DoP", "705600", "integer", "DSF", "11289600", "1"),
            ("PCM 96.0 kHz 24 bit, 2 ch", "PCM", "96000", "float32", "FLAC", "96000", "24")
        ] {
            var status = base
            status[5] = format
            status[7] = carrier
            status[8] = rate
            status[10] = encoding
            let suffix = ["DIAGNOSTICS","1","state","playing","queue_index","0","carrier",carrier,"device",
                          "Test Output","carrier_hz",rate,"stream_id","8","source_container",kind,
                          "source_hz",hz,"source_bits",bits,"encoding",encoding,"carrier_bits","24","storage_bits","32"]
            try send(status + suffix)
            await model.poll()
            precondition(model.transport.detail["source_container"] == kind)
        }
        // A delayed poll must lose to a transport request that began after it.
        let gate = folder.appendingPathComponent("gate")
        let waiting = folder.appendingPathComponent("waiting")
        try Data().write(to: gate)
        var late = base
        late[2] = "1"
        try send(late)
        let old = Task { await model.poll() }
        for _ in 0..<200 where !FileManager.default.fileExists(atPath: waiting.path) {
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        precondition(FileManager.default.fileExists(atPath: waiting.path))
        model.command(["PAUSE"])
        try FileManager.default.removeItem(at: gate)
        await old.value
        try await settle()
        precondition(model.transport.state == "paused" && model.bookmark?.track == ids[0])
        var stale = base
        stale[2] = "3" // valid only in the old queue
        try send(stale)
        model.removeQueued(ids[3])
        try await settle()
        if model.transport.active || model.error.isEmpty || model.queued.map(\.id) != ids { failures.append("queue replaced") }
        model.transport = Transport(state: "playing")
        var badInsert = base
        badInsert[2] = "99"
        try send(["INSERTED","1"] + badInsert)
        model.addToQueue([saved.current.tracks[0]], next:true)
        try await settle()
        if model.transport.active || model.error.isEmpty || model.queued.map(\.id) != ids { failures.append("inserted") }
        model.transport = Transport(state: "playing")
        try send(["STATUS","stopped","0","0","0","","","","0","disconnected","",""])
        await model.poll()
        precondition(!model.transport.active && model.transport.detail.isEmpty && model.error == "disconnected")
        await model.shutdown()
        if !failures.isEmpty {
            print("Rejected reply checks failed", failures)
            exit(1)
        }
    }

    @MainActor private static func checkColdResume(in folder: URL) async throws {
        let store = folder.appendingPathComponent("legacy.json")
        var saved = SavedPlaylists()
        let item = Recording(path: "/music/track.dsf", trackNumber: "", title: "Movement",
                             artist: "Quartet", album: "Complete works")
        let next = Recording(path: "/music/next.dsf", trackNumber: "", title: "Next movement",
                             artist: "Quartet", album: "Complete works")
        let finale = Recording(path: "/music/finale.dsf", trackNumber: "", title: "Finale",
                               artist: "Quartet", album: "Complete works")
        let encore = Recording(path: "/music/encore.dsf", trackNumber: "", title: "Encore",
                               artist: "Quartet", album: "Another album")
        saved.lists[0].tracks = [item, next, finale, encore]
        try saved.save(to: store)
        precondition(tryRead(store).current.tracks[0].metadata == nil)

        saved.playback = PlaybackMemory(output: "Test Output", repeatMode: .track, selection: item.id,
                                        queue: saved.current.tracks, linkedPlaylist: saved.selected,
                                        bookmark: Bookmark(track: item.id, elapsed: 27.25))
        try saved.save(to: store)
        let spy = folder.appendingPathComponent("bridge-spy")
        let log = folder.appendingPathComponent("commands")
        try #"""
        #!/bin/sh
        log="$(dirname "$0")/commands"
        last_error=''
        while IFS= read -r line; do
            printf '%s\n' "$line" >> "$log"
            root=$(dirname "$0")
            case "$line" in
                STATUS*|QUEUE*|NEXT*)
                    if test -f "$root/reply"; then
                        if test -f "$root/gate"; then
                            touch "$root/waiting"
                            while test -f "$root/gate"; do sleep 0.01; done
                        fi
                        cat "$root/reply"
                        continue
                    fi ;;
            esac
            case "$line" in
                HELLO*) printf 'READY\t1\n' ;;
                OUTPUTS*) if test -e "$(dirname "$0")/outputs"; then
                    cat "$(dirname "$0")/outputs"
                else printf 'OUTPUTS\tTest Output\tTest Output\tTest Output\n'; fi ;;
                QUIT*) if test -e "$(dirname "$0")/handback-failed"; then
                    printf 'ERROR\tTest Output: DAC handback failed\n'
                else printf 'BYE\n'; fi
                break ;;
                START_STATUS*) if test -e "$(dirname "$0")/pending"; then printf 'PENDING\n'; continue; fi
                    if test "$dop_only" = yes; then
                        printf 'STATUS\tplaying\t0\t27.25\t120\tDSD256\tTest Output\tDoP\t705600\t\tinteger\t\n'
                        continue
                    fi
                    if test -n "$last_error"; then
                        printf 'STATUS\tstopped\t0\t0\t0\t\t\t\t0\t%s\t\t\n' "$last_error"
                        continue
                    fi
                    printf 'STATUS\tplaying\t0\t27.25\t120\tDSD256\tTest Output\tnative DSD\t352800\t\tinteger\t\n' ;;
                START*native-only) dop_only=no; printf 'PENDING\n' ;;
                START*dop-only) dop_only=yes; printf 'PENDING\n' ;;
                START*built-in*) last_error='Encore: no attached USB DAC'; printf 'PENDING\n' ;;
                START*) last_error=''; printf 'PENDING\n' ;;
                PAUSE*) printf 'STATUS\tpaused\t0\t27.25\t120\tDSD256\tTest Output\tnative DSD\t352800\t\tinteger\t\n' ;;
                SEEK_AT*) printf 'STATUS\tpaused\t0\t45.75\t120\tDSD256\tTest Output\tnative DSD\t352800\t\tinteger\t\n' ;;
                STATUS_DETAIL*)
                    index=0
                    if test -e "$(dirname "$0")/join"; then index=1; fi
                    printf 'STATUS\tplaying\t%s\t28.5\t120\tDSD256\tTest Output\tnative DSD\t352800\t\tinteger\t\tDIAGNOSTICS\t1\tstate\tplaying\tqueue_index\t%s\tcarrier\tnative DSD\tdevice\tTest Output\tcarrier_hz\t352800\tstream_id\t7\tsource_container\tDSF\tsource_hz\t11289600\tcontinuous_transitions\t%s\n' "$index" "$index" "$index" ;;
                STATUS*) if test -e "$(dirname "$0")/disconnect"; then
                    printf 'STATUS\tstopped\t0\t0\t0\t\t\t\t0\tUSB disconnected\t\t\n'
                    continue
                fi
                printf 'STATUS\tplaying\t0\t28.5\t120\tDSD256\tTest Output\tnative DSD\t352800\t\tinteger\t\n' ;;
                STOP*|QUEUE*|REPEAT*)
                if test -e "$(dirname "$0")/reject-queue" && test "$line" != "${line#QUEUE}"; then
                    printf 'ERROR\trejected queue\n'
                    continue
                fi
                if test -e "$(dirname "$0")/remap"; then
                    printf 'STATUS\tplaying\t%s\t28\t120\tDSD256\tTest Output\tnative DSD\t352800\t\tinteger\t\n' "$(cat "$(dirname "$0")/remap")"
                    continue
                fi
                if test -e "$(dirname "$0")/handback-failed"; then
                    last_error='Test Output: DAC handback failed'
                fi
                printf 'STATUS\tstopped\t0\t0\t0\t\t\t\t0\t%s\t\t\n' "$last_error" ;;
            esac
        done
        """#.write(to: spy, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: spy.path)
        try await checkInterrupts(in: folder, saved: saved)
        try await checkReplies(in: folder, spy: spy, saved: saved)
        try FileManager.default.removeItem(at: log)
        try await checkAlbumMove(in: folder, spy: spy, log: log, saved: saved)
        try FileManager.default.removeItem(at: log)
        try await checkNativePreference(in: folder, spy: spy, log: log, saved: saved)
        try FileManager.default.removeItem(at: log)
        try await checkRejectedQueue(in: folder, spy: spy, log: log, saved: saved)
        try FileManager.default.removeItem(at: log)
        let outputs = folder.appendingPathComponent("outputs")
        func setOutputs(_ ids: [String], defaultUID: String = "built-in") throws {
            let fields = ["OUTPUTS", defaultUID] + ids.flatMap { [$0, "Output"] }
            try (fields.joined(separator: "\t") + "\n").write(to: outputs, atomically: true, encoding: .utf8)
        }
        try setOutputs(["display", "built-in", "Test Output"])
        let model = Player(backend: Backend(executable: spy), storeURL: store)
        await model.start()
        MediaAction.play.dispatch(to: model, occurrence: item.id)
        precondition(!model.busy)
        let startup = try String(contentsOf: log, encoding: .utf8)
        precondition(startup == "HELLO\t1\nOUTPUTS\n")
        precondition(model.selectedDevice == "Test Output" && model.repeatMode == .track)
        precondition(model.bookmark?.elapsed == 27.25 && model.canResume && !model.transport.active)
        try setOutputs(["display", "built-in"])
        try await model.updateDevices()
        precondition(model.selectedDevice == "built-in")
        try setOutputs(["headphones", "display", "built-in"])
        try await model.updateDevices()
        precondition(model.selectedDevice == "headphones")
        model.selectDevice("display")
        try setOutputs(["built-in", "headphones", "display"])
        try await model.updateDevices()
        precondition(model.selectedDevice == "display")
        try setOutputs([], defaultUID: "")
        try await model.updateDevices()
        precondition(!model.hasOutput && model.selectedDevice.isEmpty)
        try setOutputs(["built-in", "display"])
        try await model.updateDevices()
        precondition(model.selectedDevice == "built-in")
        try setOutputs(["Test Output", "built-in", "display"])
        try await model.updateDevices()
        precondition(model.selectedDevice == "Test Output" && !model.transport.active)
        precondition(tryRead(store).playback?.output == "Test Output")
        let passive = try String(contentsOf: log, encoding: .utf8)
        precondition(passive.dropFirst(startup.count).split(separator: "\n").allSatisfy { $0 == "OUTPUTS" })
        model.resumeSaved()
        for _ in 0..<100 where model.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(model.transport.state == "playing" && model.transport.elapsed == 27.25)
        let played = try String(contentsOf: log, encoding: .utf8)
        precondition(played.contains("START\tTest Output\t0\t27.25\n"))
        // Drag a playing album down and back. Only QUEUE should reach the worker.
        let remap = folder.appendingPathComponent("remap")
        for (destination, index) in [(2, 1), (0, 0)] {
            try String(index).write(to: remap, atomically: true, encoding: .utf8)
            model.moveAlbum(item.id, beforeIndex: destination)
            for _ in 0..<100 where model.busy { try await Task.sleep(nanoseconds: 10_000_000) }
            precondition(model.error.isEmpty && model.playingRecording?.id == item.id)
            precondition(model.transport.index == index && model.bookmark?.track == item.id)
            precondition(model.queued.map(\.id) == model.recordings.map(\.id))
        }
        // The arrows must also move a non-playing album across the current one.
        model.selectAlbum(encore.id)
        for (direction, index) in [(-1, 1), (1, 0)] {
            try String(index).write(to: remap, atomically: true, encoding: .utf8)
            precondition(model.canMoveSelection(direction, in: model.albums)
                         && !model.canMoveSelection(-direction, in: model.albums))
            model.moveSelection(direction)
            for _ in 0..<100 where model.busy { try await Task.sleep(nanoseconds: 10_000_000) }
            precondition(model.error.isEmpty && model.playingRecording?.id == item.id)
            precondition(model.selectedAlbumID == encore.id && model.transport.index == index)
            precondition(model.bookmark?.track == item.id && model.queued.map(\.id) == model.recordings.map(\.id))
            precondition(tryRead(store).current.tracks.map(\.id) == model.recordings.map(\.id))
        }
        model.selectTracks([item.id])
        try FileManager.default.removeItem(at: remap)
        let edits = try String(contentsOf: log, encoding: .utf8).dropFirst(played.count).split(separator: "\n")
        precondition(edits.count == 4 && edits.allSatisfy { $0.hasPrefix("QUEUE\t") })
        precondition(edits[0] == "QUEUE\t/music/encore.dsf\t\t3\t/music/track.dsf\t\t0\t/music/next.dsf\t\t1\t/music/finale.dsf\t\t2")
        try setOutputs(["built-in", "display"])
        try await model.updateDevices()
        precondition(model.selectedDevice == "Test Output" && model.hasOutput && !model.outputPending)
        try setOutputs(["headphones", "built-in", "display"])
        try await model.updateDevices()
        precondition(model.selectedDevice == "headphones" && model.outputPending)
        precondition(model.transport.device == "Test Output" && model.transport.active)
        try setOutputs(["Test Output", "headphones", "built-in", "display"])
        try await model.updateDevices()
        precondition(model.selectedDevice == "headphones")
        // The requested output changed. A native handoff to the old DAC would
        // silently ignore the selection.
        let beforeOutputChange = try String(contentsOf: log, encoding: .utf8)
        model.playAlbum(model.albums[0])
        for _ in 0..<100 where model.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        let outputChange = try String(contentsOf: log, encoding: .utf8).dropFirst(beforeOutputChange.count)
        precondition(outputChange.hasPrefix("QUEUE\t") && outputChange.contains("START\theadphones\t0\t0.0\n"))
        precondition(!outputChange.contains("START_QUEUE") && !model.outputPending)
        await model.shutdown()
        precondition(tryRead(store).playback?.bookmark?.elapsed == 28.5)
        // The helper retains a failed start in idle snapshots until the next START.
        try setOutputs(["built-in"])
        let restarted = Player(backend: Backend(executable: spy), storeURL: store)
        await restarted.start()
        for _ in 0..<2 {
            restarted.playAlbum(restarted.albums[1])
            for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
            precondition(!restarted.transport.active && restarted.error == "Encore: no attached USB DAC")
            restarted.error = "" // Dismiss the banner.
        }
        try setOutputs(["Test Output", "built-in"], defaultUID: "Test Output")
        try await restarted.updateDevices()
        precondition(restarted.selectedDevice == "Test Output" && restarted.error.isEmpty)
        restarted.setRepeat(.track)
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(restarted.error.isEmpty && !restarted.transport.active)
        let originalAlbum = restarted.albums[0]
        restarted.playAlbum(originalAlbum, startingAt: next.id)
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(restarted.error.isEmpty && restarted.playingRecording?.id == next.id)
        await restarted.poll()
        precondition(restarted.error.isEmpty && restarted.transport.elapsed == 28.5)
        precondition(restarted.queued.map(\.id) == [next.id, finale.id])
        precondition(restarted.recordings.map(\.id) == [item.id, next.id, finale.id, encore.id])
        let commands = try String(contentsOf: log, encoding: .utf8)
        precondition(commands.hasSuffix("QUEUE\t/music/next.dsf\t\t\t/music/finale.dsf\t\t\nREPEAT\ttrack\nSTART\tTest Output\t0\t0.0\nSTART_STATUS\nSTATUS\n"))
        restarted.inspectorOpen = true
        await restarted.poll()
        let native = SignalPath(stream: restarted.transport, cue: false)
        precondition(native.link == "Direct USB" && native.stages[0].1.contains("11289600 Hz"))
        precondition(native.stages[2].1.contains("352800 Hz") && native.packing.contains("32 DSD"))
        precondition(native.metrics.contains { $0.0 == "Underrun silence" && $0.1 == "Unavailable" })
        let boundary = folder.appendingPathComponent("join")
        try Data().write(to: boundary)
        await restarted.poll()
        precondition(restarted.playingRecording?.id == finale.id)
        precondition(restarted.transport.detail["continuous_transitions"] == "1")
        precondition(restarted.transport.detail["stream_id"] == native.stream.detail["stream_id"])
        try FileManager.default.removeItem(at: boundary)
        restarted.inspectorOpen = false
        await restarted.poll()
        let inspected = try String(contentsOf: log, encoding: .utf8)
        precondition(inspected == commands + "STATUS_DETAIL\nSTATUS_DETAIL\nSTATUS\n")
        precondition(restarted.transport.detail.isEmpty && restarted.transport.active)
        let dop = SignalPath(stream: Transport(state: "paused", carrier: "DoP", rate: 176400,
                                             detail: ["source_container": "SACD"]), cue: false)
        precondition(dop.link == "Core Audio" && dop.packing.contains("0xFA") && dop.decoding.contains("unavailable"))
        let unknownMixing = SignalPath(stream: Transport(state: "playing", carrier: "DoP",
            detail: ["exclusive": "true", "mixing_disabled": "false"]), cue: false)
        precondition(unknownMixing.access.contains("unconfirmed"))
        precondition(native.metrics.contains { $0.0 == "Ring + USB in flight" })
        let pcm = SignalPath(stream: Transport(state: "playing", carrier: "PCM", rate: 96000,
                                             detail: ["source_container": "FLAC"]), cue: true)
        precondition(pcm.stages[0].1.contains("CUE → FLAC") && pcm.decoding.contains("Lossless"))
        precondition(pcm.stages[2].1.contains("96000 Hz") && pcm.link == "Core Audio")
        precondition(SignalPath(stream: Transport(), cue: false).integrity == "No active playback")
        // Releasing a live output during a queue edit can still fail.
        let handbackFailed = folder.appendingPathComponent("handback-failed")
        try Data().write(to: handbackFailed)
        restarted.clearQueue()
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(!restarted.transport.active && restarted.error.contains("handback failed"))
        try FileManager.default.removeItem(at: handbackFailed)
        restarted.playAlbum(originalAlbum, startingAt: finale.id)
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(restarted.error.isEmpty && restarted.playingRecording?.id == finale.id)
        precondition(restarted.queued.map(\.id) == [finale.id])
        restarted.seek(to: 10, track: next.id)
        precondition(!restarted.busy)
        MediaAction.next.dispatch(to: restarted, occurrence: next.id)
        MediaAction.play.dispatch(to: restarted, occurrence: finale.id)
        precondition(!restarted.busy)
        MediaAction.pause.dispatch(to: restarted, occurrence: finale.id)
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        MediaAction.seek(45.75).dispatch(to: restarted, occurrence: finale.id)
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(restarted.error.isEmpty && restarted.transport.state == "paused")
        precondition(restarted.transport.elapsed == 45.75 && restarted.bookmark?.elapsed == 45.75)
        let afterSeek = try String(contentsOf: log, encoding: .utf8)
        precondition(afterSeek.hasSuffix("PAUSE\nSEEK_AT\t0\t45.75\n"))
        let disconnect = folder.appendingPathComponent("disconnect")
        try setOutputs(["built-in"])
        try Data().write(to: disconnect)
        await restarted.poll()
        precondition(!restarted.transport.active && restarted.error.contains("disconnected"))
        precondition(restarted.transportLabel == "Disconnected" && restarted.transport.detail.isEmpty)
        precondition(restarted.bookmark?.elapsed == 45.75)
        for _ in 0..<100 where restarted.selectedDevice != "built-in" {
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        precondition(restarted.selectedDevice == "built-in" && restarted.error.contains("disconnected"))
        try FileManager.default.removeItem(at: disconnect)
        try setOutputs(["built-in", "Test Output"])
        restarted.refreshDevices()
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        let reconnected = try String(contentsOf: log, encoding: .utf8)
        precondition(reconnected.hasSuffix("STATUS\nOUTPUTS\nOUTPUTS\n") && !restarted.transport.active)
        precondition(restarted.selectedDevice == "Test Output")
        restarted.resumeSaved()
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(restarted.transport.active && restarted.canStop)
        try Data().write(to: handbackFailed)
        restarted.command(["STOP"])
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(!restarted.transport.active && restarted.error.contains("handback failed"))
        precondition(restarted.bookmark != nil)
        try FileManager.default.removeItem(at: handbackFailed)
        restarted.resumeSaved()
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(restarted.transport.active)
        restarted.command(["STOP"])
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(!restarted.transport.active && restarted.bookmark == nil)
        precondition(!restarted.canStop)
        // Both the album heading and the menu replace an active queue in one request.
        restarted.playAlbum(restarted.albums[1])
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(restarted.playingRecording?.id == encore.id)
        restarted.playAlbum(originalAlbum)
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(restarted.queuedList == nil && restarted.playingRecording?.id == item.id)
        precondition(restarted.queued.map(\.id) == [item.id, next.id, finale.id])
        precondition(tryRead(store).playback?.queue.map(\.id) == restarted.queued.map(\.id))
        let albumStart = try String(contentsOf: log, encoding: .utf8)
        precondition(albumStart.hasSuffix("START_QUEUE\tTest Output\t/music/track.dsf\t\t/music/next.dsf\t\t/music/finale.dsf\t\nSTART_STATUS\n"))
        // Replacing a paused native album with a later movement must never
        // send an EditQueue that would release the current USB claim first.
        restarted.command(["PAUSE"])
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        precondition(restarted.transport.state == "paused")
        let beforeSwitch = try String(contentsOf: log, encoding: .utf8)
        restarted.playAlbum(originalAlbum, startingAt: next.id)
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        let afterSwitch = try String(contentsOf: log, encoding: .utf8)
        precondition(afterSwitch == beforeSwitch + "START_QUEUE\tTest Output\t/music/next.dsf\t\t/music/finale.dsf\t\nSTART_STATUS\n")
        precondition(restarted.playingRecording?.id == next.id && restarted.queued.map(\.id) == [next.id, finale.id])
        precondition(tryRead(store).playback?.queue.map(\.id) == [next.id, finale.id])
        precondition(restarted.repeatMode == .track)
        try setOutputs(["built-in", "headphones"])
        try await restarted.updateDevices()
        precondition(restarted.outputPending && restarted.selectedDevice == "headphones")
        restarted.stopForSleep()
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        try await restarted.updateDevices()
        try setOutputs(["built-in", "headphones", "Test Output"])
        try await restarted.updateDevices()
        precondition(!restarted.transport.active && restarted.selectedDevice == "headphones")
        restarted.selectDevice("Test Output")
        let pending = folder.appendingPathComponent("pending")
        restarted.playAlbum(originalAlbum)
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        let confirmed = restarted.queued.map(\.id)
        let beforePending = try String(contentsOf: log, encoding: .utf8)
        try Data().write(to: pending)
        restarted.playAlbum(originalAlbum, startingAt: finale.id)
        for _ in 0..<100 {
            let commands = try String(contentsOf: log, encoding: .utf8).dropFirst(beforePending.count)
            if commands.contains("START_STATUS") { break }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        precondition(restarted.starting && restarted.queued.map(\.id) == confirmed)
        restarted.command(["STOP"])
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        let afterCancel = try String(contentsOf: log, encoding: .utf8)
        precondition(afterCancel.dropFirst(beforePending.count).hasPrefix("START_QUEUE\tTest Output\t/music/finale.dsf\t\n"))
        precondition(!restarted.transport.active && restarted.queued.map(\.id) == confirmed)
        precondition(tryRead(store).playback?.queue.map(\.id) == confirmed)
        try FileManager.default.removeItem(at: pending)
        restarted.playQueued(next.id)
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        let recovered = try String(contentsOf: log, encoding: .utf8).dropFirst(afterCancel.count)
        precondition(recovered.hasPrefix("QUEUE\t") && recovered.contains("START\tTest Output\t1\t0.0\n"))
        restarted.command(["STOP"])
        for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
        try Data().write(to: pending)
        for quit in [false, true] {
            let before = try String(contentsOf: log, encoding: .utf8)
            restarted.playAlbum(originalAlbum)
            for _ in 0..<100 {
                let commands = try String(contentsOf: log, encoding: .utf8)
                if commands.dropFirst(before.count).contains("START_STATUS") { break }
                try await Task.sleep(nanoseconds: 10_000_000)
            }
            precondition(restarted.starting && restarted.canStop && restarted.transportLabel == "Starting…")
            if quit {
                try Data().write(to: handbackFailed)
                let failure = await restarted.shutdown()
                precondition(failure == "Test Output: DAC handback failed")
            } else {
                restarted.command(["STOP"])
                for _ in 0..<100 where restarted.busy { try await Task.sleep(nanoseconds: 10_000_000) }
            }
            let commands = try String(contentsOf: log, encoding: .utf8)
            precondition(commands.hasSuffix(quit ? "QUIT\n" : "STOP\n"))
            precondition(!restarted.busy && !restarted.transport.active)
        }
    }

    private static func tryRead(_ url: URL) -> SavedPlaylists { try! SavedPlaylists.read(from: url) }

    @MainActor private static func checkPlaylistCovers(_ player: Player, folder: URL, tagged: URL, blank: URL) async throws {
        let root = folder.appendingPathComponent("Mixed covers", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        func track(_ disc: Int, _ number: Int, from original: URL) throws -> Recording {
            let discFolder = root.appendingPathComponent("Disc \(disc)", isDirectory: true)
            try FileManager.default.createDirectory(at: discFolder, withIntermediateDirectories: true)
            let file = discFolder.appendingPathComponent("\(number).dsf")
            try FileManager.default.copyItem(at: original, to: file)
            let fields = ["", "", "", "", "", "", "", "", "\(disc)", "\(number)", "", ""]
            return Recording(path: file.path, trackNumber: "", title: "\(number)", artist: "", album: "Suite",
                             metadata: ClassicalMetadata(fields[...]))
        }
        func picture(_ url: URL, width: Int) {
            let context = CGContext(data: nil, width: width, height: 8, bitsPerComponent: 8, bytesPerRow: 0,
                                    space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
            let output = CGImageDestinationCreateWithURL(url as CFURL, "public.png" as CFString, 1, nil)!
            CGImageDestinationAddImage(output, context.makeImage()!, nil)
            precondition(CGImageDestinationFinalize(output))
        }
        let first = try track(1, 1, from: blank)
        let second = try track(1, 2, from: tagged)
        let third = try track(1, 10, from: blank)
        let later = try track(2, 1, from: blank)
        let album = AlbumGroup(tracks: [later, third, second, first])
        let missing = try await AlbumArtwork.playlistCover(AlbumGroup(tracks: [first]), through: player)
        precondition(missing == nil)
        picture(third.sourceURL.deletingPathExtension().appendingPathExtension("png"), width: 14)
        picture(later.sourceURL.deletingPathExtension().appendingPathExtension("png"), width: 16)
        let shared = root.appendingPathComponent("CoVeR.PNG")
        try Data("bad cover".utf8).write(to: shared)
        let embedded = try await AlbumArtwork.playlistCover(album, through: player)
        precondition(embedded?.width == 1)
        let sidecar = try await AlbumArtwork.playlistCover(AlbumGroup(tracks: [later, third, first]), through: player)
        precondition(sidecar?.width == 14)
        picture(shared, width: 160)
        let revision = player.tagRevision
        let cover = try await player.playlistCovers.image(for: album, revision: revision, player: player)
        precondition(cover?.width == 80)
        let selected = await AlbumArtwork.load(second, through: player.backend)
        precondition(selected?.width == 1)
        try FileManager.default.removeItem(at: shared)
        let cached = try await player.playlistCovers.image(for: album, revision: revision, player: player)
        precondition(cached?.width == 80)
        let refreshed = try await player.playlistCovers.image(for: album, revision: revision + 1, player: player)
        precondition(refreshed?.width == 1 && !player.transport.active)
        for state in ["playing", "paused"] {
            player.transport = Transport(state: state, carrier: "DoP", rate: 176400)
            precondition(!player.canRefreshArtists)
            let cold = PlaylistCovers()
            let image = try await cold.image(for: album, revision: revision, player: player)
            precondition(image?.width == 1)
            player.busy = true
            let hit = try await cold.image(for: album, revision: revision, player: player)
            precondition(hit?.width == 1)
            do {
                _ = try await cold.image(for: album, revision: revision + 1, player: player)
                preconditionFailure("A new cover read started during a transport operation")
            } catch is CancellationError {}
            player.busy = false
        }
        // A folder thumbnail can finish while another album is looking
        // through embedded pictures. Both requests use the same live cache.
        let slow = AlbumGroup(tracks: try (11...22).map { try track(1, $0, from: blank) })
        let folderCover = folder.appendingPathComponent("Fast album")
        try FileManager.default.createDirectory(at: folderCover, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folderCover) }
        picture(folderCover.appendingPathComponent("cover.png"), width: 18)
        let fast = AlbumGroup(tracks: [Recording(path: folderCover.appendingPathComponent("disc.iso").path,
            trackNumber: "1", title: "Sidecar", artist: "", album: "Fast")])
        var slowFinished = false
        let scanning = Task { @MainActor in
            defer { slowFinished = true }
            return try await player.playlistCovers.image(for: slow, revision: revision, player: player)
        }
        try await Task.sleep(nanoseconds: 300_000_000)
        let quick = try await player.playlistCovers.image(for: fast, revision: revision, player: player)
        precondition(quick?.width == 18 && !slowFinished)
        scanning.cancel()
        _ = await scanning.result
        player.transport = Transport()
        precondition(player.canRefreshArtists)
        print("Playlist cover priority, disc order, fallback, cache and separate selected artwork passed")
    }

    private static func checkArtworkAndAlbumOrder(in folder: URL) throws {
        let artURL = folder.appendingPathComponent("Cover.png")
        let context = CGContext(data: nil, width: 12, height: 8, bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
        let image = context.makeImage()!
        let output = CGImageDestinationCreateWithURL(artURL as CFURL, "public.png" as CFString, 1, nil)!
        CGImageDestinationAddImage(output, image, nil)
        precondition(CGImageDestinationFinalize(output))
        let cover = AlbumArtwork.localCover(for: [folder.appendingPathComponent("side.dsf")])
        precondition(cover?.width == 12 && cover?.height == 8)

        func track(_ disc: Int, _ number: Int) -> Recording {
            let fields = ["Ensemble", "Bach", "", "", "", "Suite", "", "", "\(disc)/2", "\(number)/12", "", ""]
            return Recording(path: folder.appendingPathComponent("Disc \(disc)/\(number).dsf").path,
                             trackNumber: "", title: "\(disc)/\(number)", artist: "Ensemble", album: "Suites",
                             metadata: ClassicalMetadata(fields[...]))
        }
        let ordered = AlbumGroup.importing([track(2, 1), track(1, 11), track(1, 2)], into: [])
        precondition(AlbumGroup.group(ordered).count == 1)
        precondition(ordered.map(\.title) == ["1/2", "1/11", "2/1"])
        precondition(ordered.map(\.discIndex) == [1, 1, 2])
        precondition(ordered.compactMap(\.trackIndex) == [2, 11, 1])

        let prelude = Recording(path: "/test-library/test2.dsf", trackNumber: "",
                                title: "Prelude", artist: "Bin Hu", album: "Ciaccona")
        let adagio = Recording(path: "/library/Ciaccona/02 Adagio.dsf", trackNumber: "",
                               title: "Adagio", artist: "Bin Hu", album: "Ciaccona")
        let otherEdition = Recording(path: "/library/Another Ciaccona/Prelude.dsf", trackNumber: "",
                                     title: "Prelude", artist: "Different Performer", album: "Ciaccona")
        let sections = AlbumGroup.group([prelude, adagio, otherEdition])
        var disclosure = AlbumDisclosure()
        let otherPlaylist = AlbumGroup.group(ordered)
        precondition(disclosure.heading(for: nil, in: sections) == nil)
        precondition(disclosure.heading(for: prelude.id, in: otherPlaylist) == nil)
        precondition(disclosure.heading(for: prelude.id, in: sections)?.row == 0)
        precondition(disclosure.heading(for: otherEdition.id, in: sections)?.row == 2)
        precondition(!disclosure.allCollapsed([]) && disclosure.allCollapsed(sections))
        precondition(disclosure.visibleTracks([prelude.id], in: sections).isEmpty)
        disclosure.setCollapsed(false, for: [sections[1]])
        precondition(disclosure.visibleTracks([prelude.id, adagio.id], in: sections) == [adagio.id])
        precondition(disclosure.heading(for: adagio.id, in: sections)?.row == 1)
        precondition(disclosure.heading(for: otherEdition.id, in: sections)?.row == 3)
        precondition(disclosure.isCollapsed(sections[0]) && !disclosure.isCollapsed(sections[1]))
        precondition(!disclosure.allCollapsed(sections))
        precondition(disclosure.allCollapsed(otherPlaylist))
        disclosure.setCollapsed(true, for: sections)
        precondition(disclosure.allCollapsed(sections))
        disclosure.setCollapsed(false, for: sections)
        precondition(!sections.contains(where: disclosure.isCollapsed))
        precondition(disclosure.heading(for: otherEdition.id, in: sections)?.row == 4)
        let combined = otherPlaylist + sections
        disclosure.setCollapsed(false, for: otherPlaylist)
        precondition(disclosure.heading(for: adagio.id, in: combined)?.row == 6)
        disclosure.setCollapsed(true, for: otherPlaylist)
        precondition(disclosure.allCollapsed(otherPlaylist))
        precondition(AlbumDisclosure().allCollapsed(sections))
        precondition(sections.map { $0.tracks.map(\.id) } == [[prelude.id], [adagio.id], [otherEdition.id]])
        precondition(AlbumGroup.importing([prelude, otherEdition, adagio], into: []).map(\.id)
                     == [prelude.id, otherEdition.id, adagio.id])
        let imported = AlbumGroup.importing([track(1, 1)], into: [track(2, 1), track(1, 2), adagio, otherEdition])
        precondition(imported.map(\.title) == ["1/1", "1/2", "2/1", adagio.title, otherEdition.title])

        let firstArtist = Recording(path: "/library/Compilation/01.dsf", trackNumber: "",
                                    title: "First", artist: "Artist A", album: "Compilation")
        let secondArtist = Recording(path: "/library/Compilation/02.dsf", trackNumber: "",
                                     title: "Second", artist: "Artist B", album: "Compilation")
        precondition(AlbumGroup.group([firstArtist, secondArtist]).count == 1)
    }
}
