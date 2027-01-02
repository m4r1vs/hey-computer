import AppKit
import SwiftUI
@testable import ViewerCards
@testable import ViewerConversation
@testable import ViewerMarkdown
@testable import ViewerShared
import XCTest

final class SheetStackTests: XCTestCase {
    private func item(_ kind: SheetStack.Item.Kind, _ height: CGFloat, gap: CGFloat = 14, turn: Int = 1) -> SheetStack.Item {
        .init(kind: kind, turn: turn, gap: gap, height: height)
    }

    private func stack(_ items: [SheetStack.Item]) -> SheetStack { SheetStack(items, padding: .init(top: 18, bottom: 14)) }

    func testAnAnswerIsOneWithItsCards() {
        func runs(_ kinds: [(SheetStack.Item.Kind, Int)]) -> [Range<Int>] { SheetStack.runs(of: kinds.map { item($0.0, 10, turn: $0.1) }) }
        XCTAssertEqual(runs([]), [])
        XCTAssertEqual(runs([(.text, 1), (.card, 1), (.text, 1), (.card, 1), (.line, 1)]), [0..<5])
        XCTAssertEqual(runs([(.prompt, 1), (.text, 1), (.line, 1), (.prompt, 2), (.card, 2)]), [0..<1, 1..<3, 3..<4, 4..<5])
        XCTAssertEqual(runs([(.text, 1), (.text, 2)]), [0..<1, 1..<2], "also without a question")
    }

    func testTheRoomIsOnTheSheetsAndBetweenThem() {
        let stack = stack([
            item(.prompt, 40), item(.text, 100), item(.card, 300, gap: 42), item(.text, 50, gap: 42), item(.line, 20), item(.prompt, 40, gap: 44, turn: 2),
        ])
        XCTAssertEqual(stack.tops, [0, 72, 182, 492, 556, 614])
        XCTAssertEqual(stack.sheets, [
            .init(blocks: 0..<1, isPrompt: true, top: 0, height: 40), .init(blocks: 1..<5, isPrompt: false, top: 54, height: 536),
            .init(blocks: 5..<6, isPrompt: true, top: 614, height: 40),
        ])
        XCTAssertEqual(stack.height, 654)
    }

    /// And at the end of all there is so much below the last words that the face does not cover them.
    func testACardHasItsOwnRoomAtTheEdges() {
        XCTAssertEqual(stack([item(.card, 300)]).sheets, [.init(blocks: 0..<1, isPrompt: false, top: 0, height: 314)])
        XCTAssertEqual(stack([item(.card, 300), item(.line, 24)]).height, 360)
        XCTAssertEqual(stack([item(.line, 24)]).height, 70, "a line alone has a slim sheet")
        XCTAssertEqual(stack([item(.text, 0)]).height, 0)
    }

    func testOfASheetNoMoreIsDrawnThanNeeded() {
        let sheet = SheetStack.Sheet(blocks: 0..<1, isPrompt: false, top: 100, height: 500)
        XCTAssertEqual(SheetStack.shown(sheet, in: 0...800), 100...600)
        XCTAssertEqual(SheetStack.shown(sheet, in: 200...400), 140...460, "its corners are out of sight")
        XCTAssertEqual(SheetStack.shown(sheet, in: 580...900), 520...600)
        XCTAssertEqual(SheetStack.shown(sheet, in: 0...120), 100...180)
        XCTAssertNil(SheetStack.shown(sheet, in: 600...900))
        XCTAssertNil(SheetStack.shown(sheet, in: 0...100))
    }
}

/// The floating prompt: 640 points wide, and nothing below the text but its sheets.
@MainActor
final class SheetTests: XCTestCase {
    private var stage: ConversationStage!
    private var view: ConversationView { stage.view }

    override func setUp() async throws {
        stage = ConversationStage(size: NSSize(width: 640, height: 600))
        view.setInsets(top: 18, bottom: 14)
        view.hasScroller = false
        view.sheet = { _ in AnyView(Color.gray) }
    }

    override func tearDown() async throws { stage.close() }

    private func send(_ type: String, _ fields: [String: AnyCodable]) {
        stage.model.receive(type, fields.merging(["turnId": 1, "conversationId": 1]) { $1 }, stream: 3)
    }

    private func write(_ segments: [AnyCodable]) { send("stream_chunk", ["delta": "x", "html": "x", "segments": .array(segments)]) }

    private func words(_ id: String, _ count: Int) -> AnyCodable {
        Made.markdown(id, (0..<count).map { "<p>\(Made.prose(2, from: $0))</p>" }.joined(), first: id == "m0")
    }

    /// The glass is there, below all else, and what is on it does not reach over its edges.
    private func assertSheetsAreRight(file: StaticString = #filePath, line: UInt = #line) {
        let visible = view.scrollView.documentVisibleRect
        let glass = view.sheets.filter { !$0.isPrompt }.compactMap { SheetStack.shown($0, in: visible.minY...visible.maxY) }
        XCTAssertEqual(view.sheetViews.map(\.frame), glass.map {
            NSRect(x: 12, y: $0.lowerBound, width: 600, height: $0.upperBound - $0.lowerBound)
        }, file: file, line: line)
        let all = view.scrollView.documentView?.subviews ?? []
        XCTAssertFalse(all.dropFirst(view.sheetViews.count).contains { $0 is SheetView }, file: file, line: line)
        for sheet in view.sheets where !sheet.isPrompt {
            for index in sheet.blocks {
                guard let frame = view.view(of: view.blocks[index].id)?.frame else { continue }
                XCTAssertGreaterThanOrEqual(frame.minY, sheet.top, file: file, line: line)
                XCTAssertLessThanOrEqual(frame.maxY, sheet.top + sheet.height, file: file, line: line)
            }
        }
        for (above, below) in zip(view.sheets, view.sheets.dropFirst()) {
            XCTAssertEqual(below.top - above.top - above.height, below.isPrompt ? SheetStack.gapBetweenTurns : SheetStack.gap, accuracy: 0.01, file: file, line: line)
        }
        XCTAssertEqual(view.contentHeight, view.sheets.last.map { $0.top + $0.height } ?? 0, file: file, line: line)
        XCTAssertEqual(view.shadows.frames.count, glass.count, file: file, line: line)
    }

    func testASheetGrowsWithItsTextAndItsCards() async throws {
        stage.model.receive("stream_start", ["localId": "stream-3", "prompt": "Why?", "optimistic": true], stream: nil)
        send("stream_start", ["localId": "stream-3", "prompt": "Why?"])
        var heights: [CGFloat] = []
        view.onContentHeight = { heights.append($0) }
        for count in 1...5 {
            write([words("m0", count)])
            assertSheetsAreRight()
            await stage.settle()
            assertSheetsAreRight()
            XCTAssertEqual(view.sheets.map(\.isPrompt), [true, false])
        }
        XCTAssertGreaterThan(heights.count, 4)
        // What the line of a turn takes when it comes is all that a height is ever less than the last one.
        let least = zip(heights, heights.dropFirst()).map { $1 - $0 }.min() ?? 0
        XCTAssertGreaterThan(least, -60, "\(heights)")
        let first = view.sheetViews[0]

        let widget = try Made.widget("w", "expand/day_plan")
        send("stream_widget", ["widgets": [widget], "segments": [words("m0", 5), Made.card(widget)]])
        await stage.settle()
        XCTAssertEqual(view.sheets.map(\.isPrompt), [true, false])
        assertSheetsAreRight()
        write([words("m0", 2), Made.card(widget), words("m1", 2)])
        await stage.settle()
        XCTAssertEqual(view.sheets.map(\.isPrompt), [true, false])
        assertSheetsAreRight()
        send("stream_done", ["html": "x", "markdown": "x", "widgets": [widget], "segments": [words("m0", 2), Made.card(widget)]])
        await stage.settle()
        XCTAssertEqual(view.sheets.map(\.isPrompt), [true, false])
        XCTAssertEqual(view.blocks.last?.id.part, .footer)
        assertSheetsAreRight()
        view.scroll(to: .y(0))
        XCTAssertTrue(view.sheetViews.contains { $0 === first }, "a sheet is used again")
        let card = try XCTUnwrap(view.blocks.first { $0.kind == .card }.flatMap { view.view(of: $0.id) })
        XCTAssertEqual([card.frame.minX, card.frame.width], [12, 600])
        // What was asked ends near the right edge, and its shadow is that of the bubble.
        let bubble = try XCTUnwrap(view.bubbleShadows.frames.first)
        XCTAssertEqual(bubble.maxX, 628, accuracy: 0.5)
        XCTAssertLessThan(bubble.width, 120)
    }

    private func bubble(_ turn: Int) throws -> HostedBlock {
        try XCTUnwrap(view.blocks.filter { $0.kind == .prompt }.map { view.view(of: $0.id) }[turn] as? HostedBlock)
    }

    func testWhatWasAskedStaysUntilTheNextQuestionPushesItOut() async throws {
        let long = (0..<14).map { "Line \($0) of a long question" }.joined(separator: "\n")
        stage.load([
            Made.turn(1, segments: [words("m0", 30)]), Made.turn(2, prompt: long, segments: [words("m0", 30)]), Made.turn(3, segments: [words("m0", 9)]),
        ], place: .y(0))
        await stage.settle()
        func top(_ turn: Int) -> CGFloat { view.sheets.filter(\.isPrompt)[turn].top }
        let height = try bubble(0).frame.height

        // Also far down in the answer, where its own place is long gone.
        for y in [1, 300, 1_500, top(1) - SheetStack.gap - height] as [CGFloat] {
            view.scroll(to: .y(y))
            await stage.settle()
            view.scroll(to: .y(min(y, top(1) - SheetStack.gap - height)))
            XCTAssertEqual(try bubble(0).frame.minY, 0, accuracy: 0.01)
            XCTAssertEqual(try bubble(0).frame.height, height)
            let seen = try XCTUnwrap(view.bubbleShadows.frames.first)
            XCTAssertEqual(seen.minY, 0, accuracy: 0.01)
            XCTAssertEqual(seen.maxX, 628, accuracy: 0.5)
            assertSheetsAreRight()
        }
        // It can be clicked on, and what is beside it too.
        let frame = try bubble(0).frame
        func hit(_ x: CGFloat) -> NSView? {
            view.hitTest(view.convert(NSPoint(x: x, y: frame.midY), to: view.superview))
        }
        XCTAssertTrue(try hit(600)?.isDescendant(of: bubble(0)) == true)
        XCTAssertFalse(try hit(100)?.isDescendant(of: bubble(0)) == true)

        view.scroll(to: .y(top(1) - 30))
        XCTAssertEqual(try bubble(0).frame.maxY, 30 - SheetStack.gap, accuracy: 0.01, "pushed out")
        XCTAssertLessThan(try bubble(0).alphaValue, 0.5)
        XCTAssertEqual(try bubble(1).frame.minY, 30, accuracy: 0.01)
        XCTAssertEqual(try bubble(1).alphaValue, 1)

        // A long one gets lower at its end, and the answer stays right below it.
        view.scroll(to: .y(top(1) + 100))
        await stage.settle()
        let full = view.sheets.filter(\.isPrompt)[1].height
        XCTAssertGreaterThan(full, 250)
        XCTAssertEqual(try bubble(1).frame.minY, 0, accuracy: 0.01)
        XCTAssertEqual(try bubble(1).frame.height, full - 100, accuracy: 0.01)
        view.scroll(to: .y(top(1) + full + 400))
        await stage.settle()
        XCTAssertEqual(try bubble(1).frame.height, ConversationView.keptHeight)
        XCTAssertEqual(view.sheets.filter(\.isPrompt)[1].height, full, "its room is what it was")
        view.scroll(to: .y(top(1)))
        await stage.settle()
        XCTAssertEqual(try bubble(1).frame.height, full, accuracy: 0.01)
        assertSheetsAreRight()
    }

    func testALongQuestionKeepsItsWidth() async throws {
        let long = "One\nTwo\nThree\nFour\nFive\n" + (0..<60).map { "word \($0)" }.joined(separator: " ")
        stage.load([Made.turn(1, prompt: long, segments: [words("m0", 30)])], place: .y(0))
        await stage.settle()
        let width = try XCTUnwrap(view.bubbleShadows.frames.first).width
        XCTAssertGreaterThan(width, 400)
        for y in stride(from: CGFloat(20), through: 400, by: 40) {
            view.scroll(to: .y(y))
            await stage.settle()
            XCTAssertEqual(try XCTUnwrap(view.bubbleShadows.frames.first).width, width)
        }
        XCTAssertEqual(try bubble(0).frame.height, ConversationView.keptHeight)
    }

    func testAQuestionThatIsHigherThanTheViewCanBeRead() async throws {
        let long = (0..<120).map { "Line \($0)" }.joined(separator: "\n")
        stage.load([Made.turn(1, prompt: long, segments: [words("m0", 30)])], place: .y(0))
        await stage.settle()
        let full = view.sheets[0].height, room = view.scrollView.frame.height - 14
        XCTAssertGreaterThan(full, 1_500)
        view.scroll(to: .y(700))
        XCTAssertEqual(try bubble(0).frame.minY, -700, accuracy: 0.01, "it scrolls as all else")
        XCTAssertEqual(try bubble(0).alphaValue, 1)
        XCTAssertNil(try bubble(0).limit)
        // Its end is there, and only then it is kept.
        view.scroll(to: .y(full - room))
        XCTAssertEqual(try bubble(0).frame.maxY, room, accuracy: 0.01)
        view.scroll(to: .y(full - room + 100))
        XCTAssertEqual(try bubble(0).frame.minY, 0, accuracy: 0.01)
        XCTAssertEqual(try bubble(0).limit, HeightLimit(height: room - 100, from: full - room))
        view.scroll(to: .y(full + 300))
        XCTAssertEqual(try bubble(0).frame.height, ConversationView.keptHeight)
    }

    func testABubbleIsPushedOutIntoTheRoomAbove() async throws {
        view.topRoom = 40
        stage.load([Made.turn(1, segments: [words("m0", 9)]), Made.turn(2, segments: [words("m0", 9)])], place: .y(0))
        await stage.settle()
        XCTAssertEqual(try bubble(0).frame.minY, 40, accuracy: 0.01)
        XCTAssertEqual(view.scrollView.frame.height, view.bounds.height - 40)
        let next = view.sheets.filter(\.isPrompt)[1].top
        view.scroll(to: .y(next - 34))
        XCTAssertEqual(try bubble(0).frame.maxY, 60, accuracy: 0.01)
        XCTAssertEqual(try bubble(0).alphaValue, try 20 / bubble(0).frame.height, accuracy: 0.01)
        XCTAssertEqual(try bubble(1).frame.minY, 74, accuracy: 0.01)
    }

    func testNoLineSaysThatATurnWorks() async throws {
        stage.model.showsWork = false
        stage.model.receive("stream_start", ["localId": "stream-3", "prompt": "Why?", "optimistic": true], stream: nil)
        send("stream_start", ["localId": "stream-3", "prompt": "Why?"])
        await stage.settle()
        XCTAssertEqual(view.blocks.map(\.kind), [.prompt])
        write([words("m0", 1)])
        await stage.settle()
        XCTAssertEqual(view.sheets.map(\.isPrompt), [true, false])
        XCTAssertFalse(view.blocks.contains { $0.id.part == .steps })
    }

    func testSheetsScrollWithTheirText() async throws {
        let widget = try Made.widget("w", "expand/day_plan")
        stage.load([Made.turn(1, segments: [words("m0", 9), Made.card(widget), words("m1", 9)], widgets: [widget])], place: .y(0))
        await stage.settle()
        for step in 0...20 {
            stage.readerScrolls(to: stage.endY * CGFloat(step) / 20)
            assertSheetsAreRight()
            await stage.settle()
            assertSheetsAreRight()
        }
        // What fades out, or is below the composer, casts no shadow.
        let height = view.scrollView.contentView.bounds.height
        view.scroll(to: .y(0))
        let end = stage.endY
        XCTAssertEqual(view.shadows.area, CGRect(x: 0, y: 0, width: 640, height: height))
        view.underlap = 64
        XCTAssertEqual(stage.endY, end + 64, "the end can be read above the composer")
        view.scroll(to: .y(20))
        let below = ConversationView.fade
        XCTAssertEqual(view.shadows.area, CGRect(x: 0, y: below, width: 640, height: height - 50 - below))
        XCTAssertEqual(Double(truncating: try XCTUnwrap(view.edge.locations?.last)) * height, below, accuracy: 0.01)
        XCTAssertEqual((view.edge.colors?.last as! CGColor?)?.alpha, 1, "nothing fades at the lower edge")
        view.scroll(to: .y(400))
        XCTAssertEqual(view.shadows.area.minY, ConversationView.fade)
        view.underlap = 0
        // Between two sheets there is nothing to click on.
        view.scroll(to: .y(view.sheets[1].top - 200))
        let between = view.convert(NSPoint(x: 320, y: view.sheets[1].top - 5), from: view.scrollView.documentView)
        let hit = view.hitTest(view.convert(between, to: view.superview))
        XCTAssertTrue(hit == nil || hit === view.scrollView.documentView, "\(String(describing: hit))")
        XCTAssertNil(view.sheetViews[0].hitTest(NSPoint(x: 100, y: 100)))
    }

    func testTheWindowHasNone() async throws {
        let widget = try Made.widget("w", "expand/day_plan")
        view.sheet = nil
        stage.load([Made.turn(1, segments: [words("m0", 1), Made.card(widget)], widgets: [widget])])
        await stage.settle()
        XCTAssertEqual(view.sheets, [])
        XCTAssertEqual(view.sheetViews, [])
        XCTAssertEqual(view.shadows.frames, [])
        XCTAssertNil(view.layer?.mask)
        let card = try XCTUnwrap(view.blocks.first { $0.kind == .card }.flatMap { view.view(of: $0.id) })
        XCTAssertEqual(card.frame.width, 508)
        // Under the middle of the composer, also with a scroll bar that takes room.
        view.hasScroller = true
        view.scrollView.scrollerStyle = .legacy
        for width in [640, 1_100] as [CGFloat] {
            stage.resize(width: width, height: 300)
            await stage.settle()
            XCTAssertLessThan(view.scrollView.contentSize.width, width)
            let card = try XCTUnwrap(view.blocks.first { $0.kind == .card }.flatMap { view.view(of: $0.id) })
            XCTAssertEqual(card.frame.midX, width / 2, accuracy: 0.5)
            XCTAssertEqual(min(width - 40, ConversationView.maxComposerWidth) / card.frame.width, 1.18, accuracy: 0.002)
        }
    }
}
