import Foundation

enum BridgeError: LocalizedError {
    case message(String)
    var errorDescription: String? {
        switch self { case .message(let text): return text }
    }
}

/// The writer queues exactly one read for each successful write, in FIFO order.
/// A slow reply cannot prevent Stop or Quit from reaching the helper.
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
    private let replies = DispatchQueue(label: "dsd-rust.replies")
    private var buffered = Data() // accessed only on replies
    private let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    private var launched = false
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

    @MainActor func request(_ fields: [String]) async throws -> [String] {
        // Enqueue on the same actor as cancellation. After a write, drain
        // even cancelled requests so their replies cannot reach another caller.
        try Task.checkCancellation()
        let result: Result<[String], Error> = await withCheckedContinuation { continuation in
            queue.async {
                do {
                    try self.write(fields)
                    self.replies.async {
                        continuation.resume(returning: Result { try self.read() })
                    }
                } catch { continuation.resume(returning: .failure(error)) }
            }
        }
        try Task.checkCancellation()
        return try result.get()
    }

    private func write(_ fields: [String]) throws {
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
                launched = true
            } catch {
                _ = Self.saveReport("launch", pid: ProcessInfo.processInfo.processIdentifier,
                                    details: Data(error.localizedDescription.utf8))
                throw error
            }
        }
        guard process.isRunning else { throw BridgeError.message("The playback process exited. Reopen the player.") }
        let line = fields.map(Self.encode).joined(separator: "\t") + "\n"
        try input.fileHandleForWriting.write(contentsOf: Data(line.utf8))
    }

    private func read() throws -> [String] {
        var newline = buffered.firstIndex(of: 10)
        while newline == nil {
            let offset = buffered.endIndex
            let chunk = output.fileHandleForReading.availableData
            guard !chunk.isEmpty else { throw BridgeError.message("Lost the playback process. Reopen the player.") }
            buffered.append(chunk)
            newline = buffered[offset...].firstIndex(of: 10)
        }
        guard let end = newline else { throw BridgeError.message("Missing playback response.") }
        let data = buffered[..<end]
        buffered = Data(buffered[(end + 1)...])
        guard let text = String(data: data, encoding: .utf8) else {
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
        await finish(captureStatus: false).failure
    }

    // Send QUIT immediately behind the optional final bookmark query. Do not
    // wait for that query behind a blocked artwork request before writing QUIT.
    func finish(captureStatus: Bool) async -> (status: [String]?, failure: String?) {
        await withCheckedContinuation { continuation in
            queue.async {
                guard !self.closed else { continuation.resume(returning: (nil, nil)); return }
                let running = self.process.isRunning
                var sentStatus = false
                var sendError: String?
                if self.launched && !running {
                    sendError = "The playback process exited before confirming output release."
                }
                if running {
                    do {
                        if captureStatus {
                            try self.write(["STATUS"])
                            sentStatus = true
                        }
                        try self.write(["QUIT"])
                    } catch { sendError = error.localizedDescription }
                }
                self.closed = true
                try? self.input.fileHandleForWriting.close()
                self.replies.async { [sentStatus, sendError] in
                    let status = sentStatus ? try? self.read() : nil
                    var failure = sendError
                    if running && failure == nil {
                        do {
                            guard try self.read() == ["BYE"] else {
                                throw BridgeError.message("Unexpected response while releasing the output.")
                            }
                        } catch { failure = error.localizedDescription }
                    }
                    if self.process.isRunning { self.process.waitUntilExit() }
                    continuation.resume(returning: (status, failure))
                }
            }
        }
    }
}
