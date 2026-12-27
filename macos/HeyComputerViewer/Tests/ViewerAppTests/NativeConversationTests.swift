import AppKit
@testable import HeyComputerViewer
@testable import ViewerCards
@testable import ViewerConversation
@testable import ViewerMarkdown
@testable import ViewerShared
@preconcurrency import WebKit
import XCTest

/// The whole way with the native view switched on: a daemon, the real bridge, the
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
    private var model: ConversationModel { state.conversation! }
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
        XCTAssertTrue(NativeConversation.isOn)
    }

    override func tearDown() async throws {
        NativeConversation.forget()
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

    private func launch() async {
        NSApplication.shared.setActivationPolicy(.prohibited)
        state = AppState(bridge: BridgeClient(
            configPath: daemon.config, socketPath: daemon.socket, stateDir: daemon.state.path, binaryOverride: daemon.binary
        ))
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
        if state.conversation != nil { showView() }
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
        guard state.conversation != nil else {
            XCTFail("not in \(timeout) s: \(what)\n\(state.toasts.map(\.message))", file: file, line: line)
            throw CancellationError()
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
                && !self.state.isStreaming && self.state.activeStreamId == nil && self.model.state.need == nil
        }
        try await until("everything in sight has painted", file: file, line: line) { self.view.blank == 0 }
        XCTAssertTrue(state.showsNativeConversation, file: file, line: line)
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
        try await until("\(text) has an answer") { !self.state.isStreaming && self.state.activeStreamId == nil }
        let turn = try XCTUnwrap(state.lastTurnId)
        let thread = try await state.bridge.send(command: "load_thread", fields: ["turn_id": .uint(turn)], as: ViewerThread.self)
        XCTAssertEqual(thread.turns.last?.prompt, text)
        return thread.primaryConversationId
    }

    func testAMessageGoesToTheThreadOnScreen() async throws {
        for isNative in [true, false] {
            NativeConversation.choose(isNative)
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
            if isNative { XCTAssertEqual(turns.map(\.turn.turnId), [second]) }

            // What a card of the first thread sends when its reply comes too late.
            await state.sendPromptText("and then", replyTo: first, page: -1)
            XCTAssertFalse(state.isStreaming)
            XCTAssertNil(state.activeStreamId)
            XCTAssertEqual(state.lastTurnId, second)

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
                XCTAssertEqual(conversation, second, "\(isNative) \(delay)")
                try await Task.sleep(for: .milliseconds(3_000))
                XCTAssertFalse(state.isStreaming)
                let again = try await self.conversation(after: "and later \(delay)?")
                XCTAssertEqual(again, second, "\(isNative) \(delay)")
            }
            await quit()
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

    func testTheMenuSwitchesBothWays() async throws {
        NativeConversation.choose(false)
        await launch()
        XCTAssertNil(state.conversation)
        await ask("take your time")
        try await until("the canvas has the answer") { !self.state.isStreaming && self.state.lastTurnId == 1 }

        // The bridge has to be another one, which knows of segments.
        await state.chooseNativeConversation(true)
        showView()
        try await untilDone(1)
        XCTAssertEqual(turns[0].turn.markdown, "First. " + Self.writing + "Second.")

        // Back in the middle of an answer, which goes on.
        await ask("take your time")
        try await until("it streams") { self.turns.last?.turn.markdown.contains("First") == true }
        await state.chooseNativeConversation(false)
        XCTAssertNil(state.conversation)
        XCTAssertFalse(state.showsNativeConversation)
        XCTAssertFalse(NativeConversation.isOn)
        try await until("the canvas follows it") { self.state.isStreaming && self.state.activeStreamId != nil }

        // Not in the middle, but with the next thread.
        await state.chooseNativeConversation(true)
        XCTAssertNil(state.conversation)
        try await until("the canvas has it") { !self.state.isStreaming }
        await state.selectTurn(2)
        showView()
        try await untilDone(2)
        XCTAssertEqual(turns[1].turn.markdown, "First. " + Self.writing + "Second.")
        XCTAssertEqual(UserDefaults.standard.object(forKey: NativeConversation.key) as? Bool, true)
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
        try await until("the page is empty") { !self.state.showsNativeConversation }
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
            XCTAssertTrue(state.showsNativeConversation)
        }
        let count = turns.count
        await ask("tell me of the ferry")
        try await until("a new answer comes") {
            self.turns.last?.turn.status == "completed" && self.turns.last?.turn.markdown.contains("Part 12") == true && !self.state.isStreaming
        }
        XCTAssertEqual(turns.count, count + 1)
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
        try await until("everything in sight has painted") { self.view.blank == 0 && self.state.showsNativeConversation }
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
