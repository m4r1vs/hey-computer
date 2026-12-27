import Foundation
import XCTest

/// A daemon of the test's own, with a scripted agent: its own folder, socket, home and
/// configuration. Nothing here knows the installed one.
///
/// It needs a built `hey-computer`, so its tests run only when asked:
///
/// ```sh
/// HC_SCRATCH_BINARY=…/target/debug/hey-computer swift test --filter ViewerAppTests
/// ```
@MainActor
final class ScratchDaemon {
    let folder: URL
    let binary: String
    private let daemonBinary: String
    private var process: Process?

    var socket: String { folder.appendingPathComponent("s.sock").path }
    var config: String { folder.appendingPathComponent("config.toml").path }
    var state: URL { folder.appendingPathComponent("state") }

    /// `other` is a daemon of another version, for the same app and bridge.
    init(script: [String: Any], other: String? = nil) throws {
        guard let binary = ProcessInfo.processInfo.environment["HC_SCRATCH_BINARY"] else {
            throw XCTSkip("HC_SCRATCH_BINARY is not set")
        }
        self.binary = binary
        daemonBinary = other ?? binary
        // The path of a socket has to be short.
        folder = URL(fileURLWithPath: "/tmp/hc-scratch-\(ProcessInfo.processInfo.processIdentifier)-\(UUID().uuidString.prefix(4))")
        let home = folder.appendingPathComponent("home")
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])

        // For the daemon and for the bridge, which the app starts with what it has
        // itself. The players and lamps of this machine are not on this path.
        let path = "/usr/bin:/bin:/usr/sbin:/sbin"
        for tool in ["spotify_player", "openhue", "remarkable-ctl", "agy", "claude"] {
            for part in path.split(separator: ":") {
                try XCTSkipIf(FileManager.default.fileExists(atPath: "\(part)/\(tool)"), "\(tool) could be used")
            }
        }
        for name in ProcessInfo.processInfo.environment.keys where name.hasPrefix("HEY_COMPUTER_") || name.hasPrefix("XDG_") {
            unsetenv(name)
        }
        setenv("PATH", path, 1)
        setenv("HOME", home.path, 1)
        setenv("HEY_COMPUTER_SOCKET", socket, 1)

        let vault = folder.appendingPathComponent("vault")
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
        let scriptPath = folder.appendingPathComponent("script.json").path
        try JSONSerialization.data(withJSONObject: script).write(to: URL(fileURLWithPath: scriptPath))
        try """
        state_dir = "\(state.path)"
        [agent]
        command = ["\(daemonBinary)", "debug", "mock-agent", "\(scriptPath)", "--log", "\(folder.path)/agent.log", "--gemini-dir", "{agent_dir}"]
        restart_delay_secs = 0.1
        [instructions]
        vault = "\(vault.path)"
        [automation]
        auth = "api_key"
        base_url = "http://127.0.0.1:9"
        [context]
        time = false
        desktop = false
        browser = false
        [present]
        notifications = false
        notifier = ["/usr/bin/true"]
        clipboard = ["/usr/bin/true"]
        """.write(toFile: config, atomically: true, encoding: .utf8)
    }

    func start() async throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: daemonBinary)
        process.arguments = ["--config", config, "--socket", socket, "daemon"]
        process.currentDirectoryURL = folder
        let log = folder.appendingPathComponent("daemon.log")
        if !FileManager.default.fileExists(atPath: log.path) { FileManager.default.createFile(atPath: log.path, contents: nil) }
        let handle = try FileHandle(forWritingTo: log)
        try handle.seekToEnd()
        process.standardOutput = handle
        process.standardError = handle
        try process.run()
        self.process = process
        for _ in 0..<500 {
            // The socket can be there before the tables are.
            if FileManager.default.fileExists(atPath: socket), (try? sqlite("SELECT 1 FROM turns LIMIT 1;")) != nil { return }
            guard process.isRunning else { break }
            try await Task.sleep(for: .milliseconds(20))
        }
        throw NSError(domain: "ScratchDaemon", code: 1, userInfo: [
            NSLocalizedDescriptionKey: "it did not start: \((try? String(contentsOf: log, encoding: .utf8).suffix(2000)) ?? "")",
        ])
    }

    /// As a crash, or in order.
    func stop(kill: Bool = false) async {
        guard let process else { return }
        if kill {
            // Its agent would stay behind for ever.
            let agents = children(of: process.processIdentifier)
            for pid in [process.processIdentifier] + agents { Darwin.kill(pid, SIGKILL) }
        } else {
            process.terminate()
        }
        while process.isRunning { try? await Task.sleep(for: .milliseconds(10)) }
        self.process = nil
        try? FileManager.default.removeItem(atPath: socket)
    }

    func children(of pid: Int32) -> [Int32] {
        let search = Process()
        search.executableURL = URL(fileURLWithPath: "/usr/bin/pgrep")
        search.arguments = ["-P", "\(pid)"]
        let output = Pipe()
        search.standardOutput = output
        guard (try? search.run()) != nil else { return [] }
        let found = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        search.waitUntilExit()
        return found.split(separator: "\n").compactMap { Int32($0) }
    }

    func remove() { try? FileManager.default.removeItem(at: folder) }

    /// Turns as an earlier daemon has stored them. Call it while none runs.
    func store(_ sql: String) throws { try sqlite(sql) }

    private func sqlite(_ sql: String) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        process.arguments = ["-bail", state.appendingPathComponent("history.db").path]
        let input = Pipe(), output = Pipe()
        process.standardInput = input
        process.standardError = output
        try process.run()
        input.fileHandleForWriting.write(Data(sql.utf8))
        try input.fileHandleForWriting.close()
        process.waitUntilExit()
        let said = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        guard process.terminationStatus == 0 else {
            throw NSError(domain: "sqlite3", code: 1, userInfo: [NSLocalizedDescriptionKey: said])
        }
    }
}
