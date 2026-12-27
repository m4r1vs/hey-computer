import Darwin
import Foundation
import ViewerShared

public enum BridgeError: Error, LocalizedError, Sendable {
    case binaryNotFound
    case processNotRunning
    case processExited(status: Int32)
    case writeFailed(String)
    case remoteError(String)
    case decodingFailed(String)
    case timedOut(command: String)
    case shutdown

    public var errorDescription: String? {
        switch self {
        case .binaryNotFound:
            return "Could not locate `hey-computer` binary (set HEY_COMPUTER_BIN or add it to PATH)."
        case .processNotRunning:
            return "Hey Computer background helper is not running."
        case .processExited(let status):
            return "Hey Computer background helper exited unexpectedly (status \(status))."
        case .writeFailed(let detail):
            return "Failed to send command to Hey Computer helper: \(detail)"
        case .remoteError(let message):
            return message
        case .decodingFailed(let detail):
            return "Failed to decode response from Hey Computer helper: \(detail)"
        case .timedOut(let command):
            return "Hey Computer helper command `\(command)` timed out."
        case .shutdown:
            return "Hey Computer helper is shutting down."
        }
    }
}

public actor BridgeClient {
    private var configPath: String?
    private var socketPath: String?
    private var stateDir: String?
    private let binaryOverride: String?

    private var process: Process?
    private var hasSegments = false
    private var stdinWriteFd: Int32 = -1
    private var stdoutReaderTask: Task<Void, Never>?
    private var stderrReaderTask: Task<Void, Never>?
    private var restartTask: Task<Void, Never>?
    private var generation: UInt64 = 0
    private var onSpawn: (@MainActor @Sendable (UInt64) -> Void)?
    /// The owner is being told of the last process. No command goes to it before.
    private var announcement: Task<Void, Never>?
    private var isShuttingDown = false
    private var consecutiveFailures = 0
    private var startedAt: Date?

    private var nextRequestId: UInt64 = 1
    private var pending: [UInt64: CheckedContinuation<BridgeReply, Error>] = [:]
    private var eventSubscribers: [UUID: AsyncStream<BridgeEvent>.Continuation] = [:]

    public init(
        configPath: String? = nil,
        socketPath: String? = nil,
        stateDir: String? = nil,
        binaryOverride: String? = nil
    ) {
        self.configPath = configPath
        self.socketPath = socketPath
        self.stateDir = stateDir
        self.binaryOverride = binaryOverride
    }

    /// Locate `hey-computer` executable via `HEY_COMPUTER_BIN`, `$PATH`, and
    /// standard macOS Nix/Homebrew install directories.
    public nonisolated static func resolveBinary(
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> String? {
        let fm = FileManager.default

        if let explicit = environment["HEY_COMPUTER_BIN"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !explicit.isEmpty
        {
            let expanded = (explicit as NSString).expandingTildeInPath
            if fm.isExecutableFile(atPath: expanded) {
                return expanded
            }
        }

        var searchDirs: [String] = []
        if let pathEnv = environment["PATH"], !pathEnv.isEmpty {
            searchDirs.append(contentsOf: pathEnv.split(separator: ":").map(String.init))
        }

        let userName = NSUserName()
        let homeDir = NSHomeDirectory()
        searchDirs.append(contentsOf: [
            "/etc/profiles/per-user/\(userName)/bin",
            "\(homeDir)/.nix-profile/bin",
            "/run/current-system/sw/bin",
            "/opt/homebrew/bin",
            "/usr/local/bin",
        ])

        if let bundleExe = Bundle.main.executableURL {
            let macOSDir = bundleExe.deletingLastPathComponent()
            let contentsDir = macOSDir.deletingLastPathComponent()
            let appDir = contentsDir.deletingLastPathComponent()
            let appsDir = appDir.deletingLastPathComponent()
            let prefixDir = appsDir.deletingLastPathComponent()
            searchDirs.append(prefixDir.appendingPathComponent("bin").path)
            searchDirs.append(macOSDir.path)
        }

        var seen = Set<String>()
        for dir in searchDirs where !dir.isEmpty {
            guard seen.insert(dir).inserted else { continue }
            let candidate = URL(fileURLWithPath: dir, isDirectory: true)
                .appendingPathComponent("hey-computer")
                .path
            if fm.isExecutableFile(atPath: candidate) {
                return candidate
            }
        }
        return nil
    }

    /// `spawned` hears of every new process before it gets a command. Returns the number of the one that
    /// runs.
    func follow(_ spawned: @escaping @MainActor @Sendable (UInt64) -> Void) -> UInt64 {
        onSpawn = spawned
        return generation
    }

    /// Lets go of a stream, unless it has gone with its process. Another one can have that number now.
    func detach(stream: UInt64, of bridge: UInt64) async {
        guard bridge == generation, process?.isRunning == true else { return }
        _ = try? await send(command: "detach", fields: ["stream_id": .uint(stream)])
    }

    /// Subscribe to unsolicited async NDJSON events emitted by `viewer-bridge`.
    public func eventStream() -> AsyncStream<BridgeEvent> {
        let id = UUID()
        return AsyncStream<BridgeEvent> { continuation in
            self.eventSubscribers[id] = continuation
            continuation.onTermination = { [weak self] _ in
                Task {
                    await self?.removeEventSubscriber(id)
                }
            }
        }
    }

    private func removeEventSubscriber(_ id: UUID) {
        eventSubscribers.removeValue(forKey: id)
    }

    private func broadcast(_ event: BridgeEvent) {
        for continuation in eventSubscribers.values {
            continuation.yield(event)
        }
    }

    /// Update `--config` / `--socket` / `--state-dir` overrides and restart if changed.
    public func reconfigure(configPath: String?, socketPath: String?, stateDir: String?) async {
        let normalizedConfig = configPath?.isEmpty == false ? configPath : nil
        let normalizedSocket = socketPath?.isEmpty == false ? socketPath : nil
        let normalizedStateDir = stateDir?.isEmpty == false ? stateDir : nil

        let changed =
            (normalizedConfig != nil && normalizedConfig != self.configPath)
            || (normalizedSocket != nil && normalizedSocket != self.socketPath)
            || (normalizedStateDir != nil && normalizedStateDir != self.stateDir)

        if let cfg = normalizedConfig { self.configPath = cfg }
        if let sock = normalizedSocket { self.socketPath = sock }
        if let dir = normalizedStateDir { self.stateDir = dir }

        if changed && process != nil {
            await restartNow()
        }
    }

    /// Start the `hey-computer viewer-bridge` child process if not already running.
    public func start() throws {
        guard !isShuttingDown else { throw BridgeError.shutdown }
        if let proc = process, proc.isRunning, stdinWriteFd >= 0 {
            return
        }
        restartTask?.cancel()
        restartTask = nil
        try spawnChildProcess()
    }

    /// Gracefully shut down the bridge child process and fail any in-flight requests.
    public func stop() {
        isShuttingDown = true
        restartTask?.cancel()
        restartTask = nil
        teardownProcess(failPendingWith: BridgeError.shutdown)
        for continuation in eventSubscribers.values {
            continuation.finish()
        }
        eventSubscribers.removeAll()
    }

    /// Send an NDJSON command and await its correlated reply payload.
    public func send(
        command type: String,
        fields: [String: AnyCodable] = [:],
        timeout: Duration = .seconds(30)
    ) async throws -> AnyCodable? {
        guard !isShuttingDown else { throw BridgeError.shutdown }
        try start()
        if let announcement {
            let announced = generation
            await announcement.value
            if announced == generation { self.announcement = nil }
        }

        let requestId = nextRequestId
        nextRequestId &+= 1
        if nextRequestId == 0 { nextRequestId = 1 }

        let envelope = BridgeRequestEnvelope.command(id: requestId, type: type, fields: fields)
        let encoded = try encodeNDJSONLine(envelope)

        let reply: BridgeReply = try await withCheckedThrowingContinuation { continuation in
            pending[requestId] = continuation

            do {
                try writeToStdin(encoded)
            } catch {
                if let failed = pending.removeValue(forKey: requestId) {
                    failed.resume(throwing: error)
                }
                return
            }

            Task { [weak self] in
                try? await Task.sleep(for: timeout)
                await self?.timeoutPending(id: requestId, command: type)
            }
        }

        if reply.ok {
            consecutiveFailures = 0
            return reply.data
        } else {
            throw BridgeError.remoteError(reply.error ?? "Hey Computer helper command `\(type)` failed")
        }
    }

    /// Send an NDJSON command and decode `reply.data` into `T`.
    public func send<T: Decodable>(
        command type: String,
        fields: [String: AnyCodable] = [:],
        as responseType: T.Type,
        timeout: Duration = .seconds(30)
    ) async throws -> T {
        let data = try await send(command: type, fields: fields, timeout: timeout)
        guard let payload = data else {
            throw BridgeError.decodingFailed("Missing data payload for `\(type)`")
        }
        do {
            return try payload.decode(responseType)
        } catch {
            throw BridgeError.decodingFailed("`\(type)` -> \(T.self): \(error.localizedDescription)")
        }
    }

    // MARK: - Child Process Lifecycle

    /// Starts the child process again if it was started without what the native view needs, and says so.
    func provideSegments() async -> Bool {
        guard process != nil, !hasSegments, NativeConversation.isOn else { return false }
        await restartNow()
        return true
    }

    private func restartNow() async {
        teardownProcess(failPendingWith: BridgeError.processExited(status: 0))
        guard !isShuttingDown else { return }
        do {
            try spawnChildProcess()
        } catch {
            scheduleRestart()
        }
    }

    private func spawnChildProcess() throws {
        let env = ProcessInfo.processInfo.environment
        let binaryPath: String
        if let override = binaryOverride, FileManager.default.isExecutableFile(atPath: override) {
            binaryPath = override
        } else if let found = Self.resolveBinary(environment: env) {
            binaryPath = found
        } else {
            throw BridgeError.binaryNotFound
        }

        var args: [String] = []
        if let cfg = configPath, !cfg.isEmpty {
            args.append(contentsOf: ["--config", cfg])
        }
        if let sock = socketPath, !sock.isEmpty {
            args.append(contentsOf: ["--socket", sock])
        }
        args.append("viewer-bridge")

        let stdinPipe = Pipe()
        let stdoutPipe = Pipe()
        let stderrPipe = Pipe()

        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: binaryPath)
        proc.arguments = args
        proc.environment = NativeConversation.environment(env)
        hasSegments = NativeConversation.isOn
        proc.standardInput = stdinPipe
        proc.standardOutput = stdoutPipe
        proc.standardError = stderrPipe

        generation &+= 1
        let currentGen = generation

        proc.terminationHandler = { [weak self] terminated in
            let status = terminated.terminationStatus
            Task {
                await self?.handleProcessExit(generation: currentGen, status: status)
            }
        }

        try proc.run()
        announcement = Task { @MainActor [onSpawn] in onSpawn?(currentGen) }

        // Duplicate read/write FDs so our tasks own them cleanly and independently of Pipe ARC.
        let writeFd = dup(stdinPipe.fileHandleForWriting.fileDescriptor)
        let stdoutReadFd = dup(stdoutPipe.fileHandleForReading.fileDescriptor)
        let stderrReadFd = dup(stderrPipe.fileHandleForReading.fileDescriptor)

        var noSigPipe: Int32 = 1
        if writeFd >= 0 {
            _ = setsockopt(writeFd, SOL_SOCKET, SO_NOSIGPIPE, &noSigPipe, socklen_t(MemoryLayout<Int32>.size))
        }

        // Close parent ends of pipes immediately (we hold dup'd fds for stdin/stdout/stderr).
        try? stdinPipe.fileHandleForReading.close()
        try? stdinPipe.fileHandleForWriting.close()
        try? stdoutPipe.fileHandleForWriting.close()
        try? stdoutPipe.fileHandleForReading.close()
        try? stderrPipe.fileHandleForWriting.close()
        try? stderrPipe.fileHandleForReading.close()

        self.process = proc
        self.stdinWriteFd = writeFd
        self.startedAt = Date()

        self.stdoutReaderTask = Task.detached(priority: .userInitiated) { [weak self] in
            defer {
                if stdoutReadFd >= 0 { close(stdoutReadFd) }
            }
            guard stdoutReadFd >= 0 else { return }
            var pendingBytes = Data()
            var chunk = [UInt8](repeating: 0, count: 16_384)
            while !Task.isCancelled {
                let n = Darwin.read(stdoutReadFd, &chunk, chunk.count)
                if n > 0 {
                    pendingBytes.append(contentsOf: chunk[0..<n])
                    while let nlIndex = pendingBytes.firstIndex(of: 0x0A) {
                        let line = Data(pendingBytes[pendingBytes.startIndex..<nlIndex])
                        pendingBytes.removeSubrange(pendingBytes.startIndex...nlIndex)
                        if !line.isEmpty {
                            await self?.handleStdoutLine(line, generation: currentGen)
                        }
                    }
                } else if n == 0 {
                    if !pendingBytes.isEmpty {
                        let remaining = pendingBytes
                        pendingBytes.removeAll(keepingCapacity: false)
                        await self?.handleStdoutLine(remaining, generation: currentGen)
                    }
                    break
                } else if errno == EINTR {
                    continue
                } else {
                    break
                }
            }
        }

        // Drain stderr so child never deadlocks if tracing logs are written there.
        self.stderrReaderTask = Task.detached(priority: .utility) {
            defer {
                if stderrReadFd >= 0 { close(stderrReadFd) }
            }
            guard stderrReadFd >= 0 else { return }
            var buf = [UInt8](repeating: 0, count: 4096)
            while !Task.isCancelled {
                let n = Darwin.read(stderrReadFd, &buf, buf.count)
                if n > 0 {
                    continue
                } else if n < 0 && errno == EINTR {
                    continue
                } else {
                    break
                }
            }
        }
    }

    private func teardownProcess(failPendingWith error: Error) {
        stdoutReaderTask?.cancel()
        stdoutReaderTask = nil
        stderrReaderTask?.cancel()
        stderrReaderTask = nil

        if stdinWriteFd >= 0 {
            close(stdinWriteFd)
            stdinWriteFd = -1
        }
        if let proc = process {
            proc.terminationHandler = nil
            if proc.isRunning {
                proc.terminate()
            }
            process = nil
        }

        let inFlight = pending
        pending.removeAll()
        for continuation in inFlight.values {
            continuation.resume(throwing: error)
        }
    }

    private func handleStdoutLine(_ lineData: Data, generation gen: UInt64) {
        guard gen == self.generation else { return }
        do {
            let incoming = try JSONDecoder().decode(BridgeIncomingLine.self, from: lineData)
            switch incoming {
            case .reply(let reply):
                if let continuation = pending.removeValue(forKey: reply.id) {
                    continuation.resume(returning: reply)
                }
            case .event(var event):
                event.bridge = gen
                broadcast(event)
            }
        } catch {
            // Ignore malformed non-JSON lines defensively (e.g. accidental stdout noise)
        }
    }

    private func handleProcessExit(generation gen: UInt64, status: Int32) {
        guard gen == self.generation else { return }

        let lifetime = startedAt.map { Date().timeIntervalSince($0) } ?? 0
        if lifetime > 5.0 {
            consecutiveFailures = 0
        }

        teardownProcess(failPendingWith: BridgeError.processExited(status: status))

        guard !isShuttingDown else { return }
        consecutiveFailures += 1
        broadcast(
            BridgeEvent(
                event: "bridge_disconnected",
                streamId: nil,
                data: .object(["status": .int(Int64(status))])
            )
        )
        scheduleRestart()
    }

    private func scheduleRestart() {
        guard !isShuttingDown else { return }
        restartTask?.cancel()
        let exponent = Double(max(0, min(consecutiveFailures - 1, 6)))
        let delaySecs = min(0.25 * pow(2.0, exponent), 10.0)

        restartTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(delaySecs))
            guard !Task.isCancelled else { return }
            await self?.attemptScheduledRestart()
        }
    }

    private func attemptScheduledRestart() {
        guard !isShuttingDown, process == nil else { return }
        do {
            try spawnChildProcess()
        } catch {
            consecutiveFailures += 1
            scheduleRestart()
        }
    }

    private func timeoutPending(id: UInt64, command: String) {
        if let continuation = pending.removeValue(forKey: id) {
            continuation.resume(throwing: BridgeError.timedOut(command: command))
        }
    }

    private func encodeNDJSONLine(_ envelope: BridgeRequestEnvelope) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.withoutEscapingSlashes]
        var data = try encoder.encode(envelope)
        data.append(0x0A)
        return data
    }

    private func writeToStdin(_ data: Data) throws {
        guard stdinWriteFd >= 0 else {
            throw BridgeError.processNotRunning
        }
        let fd = stdinWriteFd
        let writeError: Int32? = data.withUnsafeBytes { rawBuffer in
            guard let base = rawBuffer.baseAddress else { return nil }
            var sent = 0
            let total = rawBuffer.count
            while sent < total {
                let n = Darwin.write(fd, base.advanced(by: sent), total - sent)
                if n > 0 {
                    sent += n
                } else if n < 0 && errno == EINTR {
                    continue
                } else {
                    return errno
                }
            }
            return nil
        }

        if let code = writeError {
            throw BridgeError.writeFailed("errno \(code)")
        }
    }
}
