import AppKit
import SwiftUI
@testable import HeyComputerViewer
@testable import ViewerCards
@testable import ViewerConversation
@testable import ViewerMarkdown
@testable import ViewerShared
@preconcurrency import WebKit
import XCTest

/// The whole way: a daemon, the real bridge, the
/// app's state and the view, in a window that nobody sees.
@MainActor
final class NativeConversationTests: XCTestCase {
    /// See `ConversationStage` in the tests of the view.
    private final class FarWindow: NSWindow {
        override var screen: NSScreen? { NSScreen.screens.first }
        override var occlusionState: NSWindow.OcclusionState { .visible }
        override var canBecomeKey: Bool { false }
        override var canBecomeMain: Bool { false }
        override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
    }

    private var daemon: ScratchDaemon!
    private var window: FarWindow?
    private var state: AppState!
    private var model: ConversationModel { state.conversation }
    private var view: ConversationView { model.view }

    // MARK: The agent

    private static let answer = (1...12).map {
        "## Part \($0)\n\nThe ferry to the island leaves from the **north quay** at \($0) o'clock. It takes the long way when the wind is from the west, and *nobody* minds.\n\n- a rope\n- a lamp\n\n"
    }

    /// The daemon keeps a short beginning back, which could be a remark on the next step.
    private static let writing = "Writing the calendar.\n\nThe first block is there, and so is the second. The note of the day has the tasks that were ticked, in their order:\n\n- the exporter\n- the walk\n\nThere is more in the calendar of the week, but none of it is for today, and all of it can wait until the first two are done. "

    private static func fixture(_ name: String) throws -> [String: Any] {
        let file = URL(fileURLWithPath: #filePath)
            .appendingPathComponent("../../../../../tests/fixtures/widgets/expand/\(name).json").standardizedFileURL
        let all = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any])
        return try XCTUnwrap(all["input"] as? [String: Any])
    }

    private static func shows(_ id: String, _ fixture: String) throws -> [String: Any] {
        var arguments = try Self.fixture(fixture)
        arguments["id"] = id
        return ["permission": ["server": "mcp-ui", "command": "show_widget", "arguments": arguments]]
    }

    static func script() throws -> [String: Any] {
        try [
            "turns": [
                ["match": "Confirm and activate my Day Plan", "steps": [
                    ["chunk": writing], ["sleep_ms": 3000], ["chunk": "The plan is active."],
                ]],
                ["match": "my morning brief", "steps": [
                    shows("plan", "day_plan"), shows("album", "album_of_the_day"),
                    ["chunk": "# Good morning\n\nA calm day.\n\n::widget[plan]\n\n## Music\n\n"], ["sleep_ms": 100],
                    ["chunk": "::widget[album]\n\nHave a good one."],
                ]],
                ["match": "tell me of the ferry", "steps": answer.flatMap { part -> [[String: Any]] in
                    stride(from: 0, to: part.count, by: 24).flatMap { start -> [[String: Any]] in
                        let from = part.index(part.startIndex, offsetBy: start)
                        let to = part.index(from, offsetBy: 24, limitedBy: part.endIndex) ?? part.endIndex
                        return [["chunk": String(part[from..<to])], ["sleep_ms": 12]]
                    }
                }],
                ["match": "take your time", "steps": [["chunk": "First. " + writing], ["sleep_ms": 2500], ["chunk": "Second."]]],
                ["match": "never end", "steps": [["chunk": "It goes on. " + writing], "hang"]],
                ["match": "and then", "steps": [["chunk": "The follow-up is answered."]]],
            ],
            "default": ["echo"],
        ]
    }

    // MARK: The app

    override func setUp() async throws {
        daemon = try ScratchDaemon(script: Self.script())
        try await daemon.start()
    }

    override func tearDown() async throws {
        UserDefaults.standard.removeObject(forKey: "nativeConversationPlace")
        await quit()
        if let daemon {
            await daemon.stop()
            if testRun?.totalFailureCount == 0 { daemon.remove() } else { print("kept: \(daemon.folder.path)") }
        }
    }

    private func quit() async {
        window?.close()
        window = nil
        await state?.bridge.stop()
        state = nil
    }

    private func launch(isPrompt: Bool = false) async {
        NSApplication.shared.setActivationPolicy(.prohibited)
        state = AppState(bridge: BridgeClient(
            configPath: daemon.config, socketPath: daemon.socket, stateDir: daemon.state.path, binaryOverride: daemon.binary
        ), isPrompt: isPrompt)
        let size = NSSize(width: 900, height: 900)
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        let window = FarWindow(
            contentRect: NSRect(origin: NSPoint(x: screens.minX - 40_000, y: screens.minY - 40_000), size: size),
            styleMask: [.borderless], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        window.ignoresMouseEvents = true
        window.sharingType = .none
        window.collectionBehavior = [.transient, .ignoresCycle, .fullScreenNone]
        window.contentView = NSView(frame: NSRect(origin: .zero, size: size))
        self.window = window
        showView()
        window.orderBack(nil)
        await state.boot()
        XCTAssertTrue(state.isBooted, state.toasts.map(\.message).joined(separator: "\n"))
    }

    private func showView() {
        view.pool.onCreate = { page in
            let selector = NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")
            guard page.responds(to: selector), let method = page.method(for: selector) else { return }
            unsafeBitCast(method, to: (@convention(c) (AnyObject, Selector, Bool) -> Void).self)(page, selector, false)
        }
        guard let content = window?.contentView else { return }
        content.subviews.forEach { $0.removeFromSuperview() }
        view.frame = content.bounds
        content.addSubview(view)
    }

    private var turns: [ConversationTurn] {
        model.state.items.compactMap { if case .turn(let turn) = $0 { turn } else { nil } }
    }

    private func until(
        _ what: String, timeout: TimeInterval = 20, file: StaticString = #filePath, line: UInt = #line, _ isTrue: () -> Bool
    ) async throws {
        let end = Date(timeIntervalSinceNow: timeout)
        while Date.now < end {
            if isTrue() { return }
            try? await Task.sleep(for: .milliseconds(5))
        }
        XCTFail("not in \(timeout) s: \(what)\n" + turns.map {
            "\($0.turn.turnId ?? 0) \($0.turn.status) stream \(String(describing: $0.stream?.owner)) \($0.turn.markdown.prefix(80))"
        }.joined(separator: "\n") + "\n\(String(describing: model.state.need)) \(state.toasts.map(\.message))", file: file, line: line)
        // The rest would only say the same.
        throw CancellationError()
    }

    /// The last turn is over, for the view and for the composer.
    private func untilDone(_ count: Int, file: StaticString = #filePath, line: UInt = #line) async throws {
        try await until("\(count) turns are done", file: file, line: line) {
            self.turns.count == count && self.turns.allSatisfy { $0.turn.status == "completed" && $0.stream == nil }
                && !self.state.isStreaming && self.state.page.stream == nil && self.model.state.need == nil
        }
        try await until("everything in sight has painted", file: file, line: line) { self.view.blank == 0 }
    }

    private func ask(_ text: String) async {
        state.composerText = text
        await state.sendPrompt()
    }

    // MARK: The way of a morning

    func testABriefItsPlanAndQuestionsAfterIt() async throws {
        await launch()
        await ask("my morning brief")
        try await untilDone(1)
        XCTAssertEqual(turns[0].turn.widgets.map(\.id), ["plan", "album"])
        XCTAssertEqual(turns[0].segments?.count, 5)

        // Another launch finds it as it was.
        await quit()
        await launch()
        await state.selectTurn(1)
        try await untilDone(1)
        let brief = turns[0]
        XCTAssertEqual(brief.segments?.count, 5)

        // The button of the plan. What is typed meanwhile waits for its turn.
        let press = Task { try await self.activate(brief) }
        var rounds = 0
        while !state.isCardStarting, rounds < 1000 {
            await Task.yield()
            rounds += 1
        }
        XCTAssertTrue(state.isCardStarting)
        await ask("tell me of the ferry")
        await state.queuePrompt()
        XCTAssertEqual(state.composerText, "tell me of the ferry")
        XCTAssertFalse(state.isStreaming)
        try await press.value
        XCTAssertFalse(state.isCardStarting)
        XCTAssertTrue(state.isStreaming)
        state.composerText = ""
        XCTAssertEqual(turns.count, 2)
        try await until("it streams") { self.turns.last?.turn.markdown.hasPrefix("Writing the") == true && self.turns.last?.stream != nil }
        try await untilDone(2)
        XCTAssertEqual(turns[1].turn.markdown, Self.writing + "The plan is active.")
        XCTAssertEqual(turns[0].turn.widgets[0].view?["state"]?.stringValue, "done")
        XCTAssertEqual(turns[0].key, brief.key)

        // A question of one's own, in the same conversation.
        await ask("tell me of the ferry")
        XCTAssertTrue(state.isStreaming)
        try await until("it streams") { (self.turns.last?.turn.markdown.count ?? 0) > 100 && self.turns.last?.stream != nil }
        try await untilDone(3)
        XCTAssertEqual(turns[2].turn.markdown.trimmingCharacters(in: .whitespacesAndNewlines),
                       Self.answer.joined().trimmingCharacters(in: .whitespacesAndNewlines))

        // The store has the same.
        let live = turns.map(\.turn.markdown)
        await state.selectTurn(3)
        try await untilDone(3)
        XCTAssertEqual(turns.map(\.turn.markdown), live)
    }

    private func activate(_ brief: ConversationTurn) async throws {
        let plan = brief.turn.widgets[0]
        var confirm: CardNode?
        plan.card?.walk { if $0.name == "confirm" { confirm = $0 } }
        let action = try XCTUnwrap(confirm?.action)
        let outcome = await model.cards.perform(
            CardRequest(control: "confirm", action: action, values: [:], rev: plan.rev), on: plan, turn: brief.turn.turnId
        )
        XCTAssertEqual(outcome, .accepted)
    }

    private var planState: String? { turns.first?.turn.widgets.first?.view?["state"]?.stringValue }

    func testAThreadThatIsOpenedWhileItsPlanIsActivated() async throws {
        await launch()
        await ask("my morning brief")
        try await untilDone(1)
        try await activate(turns[0])
        await quit()

        await launch()
        await state.selectTurn(1)
        try await until("it is attached to") { self.turns.last?.stream?.owner != nil && self.turns.count == 2 }
        XCTAssertEqual(planState, "active")
        // Nobody wrote what the card has sent.
        func prompts() -> Int { view.blocks.count { $0.id == .init(item: turns[1].key, part: .prompt) } }
        XCTAssertEqual(turns[1].turn.hidePrompt, true)
        XCTAssertEqual(prompts(), 0)
        try await untilDone(2)
        XCTAssertEqual(prompts(), 0)
        XCTAssertEqual(planState, "done")
        XCTAssertEqual(turns[1].turn.markdown, Self.writing + "The plan is active.")
    }

    // MARK: Another thread meanwhile

    /// The conversation that the next message goes to.
    private func conversation(after text: String) async throws -> UInt64? {
        await ask(text)
        try await until("\(text) has an answer") { !self.state.isStreaming && self.state.page.stream == nil }
        let turn = try XCTUnwrap(state.lastTurnId)
        let thread = try await state.bridge.send(command: "load_thread", fields: ["turn_id": .uint(turn)], as: ViewerThread.self)
        XCTAssertEqual(thread.turns.last?.prompt, text)
        return thread.primaryConversationId
    }

    func testAMessageGoesToTheThreadOnScreen() async throws {
        await launch()
        await ask("my morning brief")
        try await until("the first is there") { !self.state.isStreaming && self.state.lastTurnId != nil }
        let first = try XCTUnwrap(state.lastTurnId)
        state.startNewThread()
        await ask("something else")
        try await until("the second is there") { !self.state.isStreaming && self.state.lastTurnId != nil }
        let second = try XCTUnwrap(state.lastTurnId)
        XCTAssertNotEqual(first, second)
        func begins(_ stream: String, _ turn: UInt64) {
            state.handleBridgeEvent(BridgeEvent(event: "stream_start", streamId: stream, data: [
                "turnId": .uint(turn), "conversationId": .uint(first), "prompt": "Confirm", "localId": .string("stream-\(stream)"),
            ]))
        }

        // A turn of the first thread begins while the second one is loaded, and another one after.
        await state.selectTurn(first)
        let open = Task { await state.selectTurn(second) }
        while !state.isLoading { await Task.yield() }
        begins("998", 9_000)
        await open.value
        XCTAssertEqual(state.lastTurnId, second)
        begins("999", 9_001)
        XCTAssertEqual(state.lastTurnId, second)
        XCTAssertFalse(state.isStreaming)
        XCTAssertEqual(turns.map(\.turn.turnId), [second])

        // A reply to the first one, from a notification.
        await state.sendPromptText("and then", to: .turn(first))
        try await untilDone(2)
        XCTAssertEqual(turns.first?.turn.turnId, first)
        XCTAssertTrue(turns[1].turn.markdown.contains("The follow-up is answered."))

        // The same with the real order of things, whatever it is: asked there, and at once here.
        for delay in [0, 2, 10, 40] {
            await state.selectTurn(first)
            try await until("nothing runs") { !self.state.isStreaming }
            let press = Task { await self.ask("take your time") }
            while !state.isStreaming { await Task.yield() }
            try await Task.sleep(for: .milliseconds(delay))
            await state.selectTurn(second)
            await press.value
            let conversation = try await conversation(after: "and now \(delay)?")
            XCTAssertEqual(conversation, second, "\(delay)")
            try await Task.sleep(for: .milliseconds(3_000))
            XCTAssertFalse(state.isStreaming)
            let again = try await self.conversation(after: "and later \(delay)?")
            XCTAssertEqual(again, second, "\(delay)")
        }
    }

    func testTheWindowOpensWhereTheReaderWas() async throws {
        await daemon.stop()
        try store(40) { _ in [] }
        try await daemon.start()
        await launch()
        await state.selectTurn(40)
        try await untilDone(40)
        view.scroll(to: .turn(21))
        let clip = view.scrollView.contentView
        clip.scroll(to: NSPoint(x: 0, y: clip.bounds.minY + 90))
        try await Task.sleep(for: .milliseconds(1_500))
        let place = try XCTUnwrap(view.readingPlace)
        XCTAssertEqual(place.turn, 21)
        await quit()

        await launch()
        await state.handleOpenRequest(OpenRequest(resume: true))
        try await untilDone(40)
        XCTAssertEqual(view.readingPlace?.turn, 21)
        XCTAssertEqual(view.readingPlace?.offset ?? 0, place.offset, accuracy: 2)
    }

    func testAFollowUpThatWaitsAndStop() async throws {
        await launch()
        await ask("take your time")
        try await until("it streams") { self.turns.last?.turn.markdown.contains("First") == true }
        state.composerText = "and then"
        await state.queuePrompt()
        try await until("it waits") { self.turns.first?.queued.count == 1 }
        try await until("the follow-up has an answer") {
            self.turns.contains { $0.turn.markdown.contains("The follow-up is answered.") } && !self.state.isStreaming
        }
        try await until("nothing is open") { self.model.state.need == nil && self.turns.allSatisfy { $0.stream == nil } }
        XCTAssertEqual(turns[0].turn.markdown, "First. " + Self.writing + "Second.")
        let count = turns.count

        await ask("never end")
        try await until("it streams") { self.turns.last?.turn.markdown.contains("It goes on") == true }
        await state.cancelActiveStream()
        try await until("it has stopped") { self.turns.last?.turn.status == "cancelled" && !self.state.isStreaming }
        XCTAssertEqual(turns.count, count + 1)

        // Another conversation and back, while a turn runs.
        await ask("take your time")
        try await until("it streams") { self.turns.last?.turn.markdown.contains("First") == true }
        let turn = try XCTUnwrap(turns.last?.turn.turnId)
        state.startNewThread()
        try await until("the page is empty") { self.turns.isEmpty }
        await state.selectTurn(turn)
        try await until("it is over") { self.turns.last?.turn.markdown == "First. " + Self.writing + "Second." && self.turns.last?.stream == nil && !self.state.isStreaming }
        // A thread has no cancelled turns, unless it is opened with one.
        XCTAssertEqual(turns.count, count + 1)
    }

    func testTheDaemonStartsAgainInTheMiddle() async throws {
        await launch()
        await ask("my morning brief")
        try await untilDone(1)
        for kill in [false, true] {
            await ask("never end")
            try await until("it streams") { self.turns.last?.turn.markdown.contains("It goes on") == true }
            await daemon.stop(kill: kill)
            try await Task.sleep(for: .milliseconds(700))
            try await daemon.start()
            try await until("the turn is over") {
                self.turns.last?.stream == nil && self.turns.last?.turn.status != "running" && !self.state.isStreaming
                    && self.model.state.need == nil
            }
        }
        let count = turns.count
        await ask("tell me of the ferry")
        try await until("a new answer comes") {
            self.turns.last?.turn.status == "completed" && self.turns.last?.turn.markdown.contains("Part 12") == true && !self.state.isStreaming
        }
        XCTAssertEqual(turns.count, count + 1)
    }

    private func killBridge() throws {
        let bridges = daemon.children(of: ProcessInfo.processInfo.processIdentifier).filter { pid in
            let ps = Process()
            ps.executableURL = URL(fileURLWithPath: "/bin/ps")
            ps.arguments = ["-o", "command=", "-p", "\(pid)"]
            let output = Pipe()
            ps.standardOutput = output
            guard (try? ps.run()) != nil else { return false }
            let command = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            ps.waitUntilExit()
            return command.contains(daemon.config) && command.contains("viewer-bridge")
        }
        XCTAssertEqual(bridges.count, 1)
        for pid in bridges { Darwin.kill(pid, SIGKILL) }
    }

    func testTheBridgeDiesInTheMiddleAndTheReaderGoesOn() async throws {
        await launch()
        for _ in 0..<2 {
            await ask("never end")
            try await until("it streams") { self.turns.last?.turn.markdown.contains("It goes on") == true }
            let running = try XCTUnwrap(state.runningTurn)
            try killBridge()
            try await Task.sleep(for: .milliseconds(900))
            state.startNewThread()
            for (index, text) in ["my morning brief", "tell me of the ferry"].enumerated() {
                await ask(text)
                try await untilDone(index + 1)
            }
            XCTAssertTrue(turns[1].turn.markdown.contains("Part 12"))
            await state.cancelActiveStream(conversationId: running)
        }
    }

    // MARK: The prompt

    func testThePromptGrowsWithItsThreadAndForgetsIt() async throws {
        await launch(isPrompt: true)
        XCTAssertFalse(state.hasThread)
        await ask("take your time")
        try await untilDone(1)
        XCTAssertTrue(state.hasThread)
        XCTAssertEqual(state.pageHeight, view.contentHeight)
        view.setInsets(top: 18, bottom: 14)
        let own = state.pageHeight
        XCTAssertGreaterThan(own, 200)
        // In its own place, where the view is without a window and without a size for a moment.
        for index in 0..<4 {
            let presentation = PromptPresentation()
            presentation.isOpen = true
            show(PromptView(appState: state, presentation: presentation), isDark: index % 2 == 1)
            try await untilPainted(model)
            try await Task.sleep(for: .milliseconds(300))
            XCTAssertEqual(state.pageHeight, own, accuracy: 30)
        }
        showView()
        await ask("tell me of the ferry")
        try await untilDone(2)
        XCTAssertGreaterThan(state.pageHeight, own + 500)
        // What a turn belongs to is opened in the window.
        var opened: [OpenRequest] = []
        state.onOpenInWindow = { opened.append($0) }
        view.actions.openProject("boat")
        view.actions.openSchedule("morning")
        XCTAssertEqual(opened.map(\.project), ["boat", nil])
        XCTAssertEqual(opened.map(\.schedule), [nil, "morning"])

        // Closed in the middle of an answer, and opened again.
        await ask("never end")
        try await until("it streams") { self.turns.last?.turn.markdown.contains("It goes on") == true }
        let running = try XCTUnwrap(state.runningTurn)
        state.leaveThread()
        XCTAssertFalse(state.hasThread)
        XCTAssertTrue(turns.isEmpty)
        XCTAssertLessThan(state.pageHeight, own)
        await ask("and then")
        try await until("it has an answer") { self.turns.last?.turn.markdown.contains("The follow-up is answered.") == true && !self.state.isStreaming }
        XCTAssertFalse(turns.contains { $0.turn.turnId == running })
        await state.cancelActiveStream(conversationId: running)
    }

    /// `--ask --reply-to`, for a conversation that rests and for one with a turn that runs.
    func testAPromptForAConversationShowsIt() async throws {
        await launch()
        await ask("my morning brief")
        try await untilDone(1)
        let first = try XCTUnwrap(state.lastTurnId)
        await quit()

        await launch(isPrompt: true)
        state.setAskContext(AskContext(replyTo: first))
        await ask("and then")
        try await untilDone(2)
        XCTAssertTrue(turns[1].turn.markdown.contains("The follow-up is answered."))

        // Interrupted, and then not: the ask waits, or the turn takes it in.
        await ask("never end")
        try await until("it streams") { self.turns.last?.turn.markdown.contains("It goes on") == true }
        state.leaveThread()
        state.setAskContext(AskContext(replyTo: first, steer: true))
        await ask("take your time")
        try await until("it streams") { self.turns.last?.turn.markdown.contains("First.") == true }
        XCTAssertEqual(turns.count, 4)
        state.leaveThread()
        state.setAskContext(AskContext(replyTo: first))
        await ask("and then")
        try await until("both are over") {
            self.turns.last?.turn.prompt == "and then" && self.turns.allSatisfy { $0.stream == nil && $0.queued.isEmpty }
                && !self.state.isStreaming && self.model.state.need == nil
        }
        // The store leaves out the one that was interrupted.
        XCTAssertEqual(turns.map(\.turn.prompt), ["my morning brief", "and then", "take your time", "and then"])
        XCTAssertTrue(turns[2].turn.markdown.hasSuffix("Second."))
        XCTAssertEqual(turns.first?.turn.turnId, first)
    }

    // MARK: Documents

    func testAFileIsReadAndAsksAreAConversation() async throws {
        await launch()
        await ask("my morning brief")
        try await untilDone(1)
        let file = daemon.folder.appendingPathComponent("knots.md")
        try "# Knots\n\nA bowline holds.\n\n```sh\ntrue\n```\n".write(to: file, atomically: true, encoding: .utf8)
        await state.openMarkdownFile(file.path)
        XCTAssertEqual(model.state.document?.kind, .markdown)
        XCTAssertEqual(model.state.document?.path.hasSuffix(file.path), true)
        try await until("it has painted") { self.view.blank == 0 }
        let isFound = await view.find("bowline")
        XCTAssertTrue(isFound)
        await ask("tell me of the ferry")
        XCTAssertNil(model.state.document)
        try await untilDone(1)
    }

    // MARK: Beside the conversation

    /// The view as the window has it, in the window that nobody sees.
    private func show(_ root: some View, isDark: Bool = false) {
        window?.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
        state.themeManager.syncSystemColorScheme(isDark ? .dark : .light)
        let host = NSHostingView(rootView: root.environment(\.colorScheme, isDark ? .dark : .light))
        host.sizingOptions = []
        host.frame = NSRect(origin: .zero, size: window!.frame.size)
        window?.contentView = host
        host.layoutSubtreeIfNeeded()
    }

    private func segments(in view: NSView?) -> NSSegmentedControl? {
        view as? NSSegmentedControl ?? view?.subviews.lazy.compactMap { self.segments(in: $0) }.first
    }

    private func untilPainted(_ model: ConversationModel, file: StaticString = #filePath, line: UInt = #line) async throws {
        try await until("the page has painted", file: file, line: line) {
            self.window?.contentView?.layoutSubtreeIfNeeded()
            return model.view.window != nil && !model.view.blocks.isEmpty && model.view.blank == 0
        }
    }

    /// Into the folder that `HC_NATIVE_PICTURES` names.
    private func draw(_ name: String, _ model: ConversationModel) async throws {
        guard let folder = ProcessInfo.processInfo.environment["HC_NATIVE_PICTURES"], let content = window?.contentView else { return }
        try await Task.sleep(for: .milliseconds(400))
        let bitmap = try XCTUnwrap(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: Int(content.bounds.width * 2), pixelsHigh: Int(content.bounds.height * 2),
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 0, bitsPerPixel: 0
        ))
        bitmap.size = content.bounds.size
        content.cacheDisplay(in: content.bounds, to: bitmap)
        let image = NSImage(size: content.bounds.size)
        image.addRepresentation(bitmap)
        let result = try XCTUnwrap(bitmap.copy() as? NSBitmapImageRep)
        var pages: [(NSImage, NSRect)] = []
        for page in model.view.pool.pages where page.alphaValue == 1 && page.superview is MarkdownPartView {
            // As in the window: above the area of AppKit, whose first line is at the top or at the bottom.
            var frame = page.convert(page.bounds, to: content)
            if content.isFlipped { frame.origin.y = content.bounds.height - frame.maxY }
            pages.append((try await page.takeSnapshot(configuration: nil), frame))
        }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: result)
        let isDark = state.themeManager.isDark
        (isDark ? NSColor(red: 15 / 255, green: 10 / 255, blue: 9 / 255, alpha: 1)
            : NSColor(red: 1, green: 252 / 255, blue: 240 / 255, alpha: 1)).setFill()
        content.bounds.fill()
        image.draw(in: content.bounds)
        for (page, frame) in pages { page.draw(in: frame) }
        NSGraphicsContext.restoreGraphicsState()
        try FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
        let file = URL(fileURLWithPath: folder).appendingPathComponent("\(name)-\(isDark ? "dark" : "light").png")
        try XCTUnwrap(result.representation(using: .png, properties: [:])).write(to: file)
    }

    func testAProjectIsReadBesideTheConversation() async throws {
        let boat = daemon.folder.appendingPathComponent("vault/Projects/Boat")
        try FileManager.default.createDirectory(at: boat, withIntermediateDirectories: true)
        try "---\ntype: project\nslug: boat\ntitle: Boat\nstatus: active\npinned: false\n---\n\n# Boat\n\nShe needs a new **brass heron** before the spring.\n\n- [x] sand the deck\n- [ ] paint it\n\n> [!note] The slip\n> It is ours until May.\n\n```sh\ntrue\n```\n"
            .write(to: boat.appendingPathComponent("Boat.md"), atomically: true, encoding: .utf8)
        try "# Sails\n\nThe old jib is good for \(String(repeating: "another year and ", count: 400)) no more. A copper gannet.\n"
            .write(to: boat.appendingPathComponent("Sails.md"), atomically: true, encoding: .utf8)
        await launch()
        await ask("my morning brief")
        try await untilDone(1)

        await state.openProject("boat")
        let detail = try XCTUnwrap(state.selectedProject)
        for isDark in [false, true] {
            show(ProjectDetailView(appState: state), isDark: isDark)
            let hub = state.detail(.hub)
            try await untilPainted(hub)
            XCTAssertTrue(state.visibleConversation === hub)
            XCTAssertEqual(hub.state.document?.title, "Boat")
            try await draw("project", hub)
        }
        state.findQuery = "brass heron"
        await state.find(backwards: false)
        XCTAssertEqual(state.hasFindMatch, true)
        state.findQuery = "copper gannet"
        await state.find(backwards: false)
        XCTAssertEqual(state.hasFindMatch, false)

        // What code says is for the page with the code. This one has the same keys as the conversation.
        let hub = state.detail(.hub)
        let key = hub.state.items[0].key
        hub.view.actions.part(key, .run(CodeBlock(number: 0, lang: "sh", source: "true")))
        try await until("it is run, or asked about") { self.state.snippetConfirmRequest != nil || self.runs(hub) == 1 }
        if state.snippetConfirmRequest != nil { state.cancelSnippetConfirm() }
        XCTAssertEqual(runs(hub), 1)
        XCTAssertEqual(runs(model), 0)

        // Its other page.
        let page = try XCTUnwrap(detail.subpages.first { $0.relPath.hasSuffix("Sails.md") })
        await state.previewProjectPage(slug: "boat", relPath: page.relPath)
        for isDark in [false, true] {
            show(ProjectDetailView(appState: state), isDark: isDark)
            let tabs = try XCTUnwrap(segments(in: window?.contentView))
            tabs.selectedSegment = 1
            tabs.sendAction(tabs.action, to: tabs.target)
            let sails = state.detail(.subpage)
            try await untilPainted(sails)
            XCTAssertTrue(state.visibleConversation === sails)
            try await draw("subpage", sails)
        }
        await state.find(backwards: false)
        XCTAssertEqual(state.hasFindMatch, true)
        let sails = state.detail(.subpage).view
        sails.scroll(by: "bottom")
        try await until("it is at the end") { sails.scrollView.contentView.bounds.minY > 300 }
        state.endFind()
        XCTAssertNil(state.hasFindMatch)

        // The conversation has not noticed.
        state.selectedTab = .threads
        XCTAssertTrue(state.visibleConversation === model)
        XCTAssertEqual(turns.count, 1)
        XCTAssertNil(model.state.document)
        await ask("and then")
        showView()
        try await untilDone(2)
    }

    private func runs(_ model: ConversationModel) -> Int {
        model.view.blocks.reduce(0) { if case .markdown(_, let state) = $1.content { $0 + state.runs.count } else { $0 } }
    }

    /// A card there goes on in the conversation that it is of, not in the one that is open.
    func testTheOutputOfAScheduleGoesOnInItsConversation() async throws {
        await daemon.stop()
        try store(2) { $0 == 2 ? try [Self.fixture("day_plan").merging(["id": "plan"]) { $1 }] : [] }
        let now = Int(Date.now.timeIntervalSince1970 * 1000)
        try daemon.store("""
        INSERT INTO schedules (name, enabled, schedule_spec, prompt, created_at, updated_at)
        VALUES ('harbour-check', 0, 'every 1h', 'Look at the harbour', \(now), \(now));
        UPDATE turns SET schedule_id = (SELECT id FROM schedules WHERE name = 'harbour-check'), origin = 'schedule',
            conversation_id = 2, project_slug = 'boat' WHERE id = 2;
        """)
        try await daemon.start()
        await launch()
        await state.selectTurn(1)
        try await untilDone(1)

        await state.openSchedule("harbour-check")
        XCTAssertEqual(state.selectedTab, .schedules)
        let page = state.detail(.schedule)
        for isDark in [false, true] {
            show(ScheduleDetailView(appState: state), isDark: isDark)
            try await untilPainted(page)
            XCTAssertTrue(state.visibleConversation === page)
            try await draw("schedule", page)
        }
        XCTAssertEqual(page.view.blocks[0].content, .project("boat"))
        guard case .turn(let shown)? = page.state.items.first else { return XCTFail("no turn") }
        XCTAssertEqual(shown.turn.turnId, 2)
        XCTAssertEqual(turns.map(\.turn.turnId), [1])

        let plan = shown.turn.widgets[0]
        var confirm: CardNode?
        plan.card?.walk { if $0.name == "confirm" { confirm = $0 } }
        let outcome = await page.cards.perform(
            CardRequest(control: "confirm", action: try XCTUnwrap(confirm?.action), values: [:], rev: plan.rev), on: plan, turn: 2
        )
        XCTAssertEqual(outcome, .accepted)
        try await until("its conversation is open") { self.state.selectedTab == .threads && self.turns.first?.turn.turnId == 2 }
        showView()
        try await untilDone(2)
        XCTAssertEqual(turns[1].turn.markdown, Self.writing + "The plan is active.")
        XCTAssertEqual(state.lastTurnId, turns[1].turn.turnId)
        await ask("and then")
        try await untilDone(3)

        // The name in the foot of its turn leads back.
        model.view.actions.openSchedule("harbour-check")
        try await until("the schedule is open") { self.state.selectedTab == .schedules }
    }

    private static let everyBlock = """
        | Knot | Turns | Holds on |
        | --- | --- | --- |
        | Bowline | 1 | anything |
        | Rolling hitch | 3 | a rope under load |

        The code is as wide as the text:

        ```rust
        /// How much of the rope is left.
        fn rest(length: u32, knots: &[Knot]) -> Option<u32> {
            let used: u32 = knots.iter().map(|knot| knot.turns * 12).sum();
            length.checked_sub(used)
        }
        ```

        A formula has a line of its own:

        $$T_1 = T_2 \\cdot e^{\\mu \\varphi}$$

        > The sea does not care which knot it was.

        > [!tip]
        > Wet ropes hold less, so take one more turn.

        <details><summary>And steel?</summary>

        No knots at all.

        </details>

        That is all about `knots`.

        """

    /// The rest of what the window and the prompt can show.
    func testDrawTheOtherPages() async throws {
        try XCTSkipIf(ProcessInfo.processInfo.environment["HC_NATIVE_PICTURES"] == nil, "HC_NATIVE_PICTURES is not set")
        await daemon.stop()
        try store(2) { $0 == 2 ? try [Self.fixture("day_plan").merging(["id": "plan"]) { $1 }] : [] }
        try await daemon.start()
        let file = daemon.folder.appendingPathComponent("knots.md")
        try "# Knots\n\n\(Self.everyBlock)".write(to: file, atomically: true, encoding: .utf8)
        await launch()
        func pictures(_ name: String) async throws {
            for isDark in [false, true] {
                show(ConversationHost(model: model, topInset: 52, bottomInset: 146), isDark: isDark)
                try await untilPainted(model)
                try await draw(name, model)
            }
        }
        try await pictures("empty")
        await state.openMarkdownFile(file.path)
        try await pictures("document")
        await state.selectTurn(2)
        try await pictures("thread")
        // As from an older server.
        let widget: AnyCodable = ["id": "map", "kind": "custom_html", "title": "A map of the coves"]
        model.receive("thread_loaded", ["thread": ["id": "old", "title": "Coves", "projectSlug": "boat", "turns": [[
            "id": "1", "turnId": 1, "prompt": "Where are the coves?", "status": "completed", "markdown": "Here.",
            "html": "<p>There are three of them, and the map has all of them.</p>", "widgets": [widget], "createdAt": "Today",
        ]]]], stream: nil)
        try await pictures("card-without-view")

        await quit()
        await launch(isPrompt: true)
        await ask("take your time")
        try await untilDone(1)
        for isDark in [false, true] {
            let presentation = PromptPresentation()
            presentation.isOpen = true
            show(PromptView(appState: state, presentation: presentation), isDark: isDark)
            try await untilPainted(model)
            try await draw("prompt", model)
        }
    }

    // MARK: Old and long conversations

    private func quoted(_ text: String) -> String { "'" + text.replacingOccurrences(of: "'", with: "''") + "'" }

    private func store(_ count: Int, widgets: (Int) throws -> [[String: Any]]) throws {
        var sql = "BEGIN;\n"
        // The daemon forgets what is old.
        let start = Int(Date.now.timeIntervalSince1970 * 1000) - count * 60_000
        for id in 1...count {
            let cards = try String(decoding: JSONSerialization.data(withJSONObject: widgets(id)), as: UTF8.self)
            let answer = "# Answer \(id)\n\n" + Self.answer.prefix(3 + id % 4).joined()
                + "```sh\necho \(id)\n```\n\n| a | b |\n|---|---|\n| 1 | \(id) |\n"
            sql += """
            INSERT INTO turns (id, lane, status, conversation_id, created_at, started_at, finished_at, request, answer, widgets_json, origin)
            VALUES (\(id), 'thread', 'completed', 1, \(start + id * 60_000), \(start + id * 60_000), \
            \(start + 4000 + id * 60_000), 'Question \(id)', \(quoted(answer)), \(quoted(cards)), 'typed');

            """
        }
        try daemon.store(sql + "COMMIT;\n")
    }

    /// Kinds that no longer exist are cards that say so.
    func testAThreadWithOldCards() async throws {
        await daemon.stop()
        let kinds = ["legacy_custom_html", "day_plan", "legacy_skill_template_draft", "calendar_agenda"]
        try store(4) { try [Self.fixture(kinds[$0 - 1]).merging(["id": "a"]) { $1 }] }
        try await daemon.start()
        await launch()
        await state.selectTurn(4)
        try await untilDone(4)
        for turn in turns {
            XCTAssertEqual(turn.turn.widgets.count, 1, "\(turn.turn.turnId ?? 0)")
            XCTAssertTrue(turn.turn.widgets.allSatisfy { $0.card != nil }, "\(turn.turn.turnId ?? 0)")
        }
    }

    /// Its cards have no tree. They are not hidden, and the rest is as ever.
    func testAnOlderServer() async throws {
        guard let old = ProcessInfo.processInfo.environment["HC_OLD_DAEMON"] else { throw XCTSkip("HC_OLD_DAEMON is not set") }
        await daemon.stop()
        daemon.remove()
        daemon = try ScratchDaemon(script: Self.script(), other: old)
        try await daemon.start()
        await launch()
        await ask("my morning brief")
        try await untilDone(1)
        await quit()
        await launch()
        await state.selectTurn(1)
        try await untilDone(1)
        XCTAssertEqual(turns[0].turn.widgets.count, 2)
        XCTAssertTrue(turns[0].turn.widgets.allSatisfy { $0.view == nil })
        let cards = view.blocks.compactMap { view.view(of: $0.id) as? CardSegment }.map(\.host.model.card)
        XCTAssertEqual(cards.count, 2)
        XCTAssertTrue(cards.allSatisfy { $0?.children == [.text(state.copy.card.unavailable, role: .note, tone: .neutral)] }, "\(cards)")
        await ask("tell me of the ferry")
        try await untilDone(2)
        XCTAssertTrue(turns[1].turn.markdown.contains("Part 12"))
    }

    func testFiftyTurns() async throws {
        await daemon.stop()
        try store(50) { $0 % 5 == 0 ? try [Self.fixture("day_plan").merging(["id": "plan"]) { $1 }] : [] }
        try await daemon.start()
        await launch()
        let before = Self.memory(of: pages)
        let clock = ContinuousClock()
        let start = clock.now
        await state.selectTurn(50)
        let loaded = clock.now
        try await until("everything in sight has painted") { self.view.blank == 0 && self.turns.count == 50 }
        let painted = clock.now

        let watch = StallWatch()
        await ask("tell me of the ferry")
        try await until("it streams") { self.turns.last?.turn.markdown.isEmpty == false }
        watch.reset()
        try await untilDone(51)
        let streaming = watch.longest

        // Through all of it, as a hand would.
        watch.reset()
        let clip = view.scrollView.contentView
        while clip.bounds.minY > 0 {
            clip.scroll(to: NSPoint(x: 0, y: max(0, clip.bounds.minY - 120)))
            view.scrollView.reflectScrolledClipView(clip)
            try await Task.sleep(for: .milliseconds(8))
        }
        let scrolling = watch.longest
        let after = Self.memory(of: pages)
        print("""
        50 turns: loaded after \(loaded - start), painted after \(painted - start)
        longest stall of the main thread: \(streaming) while an answer streams, \(scrolling) while scrolling to the top
        memory: \(before) MB before, \(after) MB after, with \(pages.count) web pages
        """)
    }

    private var pages: [WKWebView] { view.pool.pages }

    /// Of this process and the ones that its pages run in, in MB.
    private static func memory(of pages: [WKWebView]) -> [Int] {
        let web = Set(pages.compactMap { $0.value(forKey: "_webProcessIdentifier") as? Int32 }).filter { $0 > 0 }
        return ([getpid()] + web.sorted()).map { pid in
            var usage = rusage_info_v4()
            let result = withUnsafeMutablePointer(to: &usage) {
                $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) }
            }
            return result == 0 ? Int(usage.ri_phys_footprint / 1_048_576) : -1
        }
    }
}

/// How long the main thread did not answer.
private final class StallWatch: @unchecked Sendable {
    private let lock = NSLock()
    private var worst: Duration = .zero
    private var isOver = false

    var longest: Duration { lock.withLock { worst } }

    init() {
        Thread.detachNewThread { [weak self] in
            let clock = ContinuousClock()
            while let self, !self.lock.withLock({ self.isOver }) {
                let sent = clock.now
                let answered = DispatchSemaphore(value: 0)
                DispatchQueue.main.async { answered.signal() }
                answered.wait()
                let took = clock.now - sent
                self.lock.withLock { self.worst = max(self.worst, took) }
                usleep(1000)
            }
        }
    }

    func reset() { lock.withLock { worst = .zero } }
    deinit { isOver = true }
}
