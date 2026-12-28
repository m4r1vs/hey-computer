import AppKit
import SwiftUI
@testable import ViewerCards
@testable import ViewerConversation
@testable import ViewerMarkdown
@testable import ViewerShared
import XCTest

@MainActor
final class ConversationViewTests: XCTestCase {
    private var stage: ConversationStage!

    override func setUp() async throws { stage = ConversationStage() }
    override func tearDown() async throws { stage.close() }

    private func segment(_ item: Int, _ id: String = "m0") -> ConversationBlock.ID { .init(item: item, part: .segment(id)) }

    // MARK: Opening

    func testAThreadOpensAtItsLastTurn() async {
        stage.load(Made.thread(30))
        await stage.settle()
        let key = stage.model.state.items.last!.key
        let top = stage.view.seen[.init(item: key, part: .prompt)]
        XCTAssertNotNil(top)
        // Its beginning is at the top, or, if it is short, its end at the bottom.
        XCTAssertTrue(abs(top! - 24) < 1 || abs(stage.y - stage.endY) < 1, "\(top!) \(stage.y) \(stage.endY)")
    }

    func testAThreadOpensAtATurn() async {
        stage.load(Made.thread(30), place: .turn(12))
        await stage.settle()
        let key = stage.model.state.key(ofTurn: 12)!
        XCTAssertEqual(stage.view.seen[.init(item: key, part: .prompt)] ?? -1, 24, accuracy: 1)
    }

    /// SwiftUI gives the view its size after the conversation was opened.
    func testAThreadThatIsOpenedBeforeTheWindowHasASize() async {
        stage.view.frame = .zero
        stage.load(Made.thread(30), place: .turn(12))
        stage.view.setInsets(top: 60, bottom: 150)
        stage.view.frame = stage.window.contentView!.bounds
        await stage.settle()
        XCTAssertEqual(stage.view.seen[.init(item: stage.model.state.key(ofTurn: 12)!, part: .prompt)] ?? -1, 60, accuracy: 1)
        stage.view.setInsets(top: 80, bottom: 150)
        XCTAssertEqual(stage.view.seen[.init(item: stage.model.state.key(ofTurn: 12)!, part: .prompt)] ?? -1, 80, accuracy: 1)
    }

    private var parts: [ConversationBlock.Part] { stage.view.blocks.map(\.id.part) }

    /// From an older bridge there is only the whole HTML, and from an older server no tree.
    func testWhatIsOlderIsShownToo() async throws {
        let card: AnyCodable = ["id": "w", "kind": "custom_html", "title": "A map of the coves"]
        var old = Made.turn(1, segments: [], widgets: [card])
        if case .object(var turn) = old {
            turn["segments"] = nil
            turn["html"] = "<h2>Coves</h2><p>There are <em>three</em> &amp; a <a href=\"https://example.org\">fourth</a>.</p>"
            old = .object(turn)
        }
        stage.load([old])
        XCTAssertEqual(parts, [.prompt, .segment("m0"), .segment("c:w"), .footer])
        XCTAssertEqual(stage.view.blocks[1].text, "Coves\nThere are three & a fourth.\n")
        await stage.settle()
        let words = try await stage.view.pool.pages[0].evaluateJavaScript("document.body.innerText", in: nil, contentWorld: MarkdownPage.world) as? String ?? ""
        XCTAssertTrue(words.contains("There are three & a fourth."), words)
        let shown = try XCTUnwrap(stage.view.view(of: segment(stage.model.state.items[0].key, "c:w")) as? CardSegment)
        XCTAssertEqual(shown.host.model.card?.title, "A map of the coves")
        XCTAssertGreaterThan(shown.frame.height, 60)
        let isFound = await stage.view.find("FOURTH")
        XCTAssertTrue(isFound)
    }

    // MARK: Above the first turn

    func testAnEmptyPageSaysWhatToDo() {
        XCTAssertEqual(parts, [.empty])
        stage.load([])
        XCTAssertEqual(stage.view.blocks.map(\.content), [.empty(title: "A")])
        // What was sent is about to come.
        stage.model.isSending = true
        XCTAssertEqual(parts, [])
        stage.load(Made.thread(1))
        XCTAssertFalse(parts.contains(.empty))
        stage.model.receive(.cleared, stream: nil)
        stage.model.isSending = false
        XCTAssertEqual(stage.view.blocks.map(\.content), [.empty(title: "")])
    }

    func testAThreadOfAProjectNamesItAboveTheFirstTurn() async {
        func load(_ turns: Int, id: String) {
            stage.model.receive(
                "thread_loaded", ["thread": ["id": .string(id), "title": "A", "projectSlug": "boat", "turns": .array(Made.thread(turns))]],
                stream: nil
            )
        }
        load(1, id: "one")
        XCTAssertEqual(stage.view.blocks[0].content, .project("boat"))
        await stage.settle()
        // It is in sight where the first turn is the last one, too.
        XCTAssertEqual(stage.y, 0)
        load(9, id: "nine")
        await stage.settle()
        XCTAssertGreaterThan(stage.y, 100)
    }

    // MARK: Documents

    func testADocumentIsReadWithItsHead() async {
        let html = "<p>\(Made.prose(40))</p><div class=\"code-block\" data-code-index=\"0\" data-lang=\"sh\" data-raw=\"true\" data-runnable=\"true\"><div class=\"code-body\"><pre><code>true</code></pre></div></div><p>A brass heron.</p>"
        stage.load(Made.thread(9))
        await stage.settle()
        let document = ConversationDocument(kind: .markdown, title: "Knots", path: "/tmp/knots.md")
        stage.model.receive(.documentLoaded(document, html: html), stream: nil)
        XCTAssertEqual(parts, [.document, .segment("m0")])
        XCTAssertEqual(stage.view.blocks[0].content, .document(document))
        XCTAssertEqual(stage.y, 0)
        await stage.settle()
        let isFound = await stage.view.find("brass heron")
        XCTAssertTrue(isFound)

        // Its code runs as that of an answer.
        var run: (code: CodeBlock, block: String)?
        stage.model.commands.run = { run = ($0, $2) }
        let key = stage.model.state.items[0].key
        stage.view.actions.part(key, .run(CodeBlock(number: 0, lang: "sh", source: "true")))
        XCTAssertEqual(run?.code.source, "true")
        stage.model.receive("code_run_finished", ["blockId": .string(run?.block ?? ""), "exitCode": 0, "stdout": "a", "ok": true], stream: nil)
        guard case .markdown(_, let state) = stage.view.blocks[1].content else { return XCTFail() }
        XCTAssertEqual(state.runs[0], .finished(.init(end: .exit(0), stdout: "a")))

        // The same one again: the reader stays where they are, and so does the output.
        stage.readerScrolls(to: 200)
        stage.model.receive(.documentLoaded(document, html: html + "<p>More.</p>"), stream: nil)
        await stage.settle()
        XCTAssertEqual(stage.y, 200, accuracy: 1)
        guard case .markdown(let part, let kept) = stage.view.blocks[1].content else { return XCTFail() }
        XCTAssertTrue(part.html.hasSuffix("<p>More.</p>"))
        XCTAssertEqual(kept.runs.count, 1)
        stage.model.receive(.documentLoaded(ConversationDocument(kind: .markdown, title: "Bends", path: "b"), html: html), stream: nil)
        XCTAssertEqual(stage.y, 0)

        // What is asked here begins a conversation.
        stage.model.receive("stream_start", ["localId": "stream-1", "prompt": "And now?"], stream: 1)
        XCTAssertNil(stage.model.state.document)
        XCTAssertEqual(parts, [.prompt, .steps])
    }

    /// Two pages can show the same turn, and a result is only for the one that asked.
    func testAResultIsForThePageThatAskedForIt() {
        let other = ConversationModel(
            assets: MarkdownAssets(file: { _ in nil }, image: { _ in nil }), look: stage.view.pool.look,
            cards: CardContext(copy: SharedCopy.fallback.card, code: CodeColors(), accent: .blue), copy: .fallback, name: "detail:"
        )
        var block = ""
        other.commands.run = { block = $2 }
        for model in [stage.model, other] {
            model.receive(.documentLoaded(ConversationDocument(kind: .project, title: "a", path: "a"), html: "<p>a</p>"), stream: nil)
        }
        XCTAssertEqual(stage.model.state.items[0].key, other.state.items[0].key)
        other.view.actions.part(other.state.items[0].key, .run(CodeBlock(number: 0, lang: "sh", source: "true")))
        for model in [stage.model, other] {
            model.receive("code_run_started", ["blockId": .string(block)], stream: nil)
        }
        func runs(_ model: ConversationModel) -> Int {
            guard case .markdown(_, let state)? = model.view.blocks.last?.content else { return -1 }
            return state.runs.count
        }
        XCTAssertEqual(runs(stage.model), 0)
        XCTAssertEqual(runs(other), 1)
    }

    /// Unless the reader has switched them off.
    func testAMorningBriefHasADropCap() {
        var brief = Made.turn(1, segments: [Made.markdown("m0", "<p>a</p>")])
        if case .object(var turn) = brief { turn["isMorningBrief"] = true; brief = .object(turn) }
        stage.load([brief, Made.turn(2, segments: [Made.markdown("m0", "<p>a</p>")])])
        func caps() -> [Bool] {
            stage.view.blocks.compactMap { if case .markdown(let part, _) = $0.content { part.hasDropCap } else { nil } }
        }
        XCTAssertEqual(caps(), [true, false])
        stage.model.keepsDropCaps = false
        XCTAssertEqual(caps(), [false, false])
    }

    // MARK: Jumping

    func testJumpingGoesBackAndForward() async {
        stage.load(Made.thread(30), place: .y(0))
        await stage.settle()
        func press(_ action: String) async -> CGFloat {
            stage.view.scroll(by: action)
            await stage.settle()
            return stage.y
        }
        _ = await press("jump_back")
        XCTAssertEqual(stage.y, 0)
        stage.readerScrolls(to: 3_000)
        await stage.settle()
        let first = stage.y
        let end = await press("bottom")
        XCTAssertEqual(end, stage.endY, accuracy: 1)
        let back = await press("jump_back")
        XCTAssertEqual(back, first, accuracy: 2)
        let forward = await press("jump_forward")
        XCTAssertEqual(forward, stage.endY, accuracy: 2)
        // Another jump forgets what was ahead.
        _ = await press("jump_back")
        let top = await press("top")
        XCTAssertEqual(top, 0)
        let again = await press("jump_forward")
        XCTAssertEqual(again, 0)
        let before = await press("jump_back")
        XCTAssertEqual(before, first, accuracy: 2)
        // Another thread has nothing to go back to.
        stage.load(Made.thread(12), id: "b", place: .y(0))
        let other = await press("jump_back")
        XCTAssertEqual(other, 0)
    }

    func testTextKeepsItsMarginInANarrowView() async throws {
        stage.load([Made.turn(1, segments: [Made.markdown("m0", "<p>\(Made.prose(6))</p>")])])
        for width in [900.0, 560, 420] {
            stage.view.frame.size.width = width
            await stage.settle()
            let page = try XCTUnwrap(stage.view.pool.pages.first { $0.superview is MarkdownPartView })
            let left = try await page.evaluateJavaScript(
                "document.querySelector('p').getBoundingClientRect().left", in: nil, contentWorld: MarkdownPage.world
            ) as? Double
            let part = try XCTUnwrap(stage.view.view(of: stage.view.blocks[1].id))
            let prompt = try XCTUnwrap(stage.view.view(of: stage.view.blocks[0].id))
            XCTAssertEqual(part.frame.minX + (left ?? 0), prompt.frame.minX, accuracy: 1, "\(width)")
        }
    }

    // MARK: The prompt

    func testTheHeightOfAllOfItIsTold() async {
        var heights: [CGFloat] = []
        stage.view.setInsets(top: 18, bottom: 14)
        stage.view.onContentHeight = { heights.append($0) }
        stage.load([Made.turn(1, segments: [Made.markdown("m0", "<p>\(Made.prose(3))</p>")])])
        await stage.settle()
        let short = stage.view.contentHeight
        XCTAssertEqual(heights.last, short)
        XCTAssertLessThan(short, stage.view.bounds.height)
        XCTAssertGreaterThan(short, 120)
        stage.load(Made.thread(12), id: "b")
        await stage.settle()
        XCTAssertGreaterThan(try XCTUnwrap(heights.last), 2_000)
    }

    func testTextKeepsItsDistanceFromACard() throws {
        func gap(_ html: String, belowCard: Bool = true, first: Bool = false, after: MarkdownPart.BlockKind? = nil) -> CGFloat {
            ConversationPage.gap(above: MarkdownPart(html: html, text: "", isFirst: first, after: after), isBelowCard: belowCard)
        }
        XCTAssertEqual(gap("<h1>a</h1>"), 58, "the room it has in a page is more")
        XCTAssertEqual(gap("<h2>a</h2>"), 45)
        XCTAssertEqual(gap("<h3>a</h3>"), ConversationPage.gapAroundCard)
        XCTAssertEqual(gap("<hr />"), ConversationPage.gapAroundCard)
        XCTAssertEqual(gap("<p>a</p>", first: true), ConversationPage.gapAroundCard, "below a card that comes first")
        XCTAssertEqual(gap("<h2>a</h2>", belowCard: false, first: true), ConversationPage.gapInTurn)
        XCTAssertEqual(gap("<h2>a</h2>", belowCard: false, after: .paragraph), 0)

        let widget = try Made.widget("plan", "expand/day_plan")
        let turn = Made.turn(1, segments: [
            Made.markdown("m0", "<p>a</p>"), Made.card(widget), Made.markdown("m1", "<p>b</p>", first: false),
        ], widgets: [widget])
        stage.load([turn])
        XCTAssertEqual(
            stage.view.blocks.compactMap { if case .segment = $0.id.part { $0.gap } else { nil } }.suffix(2),
            [ConversationPage.gapAroundCard, ConversationPage.gapAroundCard]
        )
    }

    // MARK: Holding the place

    /// Going up through a conversation whose heights are all guesses, nothing that is
    /// in sight may move but by the scrolling.
    func testNothingMovesWhileHeightsBecomeKnown() async {
        stage.load(Made.thread(60), place: .end)
        await stage.settle()
        var worst: CGFloat = 0
        while stage.y > 400 {
            // As fast as a page needs, or faster: some are still guesses when seen.
            stage.readerScrolls(to: stage.y - 330)
            let before = stage.view.seen
            let corrections = stage.view.corrections
            try? await Task.sleep(for: .milliseconds(60))
            let after = stage.view.seen
            guard stage.view.corrections > corrections else { continue }
            // The first that begins in sight is what is held.
            if let (id, top) = before.filter({ $0.value >= 24 }).min(by: { $0.value < $1.value }), let now = after[id] {
                worst = max(worst, abs(now - top))
            }
        }
        XCTAssertGreaterThan(stage.view.corrections, 20)
        XCTAssertLessThan(worst, 1)
    }

    func testAnotherWidthKeepsThePlace() async {
        stage.load(Made.thread(40), place: .turn(20))
        await stage.settle()
        let id = ConversationBlock.ID(item: stage.model.state.key(ofTurn: 20)!, part: .prompt)
        for width in [500.0, 1_200, 640] {
            stage.resize(width: width, height: 800)
            await stage.settle()
            XCTAssertEqual(stage.view.seen[id] ?? -1, 24, accuracy: 1)
        }
    }

    /// The heights above it are guessed when it is opened again.
    func testAThreadOpensWhereTheReaderWas() async throws {
        stage.load(Made.thread(40), place: .turn(21))
        await stage.settle()
        stage.readerScrolls(to: stage.y + 130)
        await stage.settle()
        let kept = try JSONEncoder().encode(XCTUnwrap(stage.view.readingPlace))
        let before = stage.view.seen
        stage.close()

        stage = ConversationStage()
        stage.load(Made.thread(40), place: .reading(try JSONDecoder().decode(ConversationView.ReadingPlace.self, from: kept)))
        await stage.settle()
        XCTAssertEqual(Set(stage.view.seen.keys), Set(before.keys))
        for (id, top) in before { XCTAssertEqual(stage.view.seen[id] ?? -1, top, accuracy: 1) }
        // A turn that is gone.
        stage.load(Made.thread(12), id: "b", place: .reading(.init(turn: 21, part: "prompt", offset: 3)))
        await stage.settle()
        XCTAssertNotNil(stage.view.seen[.init(item: stage.model.state.items.last!.id, part: .prompt)])
    }

    func testAnotherLineInTheComposerMovesNothing() async {
        stage.load(Made.thread(20), place: .end)
        await stage.settle()
        for distance in [161.0, 100, 20] {
            stage.view.setInsets(top: 24, bottom: 120)
            stage.readerScrolls(to: stage.endY - distance)
            await stage.settle()
            let y = stage.y
            stage.view.setInsets(top: 24, bottom: 141)
            XCTAssertEqual(stage.y, y, accuracy: 0.5)
            stage.view.setInsets(top: 24, bottom: 120)
            XCTAssertEqual(stage.y, y, accuracy: 0.5)
        }
        stage.readerScrolls(to: stage.endY)
        stage.view.setInsets(top: 24, bottom: 141)
        XCTAssertEqual(stage.y, stage.endY, accuracy: 0.5)
    }

    func testTheSameThreadAgainStaysWhereItIs() async {
        stage.load(Made.thread(30), place: .turn(9))
        await stage.settle()
        stage.readerScrolls(to: stage.y + 55)
        await stage.settle()
        let before = stage.view.seen
        stage.load(Made.thread(31))
        await stage.settle()
        XCTAssertEqual(stage.view.seen, before)
    }

    func testOnlyWhatIsNearHasAView() async {
        stage.load(Made.thread(200))
        await stage.settle()
        XCTAssertLessThan(stage.view.scrollView.documentView!.subviews.count, 40)
        XCTAssertLessThan(stage.view.pool.pages.count, 12)
    }
}
