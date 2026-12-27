import AppKit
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
        XCTAssertTrue(stage.model.isShownNatively)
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

    func testWhatIsNotNativeIsNotShownAtAll() throws {
        var old = Made.turn(2, segments: [])
        if case .object(var turn) = old { turn["segments"] = nil; old = .object(turn) }
        stage.load([Made.turn(1, segments: [Made.markdown("m0", "<p>a</p>")]), old])
        XCTAssertFalse(stage.model.isShownNatively, "an older bridge")
        XCTAssertTrue(stage.view.seen.isEmpty)

        let card: AnyCodable = ["id": "w", "kind": "day_plan", "title": "a"]
        stage.load([Made.turn(1, segments: [Made.card(card)], widgets: [card])])
        XCTAssertFalse(stage.model.isShownNatively, "an older server")
        let new = try Made.widget("w", "expand/day_plan")
        stage.load([Made.turn(1, segments: [Made.card(new)], widgets: [new])])
        XCTAssertTrue(stage.model.isShownNatively)
    }

    func testAHeadingAfterACardHasTheRoomItHasInAPage() {
        func gap(_ html: String, first: Bool = false, after: MarkdownPart.BlockKind? = nil) -> CGFloat {
            ConversationPage.gap(above: MarkdownPart(html: html, text: "", isFirst: first, after: after))
        }
        XCTAssertEqual(gap("<h2>a</h2>"), 45)
        XCTAssertEqual(gap("<h2>a</h2>", first: true), ConversationPage.gapInTurn)
        XCTAssertEqual(gap("<hr />"), ConversationPage.gapInTurn)
        XCTAssertEqual(gap("<h2>a</h2>", after: .paragraph), 0)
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
