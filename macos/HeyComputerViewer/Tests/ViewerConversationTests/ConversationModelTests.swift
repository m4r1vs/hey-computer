import AppKit
@testable import ViewerConversation
@testable import ViewerMarkdown
@testable import ViewerShared
import XCTest

/// Events as the bridge sends them, up to what is on screen.
@MainActor
final class ConversationModelTests: XCTestCase {
    private var stage: ConversationStage!
    private var model: ConversationModel { stage.model }
    private var asked: [String] = []

    override func setUp() async throws {
        stage = ConversationStage()
        asked = []
        model.commands.attach = { [self] conversation, turn in asked.append("attach \(conversation) \(turn)") }
        model.commands.reload = { [self] turn in asked.append("reload \(turn)") }
        model.commands.copy = { [self] in asked.append("copy \($0)") }
        model.commands.run = { [self] code, turn, block in asked.append("run \(code.source) \(turn ?? 0) \(block)") }
        model.commands.compose = { [self] in asked.append("compose \($0)") }
    }

    override func tearDown() async throws { stage.close() }

    private var parts: [ConversationBlock.Part] { stage.view.blocks.map(\.id.part) }

    private func start(_ turn: UInt64, stream: UInt64) {
        model.receive("stream_start", ["localId": .string("stream-\(stream)"), "prompt": "Why?", "optimistic": true], stream: nil)
        model.receive("stream_start", [
            "localId": .string("stream-\(stream)"), "turnId": .uint(turn), "conversationId": 1, "prompt": "Why?",
        ], stream: stream)
    }

    private func write(_ paragraphs: Int, turn: UInt64, stream: UInt64) {
        let html = (0..<paragraphs).map { "<p>\(Made.prose(2, from: $0))</p>" }.joined()
        model.receive("stream_chunk", [
            "turnId": .uint(turn), "delta": "x", "html": .string(html), "segments": [Made.markdown("m0", html)],
        ], stream: stream)
    }

    func testAnAnswerIsFollowedWhileItIsWritten() async {
        stage.load(Made.thread(6))
        await stage.settle()
        start(7, stream: 3)
        XCTAssertEqual(parts.suffix(2), [.prompt, .steps])
        for count in 1...30 {
            write(count, turn: 7, stream: 3)
            try? await Task.sleep(for: .milliseconds(25))
        }
        await stage.settle()
        XCTAssertEqual(stage.y, stage.endY, accuracy: 0.5)
        XCTAssertGreaterThan(stage.endY, 1_000)
        model.receive("stream_done", [
            "turnId": 7, "conversationId": 1, "markdown": "x", "html": "<p>x</p>",
            "segments": [Made.markdown("m0", (0..<31).map { "<p>\(Made.prose(2, from: $0))</p>" }.joined())],
        ], stream: 3)
        await stage.settle()
        XCTAssertEqual(stage.y, stage.endY, accuracy: 0.5)
        XCTAssertEqual(parts.last, .footer)
        XCTAssertEqual(asked, [])
    }

    func testWhoScrollsUpIsLeftAlone() async {
        stage.load(Made.thread(6))
        await stage.settle()
        start(7, stream: 3)
        write(30, turn: 7, stream: 3)
        await stage.settle()
        stage.readerScrolls(to: stage.y - 700)
        await stage.settle()
        let place = stage.y
        for count in 31...50 {
            write(count, turn: 7, stream: 3)
            try? await Task.sleep(for: .milliseconds(25))
        }
        await stage.settle()
        XCTAssertEqual(stage.y, place, accuracy: 0.5)
        // Going back to the end follows it again.
        stage.readerScrolls(to: stage.endY)
        write(60, turn: 7, stream: 3)
        await stage.settle()
        XCTAssertEqual(stage.y, stage.endY, accuracy: 0.5)
    }

    /// A follow-up that waited comes with a load, whenever the turn before it is done.
    func testATurnThatTheReaderDidNotJustSendMovesNothing() async {
        for isAtEnd in [false, true] {
            let id = "\(isAtEnd)"
            stage.load(Made.thread(6), id: id)
            await stage.settle()
            start(7, stream: 3)
            write(30, turn: 7, stream: 3)
            await stage.settle()
            if !isAtEnd { stage.readerScrolls(to: stage.y - 1_500) }
            await stage.settle()
            let place = stage.y
            let html = (0..<30).map { "<p>\(Made.prose(2, from: $0))</p>" }.joined()
            model.receive("stream_done", [
                "turnId": 7, "conversationId": 1, "markdown": "x", "html": "<p>x</p>", "segments": [Made.markdown("m0", html)],
            ], stream: 3)
            let done = Made.turn(7, segments: [Made.markdown("m0", html)])
            stage.load(Made.thread(6) + [done, Made.turn(8, status: "running", segments: [])], id: id)
            XCTAssertEqual(parts.last, .steps)
            await stage.settle()
            XCTAssertEqual(stage.y, isAtEnd ? stage.endY : place, accuracy: 0.5)
        }
    }

    /// Momentum sets a place that the end has moved away from meanwhile.
    func testTheEndIsHeldWhileAGestureRunsDown() async {
        stage.load(Made.thread(6))
        await stage.settle()
        start(7, stream: 3)
        write(30, turn: 7, stream: 3)
        await stage.settle()
        stage.readerScrolls(to: stage.y - 500)
        var place = stage.y
        for count in 31...50 {
            write(count, turn: 7, stream: 3)
            place += 60
            stage.readerScrolls(to: max(place, stage.y))
            try? await Task.sleep(for: .milliseconds(20))
        }
        stage.readerScrolls(to: stage.endY)
        write(55, turn: 7, stream: 3)
        await stage.settle()
        XCTAssertEqual(stage.y, stage.endY, accuracy: 0.5)
    }

    func testARunningTurnOfAThreadIsAttachedToOnce() async {
        stage.load([Made.turn(1, status: "running", segments: [])])
        await stage.until("it asks") { !self.asked.isEmpty }
        try? await Task.sleep(for: .milliseconds(80))
        XCTAssertEqual(asked, ["attach 1 1"])
        model.receive("stream_snapshot", [
            "turnId": 1, "conversationId": 1, "status": "running", "prompt": "Why?", "markdown": "x", "html": "<p>x</p>",
            "segments": [Made.markdown("m0", "<p>x</p>")],
        ], stream: 4)
        XCTAssertTrue(model.follows(4))
        XCTAssertEqual(model.liveStream, 4)
        // At the end, where it goes away without moving the answer.
        XCTAssertEqual(parts, [.prompt, .segment("m0"), .steps])
        model.receive(.detached, stream: 4)
        await stage.until("it asks again") { self.asked.count == 2 }
        XCTAssertEqual(asked.last, "attach 1 1")
    }

    func testQuestionsErrorsAndTheQueueHaveTheirBlocks() async {
        stage.load(Made.thread(1))
        start(2, stream: 3)
        model.receive("stream_question", ["turnId": 2, "question": ["question": "Tea?", "kind": "choice", "options": ["Yes", "No"]]], stream: 3)
        XCTAssertEqual(parts.suffix(2), [.prompt, .question])
        model.receive("stream_question_cleared", ["turnId": 2, "answer": "Yes"], stream: 3)
        model.receive("stream_inbox_queued", ["conversationId": 1, "message": ["text": "And then?", "from": "user"]], stream: 3)
        XCTAssertEqual(parts.last, .queue)
        func canNudge() -> [Bool] {
            stage.view.blocks.compactMap { if case .queue(_, let canNudge) = $0.content { canNudge } else { nil } }
        }
        XCTAssertEqual(canNudge(), [true])
        model.receive("stream_question", ["turnId": 2, "question": ["question": "Milk?", "kind": "yes_no"]], stream: 3)
        XCTAssertEqual(canNudge(), [false], "it would be taken as the answer")
        model.receive("stream_question_cleared", ["turnId": 2, "answer": "No"], stream: 3)
        XCTAssertEqual(canNudge(), [true])
        model.receive("stream_error", ["turnId": 2, "message": "The kettle is broken."], stream: 3)
        XCTAssertTrue(parts.contains(.banners))
        XCTAssertFalse(model.state.items.contains { $0.isLive })
        await stage.settle()
    }

    func testCodeIsRunAndItsOutputStaysWithItsBlock() async throws {
        let code = """
            <div class="code-block" data-code-index="0" data-lang="sh" data-runnable="true" data-raw="ls"></div>
            """
        stage.load([Made.turn(1, segments: [Made.markdown("m0", code)])])
        let key = model.state.items[0].key
        stage.view.actions.part(key, .run(CodeBlock(number: 0, lang: "sh", source: "ls")))
        XCTAssertEqual(asked, ["run ls 1 \(key)/0"])
        model.receive("code_run_started", ["blockId": .string("\(key)/0"), "codeIndex": 0], stream: nil)
        model.receive("code_run_finished", ["blockId": .string("\(key)/0"), "exitCode": 3, "ok": false, "stdout": "a", "stderr": "b"], stream: nil)
        func shown() -> PartState? {
            for case .markdown(_, let state) in stage.view.blocks.map(\.content) { return state }
            return nil
        }
        XCTAssertEqual(shown()?.runs[0], .finished(.init(end: .exit(3), stdout: "a", stderr: "b")))
        stage.view.actions.part(key, .askAboutOutput(CodeBlock(number: 0, lang: "sh", source: "ls")))
        XCTAssertTrue(asked.last!.hasPrefix("compose ```sh\nls\n```"))
        // Another load keeps it, and the block can let go of it.
        stage.load([Made.turn(1, segments: [Made.markdown("m0", code)])])
        XCTAssertNotNil(shown()?.runs[0])
        stage.view.actions.part(key, .dismissOutput(0))
        XCTAssertNil(shown()?.runs[0])
        // Of a block that is another conversation's.
        model.receive("code_run_finished", ["blockId": "999/0", "exitCode": 0], stream: nil)
        XCTAssertNil(shown()?.runs[0])
    }

    func testACardThatIsReplacedStaysWhereItIs() throws {
        let old = try Made.widget("plan", "expand/day_plan")
        stage.load([Made.turn(1, segments: [Made.markdown("m0", "<p>a</p>"), Made.card(old)], widgets: [old])])
        XCTAssertEqual(parts, [.prompt, .segment("m0"), .segment("c:plan"), .footer])
        var new = try Made.widget("plan", "expand/day_plan_activated")
        if case .object(var widget) = new { widget["rev"] = "s"; new = .object(widget) }
        model.receive("card_action", ["outcome": "done", "widgets": [["turn_id": 1, "widget": new]]], stream: 9)
        XCTAssertEqual(parts, [.prompt, .segment("m0"), .segment("c:plan"), .footer])
        guard case .card(let shown, _) = stage.view.blocks[2].content else { return XCTFail("no card") }
        XCTAssertEqual(shown.rev, "s")
    }

    func testWordsAreFoundInEveryPart() async {
        stage.load(Made.thread(20) + [Made.turn(21, prompt: "Where is the brass heron?", segments: [Made.markdown("m0", "<p>Gone.</p>")])], place: .y(0))
        await stage.settle()
        let isThere = await stage.view.find("Brass Heron")
        XCTAssertTrue(isThere)
        await stage.settle()
        XCTAssertNotNil(stage.view.seen[.init(item: model.state.key(ofTurn: 21)!, part: .prompt)])
        for (words, caseSensitive) in [("Brass Heron", true), ("copper heron", false)] {
            let isThere = await stage.view.find(words, caseSensitive: caseSensitive)
            XCTAssertFalse(isThere)
        }
    }

    func testAnotherThreadCanBeOpenedDuringASearch() async {
        for steps in 0..<12 {
            // Once in each answer, so the page of the last hit is asked first and has no other one.
            stage.load((1...20).map { Made.turn($0, segments: [Made.markdown("m0", "<p>A brass heron.</p>")]) }, id: "long", place: .lastTurn)
            await stage.settle()
            _ = await stage.view.find("brass heron", backwards: true)
            await stage.settle()
            let search = Task { await stage.view.find("brass heron", backwards: true) }
            for _ in 0..<steps { await Task.yield() }
            if steps > 6 { try? await Task.sleep(for: .milliseconds(steps - 6)) }
            stage.load([Made.turn(90, prompt: "Else?", segments: [Made.markdown("m0", "<p>No.</p>")])], id: "short")
            _ = await search.value
            XCTAssertEqual(stage.view.blocks.count, 3)
        }
    }

    func testWhatIsCopiedIsWhereTheReaderIs() async throws {
        stage.load([
            Made.turn(1, segments: [Made.markdown("m0", "<p>First.</p>")]), Made.turn(2, segments: [Made.markdown("m0", "<p>Second.</p>")]),
        ], place: .y(0))
        await stage.settle()
        let pages = stage.view.pool.pages.filter { $0.superview != nil }
        XCTAssertEqual(pages.count, 2)
        var texts: [String] = []
        for page in pages {
            let text = try await page.evaluateJavaScript(
                "getSelection().selectAllChildren(document.body); String(getSelection())", in: nil, contentWorld: .page
            )
            texts.append(try XCTUnwrap(text as? String))
        }
        // The other one was marked by a search, and never had the focus that it could lose.
        stage.window.makeFirstResponder(pages[1])
        let text = await stage.view.pool.selectedText()
        XCTAssertEqual(text, texts[1])
        XCTAssertNotEqual(texts[0], texts[1])
    }

    func testTheKeysOfTheSystemScroll() async throws {
        stage.load(Made.thread(20), place: .y(0))
        await stage.settle()
        let page = try XCTUnwrap(stage.view.pool.pages.first { $0.superview != nil })
        let room = stage.clip.bounds.height - 24 - 120
        for focus in [page, nil] as [NSView?] {
            stage.window.makeFirstResponder(focus)
            stage.view.scroll(to: .y(0))
            func press(_ key: UInt16, shift: Bool = false) async -> CGFloat {
                let before = stage.y
                XCTAssertTrue(stage.view.scroll(byKey: key, shift: shift), "\(key)")
                // A page is asked first whether the space is for something in it.
                if key == 49 { try? await Task.sleep(for: .milliseconds(150)) }
                return stage.y - before
            }
            var moved = await press(125)
            XCTAssertEqual(moved, 40)
            moved = await press(126)
            XCTAssertEqual(moved, -40)
            moved = await press(121)
            XCTAssertEqual(moved, room - 40, accuracy: 1)
            moved = await press(116)
            XCTAssertEqual(moved, -(room - 40), accuracy: 1)
            moved = await press(49)
            XCTAssertEqual(moved, room - 40, accuracy: 1)
            moved = await press(49, shift: true)
            XCTAssertEqual(moved, -(room - 40), accuracy: 1)
            _ = await press(119)
            await stage.settle()
            XCTAssertEqual(stage.y, stage.endY, accuracy: 0.5)
            _ = await press(115)
            XCTAssertEqual(stage.y, 0)
        }
        // A button of a page has the space for itself.
        stage.window.makeFirstResponder(page)
        _ = try await page.evaluateJavaScript(
            "const b = document.createElement('button'); document.body.append(b); b.focus()", in: nil, contentWorld: .page
        )
        _ = stage.view.scroll(byKey: 49, shift: false)
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertEqual(stage.y, 0)
        // So has a field, with every key.
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 50, height: 20))
        stage.window.contentView?.addSubview(field)
        stage.window.makeFirstResponder(field)
        XCTAssertFalse(stage.view.scroll(byKey: 121, shift: false))
        XCTAssertFalse(stage.view.scroll(byKey: 0, shift: false))
    }

    func testFoundWordsAreMarkedOneAfterTheOther() async {
        let filler = Made.prose(30)
        stage.load([
            Made.turn(1, segments: [Made.markdown("m0", "<p>\(filler)</p><p>A brass heron.</p><p>\(filler)</p><p>A <em>brass</em> heron.</p>")]),
            Made.turn(2, segments: [Made.markdown("m0", "<p>\(filler)</p><p>Brass herons.</p><p>\(filler)</p>")]),
        ], place: .y(0))
        await stage.settle()
        var places: [CGFloat] = []
        for backwards in [false, false, false, true, true] {
            let isThere = await stage.view.find("brass heron", backwards: backwards)
            XCTAssertTrue(isThere)
            await stage.settle()
            let marked = await stage.view.pool.selectedText()
            XCTAssertEqual(marked?.lowercased(), "brass heron")
            places.append(stage.y)
        }
        XCTAssertLessThan(places[0], places[1])
        XCTAssertLessThan(places[1], places[2])
        XCTAssertEqual(places[3], places[1], accuracy: 1)
        XCTAssertEqual(places[4], places[0], accuracy: 1)
        stage.view.endFind()
        try? await Task.sleep(for: .milliseconds(200))
        let marked = await stage.view.pool.selectedText()
        XCTAssertNil(marked)
    }
}
