import Foundation
import ViewerShared
import XCTest

/// Generated runs of a daemon, a bridge and an app. The model is written from the Rust code
/// (`src/conductor.rs`, `src/viewer_bridge.rs`), not from what the reducer expects: an ask can get the
/// id of the turn whose question it answers, a running turn takes follow-ups in, a stream breaks off,
/// the bridge starts again and counts from 1. Each stream delivers its events in order, and that is
/// the only order there is. The app does nothing on its own but what `ConversationState.need` says.
///
/// What is checked is the text itself: every word that the daemon writes is there once, so what is
/// shown can be held against it.
///
/// A run is made from its seed alone.
final class ConversationInterleavingTests: XCTestCase {
    static let runs: UInt64 = 4000

    func testNoInterleavingMixesOrLeavesTurns() {
        var seen: [String: Int] = [:]
        var kinds: Set<String> = []
        for seed in 0 ..< Self.runs {
            let run = InterleavedRun(seed: seed)
            run.play()
            for (what, count) in run.seen { seen[what, default: 0] += count }
            // One run of each kind of problem.
            guard let problem = run.problems.first, kinds.count < 4,
                  kinds.insert(problem.replacing(#/\d+/#, with: "#")).inserted
            else { continue }
            XCTFail("seed \(seed):\n\(run.problems.joined(separator: "\n"))\n\n\(run.log.joined(separator: "\n"))")
        }
        // Else the runs do not go where the rules are needed.
        for what in InterleavedRun.places {
            XCTAssertGreaterThan(seen[what, default: 0], 20, what)
        }
    }

    func testARunIsMadeFromItsSeed() {
        let runs = (0 ..< 2).map { _ in InterleavedRun(seed: 7) }
        runs.forEach { $0.play() }
        XCTAssertEqual(runs[0].log, runs[1].log)
        XCTAssertFalse(runs[0].log.isEmpty)
    }
}

private struct SplitMix64: RandomNumberGenerator {
    var state: UInt64

    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}

private final class InterleavedRun {
    static let places = [
        "answer with the id of the turn that asked", "answer with an id of its own", "answer came too late",
        "older daemon: the text of the turn on the stream of its answer", "older daemon: follow-up with the text of another turn",
        "follow-up taken in", "queued behind a running turn", "cancelled by the next ask", "refused before its card",
        "refused after its card", "own start after the daemon's", "own start after the end", "reset", "text sent again",
        "waits for coding", "connection lost", "attach lost", "nothing to attach to", "second stream of a turn",
        "bridge started again", "ask lost with the bridge", "need failed", "loaded while a stream goes on",
        "queue_prompt", "text of a turn that is not shown",
    ]

    /// One try at an answer. A reset begins another one.
    private struct Answer {
        var text = ""
        var cards: [WidgetSpec] = []
    }

    private struct Turn {
        let id: UInt64
        let conversation: UInt64
        let prompt: String
        var status: String
        var tries = [Answer()]
        var notes: [StatusNote] = []
        var question: PendingQuestion?
        /// What the live buffer has of the queue. A new turn begins with none.
        var inbox: [InboxMessage] = []
        /// The turn that took this one in.
        var takenBy: UInt64?
        var answer: Answer { tries[tries.count - 1] }
    }

    /// A stream of the bridge: the turn it hears, under which id, and what it has seen itself.
    private struct Listener {
        let turn: UInt64
        let id: UInt64
        let prompt: String?
        var seen = Answer()
    }

    private struct Ask {
        let stream: UInt64
        let prompt: String
        let replyTo: UInt64?
        let interrupts: Bool
    }

    private enum Lane: Hashable, Comparable {
        case bridge(UInt64)
        case app(Int)
    }

    private var random: SplitMix64
    private let reducer = ConversationReducer()
    private(set) var state = ConversationState()
    private(set) var problems: [String] = []
    private(set) var log: [String] = []
    private(set) var seen: [String: Int] = [:]

    // The daemon.
    private var turns: [Turn] = [
        Turn(id: 12, conversation: 12, prompt: "Today?", status: "completed", tries: [Answer(text: "t12 two ")]),
        Turn(id: 44, conversation: 44, prompt: "Other?", status: "completed", tries: [Answer(text: "t44 other ")]),
        Turn(id: 57, conversation: 12, prompt: "Tomorrow?", status: "completed", tries: [Answer(text: "t57 three ")]),
    ]
    private var waiting: [UInt64] = []
    private var answers: Set<String> = []
    /// The app cannot know of them: it let go of the ask, or an older daemon says nothing.
    private var unknown: Set<UInt64> = []
    private var nextTurn: UInt64 = 58
    private var clock: Int64 = 0
    /// Says nothing of what it takes in, and goes on with the text of the turn that took it.
    private let isOldDaemon: Bool

    // The bridge.
    private var nextStream: UInt64 = 1
    private var arriving: [Ask] = []
    private var attaching: [(stream: UInt64, conversation: UInt64)] = []
    private var listeners: [UInt64: Listener] = [:]
    /// The app let go of them, so they are silent.
    private var released: Set<UInt64> = []
    private var lanes: [Lane: [ConversationEvent]] = [:]

    // The app.
    private var nextLane = 0
    /// Whether the page is a thread, and not what began on the empty page.
    private var wasLoaded = false
    private var acted: ConversationNeed?
    private var due: ConversationNeed?
    private var asksLeft = 4
    private var followUpsLeft = 1
    private var pagesLeft = 2
    private var troublesLeft = 2
    private var prompts = 0

    init(seed: UInt64) {
        random = SplitMix64(state: seed)
        isOldDaemon = seed % 3 == 0
    }

    func play() {
        open(12)
        for _ in 0 ..< 90 where problems.isEmpty { step(ending: false) }
        // What is under way comes to its end.
        var left = 3000
        while problems.isEmpty, left > 0, isBusy {
            step(ending: true)
            left -= 1
        }
        if left == 0 { problems.append("the run does not end, need \(String(describing: state.need))") }
        if problems.isEmpty { checkEnd() }
    }

    private var isBusy: Bool {
        !arriving.isEmpty || !attaching.isEmpty || lanes.values.contains { !$0.isEmpty } || due != nil || state.need != nil
            || turns.contains { Self.isActive($0.status) }
    }

    private func chance(_ percent: Int) -> Bool { Int.random(in: 0 ..< 100, using: &random) < percent }
    private func note(_ what: String) { seen[what, default: 0] += 1 }

    private func step(ending: Bool) {
        switch Int.random(in: 0 ..< 100, using: &random) {
        case 0 ..< 8 where !ending && asksLeft > 0: ask()
        case 8 ..< 10 where !ending && followUpsLeft > 0: followUp()
        case 10 ..< 13 where !ending && pagesLeft > 0:
            pagesLeft -= 1
            chance(60) ? open(12) : chance(50) ? open(44) : openEmpty()
        case 13 ..< 16 where !ending && troublesLeft > 0: trouble()
        case 16 ..< 26: arrive()
        case 26 ..< 31: attach()
        case 31 ..< 39: act()
        case 39 ..< 62: work(ending: ending)
        default: deliver()
        }
    }

    // MARK: - The app

    private func ask() {
        asksLeft -= 1
        prompts += 1
        let ask = Ask(
            stream: nextStream, prompt: "Ask \(prompts)?", replyTo: shownTurns.compactMap(\.turn.turnId).max(), interrupts: chance(30)
        )
        nextStream += 1
        arriving.append(ask)
        own(.start(StreamStart(
            localId: "stream-\(ask.stream)", conversationId: ask.replyTo, prompt: ask.prompt, createdAt: "asked \(ask.prompt)"
        )))
    }

    private func own(_ event: ConversationEvent) {
        nextLane += 1
        lanes[.app(nextLane)] = [event]
    }

    /// `queue_prompt`: no stream tells of the follow-up.
    private func followUp() {
        guard let live = state.liveTurn?.turn.turnId, let theirs = turns.first(where: { $0.id == live }) else { return }
        followUpsLeft -= 1
        note("queue_prompt")
        prompts += 1
        let prompt = "Follow-up \(prompts)?"
        take(prompt, in: theirs.conversation, interrupts: false, stream: nil)
        own(.queued(conversationId: live, message: InboxMessage(atMs: 1, text: prompt)))
    }

    /// The app lets go of the streams of the page that it leaves.
    private func leavePage() {
        for owner in shownTurns.compactMap(\.stream?.owner) {
            listeners[owner] = nil
            lanes[.bridge(owner)] = nil
            // The daemon may have an ask all the same.
            if chance(50) { arriving.removeAll { $0.stream == owner } }
            released.insert(owner)
            apply(.detached, on: owner)
        }
        // What was asked for the page before is not for this one.
        dropLoads()
        attaching = []
        due = nil
        acted = nil
    }

    private func dropLoads() {
        for lane in lanes.keys {
            if case .threadLoaded = lanes[lane]?.first { lanes[lane] = nil }
        }
    }

    private func openEmpty() {
        leavePage()
        apply(.cleared, on: nil)
        wasLoaded = false
        follow()
    }

    private func open(_ conversation: UInt64) {
        leavePage()
        let asked = turns.filter { $0.conversation == conversation }.map(\.id).randomElement(using: &random)
        apply(.threadLoaded(stored(conversation, asked: asked)), on: nil)
        wasLoaded = true
        follow()
    }

    /// `load_thread_for_turn`: a turn that failed is there only if it was asked for.
    private func stored(_ conversation: UInt64, asked: UInt64?) -> ViewerThread {
        let stored = turns.filter {
            $0.conversation == conversation && ($0.status == "completed" || Self.isActive($0.status) || $0.id == asked)
        }.sorted { $0.id < $1.id }
        return ViewerThread(
            id: "thread-\(conversation)", title: "Trains",
            activeConversationId: stored.contains { Self.isActive($0.status) } ? conversation : nil,
            turns: stored.map {
                ViewerTurn(
                    id: String($0.id), turnId: $0.id, conversationId: conversation, prompt: $0.prompt, status: $0.status,
                    createdAt: "stored", widgets: Self.isActive($0.status) ? [] : $0.answer.cards,
                    pendingQuestion: $0.question, markdown: Self.isActive($0.status) ? "" : $0.answer.text,
                    html: Self.isActive($0.status) ? "" : $0.answer.text
                )
            }
        )
    }

    /// Takes up a need when its value changes.
    private func follow() {
        guard state.need != acted else { return }
        // The app drops the reply to a need that is no more.
        dropLoads()
        acted = state.need
        due = state.need
        guard let need = state.need else { return }
        if !turns.contains(where: { Self.isActive($0.status) }), need.tries > 12 {
            problems.append("asks for ever: \(need)")
        }
    }

    private func act() {
        guard let need = due else { return }
        due = nil
        if chance(8) {
            note("need failed")
            apply(.needFailed, on: nil)
            return follow()
        }
        switch need.action {
        case .attach(let conversation, _):
            attaching.append((nextStream, conversation))
            nextStream += 1
        case .reload(let turnId):
            guard let turn = turns.first(where: { $0.id == turnId }) else { return problems.append("reload of \(turnId)") }
            // The reply is under way while other events come.
            own(.threadLoaded(stored(turn.conversation, asked: turnId)))
        }
    }

    // MARK: - Trouble

    private func trouble() {
        troublesLeft -= 1
        guard chance(60), let stream = listeners.keys.sorted().randomElement(using: &random), let listener = listeners[stream]
        else { return startBridge() }
        listeners[stream] = nil
        note("connection lost")
        if listener.prompt == nil, chance(50) {
            note("attach lost")
            let conversation = turns.first { $0.id == listener.turn }?.conversation
            lanes[.bridge(stream), default: []].append(.attachEnded(conversationId: conversation))
        } else {
            lanes[.bridge(stream), default: []].append(
                .failed(localId: nil, turnId: listener.id, message: "Connection lost", connectionLost: true)
            )
        }
    }

    private func startBridge() {
        note("bridge started again")
        // What the bridge before had said has been read by now, or never will be.
        let own = lanes.keys.sorted().filter { if case .app = $0 { true } else { false } }
        for lane in own {
            guard let event = lanes[lane]?.first, case .start = event else { continue }
            lanes[lane] = nil
            apply(event, on: nil)
        }
        lanes = lanes.filter { if case .app = $0.key { true } else { false } }
        listeners = [:]
        let lost = shownTurns.filter { $0.turn.turnId == nil && $0.stream != nil }
        arriving = []
        attaching = []
        due = nil
        nextStream = 1
        released = []
        apply(.bridgeStarted, on: nil)
        for ask in lost {
            note("ask lost with the bridge")
            let now = shownTurns.first { $0.key == ask.key }
            if now?.turn.status != "failed" || now?.turn.prompt != ask.turn.prompt { problems.append("\(ask.turn.prompt) is not failed") }
        }
        if shownTurns.contains(where: { $0.stream?.owner != nil }) { problems.append("a stream of the bridge before is left") }
        follow()
    }

    // MARK: - The daemon

    private static func isActive(_ status: String) -> Bool {
        ["running", "waiting_coding", "queued", "needs_attention"].contains(status)
    }

    private func running(_ conversation: UInt64) -> Int? {
        turns.firstIndex { $0.conversation == conversation && Self.isActive($0.status) && $0.status != "queued" }
    }

    private func arrive() {
        guard !arriving.isEmpty else { return }
        let ask = arriving.removeFirst()
        let localId = "stream-\(ask.stream)"
        defer {
            if released.contains(ask.stream) {
                unknown.formUnion(turns.filter { $0.prompt == ask.prompt }.map(\.id))
                lanes[.bridge(ask.stream)] = nil
                listeners[ask.stream] = nil
            }
        }
        if chance(10) {
            lanes[.bridge(ask.stream), default: []].append(.failed(localId: localId, turnId: nil, message: "Not reached"))
            return
        }
        let conversation = ask.replyTo.flatMap { id in turns.first { $0.id == id }?.conversation }
        take(ask.prompt, in: conversation, interrupts: ask.interrupts, stream: ask)
    }

    private func start(_ ask: Ask, _ turnId: UInt64) {
        lanes[.bridge(ask.stream), default: []].append(.start(StreamStart(
            localId: "stream-\(ask.stream)", turnId: turnId, conversationId: ask.replyTo, prompt: ask.prompt,
            createdAt: "asked \(ask.prompt)"
        )))
    }

    /// `Handle::ask` and `enqueue_thread_ask`.
    private func take(_ prompt: String, in conversation: UInt64?, interrupts: Bool, stream ask: Ask?) {
        if let ask, let conversation, let index = running(conversation), turns[index].status == "needs_attention" {
            return answer(index, ask)
        }
        let id = nextTurn
        nextTurn += 1
        turns.append(Turn(id: id, conversation: conversation ?? id, prompt: prompt, status: "running"))
        if let ask {
            start(ask, id)
            listeners[ask.stream] = Listener(turn: id, id: id, prompt: prompt)
        }
        guard let conversation, let index = running(conversation), turns[index].id != id else { return }
        turns[turns.count - 1].status = "queued"
        if interrupts {
            note("cancelled by the next ask")
            waiting.insert(id, at: 0)
            end(index, with: "cancelled")
        } else {
            note("queued behind a running turn")
            waiting.append(id)
            clock += 1
            let message = InboxMessage(atMs: clock, text: prompt)
            turns[index].inbox.append(message)
            send(to: turns[index].id) { _, _ in .queued(conversationId: conversation, message: message) }
        }
    }

    private func answer(_ index: Int, _ ask: Ask) {
        answers.insert(ask.prompt)
        let asked = turns[index].id
        var id = asked
        if chance(25) {
            // The question was asked while the ask was under way: it has a turn of its own by then.
            note("answer with an id of its own")
            id = nextTurn
            nextTurn += 1
            turns.append(Turn(id: id, conversation: turns[index].conversation, prompt: ask.prompt, status: "completed", takenBy: asked))
        } else {
            note("answer with the id of the turn that asked")
        }
        start(ask, id)
        let isLate = chance(15)
        if isOldDaemon, id == asked, !shownTurns.contains(where: { $0.turn.turnId == id }) { unknown.insert(id) }
        if isLate {
            // Somebody else has answered. The daemon lets go of the stream.
            note("answer came too late")
            lanes[.bridge(ask.stream), default: []].append(
                .failed(localId: nil, turnId: id, message: "The agent has gone away.")
            )
        } else {
            takenIn(ask.stream, id: id, by: asked, prompt: ask.prompt, listensAs: asked)
        }
        clear(index, answer: ask.prompt)
    }

    /// `send_taken`. After it the bridge says no more on this stream.
    private func takenIn(_ stream: UInt64, id: UInt64, by: UInt64, prompt: String, listensAs: UInt64) {
        if isOldDaemon {
            listeners[stream] = Listener(turn: by, id: listensAs, prompt: prompt)
        } else {
            lanes[.bridge(stream), default: []].append(.taken(localId: "stream-\(stream)", turnId: id, by: by))
            listeners[stream] = nil
        }
    }

    private func clear(_ index: Int, answer: String) {
        guard let question = turns[index].question else { return }
        clock += 1
        turns[index].question = nil
        turns[index].status = "running"
        turns[index].notes.append(StatusNote(atMs: clock, kind: "question", text: question.question, answer: answer))
        let conversation = turns[index].conversation
        send(to: turns[index].id) { _, listener in .questionCleared(turnId: listener.id, conversationId: conversation, answer: answer) }
    }

    /// `drain_thread_inbox`: the running turn reads its follow-ups. Nothing says that the queue is empty.
    private func drain(_ index: Int) {
        let by = turns[index].id
        turns[index].inbox = []
        for id in waiting {
            guard let follow = turns.firstIndex(where: { $0.id == id }), turns[follow].conversation == turns[index].conversation
            else { continue }
            note("follow-up taken in")
            turns[follow].status = "completed"
            turns[follow].takenBy = by
            for (stream, listener) in listeners.sorted(by: { $0.key < $1.key }) where listener.turn == id {
                takenIn(stream, id: id, by: by, prompt: turns[follow].prompt, listensAs: id)
            }
        }
        waiting.removeAll { id in turns.contains { $0.id == id && $0.takenBy != nil } }
    }

    private func attach() {
        guard !attaching.isEmpty else { return }
        let (stream, conversation) = attaching.removeFirst()
        guard let index = running(conversation) else {
            note("nothing to attach to")
            lanes[.bridge(stream)] = [.attachEnded(conversationId: conversation)]
            return
        }
        let turn = turns[index]
        if listeners.values.contains(where: { $0.turn == turn.id }) { note("second stream of a turn") }
        listeners[stream] = Listener(turn: turn.id, id: turn.id, prompt: nil, seen: turn.answer)
        lanes[.bridge(stream)] = [.snapshot(StreamSnapshot(
            turnId: turn.id, conversationId: conversation, status: turn.status, prompt: turn.prompt,
            markdown: turn.answer.text, html: turn.answer.text, segments: Self.segments(turn.answer), statusNotes: turn.notes,
            widgets: turn.answer.cards, pendingQuestion: turn.question, queuedMessages: turn.inbox
        ))]
    }

    private static func segments(_ answer: Answer) -> [AnswerSegment] {
        [.card(id: answer.text, widgetID: "text")] + answer.cards.map { .card(id: "c:\($0.id)", widgetID: $0.id) }
    }

    private func send(to turn: UInt64, _ event: (inout Answer, Listener) -> ConversationEvent) {
        for stream in listeners.keys.sorted() {
            guard var listener = listeners[stream], listener.turn == turn else { continue }
            lanes[.bridge(stream), default: []].append(event(&listener.seen, listener))
            listeners[stream] = listener
        }
    }

    private func write(_ index: Int, _ delta: String) {
        turns[index].tries[turns[index].tries.count - 1].text += delta
        send(to: turns[index].id) { seen, listener in
            seen.text += delta
            return .chunk(turnId: listener.id, delta: delta, html: seen.text, segments: Self.segments(seen))
        }
    }

    private func show(_ index: Int, _ card: WidgetSpec) {
        turns[index].tries[turns[index].tries.count - 1].cards.append(card)
        send(to: turns[index].id) { seen, listener in
            seen.cards.append(card)
            return .widgets(turnId: listener.id, widgets: seen.cards, segments: Self.segments(seen))
        }
    }

    private func reset(_ index: Int) {
        turns[index].tries.append(Answer())
        send(to: turns[index].id) { seen, listener in
            seen = Answer()
            return .reset(turnId: listener.id)
        }
    }

    private func work(ending: Bool) {
        let running = turns.indices.filter { Self.isActive(turns[$0].status) && turns[$0].status != "queued" }
        guard let index = running.randomElement(using: &random) else { return }
        let id = turns[index].id
        let conversation = turns[index].conversation
        clock += 1
        if turns[index].question != nil {
            // Another host answers, but not while an answer from here is under way.
            if ending || chance(25) { clear(index, answer: "Elsewhere") }
            return
        }
        if turns[index].status == "waiting_coding" { turns[index].status = "running" }
        switch Int.random(in: ending ? 78 ..< 100 : 0 ..< 100, using: &random) {
        case 0 ..< 36: write(index, "t\(id) w\(clock) ")
        case 36 ..< 40: send(to: id) { _, listener in .progress(turnId: listener.id, status: "t\(id) step") }
        case 40 ..< 45:
            let note = StatusNote(atMs: clock, kind: "status", text: "t\(id) note")
            turns[index].notes.append(note)
            send(to: id) { _, listener in .statusNote(turnId: listener.id, note: note) }
        case 45 ..< 52: show(index, WidgetSpec(id: "t\(id) card\(clock)", kind: "table", title: "Trains"))
        case 52 ..< 55:
            note("reset")
            reset(index)
        case 55 ..< 58:
            // `resuspend`: what was there comes again, as one piece.
            note("text sent again")
            let before = turns[index].answer
            reset(index)
            if !before.text.isEmpty { write(index, before.text) }
            before.cards.forEach { show(index, $0) }
        case 58 ..< 62:
            note("waits for coding")
            turns[index].status = "waiting_coding"
            send(to: id) { _, listener in .progress(turnId: listener.id, status: "Waiting for 2 coding sessions") }
        case 62 ..< 68: drain(index)
        case 68 ..< 80:
            let question = PendingQuestion(question: "t\(id) sure \(clock)?")
            turns[index].question = question
            turns[index].status = "needs_attention"
            send(to: id) { _, listener in .question(turnId: listener.id, conversationId: conversation, question: question) }
        case 80 ..< 95: end(index, with: "completed")
        default: end(index, with: "failed")
        }
    }

    private func end(_ index: Int, with status: String) {
        turns[index].status = status
        turns[index].question = nil
        turns[index].inbox = []
        let turn = turns[index]
        send(to: turn.id) { _, listener in
            switch status {
            case "completed":
                .done(StreamDone(
                    turnId: listener.id, conversationId: turn.conversation, prompt: listener.prompt ?? turn.prompt,
                    markdown: turn.answer.text, html: turn.answer.text, segments: Self.segments(turn.answer),
                    widgets: turn.answer.cards, statusNotes: turn.notes, createdAt: "done for \(listener.prompt ?? turn.prompt)"
                ))
            case "cancelled": .failed(localId: nil, turnId: listener.id, message: "Request cancelled")
            default: .failed(localId: nil, turnId: listener.id, message: "No answer")
            }
        }
        listeners = listeners.filter { $0.value.turn != turn.id }
        // `pop_next_thread_inbox_item`
        guard let next = waiting.firstIndex(where: { id in turns.contains { $0.id == id && $0.conversation == turn.conversation } }),
              let begins = turns.firstIndex(where: { $0.id == waiting[next] })
        else { return }
        waiting.remove(at: next)
        turns[begins].status = "running"
    }

    // MARK: - Delivery

    private func deliver() {
        guard let lane = lanes.keys.sorted().filter({ lanes[$0]?.isEmpty == false }).randomElement(using: &random),
              let event = lanes[lane]?.removeFirst()
        else { return }
        var stream: UInt64?
        if case .bridge(let number) = lane { stream = number }
        look(at: event, stream)
        let page = Set(shownTurns.compactMap(\.turn.turnId))
        apply(event, on: stream)
        switch event {
        case .start(let start) where start.turnId == nil:
            // A new ask is there, whatever numbers the bridge had given before.
            let isKnown = turns.contains { $0.prompt == start.prompt } || answers.contains(start.prompt)
            if !isKnown, start.conversationId.map(page.contains) ?? true,
               !shownTurns.contains(where: { $0.turn.prompt == start.prompt })
            {
                problems.append("\(start.prompt) is not shown")
            }
        case .done(let done):
            if let shown = shownTurns.first(where: { $0.turn.turnId == done.turnId }), shown.stream?.owner == stream {
                problems.append("turn \(done.turnId ?? 0) goes on after its end")
            }
        default: break
        }
        follow()
    }

    /// Notes the places that the rules are for.
    private func look(at event: ConversationEvent, _ stream: UInt64?) {
        let localId = stream.map { "stream-\($0)" }
        switch event {
        case .start(let start) where start.turnId == nil:
            if let shown = shownTurns.first(where: { $0.localId == start.localId }) {
                note(shown.stream == nil ? "own start after the end" : "own start after the daemon's")
            }
        case .failed(_, nil, _, _):
            note(shownTurns.contains { $0.localId == localId } ? "refused after its card" : "refused before its card")
        case .threadLoaded:
            if shownTurns.contains(where: { $0.stream?.owner != nil }) { note("loaded while a stream goes on") }
        case .chunk(let turnId, _, _, _):
            if !shownTurns.contains(where: { $0.turn.turnId == turnId }) { note("text of a turn that is not shown") }
            guard let stream, let listener = listeners[stream] else { return }
            if listener.prompt != nil, listener.turn == listener.id,
               turns.first(where: { $0.id == listener.turn })?.prompt != listener.prompt
            {
                note("older daemon: the text of the turn on the stream of its answer")
            }
            if listener.turn != listener.id { note("older daemon: follow-up with the text of another turn") }
        default: break
        }
    }

    private func apply(_ event: ConversationEvent, on stream: UInt64?) {
        reducer.reduce(&state, event, stream: stream, nowMs: 1000)
        let items = state.items.map { item in
            switch item {
            case .notice: "notice"
            case .turn(let shown):
                "\(shown.localId ?? "-")/\(shown.turn.turnId ?? 0):\(shown.turn.status)"
                    + (shown.stream.map { "*\($0.owner.map(String.init) ?? "-")" } ?? "")
            }
        }
        log.append("[\(stream.map(String.init) ?? "app")] \(Self.short(event))\n    -> \(items.joined(separator: " "))"
            + (state.need.map { " need \($0.action) \($0.reason) \($0.tries)" } ?? ""))
        check()
    }

    private static func short(_ event: ConversationEvent) -> String {
        switch event {
        case .threadLoaded(let thread): "load \(thread.turns.map { "\($0.id):\($0.status)" })"
        case .start(let start): "start \(start.localId ?? "-") \(start.turnId ?? 0) reply to \(start.conversationId ?? 0)"
        case .snapshot(let snapshot): "snapshot \(snapshot.turnId ?? 0) \(snapshot.status ?? "") \(snapshot.markdown)"
        case .done(let done): "done \(done.turnId ?? 0)"
        case .chunk(let turnId, let delta, _, _): "chunk \(turnId ?? 0) \(delta)"
        case .widgets(let turnId, let widgets, _): "widgets \(turnId ?? 0) \(widgets.map(\.id))"
        default: "\(event)"
        }
    }

    // MARK: - What has to hold

    private var shownTurns: [ConversationTurn] {
        state.items.compactMap { if case .turn(let item) = $0 { item } else { nil } }
    }

    private func check() {
        let shown = shownTurns
        func require(_ holds: Bool, _ problem: @autoclosure () -> String) {
            if !holds { problems.append(problem()) }
        }
        for ids in [
            shown.compactMap { $0.turn.turnId.map(String.init) }, shown.compactMap(\.localId), state.items.map { "\($0.key)" },
            shown.compactMap { $0.stream?.owner.map(String.init) },
        ] {
            require(Set(ids).count == ids.count, "shown twice: \(ids)")
        }
        for item in shown {
            let turn = item.turn
            require(item.stream == nil || Self.isActive(turn.status), "turn \(turn.id) is \(turn.status) and has a stream")
            let cards = turn.widgets.map(\.id)
            require(turn.html == turn.markdown, "turn \(turn.id) has the words \(turn.markdown) and shows \(turn.html)")
            if let segments = item.segments {
                require(
                    segments == Self.segments(Answer(text: turn.markdown, cards: turn.widgets)) || segments.isEmpty && turn.markdown.isEmpty && cards.isEmpty,
                    "turn \(turn.id) has the segments \(segments)"
                )
            }
            guard let theirs = turns.first(where: { $0.id == turn.turnId }) else {
                require(turn.turnId == nil, "turn \(turn.id) is not one of the daemon")
                require(turn.markdown.isEmpty && cards.isEmpty, "an ask without an id has \(turn.markdown)")
                continue
            }
            // The daemon's start names the turn that asked, and what follows says that it is an answer.
            // Until then, and from an older daemon, it looks like the ask of a turn that is not shown.
            if answers.contains(turn.prompt), turn.prompt != theirs.prompt {
                var isNext = false
                if let owner = item.stream?.owner, case .taken? = lanes[.bridge(owner)]?.first { isNext = true }
                if let owner = item.stream?.owner, case .failed? = lanes[.bridge(owner)]?.first { isNext = true }
                if isNext || state.need != nil || unknown.contains(theirs.id) {
                    unknown.insert(theirs.id)
                    continue
                }
            }
            require(turn.prompt == theirs.prompt, "turn \(theirs.id) asks \(turn.prompt)")
            require(
                ["", "Now", "stored", "asked \(theirs.prompt)", "done for \(theirs.prompt)"].contains(turn.createdAt)
                    || unknown.contains(theirs.id),
                "turn \(theirs.id) began \(turn.createdAt)"
            )
            // An older daemon sends a follow-up the rest of the text of the turn that took it in.
            let source = theirs.takenBy.flatMap { by in turns.first { $0.id == by } }
            let isPart = theirs.tries.contains { answer in
                answer.text.hasPrefix(turn.markdown) && answer.cards.map(\.id).starts(with: cards)
            } || source.map { source in
                source.tries.contains { turn.markdown.isEmpty || $0.text.contains(turn.markdown) } && Set(cards).isSubset(of: source.tries.flatMap(\.cards).map(\.id))
            } ?? false
            require(isPart, "turn \(theirs.id) shows \(turn.markdown)\(cards), and is \(theirs.tries)")
            for message in item.queued {
                require(
                    turns.contains { $0.prompt == message.text && $0.conversation == theirs.conversation },
                    "turn \(theirs.id) has a follow-up of another conversation"
                )
            }
            if let question = turn.pendingQuestion {
                require(question.question.hasPrefix("t\(source?.id ?? theirs.id) "), "turn \(theirs.id) asks \(question.question)")
            }
        }
    }

    /// Every turn has ended, all that the streams had to say has come, and the app did what was needed.
    private func checkEnd() {
        for item in shownTurns {
            let turn = item.turn
            if item.stream != nil || Self.isActive(turn.status) { problems.append("\(turn.id) is \(turn.status) for good") }
            if !item.queued.isEmpty { problems.append("\(turn.id) has \(item.queued.map(\.text)) in its queue for good") }
            guard let theirs = turns.first(where: { $0.id == turn.turnId }) else { continue }
            // An older daemon tells an ask that was taken in how the other turn ended.
            if turn.status != theirs.status, !(isOldDaemon && theirs.takenBy != nil) { problems.append("turn \(theirs.id) is \(turn.status), not \(theirs.status)") }
            if theirs.status == "completed", theirs.takenBy == nil,
               turn.markdown != theirs.answer.text || turn.widgets != theirs.answer.cards
            {
                problems.append("turn \(theirs.id) lost its answer")
            }
        }
        // Nor is a turn of the conversation missing.
        if wasLoaded, let conversation = shownTurns.compactMap({ item in turns.first { $0.id == item.turn.turnId }?.conversation }).first,
           state.thread?.id == "thread-\(conversation)"
        {
            let all = Set(turns.filter { $0.conversation == conversation }.map(\.id))
            let missing = all.subtracting(shownTurns.compactMap(\.turn.turnId)).filter { id in
                turns.first { $0.id == id }?.status == "completed" &&
                // An app that is not told of an answer cannot know that it was stored as a turn.
                turns.first { $0.id == id }?.takenBy == nil && !unknown.contains(id)
            }
            if !missing.isEmpty { problems.append("not shown: \(missing.sorted())") }
        }
    }
}
