import Foundation
@testable import ViewerShared
import XCTest

final class ConversationListTests: XCTestCase {
    private let copy = SharedCopy.fallback
    /// Noon, wherever this runs.
    private let now = DateComponents(calendar: Calendar(identifier: .gregorian), year: 2026, month: 12, day: 29, hour: 12).date!

    private func entry(_ turn: UInt64, of conversation: UInt64? = nil, on day: String = "2026-12-29", unseen: Bool = false, failed: Bool = false) -> HistoryEntry {
        var entry = HistoryEntry(id: "\(turn)", turnId: turn, conversationId: conversation ?? turn, title: "T\(turn)", createdDate: day)
        (entry.unseen, entry.status) = (unseen, failed ? "failed" : "completed")
        return entry
    }

    func testWhatWaitsStandsAboveTheDays() {
        let feed = ViewerHistoryFeed(
            activeThreads: [
                ViewerActiveThread(id: "9", turnId: 9, conversationId: 2, status: "needs_attention", pendingQuestion: PendingQuestion(question: "Which?")),
                ViewerActiveThread(id: "8", turnId: 8, conversationId: 8),
            ],
            items: [
                // The last turn of the one that asks.
                entry(7, of: 2), entry(6), entry(5, unseen: true), entry(4, on: "2026-12-28", failed: true),
                entry(3, on: "2026-12-28", unseen: true), entry(1, on: "2025-12-28"),
            ]
        )
        let sections = ConversationSection.sections(of: feed, copy, now: now)
        XCTAssertEqual(sections.map(\.title), [nil, "Not seen yet", "Today", "Yesterday", "Sun 28 December 2025"])
        XCTAssertEqual(sections.map { $0.rows.map(\.turnId) }, [[9, 8], [5, 3], [6], [4], [1]])
        XCTAssertEqual(sections.flatMap(\.rows).map(\.state), [.question, .running, .unseen, .unseen, .plain, .failed, .plain])
    }

    func testWhatALineSays() {
        func details(_ row: ConversationRow) -> [String] { [row.title, row.detail(copy)] }
        let runs = ViewerActiveThread(id: "8", turnId: 8, conversationId: 8, elapsedSecs: 60, request: "When\n does it  leave?")
        XCTAssertEqual(details(.active(runs)), ["When does it leave?", "Running"])
        XCTAssertEqual(ConversationRow.active(runs).time(copy, since: 5, now: now), "1m 5s")
        var waits = runs
        waits.status = "queued"
        XCTAssertEqual(details(.active(waits))[1], "Queued")
        var reads = runs
        reads.latestStatus = "Reading the tides"
        XCTAssertEqual(details(.active(reads))[1], "Reading the tides")

        var ended = entry(3)
        ended.answerSnippet = "At nine.\n\nFrom the quay."
        XCTAssertEqual(details(.ended(ended)), ["T3", "At nine. From the quay."])
        ended.failed = true
        XCTAssertEqual(details(.ended(ended))[1], "Could not answer")
        var stopped = entry(4)
        stopped.status = "cancelled"
        XCTAssertEqual(details(.ended(stopped))[1], "Stopped")
        stopped.title = ""
        XCTAssertEqual(details(.ended(stopped))[0], "#4")
        stopped.createdAtMs = Int64(now.timeIntervalSince1970 * 1_000) - 5 * 60_000
        XCTAssertEqual(ConversationRow.ended(stopped).time(copy, since: 0, now: now), "5m ago")
    }

    /// The daemon lists what waits by its words alone.
    func testWhatWaitsIsKnownByItsWords() {
        let reducer = ConversationReducer()
        var state = ConversationState()
        func apply(_ event: ConversationEvent, stream: UInt64? = nil) { reducer.reduce(&state, event, stream: stream, nowMs: 0) }
        var queued: [UInt64?] {
            guard case .turn(let turn)? = state.items.first else { return [] }
            return turn.queued.map(\.turnId)
        }
        func snapshot(_ texts: [String]) -> ConversationEvent {
            .snapshot(StreamSnapshot(
                turnId: 1, conversationId: 1, status: "running", prompt: "p", queuedMessages: texts.map { InboxMessage(text: $0) }
            ))
        }
        apply(.threadLoaded(ViewerThread(id: "1", title: "T", turns: [ViewerTurn(id: "1", turnId: 1, prompt: "p", status: "running")])))
        apply(.queued(conversationId: 1, message: InboxMessage(text: "again", turnId: 5)))
        apply(.queued(conversationId: 1, message: InboxMessage(text: "again", turnId: 6)))
        apply(snapshot(["from elsewhere", "again", "again"]), stream: 1)
        XCTAssertEqual(queued, [nil, 5, 6])
        apply(.withdrawn(turnId: 5))
        XCTAssertEqual(queued, [nil, 6])
        // Still in the list of the daemon, and then not any more.
        for texts in [["again", "again"], ["again"]] {
            apply(.detached, stream: 1)
            apply(snapshot(texts), stream: 2)
            XCTAssertEqual(queued, [6], "\(texts)")
            apply(.detached, stream: 2)
        }
    }
}
