import Foundation
@testable import ViewerShared
import XCTest

final class ConversationListTests: XCTestCase {
    private let copy = SharedCopy.shared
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
                entry(6), entry(5, unseen: true), entry(4, on: "2026-12-28", failed: true),
                entry(3, on: "2026-12-28", unseen: true), entry(1, on: "2025-12-28"),
            ]
        )
        let sections = ConversationSection.sections(of: feed, copy, now: now, isSearch: false)
        XCTAssertEqual(sections.map(\.title), [nil, "Not seen yet", "Today", "Yesterday", "Sun 28 December 2025"])
        XCTAssertEqual(sections.map { $0.rows.map(\.turnId) }, [[9, 8], [5, 3], [6], [4], [1]])
        XCTAssertEqual(sections.flatMap(\.rows).map(\.state), [.question, .running, .unseen, .unseen, .plain, .failed, .plain])
        // The best comes first, whatever day it is of.
        let found = ConversationSection.sections(of: feed, copy, now: now, isSearch: true)
        XCTAssertEqual(found.map(\.title), [nil])
        XCTAssertEqual(found.flatMap(\.rows).map(\.turnId), [9, 8, 6, 5, 4, 3, 1])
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
        ended.status = "failed"
        XCTAssertEqual(details(.ended(ended))[1], "Could not answer")
        var stopped = entry(4)
        stopped.status = "cancelled"
        XCTAssertEqual(details(.ended(stopped))[1], "Stopped")
        stopped.title = ""
        XCTAssertEqual(details(.ended(stopped))[0], "#4")
        stopped.createdAtMs = Int64(now.timeIntervalSince1970 * 1_000) - 5 * 60_000
        XCTAssertEqual(ConversationRow.ended(stopped).time(copy, since: 0, now: now), "5m ago")
    }

    /// On whichever device it was queued or taken back.
    func testWhatWaitsComesAndGoesWithItsTurn() {
        let reducer = ConversationReducer()
        var state = ConversationState()
        func apply(_ event: ConversationEvent, stream: UInt64? = nil) { reducer.reduce(&state, event, stream: stream, nowMs: 0) }
        var queued: [UInt64?] {
            guard case .turn(let turn)? = state.items.first else { return [] }
            return turn.queued.map(\.turnId)
        }
        apply(.threadLoaded(ViewerThread(id: "1", title: "T", turns: [ViewerTurn(id: "1", turnId: 1, prompt: "p", status: "running")])))
        let waits = [5, 6].map { InboxMessage(text: "again", turnId: $0) }
        apply(.snapshot(StreamSnapshot(turnId: 1, conversationId: 1, status: "running", prompt: "p", queuedMessages: waits)), stream: 1)
        apply(.queued(conversationId: 1, message: InboxMessage(text: "last", turnId: 7)), stream: 1)
        XCTAssertEqual(queued, [5, 6, 7])
        apply(.unqueued(turnId: 6), stream: 1)
        XCTAssertEqual(queued, [5, 7])
        // The answer took one in, which stays below it.
        apply(.queued(conversationId: 1, message: InboxMessage(text: "also", turnId: 8)), stream: 1)
        apply(.unqueued(turnId: 8, isTakenIn: true), stream: 1)
        XCTAssertEqual(queued, [5, 7])
        guard case .turn(let message)? = state.items.last else { return XCTFail("no message") }
        XCTAssertEqual([message.turn.turnId], [8])
        XCTAssertEqual([message.turn.prompt, message.turn.status], ["also", "completed"])
        XCTAssertEqual(state.liveTurn?.turn.turnId, 1)
        // It is the next turn now, and has what is left.
        apply(.done(StreamDone(turnId: 1, conversationId: 1)), stream: 1)
        apply(.snapshot(StreamSnapshot(turnId: 5, conversationId: 1, status: "running", prompt: "again", queuedMessages: [InboxMessage(text: "last", turnId: 7)])), stream: 2)
        XCTAssertEqual(queued, [])
    }
}
