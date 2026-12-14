import Foundation

enum BridgeError: LocalizedError {
    case message(String)
    var errorDescription: String? {
        switch self { case .message(let text): return text }
    }
}

/// One outstanding request per pipe. Blocking reads and device acquisition stay off the UI thread.
final class Backend: @unchecked Sendable {
    static let logDirectory: URL = {
        if let path = ProcessInfo.processInfo.environment["DSD_PLAYER_LOG_DIR"] {
            return URL(fileURLWithPath: path, isDirectory: true)
        }
        return FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Logs/DSD Player", isDirectory: true)
    }()

    private static func saveReport(_ event: String, pid: Int32, details: Data) -> Bool {
        let now = Date()
        let report = logDirectory.appendingPathComponent("DSD-\(Int64(now.timeIntervalSince1970 * 1000))-\(pid)-\(event).log")
        var data = Data("Event = helper \(event)\nUTC = \(now.ISO8601Format())\nPID = \(pid)\n".utf8)
        data.append(details)
        return FileManager.default.createFile(atPath: report.path, contents: data, attributes: [.posixPermissions: 0o600])
    }

    // The helper writes its own errors. A fatal signal can interrupt it before
    // it has a chance to report, so preserve its last complete snapshot here.
    private static func helperExited(_ process: Process) {
        let pid = process.processIdentifier
        let pending = logDirectory.appendingPathComponent("session-\(pid).pending")
        let signal = process.terminationReason == .uncaughtSignal
        guard signal || process.terminationStatus != 0 else { return }
        let files = FileManager.default
        let snapshot = files.contents(atPath: pending.path)
        guard signal || snapshot != nil else { return } // handled error, already logged
        let event = "\(signal ? "signal" : "exit")-\(process.terminationStatus)"
        if saveReport(event, pid: pid, details: snapshot ?? Data()) {
            try? files.removeItem(at: pending)
        }
    }

    private let queue = DispatchQueue(label: "dsd-rust.bridge")
    private let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    private var closed = false
    private let executable: URL

    init(executable: URL) { self.executable = executable }

    private static func encode(_ s: String) -> String {
        s.replacingOccurrences(of: "%", with: "%25")
            .replacingOccurrences(of: "\t", with: "%09")
            .replacingOccurrences(of: "\r", with: "%0D")
            .replacingOccurrences(of: "\n", with: "%0A")
    }

    private static func decode(_ s: Substring) -> String {
        String(s).replacingOccurrences(of: "%09", with: "\t")
            .replacingOccurrences(of: "%0D", with: "\r")
            .replacingOccurrences(of: "%0A", with: "\n")
            .replacingOccurrences(of: "%25", with: "%")
    }

    func request(_ fields: [String]) async throws -> [String] {
        try await withCheckedThrowingContinuation { continuation in
            queue.async {
                continuation.resume(with: Result { try self.exchange(fields) })
            }
        }
    }

    private func exchange(_ fields: [String]) throws -> [String] {
        guard !closed else { throw BridgeError.message("The playback process has closed.") }
        if fields == ["HELLO", "1"] {
            process.executableURL = executable
            process.arguments = ["gui-bridge"]
            process.standardInput = input
            process.standardOutput = output
            var environment = ProcessInfo.processInfo.environment
            environment["DSD_PLAYER_LOG_DIR"] = Self.logDirectory.path
            environment["DSD_PLAYER_GUI_PID"] = String(ProcessInfo.processInfo.processIdentifier)
            environment["DSD_PLAYER_OS"] = ProcessInfo.processInfo.operatingSystemVersionString
            process.environment = environment
            process.terminationHandler = { Self.helperExited($0) }
            try? FileManager.default.createDirectory(at: Self.logDirectory, withIntermediateDirectories: true,
                                                     attributes: [.posixPermissions: 0o700])
            do {
                try process.run()
            } catch {
                _ = Self.saveReport("launch", pid: ProcessInfo.processInfo.processIdentifier,
                                    details: Data(error.localizedDescription.utf8))
                throw error
            }
        }
        guard process.isRunning else { throw BridgeError.message("The playback process exited. Reopen the player.") }
        let line = fields.map(Self.encode).joined(separator: "\t") + "\n"
        try input.fileHandleForWriting.write(contentsOf: Data(line.utf8))
        var data = Data()
        repeat {
            let chunk = output.fileHandleForReading.availableData
            guard !chunk.isEmpty else { throw BridgeError.message("Lost the playback process. Reopen the player.") }
            data.append(chunk)
        } while data.last != 10
        guard let text = String(data: data.dropLast(), encoding: .utf8) else {
            throw BridgeError.message("Invalid playback response.")
        }
        // Split UTF-8 bytes because a combining mark can join an adjacent delimiter in a Swift Character.
        let reply = text.utf8.split(separator: 9, omittingEmptySubsequences: false)
            .map { Self.decode(Substring(String(decoding: $0, as: UTF8.self))) }
        if reply.first == "ERROR" { throw BridgeError.message(reply.dropFirst().first ?? "Playback failed.") }
        return reply
    }

    @discardableResult
    func shutdown() async -> String? {
        await withCheckedContinuation { continuation in
            queue.async {
                guard !self.closed else { continuation.resume(returning: nil); return }
                var failure: String?
                if self.process.isRunning {
                    do {
                        guard try self.exchange(["QUIT"]) == ["BYE"] else {
                            throw BridgeError.message("Unexpected response while releasing the output.")
                        }
                    } catch { failure = error.localizedDescription }
                }
                self.closed = true
                try? self.input.fileHandleForWriting.close()
                if self.process.isRunning { self.process.waitUntilExit() }
                continuation.resume(returning: failure)
            }
        }
    }
}
