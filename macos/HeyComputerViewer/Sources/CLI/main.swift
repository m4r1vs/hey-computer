import Darwin
import Foundation
import ViewerShared

private func writeStderr(_ message: String) {
    if let data = "\(message)\n".data(using: .utf8) {
        FileHandle.standardError.write(data)
    }
}

private enum SocketExchangeError: Error, LocalizedError {
    case socketPathTooLong(String)
    case socketCreateFailed(Int32)
    case connectFailed(Int32)
    case writeFailed(Int32)
    case readFailed(Int32)
    case replyTooLong
    case unexpectedEOF
    case decodeFailed(String)

    var errorDescription: String? {
        switch self {
        case .socketPathTooLong(let path):
            return "Hey Computer control socket path exceeds sockaddr_un limit: \(path)"
        case .socketCreateFailed(let code):
            return "Failed to create Unix socket (errno \(code))"
        case .connectFailed(let code):
            return "Failed to connect to Hey Computer control socket (errno \(code))"
        case .writeFailed(let code):
            return "Failed to write Hey Computer control request (errno \(code))"
        case .readFailed(let code):
            return "Failed to read Hey Computer control reply (errno \(code))"
        case .replyTooLong:
            return "Hey Computer control reply exceeded \(ControlProtocol.maxReplyLineBytes) bytes"
        case .unexpectedEOF:
            return "Hey Computer control socket closed without reply"
        case .decodeFailed(let msg):
            return "Failed to decode Hey Computer control reply: \(msg)"
        }
    }
}

private func connectUnixSocket(path: String, timeoutMs: Int32) -> Result<Int32, SocketExchangeError> {
    let fd = socket(AF_UNIX, SOCK_STREAM, 0)
    guard fd >= 0 else {
        return .failure(.socketCreateFailed(errno))
    }

    var noSigPipe: Int32 = 1
    _ = setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &noSigPipe, socklen_t(MemoryLayout<Int32>.size))

    var tv = timeval(
        tv_sec: Int(timeoutMs / 1000),
        tv_usec: __darwin_suseconds_t((timeoutMs % 1000) * 1000)
    )
    _ = setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
    _ = setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

    var addr = sockaddr_un()
    addr.sun_family = sa_family_t(AF_UNIX)
    let pathBytes = path.utf8CString
    guard pathBytes.count <= MemoryLayout.size(ofValue: addr.sun_path) else {
        close(fd)
        return .failure(.socketPathTooLong(path))
    }

    withUnsafeMutablePointer(to: &addr.sun_path) { ptr in
        let raw = UnsafeMutableRawPointer(ptr).assumingMemoryBound(to: CChar.self)
        for (i, byte) in pathBytes.enumerated() {
            raw[i] = byte
        }
    }

    let addrLen = socklen_t(MemoryLayout<sockaddr_un>.size)
    let res = withUnsafePointer(to: &addr) { ptr in
        ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
            connect(fd, sa, addrLen)
        }
    }

    guard res == 0 else {
        let err = errno
        close(fd)
        return .failure(.connectFailed(err))
    }
    return .success(fd)
}

private func writeAll(fd: Int32, data: Data) -> Int32? {
    data.withUnsafeBytes { rawBuffer in
        guard let base = rawBuffer.baseAddress else { return nil }
        var sent = 0
        let total = rawBuffer.count
        while sent < total {
            let n = write(fd, base.advanced(by: sent), total - sent)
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
}

private func readLine(fd: Int32, maxBytes: Int) -> Result<Data, SocketExchangeError> {
    var buffer = Data()
    var chunk = [UInt8](repeating: 0, count: 4096)

    while buffer.count < maxBytes {
        let n = read(fd, &chunk, min(chunk.count, maxBytes - buffer.count))
        if n > 0 {
            if let newlineIdx = chunk[0..<n].firstIndex(of: 0x0A) {
                buffer.append(contentsOf: chunk[0..<newlineIdx])
                return .success(buffer)
            }
            buffer.append(contentsOf: chunk[0..<n])
        } else if n == 0 {
            if buffer.isEmpty {
                return .failure(.unexpectedEOF)
            }
            return .success(buffer)
        } else if errno == EINTR {
            continue
        } else {
            return .failure(.readFailed(errno))
        }
    }
    return .failure(.replyTooLong)
}

private func sendControlRequest(
    socketPath: String,
    request: ControlRequest,
    timeoutMs: Int32 = 3000
) -> Result<ControlReply, Error> {
    do {
        try ControlProtocol.validateExistingSocket(at: socketPath)
    } catch {
        return .failure(error)
    }

    let payload: Data
    do {
        payload = try ControlProtocol.encodeLine(request)
    } catch {
        return .failure(error)
    }

    let fd: Int32
    switch connectUnixSocket(path: socketPath, timeoutMs: timeoutMs) {
    case .success(let connected):
        fd = connected
    case .failure(let err):
        return .failure(err)
    }
    defer { close(fd) }

    if let writeErr = writeAll(fd: fd, data: payload) {
        return .failure(SocketExchangeError.writeFailed(writeErr))
    }

    switch readLine(fd: fd, maxBytes: ControlProtocol.maxReplyLineBytes) {
    case .failure(let err):
        return .failure(err)
    case .success(let line):
        do {
            let reply = try ControlProtocol.decodeReply(from: line)
            return .success(reply)
        } catch {
            return .failure(SocketExchangeError.decodeFailed(error.localizedDescription))
        }
    }
}

private func resolveAppExecutablePath(environment: [String: String]) -> String? {
    let fm = FileManager.default

    func executableFromCandidate(_ candidate: String) -> String? {
        let trimmed = candidate.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let expanded = (trimmed as NSString).expandingTildeInPath
        if expanded.hasSuffix(".app") {
            let inside = URL(fileURLWithPath: expanded, isDirectory: true)
                .appendingPathComponent("Contents/MacOS/Hey Computer")
                .path
            return fm.isExecutableFile(atPath: inside) ? inside : nil
        }
        return fm.isExecutableFile(atPath: expanded) ? expanded : nil
    }

    var candidates: [String] = []
    if let envApp = environment["HEY_COMPUTER_VIEWER_APP"], !envApp.isEmpty {
        candidates.append(envApp)
    }

    let argv0 = CommandLine.arguments.first ?? ""
    if !argv0.isEmpty {
        let exeURL = URL(fileURLWithPath: argv0).resolvingSymlinksInPath().standardizedFileURL
        let exeDir = exeURL.deletingLastPathComponent()
        let parentDir = exeDir.deletingLastPathComponent()

        // Nix profile / bundle layout: <prefix>/bin/hey-computer-viewer -> <prefix>/Applications/Hey Computer.app
        candidates.append(
            parentDir.appendingPathComponent("Applications/Hey Computer.app").path
        )
        candidates.append(
            exeDir.appendingPathComponent("Hey Computer.app").path
        )
        // Development SPM layout: .build/{debug,release}/HeyComputerViewer
        candidates.append(
            exeDir.appendingPathComponent("HeyComputerViewer").path
        )
    }

    candidates.append(
        URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true)
            .appendingPathComponent("Applications/Hey Computer.app")
            .path
    )
    candidates.append("/Applications/Hey Computer.app")

    for candidate in candidates {
        if let resolved = executableFromCandidate(candidate) {
            return resolved
        }
    }
    return nil
}

private func launchViewerApp(
    executablePath: String,
    request: OpenRequest,
    environment: [String: String]
) throws {
    var args = ["--background"]
    if let cfg = request.config, !cfg.isEmpty {
        args.append(contentsOf: ["--config", cfg])
    }
    if let sock = request.socket, !sock.isEmpty {
        args.append(contentsOf: ["--socket", sock])
    }
    if let stateDir = request.stateDir, !stateDir.isEmpty {
        args.append(contentsOf: ["--state-dir", stateDir])
    }

    let process = Process()
    process.executableURL = URL(fileURLWithPath: executablePath)
    process.arguments = args
    process.environment = environment
    process.standardInput = FileHandle.nullDevice
    process.standardOutput = FileHandle.nullDevice
    process.standardError = FileHandle.nullDevice
    try process.run()
}

private func runCLI() -> Int32 {
    signal(SIGPIPE, SIG_IGN)

    let rawArgs = Array(CommandLine.arguments.dropFirst())
    let openRequest: OpenRequest
    switch ViewerCLIArgs.parse(rawArgs) {
    case .success(let req):
        openRequest = req
    case .failure(.helpRequested):
        print(ViewerCLIArgs.helpText)
        return 0
    case .failure(.versionRequested):
        print(ViewerCLIArgs.versionText)
        return 0
    case .failure(let err):
        writeStderr("hey-computer-viewer: \(err.localizedDescription)")
        return 2
    }

    let env = ProcessInfo.processInfo.environment
    let socketPath: String
    do {
        socketPath = try ControlProtocol.socketPath(environment: env, createParentIfNeeded: false)
    } catch {
        writeStderr("hey-computer-viewer: \(error.localizedDescription)")
        return 1
    }

    // 1. Fast path: try sending directly to an already-running viewer instance.
    let initialResult: Result<ControlReply, Error>
    if openRequest.background && !openRequest.hasExplicitDestination {
        initialResult = sendControlRequest(socketPath: socketPath, request: .ping, timeoutMs: 500)
    } else {
        initialResult = sendControlRequest(socketPath: socketPath, request: .open(openRequest), timeoutMs: 3000)
    }

    if case .success(let reply) = initialResult {
        if reply.ok {
            return 0
        }
        writeStderr("hey-computer-viewer: \(reply.error ?? "Hey Computer rejected request")")
        return 1
    }

    // 2. Cold start: spawn the app with --background with inherited env, poll ping up to 3s.
    guard let appExecutable = resolveAppExecutablePath(environment: env) else {
        writeStderr(
            "hey-computer-viewer: Hey Computer app not found (set HEY_COMPUTER_VIEWER_APP or install Hey Computer.app)"
        )
        return 1
    }

    do {
        try launchViewerApp(executablePath: appExecutable, request: openRequest, environment: env)
    } catch {
        writeStderr("hey-computer-viewer: failed to launch \(appExecutable): \(error.localizedDescription)")
        return 1
    }

    let deadline = Date().addingTimeInterval(3.0)
    var ready = false
    while Date() < deadline {
        usleep(30_000) // 30ms poll interval
        if case .success(let pingReply) = sendControlRequest(
            socketPath: socketPath,
            request: .ping,
            timeoutMs: 250
        ), pingReply.ok {
            ready = true
            break
        }
    }

    guard ready else {
        writeStderr("hey-computer-viewer: timed out waiting for the control socket of Hey Computer at \(socketPath)")
        return 1
    }

    if openRequest.background && !openRequest.hasExplicitDestination {
        return 0
    }

    switch sendControlRequest(socketPath: socketPath, request: .open(openRequest), timeoutMs: 3000) {
    case .success(let reply):
        if reply.ok {
            return 0
        }
        writeStderr("hey-computer-viewer: \(reply.error ?? "Hey Computer rejected open request")")
        return 1
    case .failure(let err):
        writeStderr("hey-computer-viewer: \(err.localizedDescription)")
        return 1
    }
}

exit(runCLI())
