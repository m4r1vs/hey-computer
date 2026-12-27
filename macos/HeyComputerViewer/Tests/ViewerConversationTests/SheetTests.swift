import AppKit
import SwiftUI
@testable import ViewerCards
@testable import ViewerConversation
@testable import ViewerMarkdown
@testable import ViewerShared
import XCTest

final class SheetStackTests: XCTestCase {
    private func item(_ kind: SheetStack.Item.Kind, _ height: CGFloat, gap: CGFloat = 14) -> SheetStack.Item {
        .init(kind: kind, gap: gap, height: height)
    }

    private func stack(_ items: [SheetStack.Item]) -> SheetStack { SheetStack(items, padding: .init(top: 18, bottom: 14)) }

    func testEachRunBetweenTwoCardsIsOne() {
        XCTAssertEqual(SheetStack.runs(of: []), [])
        XCTAssertEqual(SheetStack.runs(of: [.text, .line, .text]), [0..<3])
        XCTAssertEqual(SheetStack.runs(of: [.text, .text, .card, .text, .line]), [0..<2, 2..<3, 3..<5])
        XCTAssertEqual(SheetStack.runs(of: [.card, .card, .line]), [0..<1, 1..<2, 2..<3])
    }

    func testTheRoomIsOnTheSheetsAndBetweenThem() {
        let stack = stack([item(.text, 40, gap: 72), item(.text, 100), item(.card, 300, gap: 42), item(.text, 50, gap: 42), item(.line, 20)])
        XCTAssertEqual(stack.tops, [18, 72, 196, 524, 588])
        XCTAssertEqual(stack.sheets, [
            .init(blocks: 0..<2, isCard: false, top: 0, height: 186), .init(blocks: 2..<3, isCard: true, top: 196, height: 300),
            .init(blocks: 3..<5, isCard: false, top: 506, height: 116),
        ])
        XCTAssertEqual(stack.height, 622)
    }

    func testALineAloneHasASlimSheetAndNothingHasNone() {
        let stack = stack([item(.card, 300), item(.text, 0), item(.card, 100), item(.line, 24)])
        XCTAssertEqual(stack.sheets.map(\.isCard), [true, true, false])
        XCTAssertEqual(stack.sheets[1].top, 310, "one gap, not two")
        XCTAssertEqual(stack.sheets[2].height, 44)
        XCTAssertEqual(stack.height, 464)
        XCTAssertEqual(self.stack([item(.text, 0)]).height, 0)
    }

    func testOfASheetNoMoreIsDrawnThanNeeded() {
        let sheet = SheetStack.Sheet(blocks: 0..<1, isCard: false, top: 100, height: 500)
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
        view.sheet = { AnyView(Color.gray) }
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
        let glass = view.sheets.filter { !$0.isCard }.compactMap { SheetStack.shown($0, in: visible.minY...visible.maxY) }
        XCTAssertEqual(view.sheetViews.map(\.frame), glass.map {
            NSRect(x: 0, y: $0.lowerBound, width: 640, height: $0.upperBound - $0.lowerBound)
        }, file: file, line: line)
        let all = view.scrollView.documentView?.subviews ?? []
        XCTAssertFalse(all.dropFirst(view.sheetViews.count).contains { $0 is SheetView }, file: file, line: line)
        for sheet in view.sheets {
            for index in sheet.blocks {
                guard let frame = view.view(of: view.blocks[index].id)?.frame else { continue }
                XCTAssertGreaterThanOrEqual(frame.minY, sheet.top, file: file, line: line)
                XCTAssertLessThanOrEqual(frame.maxY, sheet.top + sheet.height, file: file, line: line)
            }
        }
        for (above, below) in zip(view.sheets, view.sheets.dropFirst()) {
            XCTAssertEqual(below.top - above.top - above.height, SheetStack.gap, accuracy: 0.01, file: file, line: line)
        }
        XCTAssertEqual(view.contentHeight, view.sheets.last.map { $0.top + $0.height } ?? 0, file: file, line: line)
        XCTAssertEqual(view.shadows.frames.count, view.sheets.count { sheet in
            SheetStack.shown(sheet, in: visible.minY...visible.maxY) != nil
        }, file: file, line: line)
    }

    func testASheetGrowsWithItsTextAndSplitsAtACard() async throws {
        stage.model.receive("stream_start", ["localId": "stream-3", "prompt": "Why?", "optimistic": true], stream: nil)
        send("stream_start", ["localId": "stream-3", "prompt": "Why?"])
        var heights: [CGFloat] = []
        view.onContentHeight = { heights.append($0) }
        for count in 1...5 {
            write([words("m0", count)])
            assertSheetsAreRight()
            await stage.settle()
            assertSheetsAreRight()
            XCTAssertEqual(view.sheets.count, 1)
        }
        XCTAssertGreaterThan(heights.count, 4)
        // What the line of a turn takes when it comes is all that a height is ever less than the last one.
        let least = zip(heights, heights.dropFirst()).map { $1 - $0 }.min() ?? 0
        XCTAssertGreaterThan(least, -60, "\(heights)")
        let first = view.sheetViews[0]

        let widget = try Made.widget("w", "expand/day_plan")
        send("stream_widget", ["widgets": [widget], "segments": [words("m0", 5), Made.card(widget)]])
        await stage.settle()
        XCTAssertEqual(view.sheets.map(\.isCard), [false, true, false], "the line that it goes on is below the card")
        assertSheetsAreRight()
        write([words("m0", 2), Made.card(widget), words("m1", 2)])
        await stage.settle()
        XCTAssertEqual(view.sheets.map(\.isCard), [false, true, false])
        assertSheetsAreRight()
        send("stream_done", ["html": "x", "markdown": "x", "widgets": [widget], "segments": [words("m0", 2), Made.card(widget)]])
        await stage.settle()
        XCTAssertEqual(view.sheets.map(\.isCard), [false, true, false])
        XCTAssertEqual(view.blocks.last?.id.part, .footer)
        assertSheetsAreRight()
        view.scroll(to: .y(0))
        XCTAssertTrue(view.sheetViews.contains { $0 === first }, "a sheet is used again")
        guard view.sheets.count == 3 else { return }
        let card = try XCTUnwrap(view.view(of: view.blocks[view.sheets[1].blocks.lowerBound].id))
        XCTAssertEqual(card.frame.minX, 0)
        XCTAssertEqual(card.frame.width, 640)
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
        XCTAssertEqual(view.edges.colors?.count, 4)
        view.underlap = 64
        XCTAssertEqual(stage.endY, end + 64, "the end can be read above the composer")
        view.scroll(to: .y(20))
        XCTAssertEqual(view.shadows.area, CGRect(x: 0, y: 20, width: 640, height: height - 74))
        XCTAssertEqual(Double(truncating: view.edges.locations![2]) * height, height - 54, accuracy: 0.01, "nothing fades above the composer")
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
