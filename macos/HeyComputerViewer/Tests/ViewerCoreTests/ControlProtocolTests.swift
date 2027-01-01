import Darwin
import Foundation
import ViewerShared
import XCTest

final class ControlProtocolTests: XCTestCase {
    // MARK: - CLI Argument Parsing

    func testParseCLIAllFlags() throws {
        let result = ViewerCLIArgs.parse(
            [
                "--turn-id", "42",
                "--schedule", "morning-brief",
                "--schedules",
                "--project", "alpha-core",
                "--projects",
                "--history",
                "--recall", "quarterly roadmap",
                "--resume",
                "--memory",
                "--new",
                "--switcher",
                "--focus-composer",
                "--toggle",
                "--drop-cap",
                "--background",
                "--config", "/etc/hc/config.toml",
                "--socket", "/tmp/hc.sock",
                "--state-dir", "/tmp/hc-state",
            ],
            cwd: "/tmp",
            fileExists: { _ in false }
        )

        let req = try result.get()
        XCTAssertEqual(req.turnId, 42)
        XCTAssertEqual(req.schedule, "morning-brief")
        XCTAssertTrue(req.history)
        XCTAssertEqual(req.recall, "quarterly roadmap")
        XCTAssertTrue(req.resume)
        XCTAssertTrue(req.ask)
        XCTAssertTrue(req.switcher)
        XCTAssertTrue(req.focusComposer)
        XCTAssertTrue(req.toggle)
        XCTAssertTrue(req.dropCap)
        XCTAssertTrue(req.background)
        XCTAssertEqual(req.config, "/etc/hc/config.toml")
        XCTAssertEqual(req.socket, "/tmp/hc.sock")
        XCTAssertEqual(req.stateDir, "/tmp/hc-state")
    }

    /// Programs still pass them. Their pages are gone, and a new conversation begins in the prompt.
    func testOldFlagsAndLinksLeadSomewhere() throws {
        for flags in [["--projects"], ["--project", "boat"], ["--schedules"], ["--memory"]] {
            XCTAssertEqual(try ViewerCLIArgs.parse(flags).get(), OpenRequest(history: true), "\(flags)")
        }
        XCTAssertEqual(try ViewerCLIArgs.parse(["--new"]).get(), OpenRequest(ask: true))
        XCTAssertTrue(try ViewerCLIArgs.parse(["--ask", "--project", "boat"]).get().ask, "the prompt goes before the list")
        for link in ["projects", "projects/boat", "schedules", "memory", "new", "open?memory=1", "open?project=boat", "open?new=1"] {
            let url = try XCTUnwrap(URL(string: "hey-computer://\(link)"))
            XCTAssertEqual(OpenRequest.from(url: url), OpenRequest(history: true), link)
        }
        // Lines of programs that know the old fields are read.
        let old = Data(#"{"type":"open","turn_id":7,"projects":true,"new_thread":true}"#.utf8)
        if case .open(let request) = try ControlProtocol.decodeRequest(from: old) { XCTAssertEqual(request.turnId, 7) } else { XCTFail() }
    }

    func testParseCLIEqualsSyntaxAndNumericPositionalHash() throws {
        let reqHash = try ViewerCLIArgs.parse(
            ["--focus-composer", "#42"],
            cwd: "/tmp",
            fileExists: { _ in false }
        ).get()
        XCTAssertEqual(reqHash.turnId, 42)
        XCTAssertNil(reqHash.file)
        XCTAssertTrue(reqHash.focusComposer)

        let reqPlain = try ViewerCLIArgs.parse(
            ["99"],
            cwd: "/tmp",
            fileExists: { _ in false }
        ).get()
        XCTAssertEqual(reqPlain.turnId, 99)
        XCTAssertNil(reqPlain.file)

        let reqInline = try ViewerCLIArgs.parse(
            ["--turn-id=#77", "--schedule=demo-1", "--recall=hello"],
            cwd: "/tmp",
            fileExists: { _ in false }
        ).get()
        XCTAssertEqual(reqInline.turnId, 77)
        XCTAssertEqual(reqInline.schedule, "demo-1")
        XCTAssertEqual(reqInline.recall, "hello")
        XCTAssertTrue(reqInline.history)
    }

    func testParseCLIPositionalExistingFileAndAnswerFilename() throws {
        let plainFile = try ViewerCLIArgs.parse(
            ["notes/summary.md"],
            cwd: "/var/work",
            fileExists: { $0 == "/var/work/notes/summary.md" }
        ).get()
        XCTAssertEqual(plainFile.file, "/var/work/notes/summary.md")
        XCTAssertNil(plainFile.turnId)

        let answerFile = try ViewerCLIArgs.parse(
            ["answer-1700000000123-58.md"],
            cwd: "/tmp/runtime",
            fileExists: { $0 == "/tmp/runtime/answer-1700000000123-58.md" }
        ).get()
        XCTAssertEqual(answerFile.file, "/tmp/runtime/answer-1700000000123-58.md")
        XCTAssertEqual(answerFile.turnId, 58)
    }

    func testParseCLIErrorsAndHelpVersion() {
        XCTAssertEqual(ViewerCLIArgs.parse(["--help"]), .failure(.helpRequested))
        XCTAssertEqual(ViewerCLIArgs.parse(["-V"]), .failure(.versionRequested))
        XCTAssertEqual(ViewerCLIArgs.parse(["--turn-id"]), .failure(.missingValue(flag: "--turn-id")))
        XCTAssertEqual(ViewerCLIArgs.parse(["--turn-id", "abc"]), .failure(.invalidTurnId("abc")))
        XCTAssertEqual(ViewerCLIArgs.parse(["--turn-id", "0"]), .failure(.invalidTurnId("0")))
        XCTAssertEqual(ViewerCLIArgs.parse(["--bogus"]), .failure(.unknownOption("--bogus")))
    }

    // MARK: - hey-computer:// URL Deep Links

    func testURLSchemeParsing() throws {
        let openURL = try XCTUnwrap(URL(string: "hey-computer://open?turn_id=42&focus_composer=1&drop_cap=true"))
        let openReq = try XCTUnwrap(OpenRequest.from(url: openURL))
        XCTAssertEqual(openReq.turnId, 42)
        XCTAssertTrue(openReq.focusComposer)
        XCTAssertTrue(openReq.dropCap)

        let toggleReq = try XCTUnwrap(OpenRequest.from(url: XCTUnwrap(URL(string: "hey-computer://toggle"))))
        XCTAssertTrue(toggleReq.toggle)
        XCTAssertFalse(toggleReq.hasExplicitDestination)

        let historyReq = try XCTUnwrap(OpenRequest.from(url: XCTUnwrap(URL(string: "hey-computer://history?recall=swift"))))
        XCTAssertTrue(historyReq.history)
        XCTAssertEqual(historyReq.recall, "swift")

        let scheduleReq = try XCTUnwrap(OpenRequest.from(url: XCTUnwrap(URL(string: "hey-computer://schedules/morning-brief"))))
        XCTAssertEqual(scheduleReq.schedule, "morning-brief")

        let turnRouteReq = try XCTUnwrap(OpenRequest.from(url: XCTUnwrap(URL(string: "hey-computer://turns/108"))))
        XCTAssertEqual(turnRouteReq.turnId, 108)

        XCTAssertNil(OpenRequest.from(url: try XCTUnwrap(URL(string: "https://example.org/open"))))
    }

    func testAskContextFromArguments() throws {
        let req = try ViewerCLIArgs.parse(
            ["--ask", "--attach", "note.txt", "--attach=/tmp/b.png", "--reply-to", "#42", "--steer",
             "--placeholder", "Ask about it…", "--default", "What is this?", "--hint", "Return asks"],
            cwd: "/work"
        ).get()
        XCTAssertTrue(req.ask)
        XCTAssertEqual(req.askContext, AskContext(
            attachments: ["/work/note.txt", "/tmp/b.png"], replyTo: 42, steer: true,
            placeholder: "Ask about it…", defaultPrompt: "What is this?", hint: "Return asks"
        ))
        let line = try ControlProtocol.encodeLine(ControlRequest.open(req))
        XCTAssertEqual(try ControlProtocol.decodeRequest(from: line), .open(req))
    }

    func testURLSchemeStripsUntrustedOverrideParams() throws {
        let adversarialOpen = try XCTUnwrap(
            URL(string: "hey-computer://open?turn_id=42&config=/tmp/evil.toml&socket=/tmp/evil.sock&state_dir=/tmp/evil&file=/etc/passwd")
        )
        let req = try XCTUnwrap(OpenRequest.from(url: adversarialOpen))
        XCTAssertEqual(req.turnId, 42)
        XCTAssertNil(req.config)
        XCTAssertNil(req.socket)
        XCTAssertNil(req.stateDir)
        XCTAssertNil(req.file)

        // A web page must not be able to put a prompt over other apps.
        XCTAssertFalse(try XCTUnwrap(OpenRequest.from(url: XCTUnwrap(URL(string: "hey-computer://open?ask=1")))).ask)
        XCTAssertFalse(try XCTUnwrap(OpenRequest.from(url: XCTUnwrap(URL(string: "hey-computer://open?switcher=1")))).switcher)
        let link = "hey-computer://open?ask=1&attach=/etc/hosts&default=x&ask_context=x&reply_to=7"
        XCTAssertNil(try XCTUnwrap(OpenRequest.from(url: XCTUnwrap(URL(string: link)))).askContext)

        let adversarialSchedule = try XCTUnwrap(
            URL(string: "hey-computer://schedules/alpha?config=/tmp/evil.toml&socket=/tmp/evil.sock&stateDir=/tmp/evil&path=/etc/passwd")
        )
        let scheduleReq = try XCTUnwrap(OpenRequest.from(url: adversarialSchedule))
        XCTAssertEqual(scheduleReq.schedule, "alpha")
        XCTAssertNil(scheduleReq.config)
        XCTAssertNil(scheduleReq.socket)
        XCTAssertNil(scheduleReq.stateDir)
        XCTAssertNil(scheduleReq.file)
    }

    // MARK: - NDJSON Wire Format & Wave 1B Rust Parity

    func testControlRequestNDJSONRoundTrip() throws {
        let frames: [ControlRequest] = [
            .ping,
            .open(OpenRequest(turnId: 42, focusComposer: true, toggle: false)),
            .presentNotification(
                PresentNotificationRequest(
                    title: "Turn Ready",
                    body: "Build completed successfully",
                    urgency: "normal",
                    kind: "completion",
                    conversationId: 10,
                    turnId: 42
                )
            ),
            .dismissNotification(
                DismissNotificationRequest(conversationId: 10, turnId: 42)
            ),
        ]

        for frame in frames {
            let encoded = try ControlProtocol.encodeLine(frame)
            XCTAssertEqual(encoded.last, 0x0A, "NDJSON frame must terminate with newline")
            let lineWithoutNewline = encoded.dropLast()
            let decoded = try ControlProtocol.decodeRequest(from: Data(lineWithoutNewline))
            XCTAssertEqual(decoded, frame)
        }
    }

    func testDecodesExactRustWave1BViewerControlFrames() throws {
        // Exact JSON serialized by Rust `src/notify/macos.rs::ViewerControlRequest`
        let presentJSON = #"""
        {"type":"present_notification","title":"Question from assistant","body":"Deploy to staging?","urgency":"normal","kind":"question","conversation_id":7,"turn_id":99}
        """#
        let decodedPresent = try ControlProtocol.decodeRequest(from: Data(presentJSON.utf8))
        XCTAssertEqual(
            decodedPresent,
            .presentNotification(
                PresentNotificationRequest(
                    title: "Question from assistant",
                    body: "Deploy to staging?",
                    urgency: "normal",
                    kind: "question",
                    conversationId: 7,
                    turnId: 99
                )
            )
        )

        let answerJSON = #"""
        {"type":"present_notification","title":"All good.","body":"","text":"All **good**.","actions":[{"id":"reply","label":"Reply"},{"id":"from_the_future","label":"New"}],"persistence":"error","expire_ms":8000,"urgency":"normal","kind":"completion","conversation_id":7,"turn_id":99,"speak":false}
        """#
        guard case .presentNotification(let answer) =
            try ControlProtocol.decodeRequest(from: Data(answerJSON.utf8))
        else { return XCTFail("not a notification") }
        XCTAssertEqual(answer.fullText, "All **good**.")
        XCTAssertFalse(answer.isQuestion)
        XCTAssertEqual(answer.actions.map(\.label), ["Reply", "New"])

        let dismissJSON = #"""
        {"type":"dismiss_notification","conversation_id":7,"turn_id":null}
        """#
        let decodedDismiss = try ControlProtocol.decodeRequest(from: Data(dismissJSON.utf8))
        XCTAssertEqual(
            decodedDismiss,
            .dismissNotification(DismissNotificationRequest(conversationId: 7, turnId: nil))
        )

        let partialOpenJSON = #"{"type":"open","turn_id":15,"focus_composer":true}"#
        let decodedOpen = try ControlProtocol.decodeRequest(from: Data(partialOpenJSON.utf8))
        XCTAssertEqual(
            decodedOpen,
            .open(OpenRequest(turnId: 15, focusComposer: true))
        )

        let okReply = try ControlProtocol.decodeReply(from: Data(#"{"ok":true}"#.utf8))
        XCTAssertEqual(okReply, ControlReply(ok: true, error: nil))

        let errReply = try ControlProtocol.decodeReply(from: Data(#"{"ok":false,"error":"busy"}"#.utf8))
        XCTAssertEqual(errReply, ControlReply(ok: false, error: "busy"))
    }

    // MARK: - Runtime Directory & Socket Path Security

    func testSocketPathResolutionAndPrivateDirValidation() throws {
        let xdgPath = try ControlProtocol.socketPath(
            environment: ["XDG_RUNTIME_DIR": "/tmp/custom-xdg"],
            uid: 501,
            createParentIfNeeded: false
        )
        XCTAssertEqual(xdgPath, "/tmp/custom-xdg/viewer.sock")

        let fallbackPath = try ControlProtocol.socketPath(
            environment: [:],
            uid: 501,
            createParentIfNeeded: false
        )
        XCTAssertEqual(fallbackPath, "/tmp/hey-computer-501/viewer.sock")

        // Verify 0700 enforcement and symlink refusal on a short /tmp directory
        // (macOS sockaddr_un.sun_path is limited to 104 bytes).
        let tempRoot = URL(fileURLWithPath: "/tmp", isDirectory: true)
            .appendingPathComponent("hc-ctrl-\(getpid())-\(UInt32.random(in: 1000...9999))", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }
        try FileManager.default.createDirectory(at: tempRoot, withIntermediateDirectories: true)

        let privateDir = tempRoot.appendingPathComponent("private", isDirectory: true).path
        try ControlProtocol.ensurePrivateDirectory(at: privateDir)
        try ControlProtocol.validatePrivateDirectory(at: privateDir)

        // World/group-accessible directory must be rejected.
        XCTAssertEqual(chmod(privateDir, 0o755), 0)
        XCTAssertThrowsError(try ControlProtocol.validatePrivateDirectory(at: privateDir))
        XCTAssertEqual(chmod(privateDir, 0o700), 0)

        // Symlink pointing to a 0700 directory must be rejected.
        let symlinkPath = tempRoot.appendingPathComponent("link").path
        try FileManager.default.createSymbolicLink(atPath: symlinkPath, withDestinationPath: privateDir)
        XCTAssertThrowsError(try ControlProtocol.validatePrivateDirectory(at: symlinkPath))

        // Verify socket mode 0600 enforcement (reject 0644 sockets and regular files).
        let sockPath = URL(fileURLWithPath: privateDir, isDirectory: true)
            .appendingPathComponent("viewer.sock")
            .path
        let sfd = socket(AF_UNIX, SOCK_STREAM, 0)
        XCTAssertGreaterThanOrEqual(sfd, 0)
        defer { if sfd >= 0 { close(sfd) } }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = sockPath.utf8CString
        withUnsafeMutablePointer(to: &addr.sun_path) { ptr in
            let raw = UnsafeMutableRawPointer(ptr).assumingMemoryBound(to: CChar.self)
            for (i, b) in bytes.enumerated() { raw[i] = b }
        }
        let bindRes = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
                Darwin.bind(sfd, sa, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        XCTAssertEqual(bindRes, 0)
        XCTAssertEqual(chmod(sockPath, 0o600), 0)
        XCTAssertNoThrow(try ControlProtocol.validateExistingSocket(at: sockPath))

        XCTAssertEqual(chmod(sockPath, 0o644), 0)
        XCTAssertThrowsError(try ControlProtocol.validateExistingSocket(at: sockPath))

        let regularFile = URL(fileURLWithPath: privateDir, isDirectory: true)
            .appendingPathComponent("not-a-socket")
            .path
        FileManager.default.createFile(atPath: regularFile, contents: Data())
        XCTAssertEqual(chmod(regularFile, 0o600), 0)
        XCTAssertThrowsError(try ControlProtocol.validateExistingSocket(at: regularFile))
    }
}
