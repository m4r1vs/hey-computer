import Foundation
import ViewerShared
import XCTest

/// The sequences of `Fixtures/Conversation`. What is easy to get wrong has a test of its own, which
/// says what would go wrong.
final class ConversationSequenceTests: XCTestCase {
    func testEverySequenceEndsAsItsFixtureSays() throws {
        let sequences = try ConversationSequence.all()
        XCTAssertGreaterThan(sequences.count, 70)
        for sequence in sequences {
            XCTAssertEqual(
                ConversationSequence.json(ConversationSequence.shown(sequence.run())),
                ConversationSequence.json(sequence.expect),
                sequence.name
            )
        }
    }

    /// What is asked over a document begins a conversation, which takes its place.
    func testAnAskOverADocument() throws {
        var state = ConversationState()
        let reducer = ConversationReducer()
        let notes = ConversationDocument(kind: .markdown, title: "Notes", path: "/tmp/notes.md")
        reducer.reduce(&state, .documentLoaded(notes, html: "<p>Notes</p>"), stream: nil, nowMs: 1000)
        XCTAssertEqual(state.document, notes)
        let start = try XCTUnwrap(ConversationEvent(type: "stream_start", payload: [
            "id": "stream-1", "localId": "stream-1", "optimistic": true, "status": "running", "prompt": "Which trains leave today?",
        ]))
        reducer.reduce(&state, start, stream: 1, nowMs: 1000)
        XCTAssertNil(state.document)
        XCTAssertEqual(turns(state).map(\.turn.prompt), ["Which trains leave today?"])
        XCTAssertEqual(state.items.count, 1)
        XCTAssertNotNil(state.liveTurn)
        XCTAssertEqual(state.thread?.title, "Which trains leave today?")
    }

    // MARK: - Easy to get wrong

    /// Wrong: shows no queued follow-up from the third turn of a conversation on, because the
    /// start names the turn that was replied to as the conversation. Here its stream says whose it is.
    func testAStreamSaysWhichTurnItIsOf() throws {
        let queued = try ended("queued-in-a-third-turn")
        XCTAssertEqual(queued.liveTurn?.queued.map(\.text), ["Also show the prices."])
        XCTAssertEqual(queued.live?.conversation, .guess(57))

        for name in [
            "queued-elsewhere-in-a-third-turn",
            "attach-ends-elsewhere-during-an-ask",
            "attach-ends-during-a-third-turn",
            "done-elsewhere-before-the-turn-has-an-id",
            "question-elsewhere-before-the-turn-has-an-id",
        ] {
            let sequence = try ConversationSequence.named(name)
            let state = sequence.run()
            XCTAssertEqual(state.live?.conversation, .guess(57), name)
            XCTAssertEqual(state.liveTurn?.turn.status, "running", name)
            XCTAssertEqual(state.liveTurn?.queued, [], name)
            XCTAssertEqual(state.items.count, 3, name)
        }
        XCTAssertEqual(try ended("attach-ends-during-a-second-turn").liveTurn?.turn.turnId, 13)
    }

    /// Wrong: shows the echo of the app and the event of the daemon.
    func testAQueuedFollowUpIsShownOnce() throws {
        for name in ["queued-in-a-first-turn", "queued-echo-in-a-third-turn"] {
            let state = try ended(name)
            XCTAssertEqual(state.liveTurn?.queued.map(\.atMs), [1_700_000_003_007], name)
        }
    }

    /// Wrong: empties the queue when a turn ends.
    func testWhatWaitsIsNotGoneWithTheTurnBeforeIt() throws {
        for name in ["done-keeps-the-queue", "error-cancels-the-live-turn", "snapshot-then-the-stream"] {
            let state = try ended(name)
            XCTAssertNil(state.live, name)
            XCTAssertEqual(turns(state).last?.queued.map(\.text), ["Also show the prices."], name)
            // What was only attached to is read again in any case.
            XCTAssertEqual(state.need?.reason, name == "snapshot-then-the-stream" ? .missing : .waiting, name)
        }
    }

    // MARK: - Two streams of one turn

    /// Wrong: writes both.
    func testATurnIsWrittenByItsFirstStream() throws {
        for name in [
            "answer-has-the-id-of-the-turn-that-asked", "answer-on-a-second-stream-from-an-older-daemon", "a-second-stream-breaks-off",
        ] {
            let state = try ended(name)
            XCTAssertEqual(turns(state).map(\.turn.turnId), [12, 57, 58], name)
            let turn = try XCTUnwrap(turns(state).last)
            XCTAssertEqual(turn.turn.markdown, "One at 10:04.", name)
            XCTAssertEqual(turn.turn.html, "<p>One at 10:04.</p>", name)
            XCTAssertEqual(turn.turn.prompt, "And on Sunday?", name)
            XCTAssertEqual(turn.localId, "stream-7", name)
            XCTAssertNil(state.need, name)
        }
    }

    /// Wrong: fails the turn, which goes on.
    func testAStreamThatBreaksOffDoesNotEndItsTurn() throws {
        let lost = try ended("connection-lost")
        XCTAssertEqual(turns(lost).last?.turn.status, "running")
        XCTAssertNil(lost.live)
        XCTAssertEqual(lost.need?.action, .attach(conversationId: 12, turnId: 58))

        for name in ["connection-lost-then-attached", "a-snapshot-after-a-failure"] {
            let state = try ended(name)
            XCTAssertEqual(turns(state).map(\.turn.turnId), [12, 57, 58], name)
            XCTAssertEqual(state.liveTurn?.turn.status, "running", name)
            XCTAssertNil(state.liveTurn?.turn.errorMessage, name)
            XCTAssertNil(state.need, name)
        }
    }

    /// Wrong: does not know that another bridge runs.
    func testAnotherBridgeCountsFromTheStart() throws {
        let asked = try ended("bridge-starts-again-while-an-ask-waits")
        XCTAssertEqual(turns(asked).map(\.localId), [nil, nil, nil, "stream-7"])
        XCTAssertEqual(turns(asked).map(\.turn.status), ["completed", "completed", "failed", "running"])
        XCTAssertEqual(turns(asked)[2].turn.prompt, "And on Sunday?")

        let running = try ended("bridge-starts-again-while-a-turn-runs")
        XCTAssertNil(running.live)
        XCTAssertEqual(turns(running).last?.turn.markdown, "One at ")
        XCTAssertEqual(running.need?.action, .attach(conversationId: 12, turnId: 58))
    }

    /// Wrong: fails the live turn with the error of an ask that the bridge refused.
    func testFailureOfAnotherAskLeavesTheLiveTurn() throws {
        let state = try ended("ask-failure-leaves-the-live-turn")
        XCTAssertEqual(state.liveTurn?.turn.status, "running")
        XCTAssertNil(state.liveTurn?.turn.errorMessage)
        XCTAssertEqual(state.items.count, 3)
    }

    /// Wrong: the app's own start, coming second, takes back the profile and the conversation.
    func testLateOptimisticStartChangesNothing() throws {
        let state = try ended("late-optimistic-start-changes-nothing")
        XCTAssertEqual(state.liveTurn?.turn.profile, "deep")
        XCTAssertEqual(state.live?.conversation, .named(12))
        XCTAssertEqual(state.thread?.activeConversationId, 12)
    }

    /// Wrong: writes the newer turn over the live one of the same conversation.
    func testSnapshotOfANewerTurnKeepsTheLiveOne() throws {
        let state = try ended("snapshot-of-a-newer-turn")
        XCTAssertEqual(turns(state).map(\.turn.turnId), [12, 58, 59])
        XCTAssertEqual(state.liveTurn?.turn.turnId, 59)
        // What became of turn 58 is not known. It is not live any more, whatever its status says.
        XCTAssertEqual(turns(state)[1].turn.status, "running")

        // Nor does it come back when the newer one ends.
        var ended = state
        ConversationReducer().reduce(&ended, .done(StreamDone(turnId: 59, conversationId: 12)), stream: 101, nowMs: 1000)
        XCTAssertNil(ended.live)
    }

    /// A turn that waited is live once it is answered, also after one with a higher id: an ask that
    /// interrupts goes first.
    func testTheDaemonGoesFromTurnToTurnInItsOwnOrder() {
        func after(_ statuses: [String], _ events: ConversationEvent...) -> [UInt64?] {
            let loaded = zip([UInt64(58), 59, 60], statuses).map { id, status in
                ViewerTurn(id: String(id), turnId: id, conversationId: 12, prompt: "Ask \(id)?", status: status)
            }
            let thread = ViewerThread(id: "thread-12", title: "Trains", activeConversationId: 12, turns: loaded)
            return turns(ConversationSequence.play([.threadLoaded(thread)] + events)).filter { $0.stream != nil }.map(\.turn.turnId)
        }
        func snapshot(_ id: UInt64) -> ConversationEvent {
            .snapshot(StreamSnapshot(turnId: id, conversationId: 12, status: "running"))
        }
        func done(_ id: UInt64) -> ConversationEvent { .done(StreamDone(turnId: id, conversationId: 12)) }

        XCTAssertEqual(after(["running", "queued"]), [58])
        XCTAssertEqual(after(["running", "queued"], snapshot(59)), [59])
        XCTAssertEqual(after(["completed", "queued", "running"]), [60])
        XCTAssertEqual(after(["completed", "queued", "running"], snapshot(59)), [59])

        // The end of a later turn says the same, but its text does not: a follow-up that the running
        // turn took in has the same text from an older daemon, and its own id.
        let later = ConversationEvent.start(StreamStart(localId: "stream-1", turnId: 60, conversationId: 58))
        let text = ConversationEvent.chunk(turnId: 60, delta: "Two", html: "Two")
        XCTAssertEqual(after(["running"], later, text), [58, 60])
        XCTAssertEqual(after(["running"], later, text, done(60)), [])
        // Nor does what comes for a turn that was over when the page was loaded.
        XCTAssertEqual(after(["completed", "completed", "running"], snapshot(59)), [60])
        XCTAssertEqual(after(["completed", "completed", "running"], done(59)), [60])
        // A turn that has a stream hears its own end there.
        XCTAssertEqual(after(["running", "queued"], snapshot(58), done(59)), [58])
    }

    /// An ask whose page was left before it had an id does not follow to another page.
    func testAnAskStaysOnItsPage() {
        var state = ConversationState()
        let other = ViewerThread(id: "thread-44", title: "Other", turns: [ViewerTurn(id: "44", turnId: 44, conversationId: 44)])
        for event: ConversationEvent in [
            .start(StreamStart(localId: "stream-1", prompt: "Today?")), .threadLoaded(other),
            .start(StreamStart(localId: "stream-1", turnId: 58, prompt: "Today?")),
        ] {
            ConversationReducer().reduce(&state, event, stream: nil, nowMs: 1000)
        }
        XCTAssertEqual(turns(state).map(\.turn.turnId), [44])
        XCTAssertNil(state.live)
    }

    /// Wrong: gives any snapshot to an ask that has no id yet.
    func testASnapshotDoesNotGiveAnAskItsTurn() throws {
        let state = try ended("snapshot-before-the-ask-has-its-id")
        XCTAssertEqual(turns(state).map(\.turn.turnId), [12, 57, 58])
        XCTAssertEqual(state.live?.conversation, .named(12))
    }

    /// Wrong: 0 words, which the turn began with.
    func testWordsAreCountedWhenTheAnswerIsComplete() throws {
        let state = try ended("word-count-after-done")
        XCTAssertEqual(turns(state).last?.turn.wordCount, 3)
    }

    /// Wrong: drops the error and the answer of a turn that another one replaced while that
    /// one is live, and shows the error as one without a turn once it is not.
    func testATurnThatWasLeftStillEnds() throws {
        let cancelled = try ended("error-for-a-turn-that-was-left")
        XCTAssertEqual(turns(cancelled)[2].turn.status, "cancelled")
        XCTAssertEqual(turns(cancelled)[2].turn.errorMessage, "Request cancelled")
        XCTAssertEqual(cancelled.liveTurn?.turn.turnId, 59)
        XCTAssertEqual(cancelled.thread?.activeConversationId, 58)

        let completed = try ended("done-for-a-turn-that-was-left")
        XCTAssertEqual(turns(completed)[2].turn.status, "completed")
        XCTAssertEqual(turns(completed)[2].turn.markdown, "One at 10:04.")
        XCTAssertEqual(completed.liveTurn?.turn.turnId, 59)

        let later = try ended("error-for-a-left-turn-after-the-other-ended")
        XCTAssertEqual(turns(later)[2].turn.status, "cancelled")
        XCTAssertEqual(later.items.count, 4)
        XCTAssertNil(later.live)
    }

    /// Wrong: takes only the last turn for the live one.
    func testATurnRunsBeforeTheFollowUpsThatWaitForIt() throws {
        let state = try ended("load-with-a-queued-follow-up")
        XCTAssertEqual(turns(state).map(\.turn.turnId), [12, 57, 58, 59])
        XCTAssertEqual(turns(state).map(\.turn.status), ["completed", "completed", "completed", "queued"])
        XCTAssertNil(state.live)
    }

    /// Wrong: an ask that has no id yet takes the text, the end and the id of any turn.
    func testAnAskThatWaitsForItsIdTakesNothingOfAnotherTurn() throws {
        let text = try ended("text-of-a-left-turn-while-an-ask-waits")
        XCTAssertEqual(turns(text)[2].turn.markdown, "One at 10:04.")
        XCTAssertEqual(text.liveTurn?.localId, "stream-8")
        XCTAssertNil(text.liveTurn?.turn.turnId)
        XCTAssertEqual(text.liveTurn?.turn.markdown, "")

        for (name, status) in [
            ("done-for-a-left-turn-while-an-ask-waits", "completed"),
            ("error-for-a-left-turn-while-an-ask-waits", "cancelled"),
        ] {
            let state = try ended(name)
            XCTAssertEqual(turns(state).map(\.turn.turnId), [12, 57, 58, 59], name)
            XCTAssertEqual(turns(state)[2].turn.status, status, name)
            XCTAssertEqual(state.liveTurn?.turn.prompt, "No, on Saturday.", name)
            XCTAssertEqual(state.liveTurn?.turn.turnId, 59, name)
        }

        let other = try ended("text-of-a-page-that-was-left-while-an-ask-waits")
        XCTAssertEqual(turns(other).map(\.turn.turnId), [70])
        XCTAssertEqual(other.liveTurn?.turn.markdown, "Two")
    }

    /// Wrong: drops the text of a turn that another one replaced.
    func testATurnThatWasLeftGetsItsText() throws {
        let state = try ended("text-of-a-turn-that-was-left")
        XCTAssertEqual(turns(state)[2].turn.markdown, "One at 10:04.")
        XCTAssertEqual(state.liveTurn?.turn.turnId, 59)

        // It is the live one again when the ask that replaced it fails.
        let back = try ended("refusal-gives-the-one-before-it-back")
        XCTAssertEqual(back.liveTurn?.turn.turnId, 58)
        XCTAssertEqual(turns(back).last?.turn.status, "failed")
        XCTAssertEqual(back.items.count, 4)
    }

    /// Wrong: begins a turn for whatever comes while none is live.
    func testOnlyAStartOrASnapshotOfTheConversationShowsATurn() throws {
        XCTAssertEqual(try ended("text-of-a-page-that-was-left").items, [])
        XCTAssertEqual(try ended("done-on-the-empty-page").items, [])
        XCTAssertEqual(try ended("snapshot-on-the-empty-page").items, [])
        XCTAssertEqual(turns(try ended("done-for-a-turn-that-is-not-shown")).map(\.turn.turnId), [12, 57])
        XCTAssertEqual(turns(try ended("text-after-the-attach-ended")).map(\.turn.turnId), [12, 58])
    }

    /// Wrong: a start without a turn id always shows a card, which nothing can end when the turn
    /// is already over.
    func testTheAppsOwnStartCanComeAfterTheEnd() throws {
        let done = try ended("own-start-after-the-end")
        XCTAssertEqual(turns(done).map(\.turn.status), ["completed", "completed", "completed"])
        XCTAssertNil(done.live)

        XCTAssertEqual(try ended("own-start-after-its-page-was-left").items, [])

        let refused = try ended("own-start-after-its-refusal")
        XCTAssertEqual(refused.liveTurn?.turn.turnId, 58)
        XCTAssertEqual(turns(refused).last?.localId, "stream-8")
        XCTAssertEqual(turns(refused).last?.turn.status, "failed")
        XCTAssertEqual(turns(refused).last?.turn.errorMessage, "Computer is not running")
    }

    /// Wrong: fails the last ask, whichever the daemon refused.
    func testARefusalIsThatOfTheAskThatGetsNoTurn() throws {
        let state = try ended("refusal-while-two-asks-wait")
        XCTAssertEqual(turns(state).map(\.localId), [nil, nil, "stream-7", "stream-8"])
        XCTAssertEqual(turns(state).map(\.turn.status), ["completed", "completed", "running", "failed"])
        XCTAssertNil(turns(state)[2].turn.errorMessage)
    }

    /// Wrong: an ask that the daemon took as the answer to a question runs for good.
    func testAnAskThatWasTakenAsAnAnswerIsOver() throws {
        for name in ["ask-taken-as-an-answer", "ask-taken-as-an-answer-before-it-has-an-id"] {
            let state = try ended(name)
            XCTAssertEqual(turns(state).map(\.turn.turnId), [12, 57, 58, 59], name)
            XCTAssertEqual(turns(state).last?.turn.status, "completed", name)
            XCTAssertEqual(state.liveTurn?.turn.turnId, 58, name)
            XCTAssertEqual(state.live?.label, .resuming, name)
            XCTAssertEqual(state.liveTurn?.turn.statusNotes.last?.answer, "No, on Saturday.", name)
        }
        let absorbed = try ended("follow-up-taken-in")
        XCTAssertEqual(turns(absorbed).last?.turn.status, "completed")
        XCTAssertEqual(absorbed.liveTurn?.turn.turnId, 58)
        XCTAssertEqual(absorbed.liveTurn?.queued.map(\.text), ["Also show the prices."])
    }

    /// Wrong: makes a new turn of the last event when none is live.
    func testAnAnswerKeepsWhatWasKnownOfItsTurn() throws {
        let left = try ended("done-for-a-left-turn-after-the-other-ended")
        XCTAssertEqual(turns(left)[2].localId, "stream-7")
        XCTAssertEqual(turns(left)[2].turn.origin, "typed")
        XCTAssertEqual(turns(try ended("done-for-a-stored-turn"))[1].turn.origin, "typed")

        // Also the cards, which the last event leaves out when they were streamed.
        let card = WidgetSpec(id: "card", kind: "table", title: "Trains")
        let state = ConversationSequence.play([
            .start(StreamStart(localId: "stream-1", turnId: 70)), .widgets(turnId: 70, widgets: [card]),
            .start(StreamStart(localId: "stream-2", turnId: 71)), .done(StreamDone(turnId: 71)),
            .done(StreamDone(turnId: 70)),
        ])
        XCTAssertEqual(turns(state).first?.turn.widgets, [card])
    }

    /// Wrong: guesses from the prompt and the title. The daemon says it for a stored turn.
    func testMorningBriefIsNotGuessed() throws {
        let state = try ended("morning-brief-is-not-guessed")
        XCTAssertEqual(state.liveTurn?.turn.isMorningBrief, false)
    }

    /// Wrong: hides a prompt by its own list of prefixes. The bridge marks such a prompt.
    func testWhetherAPromptIsShownIsNotDecidedHere() throws {
        let state = try ended("unmarked-synthetic-prompt-is-shown")
        XCTAssertEqual(state.liveTurn?.turn.hidePrompt, false)
        XCTAssertEqual(state.liveTurn?.turn.prompt, "Turn off all Hue room lights.")

        // What the store hid for where the turn came from stays hidden when the bridge, which
        // only reads the prompt, says otherwise.
        let scheduled = try ConversationSequence.named("a-hidden-prompt-stays-hidden").run()
        XCTAssertEqual(turns(scheduled).first?.turn.hidePrompt, true)
    }

    // MARK: - Helpers

    private func ended(_ name: String, file: StaticString = #filePath, line: UInt = #line) throws -> ConversationState {
        try ConversationSequence.named(name).run(file: file, line: line)
    }

    private func turns(_ state: ConversationState) -> [ConversationTurn] {
        state.items.compactMap { item in
            if case .turn(let turn) = item { turn } else { nil }
        }
    }
}
