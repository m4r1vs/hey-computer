import Foundation
@testable import HeyComputerViewer
@testable import ViewerShared
import XCTest

@MainActor
final class ConversationPickerTests: XCTestCase {
    private var state: AppState!

    override func setUp() async throws {
        // It is never started.
        state = AppState(bridge: BridgeClient(binaryOverride: "/usr/bin/false"))
        state.historyFeed = ViewerHistoryFeed(
            activeThreads: [
                ViewerActiveThread(id: "9", turnId: 9, conversationId: 9, status: "needs_attention", pendingQuestion: PendingQuestion(question: "Which?")),
                ViewerActiveThread(id: "8", turnId: 8, conversationId: 8),
            ],
            items: [HistoryEntry(id: "7", turnId: 7, conversationId: 7, title: "T")]
        )
    }

    func testTheSwitcherBeginsBelowWhatIsAsked() {
        let picker = ConversationPicker(appState: state, limit: 9) { _ in }
        picker.reset()
        XCTAssertEqual(picker.selection, 8)
        picker.point(at: 7, true)
        picker.point(at: 7, false)
        XCTAssertEqual(picker.selection, 7, "Return has to have one")
    }

    /// A marked row would look like one that is special.
    func testThePageMarksNothingByItself() {
        var opened: [UInt64] = []
        let picker = ConversationPicker(appState: state, startsAtFirst: false) { opened.append($0) }
        picker.reset()
        XCTAssertNil(picker.selection)
        picker.activate()
        XCTAssertEqual(opened, [])
        picker.point(at: 7, true)
        XCTAssertEqual(picker.selection, 7)
        // The pointer is at the next row before it has left this one.
        picker.point(at: 8, true)
        picker.point(at: 7, false)
        XCTAssertEqual(picker.selection, 8)
        picker.point(at: 8, false)
        XCTAssertNil(picker.selection)
        picker.move(by: 1)
        picker.move(by: 1)
        XCTAssertEqual(picker.selection, 8)
        picker.point(at: 8, false)
        XCTAssertEqual(picker.selection, 8, "the keys are there")
        picker.activate()
        XCTAssertEqual(opened, [8])
        picker.reset()
        XCTAssertNil(picker.selection)
    }
}
