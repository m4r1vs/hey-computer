import Foundation
@testable import ViewerShared
import XCTest

/// Where the events do not say what became of a turn, the page asks for another load
/// and does not settle on a guess.
final class ConversationDoubtTests: XCTestCase {
    private var state = ConversationState()

    override func setUp() { state = ConversationState() }

    private func send(_ event: ConversationEvent, _ stream: UInt64? = nil) {
        ConversationReducer().reduce(&state, event, stream: stream, nowMs: 1_000)
    }

    private func load(_ turns: (UInt64, String)...) {
        send(.threadLoaded(ViewerThread(id: "t", title: "T", turns: turns.map { id, status in
            ViewerTurn(id: "\(id)", turnId: id, conversationId: 57, prompt: "\(id)", status: status)
        })))
    }

    private func start(_ stream: UInt64, _ turn: UInt64? = nil) {
        send(.start(StreamStart(localId: "stream-\(stream)", turnId: turn, conversationId: 57, prompt: "And on Sunday?")), turn == nil ? nil : stream)
    }

    private var turns: [ConversationTurn] {
        state.items.compactMap { if case .turn(let turn) = $0 { turn } else { nil } }
    }

    private var statuses: [String] { turns.map { "\($0.turn.turnId ?? 0) \($0.turn.status)" } }

    func testALoadFromBeforeATurnDoesNotTakeItAway() {
        load((57, "completed"))
        start(3)
        start(3, 61)
        send(.done(StreamDone(turnId: 61, conversationId: 57, markdown: "Yes.", html: "<p>Yes.</p>")), 3)
        XCTAssertNil(state.need)
        load((57, "completed"))
        XCTAssertEqual(statuses, ["57 completed", "61 completed"])
        XCTAssertEqual(turns[1].turn.markdown, "Yes.")
        XCTAssertEqual(state.need?.action, .reload(turnId: 61))
        load((57, "completed"), (61, "completed"))
        XCTAssertNil(state.need)
        // Once the store had it, its word counts: the reader has gone to an older branch.
        load((57, "completed"))
        XCTAssertEqual(statuses, ["57 completed"])
        XCTAssertNil(state.need)
    }

    func testTheEndOfATurnThatWasOnlyAttachedToIsReadAgain() {
        for isFailure in [false, true] {
            load((57, "completed"), (61, "running"))
            send(.snapshot(StreamSnapshot(turnId: 61, conversationId: 57, status: "running", prompt: "61")), 4)
            XCTAssertNil(state.need)
            send(isFailure ? .failed(localId: nil, turnId: 61, message: "No.", connectionLost: false)
                : .done(StreamDone(turnId: 61, conversationId: 57)), 4)
            XCTAssertEqual(state.need?.action, .reload(turnId: 61))
            load((57, "completed"), (61, isFailure ? "failed" : "completed"))
            XCTAssertNil(state.need)
            state = ConversationState()
        }
    }

    func testATurnThatTheStoreNeverHasIsNotAskedForForEver() {
        load((57, "completed"))
        start(3, 61)
        send(.done(StreamDone(turnId: 61, conversationId: 57)), 3)
        var loads = 0
        repeat {
            load((57, "completed"))
            loads += 1
        } while state.need != nil && loads < 30
        XCTAssertLessThan(loads, 12)
        XCTAssertEqual(statuses, ["57 completed", "61 completed"])
    }

    /// A thread has a turn that failed only if it was loaded by that turn.
    func testATurnThatFailedStaysAndIsNotAskedFor() {
        load((57, "completed"))
        start(3, 61)
        send(.progress(turnId: 61, status: "Reading"), 3)
        send(.failed(localId: nil, turnId: 61, message: "Out of tea."), 3)
        load((57, "completed"))
        XCTAssertEqual(statuses, ["57 completed", "61 failed"])
        XCTAssertNil(state.need)
    }

    func testATurnThatALoadLeavesOutIsAskedForByItsNumber() {
        load((57, "completed"), (61, "running"), (62, "queued"))
        send(.needFailed)
        load((57, "completed"), (62, "completed"))
        XCTAssertEqual(statuses, ["57 completed", "61 running", "62 completed"])
        XCTAssertEqual(state.need?.action, .attach(conversationId: 57, turnId: 61))
        send(.needFailed)
        XCTAssertEqual(state.need?.action, .reload(turnId: 61))
        load((57, "completed"), (61, "failed"), (62, "completed"))
        XCTAssertEqual(statuses, ["57 completed", "61 failed", "62 completed"])
        XCTAssertNil(state.need)
    }

    func testAFailureOnAnotherStreamIsNotThatOfTheTurn() {
        load((57, "completed"), (58, "needs_attention"))
        let before = state.need
        XCTAssertEqual(before?.action, .attach(conversationId: 57, turnId: 58))
        send(.failed(localId: nil, turnId: 58, message: "The agent has gone away."), 9)
        XCTAssertEqual(statuses.last, "58 needs_attention")
        XCTAssertNotNil(state.need)

        send(.snapshot(StreamSnapshot(turnId: 58, conversationId: 57, status: "running", prompt: "58")), 10)
        send(.failed(localId: nil, turnId: 58, message: "The agent has gone away."), 11)
        XCTAssertEqual(statuses.last, "58 running")
        // Its own stream can say so.
        send(.failed(localId: nil, turnId: 58, message: "Out of tea."), 10)
        XCTAssertEqual(statuses.last, "58 failed")
    }

    /// The answer to a question came too late, and the turn that asked was not shown.
    func testATurnThatFailsBeforeItSpokeIsLookedUp() {
        load((57, "completed"))
        start(3)
        start(3, 58)
        send(.failed(localId: nil, turnId: 58, message: "The agent has gone away."), 3)
        XCTAssertEqual(state.need?.action, .reload(turnId: 58))
        load((57, "completed"), (58, "running"))
        XCTAssertEqual(statuses.last, "58 running")
        XCTAssertEqual(state.need?.action, .attach(conversationId: 57, turnId: 58))
    }

    func testAnAskThatTheDaemonIsTooSlowToTakeIsLookedUpOnce() {
        load((57, "completed"))
        start(3)
        send(.failed(localId: "stream-3", turnId: nil, message: "No answer in 10 s."), 3)
        XCTAssertEqual(statuses.last, "0 failed")
        XCTAssertEqual(state.need?.action, .reload(turnId: 57))
        let refused = state
        load((57, "completed"))
        XCTAssertEqual(statuses, ["57 completed", "0 failed"])
        XCTAssertNil(state.need)

        // Or it had taken it.
        state = refused
        send(.threadLoaded(ViewerThread(id: "t", title: "T", turns: [
            ViewerTurn(id: "57", turnId: 57, conversationId: 57, prompt: "57"),
            ViewerTurn(id: "61", turnId: 61, conversationId: 57, prompt: "And on Sunday?", status: "running"),
        ])))
        XCTAssertEqual(statuses, ["57 completed", "61 running"])
    }

    func testAnAskThatWasTakenInIsLookedUp() {
        load((57, "completed"), (58, "completed"))
        start(3)
        start(3, 61)
        send(.taken(localId: "stream-3", turnId: 61, by: 58), 3)
        XCTAssertEqual(state.need?.reason, .missing)
        load((57, "completed"), (58, "completed"), (61, "completed"))
        XCTAssertNil(state.need)
    }

    func testStreamsThatKeepBreakingAreTriedLessOften() {
        load((57, "running"))
        var delays: [Int] = []
        for stream in 10..<18 {
            send(.snapshot(StreamSnapshot(turnId: 57, conversationId: 57, status: "running", prompt: "57")), UInt64(stream))
            send(.progress(turnId: 57, status: "Reading"), UInt64(stream))
            send(.failed(localId: nil, turnId: 57, message: "Lost", connectionLost: true), UInt64(stream))
            delays.append(state.need?.delayMs ?? -1)
        }
        XCTAssertEqual(delays, delays.sorted())
        XCTAssertEqual(delays.first, 500)
        XCTAssertEqual(delays.last, 10_000)
    }
}
