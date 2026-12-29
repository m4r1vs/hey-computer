import AppKit
@testable import ViewerCards
@testable import ViewerConversation
@testable import ViewerShared
import XCTest

/// Cards in a conversation: what the reader did to them stays, and so does the
/// reader's place.
@MainActor
final class ConversationCardTests: XCTestCase {
    private var stage: ConversationStage!
    private var model: ConversationModel { stage.model }

    /// Low, so that a card is higher than what is in sight.
    override func setUp() async throws { stage = ConversationStage(size: NSSize(width: 900, height: 420)) }
    override func tearDown() async throws { stage.close() }

    // MARK: Helpers

    private func id(_ turn: UInt64, _ card: String) throws -> ConversationBlock.ID {
        .init(item: try XCTUnwrap(model.state.key(ofTurn: turn)), part: .segment("c:\(card)"))
    }

    private func segment(_ turn: UInt64, _ card: String) throws -> CardSegment {
        try XCTUnwrap(stage.view.view(of: id(turn, card)) as? CardSegment)
    }

    private func input(_ turn: UInt64, _ card: String) -> CardInput {
        model.cards.inputs.input(of: CardKey(turn: .id(turn), card: card))
    }

    private func control(_ name: String, in card: Card) throws -> CardNode {
        var found: CardNode?
        card.walk { if $0.name == name { found = $0 } }
        return try XCTUnwrap(found)
    }

    private func fold(in card: Card) throws -> (key: String, isOpen: Bool) {
        func find(_ blocks: [CardBlock]) -> (String, Bool)? {
            for block in blocks {
                let found: (String, Bool)? = switch block {
                case .part(_, _, let blocks), .highlight(_, let blocks): find(blocks)
                case .cells(let cells), .split(let cells), .pages(let cells): cells.lazy.compactMap(find).first
                case .rows(let rows), .steps(let rows): rows.lazy.compactMap { row -> (String, Bool)? in
                        switch row {
                        case .fold(let key, _, let isOpen, _): (key, isOpen)
                        case .entry(_, _, let body, _): find(body)
                        case .input: nil
                        }
                    }.first
                case .facts, .buttons, .single: nil
                }
                if let found { return found }
            }
            return nil
        }
        return try XCTUnwrap(find(CardPlan(card).blocks))
    }

    private func change(_ widget: AnyCodable, _ fields: [String: AnyCodable]) -> AnyCodable {
        guard case .object(var object) = widget else { return widget }
        for (name, value) in fields { object[name] = value }
        return .object(object)
    }

    private func replace(_ turn: UInt64, _ widget: AnyCodable) {
        model.receive("card_action", [
            "outcome": "done", "widgets": [["turn_id": .uint(turn), "widget": change(widget, ["rev": "new"])]],
        ], stream: 99)
    }

    /// Prose, a card, prose: more than fits.
    private func turn(_ id: UInt64, _ widget: AnyCodable) -> AnyCodable {
        Made.turn(id, segments: [
            Made.markdown("m0", "<p>\(Made.prose(3))</p>"), Made.card(widget),
            Made.markdown("m1", "<p>\(Made.prose(3))</p>", first: false),
        ], widgets: [widget])
    }

    /// No card is cut off, and none has room below.
    private func assertHeightsAreRight(_ line: UInt = #line) {
        for block in stage.view.blocks {
            guard case .card = block.content, let view = stage.view.view(of: block.id) as? CardSegment,
                  view.frame.intersects(stage.clip.bounds)
            else { continue }
            XCTAssertEqual(view.frame.height, view.height(forWidth: view.frame.width), accuracy: 1, line: line)
        }
    }

    // MARK: Another card in its place

    func testACardThatIsReplacedOutOfSightMovesNothing() async throws {
        let short = try Made.widget("w", "expand/album_of_the_day")
        let long = try Made.widget("w", "expand/day_plan")
        for (before, after) in [(short, long), (long, short)] {
            // Far away, and just above what is in sight.
            for place in [ConversationView.Place.turn(12), .turn(3)] {
                stage.load([Made.turn(1, segments: [Made.markdown("m0", "<p>a</p>")]), turn(2, before)] + Made.thread(12).suffix(10), place: .turn(2))
                await stage.settle()
                stage.view.scroll(to: place)
                await stage.settle()
                let seen = stage.view.seen
                XCTAssertNil(seen[try id(2, "w")])
                replace(2, after)
                await stage.settle()
                XCTAssertEqual(stage.view.seen, seen, "\(place)")

                // Coming back, all of the new card is there.
                stage.view.scroll(to: .turn(2))
                await stage.settle()
                XCTAssertNotNil(stage.view.seen[try id(2, "w")])
                XCTAssertEqual(try segment(2, "w").host.model.card?.children, Card(view: after["view"])?.children)
                assertHeightsAreRight()
            }
        }
    }

    func testACardThatIsReplacedInSightStaysWhereItBegins() async throws {
        let long = try Made.widget("w", "expand/day_plan")
        stage.load([turn(1, long), turn(2, try Made.widget("other", "expand/hue_rooms"))], place: .y(0))
        await stage.settle()
        let input = self.input(1, "w")
        let view = try segment(1, "w")
        let card = try XCTUnwrap(view.host.model.card)
        input.set(.tick(false), of: try control("task.0", in: card), in: card)
        let top = try XCTUnwrap(stage.view.seen[try id(1, "w")])

        // The same card with another number takes nothing back.
        replace(1, long)
        await stage.settle()
        XCTAssertEqual(input.value(of: try control("task.0", in: card), in: card), .tick(false))

        replace(1, try Made.widget("w", "expand/day_plan_activated"))
        await stage.settle()
        XCTAssertTrue(try segment(1, "w") === view)
        XCTAssertEqual(stage.view.seen[try id(1, "w")] ?? -1, top, accuracy: 0.5)
        XCTAssertEqual(view.host.model.card?.isActive, false)
        XCTAssertEqual(view.host.model.card?.rev, "new")
        assertHeightsAreRight()
    }

    /// Neither do the words around it, nor is there another height to remember.
    func testAnotherDayOnACardMovesNothing() async throws {
        stage.resize(width: 420, height: 420)
        stage.load([turn(1, try Made.widget("w", "expand/weather_rain_week")), turn(2, try Made.widget("x", "expand/hue_rooms"))], place: .y(0))
        await stage.settle()
        let card = try XCTUnwrap(try segment(1, "w").host.model.card), input = input(1, "w")
        var courses: [CardNode.Course] = []
        card.walk { if case .course(let course) = $0 { courses.append(course) } }
        let course = try XCTUnwrap(courses.first), seen = stage.view.seen, end = stage.endY, corrections = stage.view.corrections
        for day in [3, 6, 0] {
            input.choose(day, in: course, of: card)
            await stage.settle()
            XCTAssertEqual(stage.view.seen, seen)
            XCTAssertEqual(stage.endY, end)
        }
        XCTAssertEqual(stage.view.corrections, corrections)
        assertHeightsAreRight()
        // The choice is still there when the card has been out of sight.
        input.choose(4, in: course, of: card)
        stage.view.scroll(to: .turn(2))
        await stage.settle()
        XCTAssertEqual(self.input(1, "w").cover(of: card)?.title, course.points[4].cover?.title)
        XCTAssertEqual(model.cards.inputs.lines(beside: ""), [], "it is no change")
    }

    /// A day with much is higher than one with little. The words above stay, and so does the row that
    /// was pressed.
    func testAnotherDayOfAWeekGrowsDownwards() async throws {
        func page(_ entries: Int) -> AnyCodable {
            ["children": [["type": "agenda", "entries": .array((0..<entries).map { ["when": "9:00", "look": "solid", "title": .string("Entry \($0)")] })]]]
        }
        let week: AnyCodable = ["id": "w", "kind": "a", "title": "a", "rev": "r", "view": ["title": "Week 2", "state": "active", "children": [
            ["type": "cover", "figure": "2", "title": "Tuesday is full", "hours": [
                "from": 420, "to": 1_380, "rows": [["label": "Mon", "spans": []], ["label": "Tue", "spans": []], ["label": "Wed", "spans": []]],
            ]],
            ["type": "pages", "current": 0, "pages": [page(3), page(14), page(1)]],
        ]]]
        stage.load([turn(1, week), turn(2, try Made.widget("x", "expand/hue_rooms"))], place: .y(0))
        await stage.settle()
        let segment = try segment(1, "w"), card = try XCTUnwrap(segment.host.model.card), input = input(1, "w")
        for place in [CGFloat(0), 160] {
            stage.readerScrolls(to: place)
            await stage.settle()
            let top = segment.frame.minY, y = stage.y, few = segment.frame.height
            input.choose(row: 1, of: card)
            await stage.settle()
            XCTAssertEqual([segment.frame.minY, stage.y], [top, y])
            XCTAssertGreaterThan(segment.frame.height, few + 300)
            assertHeightsAreRight()
            input.choose(row: 2, of: card)
            await stage.settle()
            XCTAssertEqual([segment.frame.minY, stage.y], [top, y])
            XCTAssertLessThan(segment.frame.height, few)
            assertHeightsAreRight()
            input.choose(row: 0, of: card)
            await stage.settle()
        }
        // The choice is still there, and with it the height, when the card has been out of sight.
        input.choose(row: 1, of: card)
        stage.view.scroll(to: .turn(2))
        await stage.settle()
        stage.view.scroll(to: .turn(1))
        await stage.settle()
        XCTAssertEqual(self.input(1, "w").page(of: card), 1)
        assertHeightsAreRight()
        XCTAssertEqual(model.cards.inputs.lines(beside: ""), [], "it is no change")
    }

    // MARK: Changes that go along with a message

    func testOnlyAChangeOnACardOfThisConversationThatCanBeUsedGoesAlong() async throws {
        let plan = try Made.widget("w", "expand/day_plan")
        func lines() -> [String] { model.cards.inputs.lines(beside: "") }
        func tick(_ turn: UInt64) throws {
            let card = try XCTUnwrap(Card(view: plan["view"]))
            input(turn, "w").set(.tick(false), of: try control("task.0", in: card), in: card)
        }
        let line = "✗ Review the exporter fix"
        // Far below, so that the first card has no view.
        stage.load([turn(1, plan)] + Made.thread(12).dropFirst(), place: .end)
        await stage.settle()
        XCTAssertNil(stage.view.view(of: try id(1, "w")))
        try tick(1)
        XCTAssertEqual(lines(), [line])

        // A turn begins, and brings a newer card of the group.
        model.receive("stream_start", ["localId": "stream-3", "prompt": "Why?"], stream: 3)
        XCTAssertEqual(lines(), [line])
        model.receive("stream_start", ["localId": "stream-3", "turnId": 13, "conversationId": 1, "prompt": "Why?"], stream: 3)
        model.receive("stream_widget", ["turnId": 13, "widgets": [plan], "segments": [Made.card(plan)]], stream: 3)
        XCTAssertEqual(lines(), [])
        try tick(13)
        XCTAssertEqual(lines(), [line])
        replace(13, try Made.widget("w", "expand/day_plan_activated"))
        XCTAssertEqual(lines(), [])

        // Another conversation, and an empty page.
        model.receive("cleared", [:], stream: nil)
        for leave in [{ self.stage.load([Made.turn(20, segments: [])], id: "b") }, { self.model.receive("cleared", [:], stream: nil) }] {
            stage.load([turn(1, plan)])
            XCTAssertEqual(lines(), [line])
            leave()
            XCTAssertEqual(lines(), [])
        }
    }

    func testTheReaderStaysWhenOnlyTheComposerGetsHigher() async throws {
        stage.load([turn(1, try Made.widget("w", "expand/day_plan"))], place: .end)
        await stage.settle()
        stage.view.setInsets(top: 0, bottom: 120)
        XCTAssertEqual(stage.y, stage.endY, accuracy: 1)
        let y = stage.y
        stage.view.setInsets(top: 0, bottom: 154, changesHeight: 34)
        XCTAssertEqual(stage.y, y, accuracy: 0.5)
        XCTAssertEqual(stage.endY, y + 34, accuracy: 1)
        // The prompt has less room for it.
        stage.resize(width: 900, height: 390)
        XCTAssertEqual(stage.y, y, accuracy: 0.5)
        stage.resize(width: 900, height: 420)
        // What is typed then is as without the change.
        stage.view.setInsets(top: 0, bottom: 224, changesHeight: 34)
        XCTAssertEqual(stage.y, stage.endY, accuracy: 1)
        stage.view.setInsets(top: 0, bottom: 154, changesHeight: 34)
        XCTAssertEqual(stage.y, stage.endY, accuracy: 1)
        stage.view.setInsets(top: 0, bottom: 120)
        XCTAssertEqual(stage.y, stage.endY, accuracy: 1)
        stage.view.setInsets(top: 0, bottom: 154)
        XCTAssertEqual(stage.y, stage.endY, accuracy: 1)
        // Unless the reader has gone away from the end.
        stage.view.setInsets(top: 0, bottom: 188, changesHeight: 34)
        stage.readerScrolls(to: stage.y - 40)
        let read = stage.y
        stage.view.setInsets(top: 0, bottom: 288, changesHeight: 34)
        XCTAssertEqual(stage.y, read, accuracy: 0.5)
    }

    // MARK: The keyboard

    /// Else the arrows choose days that nobody sees.
    func testACardThatIsScrolledAwayGivesTheKeysBack() async throws {
        stage.load([turn(1, try Made.widget("w", "expand/calendar_week"))] + Made.thread(6).dropFirst(), place: .y(0))
        await stage.settle()
        let view = try segment(1, "w")
        func all(_ view: NSView) -> [NSView] { [view] + view.subviews.flatMap(all) }
        stage.window.makeFirstResponder(all(view).first { $0.canBecomeKeyView })
        let days = try XCTUnwrap(stage.window.firstResponder as? NSView)
        XCTAssertTrue(stage.view.focusedCard === view)
        let end = days.convert(days.bounds, to: view.superview).maxY
        XCTAssertLessThan(end, view.frame.maxY - 100, "more of the card is below them")
        // Under the upper edge there are 24 points that are not seen.
        stage.readerScrolls(to: end - 24 - 10)
        XCTAssertTrue(stage.window.firstResponder === days, "some of it is still there")
        stage.readerScrolls(to: end - 24 + 10)
        XCTAssertNil(stage.view.focusedCard)
        XCTAssertTrue(view.frame.intersects(stage.clip.bounds), "the rest of the card is still there")
        let y = stage.y
        XCTAssertTrue(stage.view.scroll(byKey: 125, shift: false))
        XCTAssertEqual(stage.y, y + 40, accuracy: 0.5)
    }

    // MARK: Unfolding

    func testWhatIsUnfoldedGrowsDownwards() async throws {
        let widget = try Made.widget("w", "authored/every_element")
        stage.load([turn(1, widget)] + Made.thread(6).dropFirst(), place: .y(0))
        await stage.settle()
        let id = try self.id(1, "w")
        let view = try segment(1, "w")
        let fold = try self.fold(in: try XCTUnwrap(view.host.model.card))
        // The card begins above what is in sight, and ends below it.
        stage.readerScrolls(to: view.frame.minY + 120)
        await stage.settle()
        let top = try XCTUnwrap(stage.view.seen[id])
        XCTAssertEqual(top, -120, accuracy: 1)
        var heights = [view.frame.height]
        for isOpen in [!fold.isOpen, fold.isOpen] {
            input(1, "w").setOpen(fold.key, isOpen)
            await stage.until("another height") { view.frame.height != heights.last }
            await stage.settle()
            heights.append(view.frame.height)
            XCTAssertEqual(stage.view.seen[id] ?? 0, top, accuracy: 0.5)
            assertHeightsAreRight()
        }
        XCTAssertEqual(heights[0], heights[2], accuracy: 0.5)
    }

    /// The view of a card goes when it is far away, what was unfolded does not.
    func testWhatIsUnfoldedStaysSo() async throws {
        let widget = try Made.widget("w", "authored/every_element")
        stage.load([turn(1, widget)] + Made.thread(40).dropFirst(), place: .y(0))
        await stage.settle()
        let fold = try self.fold(in: try XCTUnwrap(try segment(1, "w").host.model.card))
        let before = try segment(1, "w").frame.height
        input(1, "w").setOpen(fold.key, !fold.isOpen)
        await stage.until("another height") { (try? self.segment(1, "w").frame.height) != before }
        await stage.settle()
        let height = try segment(1, "w").frame.height
        stage.view.scroll(to: .end)
        await stage.settle()
        XCTAssertNil(stage.view.view(of: try id(1, "w")))
        stage.view.scroll(to: .y(0))
        await stage.settle()
        XCTAssertEqual(try segment(1, "w").frame.height, height, accuracy: 0.5)
        assertHeightsAreRight()
    }

    // MARK: While an answer is written

    func testNoCardSendsWhileAnotherTurnIsAnswered() async throws {
        stage.load([turn(1, try Made.widget("w", "expand/day_plan"))], place: .y(0))
        await stage.settle()
        func isAnswering() throws -> Bool { try segment(1, "w").host.model.abilities.isAnswering }
        XCTAssertFalse(try isAnswering())
        model.isSending = true
        XCTAssertTrue(try isAnswering())
        model.receive("stream_start", ["localId": "stream-3", "prompt": "Why?"], stream: 3)
        model.isSending = false
        XCTAssertTrue(try isAnswering())
        model.receive("stream_start", ["localId": "stream-3", "turnId": 2, "conversationId": 1, "prompt": "Why?"], stream: 3)
        stage.view.scroll(to: .y(0))
        await stage.settle()
        XCTAssertTrue(try isAnswering())
        XCTAssertFalse(try segment(1, "w").host.model.isSuperseded)

        // A card that the answer brings replaces the one before.
        let new = try Made.widget("n", "expand/day_plan")
        model.receive("stream_widget", ["turnId": 2, "widgets": [new], "segments": [Made.card(new)]], stream: 3)
        XCTAssertTrue(try segment(1, "w").host.model.isSuperseded)
        model.receive("stream_done", [
            "turnId": 2, "conversationId": 1, "html": "", "markdown": "", "widgets": [new], "segments": [Made.card(new)],
        ], stream: 3)
        XCTAssertFalse(try isAnswering())
        XCTAssertTrue(try segment(1, "w").host.model.isSuperseded)
    }

    func testACardOfAnAnswerIsTheSameWhenTheAnswerIsDone() async throws {
        stage.load(Made.thread(2))
        let widget = try Made.widget("w", "expand/day_plan")
        model.receive("stream_start", ["localId": "stream-3", "turnId": 3, "conversationId": 1, "prompt": "Why?"], stream: 3)
        model.receive("stream_widget", ["turnId": 3, "widgets": [widget], "segments": [Made.card(widget)]], stream: 3)
        await stage.settle()
        let view = try segment(3, "w")
        let card = try XCTUnwrap(view.host.model.card)
        let task = try control("task.0", in: card)
        input(3, "w").set(.tick(false), of: task, in: card)
        // Below the card's beginning: above it, the line with the steps goes at the end.
        stage.readerScrolls(to: view.frame.minY - 10)
        await stage.settle()
        let top = try XCTUnwrap(stage.view.seen[try id(3, "w")])

        let words = Made.markdown("m0", "<p>\(Made.prose(2))</p>", first: false)
        model.receive("stream_chunk", ["turnId": 3, "delta": "x", "html": "x", "segments": [Made.card(widget), words]], stream: 3)
        await stage.settle()
        model.receive("stream_done", [
            "turnId": 3, "conversationId": 1, "html": "x", "markdown": "x",
            "widgets": [change(widget, ["rev": "final"])], "segments": [Made.card(widget), words],
        ], stream: 3)
        await stage.settle()
        XCTAssertTrue(try segment(3, "w") === view)
        XCTAssertEqual(stage.view.seen[try id(3, "w")] ?? -1, top, accuracy: 0.5)
        XCTAssertEqual(input(3, "w").value(of: task, in: card), .tick(false))
        XCTAssertFalse(view.host.model.abilities.isAnswering)
        XCTAssertEqual(stage.view.blocks.last?.id.part, .footer)
        assertHeightsAreRight()
    }
}
