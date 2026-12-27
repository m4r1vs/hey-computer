import Foundation
import ViewerShared
import XCTest

final class ConversationReducerTests: XCTestCase {
    private let reducer = ConversationReducer()

    private func state(after events: [ConversationEvent], nowMs: Int64 = 1000) -> ConversationState {
        ConversationSequence.play(events, nowMs: nowMs)
    }

    private func turns(_ state: ConversationState) -> [ConversationTurn] {
        state.items.compactMap { item in
            if case .turn(let turn) = item { turn } else { nil }
        }
    }

    private let stored = ViewerThread(id: "thread-12", title: "Trains", turns: [
        ViewerTurn(id: "12", turnId: 12, conversationId: 12, prompt: "Today?", markdown: "Two.", html: "<p>Two.</p>"),
        ViewerTurn(id: "57", turnId: 57, conversationId: 12, prompt: "Tomorrow?", markdown: "Three.", html: "<p>Three.</p>"),
    ])

    /// The ask of the app, then the daemon's word for it: turn 58 in reply to turn 57.
    private var replying: [ConversationEvent] {
        [
            .threadLoaded(stored),
            .start(StreamStart(localId: "stream-3", conversationId: 57, prompt: "Sunday?")),
            .start(StreamStart(localId: "stream-3", turnId: 58, conversationId: 57, prompt: "Sunday?")),
        ]
    }

    // MARK: - Which turn an event is about

    func testTheIdsOfAnEventNameItsTurn() {
        let question = PendingQuestion(question: "Morning?")
        let asked = replying + [.question(turnId: 58, conversationId: 12, question: question)]
        let unbound: [ConversationEvent] = [.start(StreamStart(localId: "stream-1", prompt: "Today?"))]

        /// On the stream of the turn, or another one.
        func isTaken(_ event: ConversationEvent, on stream: UInt64? = 3, after events: [ConversationEvent]) -> Bool {
            let before = state(after: events)
            var after = before
            reducer.reduce(&after, event, stream: stream, nowMs: 1000)
            return after.items != before.items
        }

        // The turn and the stream decide, not the conversation.
        XCTAssertTrue(isTaken(.progress(turnId: 58, status: "Searching"), after: replying))
        XCTAssertFalse(isTaken(.progress(turnId: 58, status: "Searching"), on: 4, after: replying))
        XCTAssertFalse(isTaken(.progress(turnId: 58, status: "Searching"), on: nil, after: replying))
        XCTAssertFalse(isTaken(.progress(turnId: 59, status: "Searching"), after: replying))
        XCTAssertFalse(isTaken(.progress(turnId: nil, status: "Searching"), after: replying))
        XCTAssertTrue(isTaken(.question(turnId: 58, conversationId: 99, question: PendingQuestion(question: "Now?")), after: asked))
        XCTAssertFalse(isTaken(.question(turnId: 59, conversationId: 12, question: question), after: asked))

        // An ask gets its id only from the start that has both.
        XCTAssertFalse(isTaken(.progress(turnId: 70, status: "Searching"), on: 1, after: unbound))
        let bound = unbound + [.start(StreamStart(localId: "stream-1", turnId: 70))]
        XCTAssertEqual(state(after: bound).liveTurn?.turn.id, "70")
        XCTAssertTrue(isTaken(.progress(turnId: 70, status: "Searching"), on: 1, after: bound))

        // A follow-up waits for the turn whose stream tells of it. The app's own word is no stream.
        let message = InboxMessage(atMs: 5, text: "And the prices?")
        XCTAssertTrue(isTaken(.queued(conversationId: 12, message: message), after: replying))
        XCTAssertFalse(isTaken(.queued(conversationId: 12, message: message), on: 4, after: replying))
        XCTAssertFalse(isTaken(.queued(conversationId: 58, message: message), on: nil, after: replying))

        XCTAssertTrue(isTaken(.attachEnded(conversationId: 12), after: asked))
        XCTAssertFalse(isTaken(.attachEnded(conversationId: 12), on: 4, after: asked))

        // An error without a turn is that of the ask of its stream.
        XCTAssertFalse(isTaken(.failed(localId: "stream-4", turnId: nil, message: "No"), on: 4, after: replying))
        XCTAssertFalse(isTaken(.failed(localId: "local-9", turnId: nil, message: "No"), on: nil, after: replying))
        XCTAssertTrue(isTaken(.failed(localId: "stream-1", turnId: nil, message: "No"), on: 1, after: unbound))
        XCTAssertTrue(isTaken(.failed(localId: nil, turnId: 58, message: "No"), after: replying))
        XCTAssertFalse(isTaken(.failed(localId: nil, turnId: 58, message: "No"), on: 4, after: replying))
        XCTAssertFalse(isTaken(.failed(localId: nil, turnId: 99, message: "No"), on: 98, after: replying))
        // Also before the card is there.
        let refused = state(after: [.threadLoaded(stored), .failed(localId: "stream-3", turnId: nil, message: "No"), replying[1]])
        XCTAssertEqual(turns(refused).last?.turn.status, "failed")
        XCTAssertEqual(turns(refused).last?.turn.errorMessage, "No")
    }

    // MARK: - What the page needs

    /// A conversation can wait for hours without a word. Nothing is asked for at once twice.
    func testWaitingIsAskedForMoreAndMoreSeldom() {
        var loaded = stored
        loaded.turns[1].status = "queued"
        var state = state(after: [.threadLoaded(loaded)])
        var delays: [Int] = []
        for _ in 0 ..< 8 {
            guard let need = state.need else { return XCTFail("nothing is needed") }
            XCTAssertEqual(need.reason, .waiting)
            XCTAssertEqual(need.action, .reload(turnId: 57))
            delays.append(need.delayMs)
            reducer.reduce(&state, .threadLoaded(loaded), stream: nil, nowMs: 1000)
        }
        XCTAssertEqual(delays, [0, 500, 1000, 2000, 4000, 8000, 10_000, 10_000])
        loaded.turns[1].status = "completed"
        reducer.reduce(&state, .threadLoaded(loaded), stream: nil, nowMs: 1000)
        XCTAssertNil(state.need)
    }

    /// The store says that a turn runs, and the daemon has nothing to attach to: it waits for its
    /// place again, or has just ended.
    func testAnAttachThatEndsAsksForTheThread() {
        var loaded = stored
        loaded.turns[1].status = "running"
        var state = state(after: [.threadLoaded(loaded)])
        var seen: [ConversationNeed] = []
        for stream in UInt64(1) ... 3 {
            seen += state.need.map { [$0] } ?? []
            reducer.reduce(&state, .attachEnded(conversationId: 12), stream: stream, nowMs: 1000)
            seen += state.need.map { [$0] } ?? []
            reducer.reduce(&state, .threadLoaded(loaded), stream: nil, nowMs: 1000)
        }
        XCTAssertEqual(seen.map(\.reason), [.unheard, .nothingToAttachTo, .unheard, .nothingToAttachTo, .unheard, .nothingToAttachTo])
        XCTAssertEqual(seen.map(\.delayMs), [0, 0, 500, 500, 1000, 1000])
    }

    func testTheConversationIsAGuessUntilTheDaemonNamesIt() {
        var events = replying
        XCTAssertEqual(state(after: events).live?.conversation, .guess(57))

        events.append(.queued(conversationId: 12, message: InboxMessage(text: "And the prices?")))
        XCTAssertEqual(state(after: events).live?.conversation, .guess(57))

        events.append(.question(turnId: 58, conversationId: 12, question: PendingQuestion(question: "Morning?")))
        XCTAssertEqual(state(after: events).live?.conversation, .named(12))
        XCTAssertEqual(state(after: events).liveTurn?.turn.conversationId, 12)

        // A start knows less than the daemon.
        events.append(.start(StreamStart(localId: "stream-3", turnId: 58, conversationId: 57)))
        XCTAssertEqual(state(after: events).live?.conversation, .named(12))

        let attached = state(after: [.threadLoaded(stored), .snapshot(StreamSnapshot(turnId: 58, conversationId: 12))])
        XCTAssertEqual(attached.live?.conversation, .named(12))

        var running = stored
        running.turns[1].status = "running"
        XCTAssertEqual(state(after: [.threadLoaded(running)]).live?.conversation, .named(12))
        running.turns[1].conversationId = nil
        XCTAssertEqual(state(after: [.threadLoaded(running)]).live?.conversation, .guess(57))
    }

    // MARK: - Keys

    func testAKeyStaysFromTheAskToTheStoredTurn() {
        var events: [ConversationEvent] = [.cleared, .start(StreamStart(localId: "stream-1", prompt: "Today?"))]
        let key = state(after: events).live?.key
        XCTAssertNotNil(key)

        events.append(.start(StreamStart(localId: "stream-1", turnId: 70, prompt: "Today?")))
        XCTAssertEqual(state(after: events).live?.key, key)
        XCTAssertEqual(state(after: events).liveTurn?.turn.id, "70")

        events.append(.chunk(turnId: 70, delta: "Two.", html: "<p>Two.</p>"))
        events.append(.done(StreamDone(turnId: 70, conversationId: 70, markdown: "Two.", html: "<p>Two.</p>")))
        let done = state(after: events)
        XCTAssertNil(done.live)
        XCTAssertEqual(done.items.map(\.key), [key])
        XCTAssertEqual(turns(done).first?.turn.status, "completed")
    }

    func testAKeyIsNeverGivenTwice() {
        var seen: Set<Int> = []
        var state = ConversationState()
        let events: [ConversationEvent] = [
            .threadLoaded(stored),
            .failed(localId: "local-1", turnId: nil, message: "No"),
            .start(StreamStart(localId: "stream-1")),
            .cleared,
            .threadLoaded(stored),
            .snapshot(StreamSnapshot(turnId: 58, conversationId: 12)),
            .done(StreamDone(turnId: 58, conversationId: 12)),
            .done(StreamDone(turnId: 99, conversationId: 12)),
        ]
        for event in events {
            let before = Set(state.items.map(\.key))
            reducer.reduce(&state, event, stream: 1, nowMs: 1000)
            let new = Set(state.items.map(\.key)).subtracting(before)
            XCTAssertTrue(seen.isDisjoint(with: new), "\(event)")
            seen.formUnion(new)
        }
        XCTAssertEqual(seen.count, 2 + 1 + 1 + 2)
    }

    // MARK: - Purity

    func testTheClockComesWithTheCall() {
        let asked = replying + [
            .question(turnId: 58, conversationId: 12, question: PendingQuestion(question: "Morning?")),
            .questionCleared(turnId: 58, conversationId: 12, answer: "Yes"),
        ]
        XCTAssertEqual(
            state(after: asked, nowMs: 4242).liveTurn?.turn.statusNotes,
            [StatusNote(atMs: 4242, kind: "question", text: "Morning?", answer: "Yes")]
        )
        XCTAssertEqual(state(after: [.start(StreamStart())], nowMs: 4242).thread?.id, "stream-4242")
        XCTAssertEqual(state(after: [.start(StreamStart())], nowMs: 4242).liveTurn?.turn.id, "stream-4242")
        XCTAssertEqual(state(after: asked, nowMs: 7), state(after: asked, nowMs: 7))
    }

    // MARK: - The label

    func testTheLabelHasTheWordsOfTheProfile() {
        let copy = SharedCopy.fallback
        XCTAssertEqual(StepLabel.thinking.text(), copy.turn.thinking)
        XCTAssertEqual(StepLabel.thinking.text(profile: "Deep"), copy.thinking.deep)
        XCTAssertEqual(StepLabel.thinking.text(profile: "carbon"), copy.thinking.carbon)
        XCTAssertEqual(StepLabel.thinking.text(profile: "Deep", thinkingLabels: ["deep": "Digging…"]), "Digging…")
        XCTAssertEqual(StepLabel.thinking.text(profile: "fast", thinkingLabels: ["fast": " "]), copy.turn.thinking)
        XCTAssertEqual(StepLabel.step("Reading").text(profile: "deep"), "Reading")
        XCTAssertEqual(StepLabel.retrying.text(), copy.turn.retrying)
        XCTAssertEqual(StepLabel.waitingForInput.text(), copy.turn.waitingForInput)
    }

    func testThinkingAsAStepIsNoStep() {
        let thinking = SharedCopy.fallback.turn.thinking
        XCTAssertEqual(state(after: replying + [.progress(turnId: 58, status: thinking)]).live?.label, .thinking)
        XCTAssertEqual(state(after: replying + [.progress(turnId: 58, status: " Reading ")]).live?.label, .step("Reading"))
        XCTAssertEqual(
            state(after: replying + [.progress(turnId: 58, status: "waiting for 3 Coding Sessions to end")]).liveTurn?.turn.status,
            "waiting_coding"
        )
    }

    // MARK: - Widgets

    /// The list of the event is taken whole. Ids are not compared: they are not yet the widget's
    /// own within a turn.
    func testWidgetsAreTakenAsTheListOfTheEvent() {
        let first = WidgetSpec(id: "card", kind: "table", title: "First")
        let second = WidgetSpec(id: "card", kind: "table", title: "Second")
        let both = state(after: replying + [
            .widgets(turnId: 58, widgets: [first]),
            .widgets(turnId: 58, widgets: [first, second]),
        ])
        XCTAssertEqual(both.liveTurn?.turn.widgets, [first, second])

        let fewer = state(after: replying + [
            .widgets(turnId: 58, widgets: [first, second]),
            .widgets(turnId: 58, widgets: [second]),
        ])
        XCTAssertEqual(fewer.liveTurn?.turn.widgets, [second])
    }
}
