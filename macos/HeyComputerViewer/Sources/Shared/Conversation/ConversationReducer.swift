import Foundation

// The rules by which events change a conversation. `Fixtures/Conversation` pins them.
//
// Pure: the same state, event and time give the same state. The time comes with the call.
//
// Which turn an event belongs to. The events of several streams come in any order, also those of a
// page that was left, so the live turn is never the answer by default:
//
// 1. The turn id decides alone. The event is about the shown turn with that id, live or not. If none
//    is shown, it is of another page and is dropped.
// 2. Without a turn id, the stream decides: the event is about the turn that it owns.
//
// Which stream may write it. Two streams can tell of one turn: an ask that answers a question gets
// the id of the turn that asked, and the app can attach to a turn that it follows already. Each tells
// all from where it began, so only one is listened to, the owner:
//
// 1. A turn that an ask begins is owned by the stream of the ask. What another one sends for it is
//    ignored, also a start.
// 2. A turn loses its owner when the stream ends without saying how the turn did: the connection was
//    lost, the app let go of it, another bridge runs. A loaded turn has none.
// 3. Then only a snapshot gives it another one, because it alone holds what was missed. But the answer
//    of a turn is taken from any stream while it has no owner. A failure is not: it can be that of an
//    ask only, and the store has to say what became of the turn.
//
// In doubt the page asks for another load (`doubt`). It settles on a failure only if the daemon
// has said it of that turn.
//
// So only a start, or a snapshot of the conversation on screen, shows a turn. Only the daemon's
// start, which has both ids, gives an ask its turn. The bridge sends one of the two before anything
// else of a stream, except the error of an ask that the daemon never took.
//
// The app's own start can come after any of the events of its stream: the bridge starts the stream
// before it replies to `ask`, and the app takes replies and events off two queues. `asks` holds what
// is needed to know such a start.
//
// A turn that has ended stays ended. Only a failure can be taken back: by its answer, or by a later
// snapshot. If an end was missed, the next turn of the conversation shows it (`pass`), and
// `ConversationState.need` says what to fetch.
//
// What it leaves to others:
// - Whether a prompt is shown. The daemon and the bridge decide that (`hidePrompt`, and a prompt
//   without its wrappers); here a hidden prompt only never comes back while its turn is live.
// - Where a card goes in the answer. `segments` say it, as the bridge sends them.

public struct ConversationReducer: Sendable {
    public var copy: SharedCopy

    public init(copy: SharedCopy = .fallback) {
        self.copy = copy
    }

    /// `stream` is the number of the bridge's stream that the event came on, `nil` for one that the app
    /// made itself.
    public func reduce(_ state: inout ConversationState, _ event: ConversationEvent, stream: UInt64?, nowMs: Int64) {
        apply(event, to: &state, stream: stream, nowMs: nowMs)
        // From now on until the next load, one can be under way.
        if case .reload = state.need?.action { state.follow.mayBeLoading = true }
    }

    private func apply(_ event: ConversationEvent, to state: inout ConversationState, stream: UInt64?, nowMs: Int64) {
        switch event {
        case .threadLoaded(let thread):
            load(&state, thread)
            if state.need == nil { state.follow.tries = 0 }
            return
        case .cleared:
            clear(&state)
            return
        case .documentLoaded(let document, let html):
            if state.document == document, case .turn(var turn)? = state.items.first {
                // The same one again, and the reader stays where they are.
                turn.turn.html = html
                state.items = [.turn(turn)]
                return
            }
            clear(&state)
            state.document = document
            state.items = [.turn(ConversationTurn(
                key: state.takeKey(), turn: ViewerTurn(id: "document", html: html)
            ))]
            return
        case .start(let start):
            begin(&state, start, stream: stream ?? Self.stream(of: start.localId), nowMs: nowMs)
        case .snapshot(let snapshot):
            attach(&state, snapshot, stream: stream)
        case .progress(let turnId, let status):
            change(&state, turnId, stream) { progress(&$0, status) }
        case .statusNote(let turnId, let note):
            change(&state, turnId, stream) { add(&$0, note) }
        case .question(let turnId, let conversationId, let question):
            change(&state, turnId, stream) { ask(&$0, question, conversationId: conversationId) }
        case .questionCleared(let turnId, _, let answer):
            change(&state, turnId, stream) { clearQuestion(&$0, answer: answer, nowMs: nowMs) }
        case .queued(let conversation, let message):
            if let turnId = message.turnId { remember(&state, message, as: turnId, in: conversation) }
            queue(&state, message, stream: stream)
        case .withdrawn(let turnId):
            guard let index = state.waiting.firstIndex(where: { $0.turnId == turnId }) else { return }
            state.waiting[index].isGone = true
            for index in state.items.indices { state.withTurn(at: index) { $0.queued.removeAll { $0.turnId == turnId } } }
        case .chunk(let turnId, let delta, let html, let segments):
            change(&state, turnId, stream) { append(&$0, delta: delta, html: html, segments: segments) }
        case .widgets(let turnId, let widgets, let segments):
            // The bridge sends all widgets of the answer each time, so the list is taken whole.
            change(&state, turnId, stream) {
                $0.turn.widgets = widgets
                if let segments { $0.segments = segments }
            }
        case .reset(let turnId):
            change(&state, turnId, stream) {
                clearAnswer(&$0)
                $0.stream?.label = .retrying
            }
        case .done(let done):
            complete(&state, done, stream: stream)
            lose(&state, stream)
        case .failed(let localId, let turnId, let message, let connectionLost):
            // An ask that nobody has answered is over for the page, and `fail` leaves it in doubt.
            if !connectionLost || turnId == nil {
                fail(&state, localId: localId, turnId: turnId, message: message, stream: stream)
            }
            lose(&state, stream)
        case .attachEnded(let conversationId):
            attachEnded(&state, stream, in: conversationId)
        case .taken(let localId, let turnId, let by):
            take(&state, turnId: turnId, by: by, stream: stream ?? Self.stream(of: localId))
            lose(&state, stream)
        case .detached:
            letGo(&state, stream)
        case .cardsReplaced(let replacements):
            // From any stream: a card can be used while another turn is being answered.
            for replacement in replacements { replace(&state, replacement) }
        case .bridgeStarted:
            for case .turn(let item) in state.items { letGo(&state, item.stream?.owner) }
            state.asks = [:]
            for index in state.items.indices { state.withTurn(at: index) { $0.localId = nil } }
            // What was asked for has gone with the bridge.
            state.follow.tries += 1
        case .needFailed:
            state.follow.mayBeLoading = false
            if case .attach = state.need?.action {
                state.follow.couldNotAttach = true
            } else {
                state.follow.tries += 1
            }
        }
        // The conversation that the composer acts on is that of the live turn.
        let conversationId = state.live?.conversation.id
        state.thread?.activeConversationId = conversationId
    }

    private func clear(_ state: inout ConversationState) {
        state.thread = nil
        state.document = nil
        state.items = []
        state.follow = FollowUp()
    }

    private func replace(_ state: inout ConversationState, _ new: CardReply.Replacement) {
        guard let index = state.firstTurn(where: { $0.turn.turnId == new.turnID }) else { return }
        state.withTurn(at: index) { item in
            guard let card = item.turn.widgets.firstIndex(where: { $0.id == new.widget.id }) else { return }
            var widget = new.widget
            // Where the card stands in the answer is not for the action to say.
            widget.slot = widget.slot ?? item.turn.widgets[card].slot
            item.turn.widgets[card] = widget
        }
    }

    // MARK: - Which turn an event is about

    private static func stream(of localId: String?) -> UInt64? {
        guard let localId, localId.hasPrefix("stream-") else { return nil }
        return UInt64(localId.dropFirst("stream-".count))
    }

    private func owned(_ state: ConversationState, by stream: UInt64?) -> Int? {
        guard let stream else { return nil }
        return state.firstTurn { $0.stream?.owner == stream }
    }

    private func shown(_ state: ConversationState, _ turnId: UInt64?) -> Int? {
        guard let turnId else { return nil }
        return state.firstTurn { $0.turn.turnId == turnId }
    }

    /// Changes the turn that an event names, if the event comes on the stream that writes it.
    ///
    /// The live turn does not take whatever its ids do not send away: an ask that waits for its id
    /// would take the text, the end and the id of any other turn, and a second stream of one turn
    /// would double its text.
    private func change(
        _ state: inout ConversationState,
        _ turnId: UInt64?,
        _ stream: UInt64?,
        _ body: (inout ConversationTurn) -> Void
    ) {
        guard let index = shown(state, turnId), index == owned(state, by: stream) else { return }
        hear(&state, at: index)
        state.withTurn(at: index, body)
    }

    /// The store has to say it. A load that is under way may have been read before.
    private func doubt(_ state: inout ConversationState) {
        state.follow.loadsMissing = max(state.follow.loadsMissing, state.follow.mayBeLoading ? 2 : 1)
    }

    /// The daemon answers this turn: its stream says more than that it began.
    private func hear(_ state: inout ConversationState, at index: Int) {
        state.follow.heard()
        guard case .turn(let item) = state.items[index], item.stream?.hasSpoken != true else { return }
        state.withTurn(at: index) { $0.stream?.hasSpoken = true }
        leaveQueue(&state, item)
    }

    /// A follow-up that is being answered, or was taken in, does not wait any more.
    private func leaveQueue(_ state: inout ConversationState, _ item: ConversationTurn) {
        let prompt = item.turn.prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !prompt.isEmpty, let root = state.root(of: item) else { return }
        if let known = state.waiting.firstIndex(where: { !$0.isGone && $0.text == prompt && ($0.root == nil || $0.root == root) }) {
            state.waiting.remove(at: known)
        }
        for index in state.items.indices {
            guard case .turn(let other) = state.items[index], other.key != item.key, state.root(of: other) == root,
                  let waiting = other.queued.firstIndex(where: { $0.text == prompt })
            else { continue }
            state.withTurn(at: index) { _ = $0.queued.remove(at: waiting) }
            return
        }
    }

    private func name(_ item: inout ConversationTurn, _ conversationId: UInt64?) {
        guard let conversationId else { return }
        item.root = conversationId
        item.stream?.conversation = .named(conversationId)
        item.turn.conversationId = conversationId
    }

    // MARK: - How a stream ends

    /// The stream has ended. If it said how its turn did, that one has no stream any more.
    private func lose(_ state: inout ConversationState, _ stream: UInt64?) {
        guard let index = owned(state, by: stream) else { return }
        state.withTurn(at: index) { $0.stream = nil }
        state.follow.couldNotAttach = false
        // One that breaks off again and again has said something each time.
        state.follow.breaks += 1
        state.follow.tries = max(state.follow.tries + 1, state.follow.breaks)
    }

    /// Nothing more comes on the stream, and nothing says what became of its turn. An ask that had
    /// none yet keeps its prompt, for the reader to send again. The daemon may have it all the same.
    private func letGo(_ state: inout ConversationState, _ stream: UInt64?) {
        if let index = owned(state, by: stream), case .turn(let item) = state.items[index], item.turn.turnId == nil {
            state.withTurn(at: index) { Self.fail(&$0, copy.fail.unknown) }
            if item.turn.conversationId != nil { doubt(&state) }
        }
        lose(&state, stream)
    }

    private func attachEnded(_ state: inout ConversationState, _ stream: UInt64?, in conversationId: UInt64?) {
        if owned(state, by: stream) != nil { return lose(&state, stream) }
        guard shows(state, conversationId) else { return }
        state.follow.couldNotAttach = true
        // There is nothing to attach to, so what the store said is no longer so.
        if let index = state.firstTurn(where: {
            $0.stream != nil && $0.stream?.owner == nil && $0.turn.turnId != nil && state.root(of: $0) == conversationId
        }) {
            state.withTurn(at: index) { $0.stream = nil }
        }
    }

    /// A running turn took an ask in, so the ask gets no answer of its own.
    private func take(_ state: inout ConversationState, turnId: UInt64?, by: UInt64?, stream: UInt64?) {
        if let index = owned(state, by: stream), case .turn(let item) = state.items[index] {
            if item.turn.turnId == by {
                // It has the id of the turn that took it, which is not shown: this is not its prompt.
                state.items.remove(at: index)
            } else {
                Self.end(&state, at: index, "completed")
                leaveQueue(&state, item)
            }
        }
        // The store says what became of the ask, and knows the turn that took it.
        doubt(&state)
    }

    // MARK: - Loading and beginning

    private func load(_ state: inout ConversationState, _ loaded: ViewerThread) {
        let turnSlug = loaded.turns.reversed().lazy.compactMap { Self.nonEmpty($0.projectSlug) }.first
        let thread = ConversationThread(
            id: loaded.id,
            title: loaded.title,
            badge: loaded.badge,
            createdAt: loaded.createdAt,
            projectSlug: Self.nonEmpty(loaded.projectSlug) ?? turnSlug,
            activeConversationId: Self.positive(loaded.activeConversationId),
            dropCapHint: loaded.dropCapHint
        )
        let isAgain = state.thread?.id == thread.id
        let before = state.items
        state.thread = thread
        state.document = nil
        state.items = []
        for (index, loadedTurn) in loaded.turns.enumerated() {
            var turn = loadedTurn
            turn.turnId = Self.positive(turn.turnId)
            turn.conversationId = Self.positive(turn.conversationId)
            if turn.id.isEmpty {
                turn.id = turn.turnId.map(String.init) ?? "\(thread.id)-\(index + 1)"
            }
            if turn.badge.isEmpty { turn.badge = turn.profile.isEmpty ? thread.badge : turn.profile }
            turn.status = turn.status.isEmpty ? "completed" : turn.status.lowercased()
            turn.projectSlug = Self.nonEmpty(turn.projectSlug) ?? thread.projectSlug
            if turn.createdAt.isEmpty { turn.createdAt = thread.createdAt.isEmpty ? "Now" : thread.createdAt }
            if turn.wordCount == 0 { turn.wordCount = Self.countWords(turn.markdown) }
            turn.statusNotes = turn.statusNotes.compactMap(Self.normalized)
            turn.pendingQuestion = turn.pendingQuestion.flatMap(Self.normalized)
            turn.dropCapHint = turn.dropCapHint || thread.dropCapHint
            turn.segments = nil
            var item = ConversationTurn(
                key: Self.key(of: turn.turnId, in: before) ?? state.takeKey(),
                turn: turn,
                segments: AnswerSegment.list(loadedTurn.segments, widgets: turn.widgets.map(\.id))
            )
            item.root = turn.conversationId
            item.endedAtLoad = !Self.isActive(turn.status)
            state.items.append(.turn(item))
        }
        let turns = state.items.compactMap { item in
            if case .turn(let item) = item, item.turn.turnId != nil {
                FollowUp.LoadedTurn(turnId: item.turn.turnId, status: item.turn.status)
            } else {
                nil
            }
        }
        // The same again has not helped.
        let tries = isAgain && turns == state.follow.loaded ? state.follow.tries + 1 : 0
        let breaks = isAgain ? state.follow.breaks : 0
        // It gives up at some time: then the store does not have the turn.
        let isMissing = keepMissing(&state, of: before, known: state.follow.loaded, goesOn: tries < 8)
        keepAsks(&state, of: before)
        state.follow = FollowUp(
            tries: tries, loadsMissing: max(state.follow.loadsMissing - 1, isMissing ? 1 : 0), loaded: turns, breaks: breaks,
            loads: state.follow.loads + 1
        )
        // Not always the last turn: queued follow-ups, and an ask that was taken as an answer, stand
        // after the turn that is being answered.
        guard state.firstTurn(where: { $0.stream?.hasSpoken == true }) == nil,
              let running = state.firstTurn(where: { $0.stream == nil && $0.turn.turnId != nil && Self.isActive($0.turn.status) && $0.turn.status != "queued" })
            ?? state.firstTurn(where: { $0.stream == nil && $0.turn.turnId != nil && Self.isActive($0.turn.status) })
        else { return }
        state.withTurn(at: running) { item in
            let conversation: ConversationRef =
                if let id = thread.activeConversationId ?? item.turn.conversationId {
                    .named(id)
                } else if let id = item.turn.turnId {
                    .guess(id)
                } else {
                    .unknown
                }
            if case .named(let root) = conversation { item.root = root }
            item.stream = TurnStream(conversation: conversation, label: label(for: item.turn, progress: nil))
            item.ranAtLoad = item.turn.status != "queued"
        }
    }

    private static func key(of turnId: UInt64?, in items: [ConversationItem]) -> Int? {
        for case .turn(let item) in items where turnId != nil && item.turn.turnId == turnId { return item.key }
        return nil
    }

    /// A stream knows its turn better than the store, which has no text before the end. When the page is
    /// left, the app lets go of the stream first.
    ///
    /// A turn on screen can be missing in a load for two reasons. The store was read before the turn began,
    /// or ended. Or the turn has failed: a load has such a turn only if it was asked for by its number. So
    /// it stays. True if another load has to say what became of one.
    private func keepMissing(
        _ state: inout ConversationState, of before: [ConversationItem], known: [FollowUp.LoadedTurn], goesOn: Bool
    ) -> Bool {
        var isMissing = false
        for case .turn(var item) in before where item.turn.turnId != nil {
            let isOwned = item.stream?.owner != nil
            if let index = shown(state, item.turn.turnId) {
                if isOwned { state.items[index] = .turn(item) }
                continue
            }
            guard shows(state, item.root ?? item.turn.conversationId) else { continue }
            let isInDoubt = Self.isActive(item.turn.status) || item.isUnsure
                || item.turn.status == "completed" && !known.contains { $0.turnId == item.turn.turnId }
            switch item.turn.status {
            case _ where isOwned: break
            case _ where isInDoubt && goesOn: isMissing = true
            case "failed", "cancelled":
                // Nothing waits for it any more, or the store would have a turn that is active.
                item.queued = []
                item.isUnsure = false
            case "completed" where isInDoubt: break
            default: continue
            }
            state.insert(item)
        }
        return isMissing
    }

    /// The store does not know of an ask that has no turn. Its card stays when the thread it belongs to
    /// is loaded again, unless the store now has a turn that the page did not show and that asks the
    /// same: then the daemon had it after all.
    private func keepAsks(_ state: inout ConversationState, of before: [ConversationItem]) {
        let known = Set(before.compactMap { item in
            if case .turn(let item) = item { item.turn.turnId } else { nil }
        })
        for case .turn(let ask) in before where ask.turn.turnId == nil && shows(state, ask.turn.conversationId) {
            let isStored = state.firstTurn {
                $0.turn.turnId.map { !known.contains($0) } ?? false && $0.turn.prompt == ask.turn.prompt
            } != nil
            if !isStored { state.items.append(.turn(ask)) }
        }
    }

    /// Whether a turn is shown that has this id, or is of this conversation. A reply names either. An
    /// ask without a turn id only guesses its conversation, on whatever page it is.
    private func shows(_ state: ConversationState, _ conversationId: UInt64?) -> Bool {
        guard let conversationId else { return false }
        return state.firstTurn {
            $0.turn.turnId != nil && ($0.turn.turnId == conversationId || $0.root == conversationId
                || $0.turn.conversationId == conversationId)
        } != nil
    }

    private func begin(_ state: inout ConversationState, _ start: StreamStart, stream: UInt64?, nowMs: Int64) {
        guard let stream else {
            // Not of the bridge, so nothing more comes of it but its error.
            return beginTurn(&state, start, stream: nil, nowMs: nowMs)
        }
        var ask = state.asks[stream] ?? BridgeAsk()
        defer { state.asks[stream] = ask }

        if let turnId = start.turnId {
            ask.turnId = turnId
            bind(&state, start, turnId: turnId, stream: stream, wasShown: ask.isShown, nowMs: nowMs)
        } else if !ask.isShown {
            ask.isShown = true
            // Else the app's own start came after the daemon's, or after the end of the turn. It knows
            // nothing new then, and would take the profile and the conversation back, or begin a turn
            // that never ends.
            guard ask.turnId == nil, belongs(start, state) else { return }
            beginTurn(&state, start, stream: stream, nowMs: nowMs)
            if let error = ask.error, let index = owned(state, by: stream) {
                state.withTurn(at: index) { Self.fail(&$0, error) }
            }
        }
    }

    /// Whether an ask is of this page. A reply is where its conversation is, so the app opens that first.
    /// One that begins a conversation makes the page its own.
    private func belongs(_ start: StreamStart, _ state: ConversationState) -> Bool {
        start.conversationId == nil || shows(state, start.conversationId)
    }

    /// The daemon has given an ask its turn.
    private func bind(
        _ state: inout ConversationState,
        _ start: StreamStart,
        turnId: UInt64,
        stream: UInt64,
        wasShown: Bool,
        nowMs: Int64
    ) {
        let waiting = state.firstTurn { $0.localId == "stream-\(stream)" && $0.turn.turnId == nil }
        if shown(state, turnId) != nil {
            // The ask answers the question of this turn, or the turn came with a snapshot or from the
            // store first. It is there, with what was asked, so nothing here is new.
            if let waiting { state.items.remove(at: waiting) }
        } else if let waiting {
            state.withTurn(at: waiting) { item in
                item.turn.turnId = turnId
                item.turn.id = String(turnId)
                refresh(&item, start)
                // The app had let go of the stream, and this was still under way.
                if item.stream == nil {
                    item.turn.errorMessage = nil
                    item.turn.status = "running"
                }
            }
        } else if wasShown ? shows(state, start.conversationId) : belongs(start, state) {
            // Else the ask is of a page that was left, and does not follow to another one.
            beginTurn(&state, start, stream: stream, nowMs: nowMs)
        }
    }

    /// What the daemon's start adds to the app's own.
    private func refresh(_ item: inout ConversationTurn, _ start: StreamStart) {
        if let conversationId = start.conversationId {
            item.stream?.conversation = .guess(conversationId)
            item.turn.conversationId = conversationId
        }
        if start.hidePrompt { item.turn.hidePrompt = true }
        let profile = Self.nonEmpty(start.profile)
        if let badge = profile ?? Self.nonEmpty(start.badge) {
            item.turn.profile = profile ?? ""
            item.turn.badge = badge
        }
        if let createdAt = Self.nonEmpty(start.createdAt) { item.turn.createdAt = createdAt }
        item.stream?.label = label(for: item.turn, progress: nil)
    }

    /// Another turn begins. Those that are being answered stay as they are.
    private func beginTurn(_ state: inout ConversationState, _ start: StreamStart, stream: UInt64?, nowMs: Int64) {
        // An ask can begin where no conversation is shown. It gets one.
        if state.thread == nil {
            state.items = []
            state.document = nil
            state.thread = ConversationThread(
                id: start.conversationId.map { "thread-\($0)" } ?? "stream-\(nowMs)",
                title: String((start.prompt.isEmpty ? copy.brand.app : start.prompt).prefix(68)),
                badge: start.profile ?? "",
                createdAt: "Just now",
                projectSlug: Self.nonEmpty(start.projectSlug)
            )
        }
        let profile = Self.nonEmpty(start.profile)
        // An ask that is no reply begins a conversation, which gets the number of its first turn. It is
        // not one of the conversation on screen.
        let conversationId = start.conversationId ?? start.turnId
        let turn = ViewerTurn(
            id: start.turnId.map(String.init) ?? start.localId ?? "stream-\(nowMs)",
            turnId: start.turnId,
            conversationId: conversationId,
            prompt: start.prompt,
            hidePrompt: start.hidePrompt,
            badge: profile ?? Self.nonEmpty(start.badge) ?? "",
            profile: profile ?? "",
            lane: "thread",
            origin: "typed",
            status: "running",
            projectSlug: Self.nonEmpty(start.projectSlug) ?? state.thread?.projectSlug,
            createdAt: Self.nonEmpty(start.createdAt) ?? "Just now",
            dropCapHint: state.thread?.dropCapHint ?? false
        )
        state.insert(ConversationTurn(
            key: state.takeKey(),
            turn: turn,
            localId: start.localId,
            stream: TurnStream(
                conversation: conversationId.map(ConversationRef.guess) ?? .unknown,
                label: label(for: turn, progress: nil),
                owner: stream
            )
        ))
    }

    private func attach(_ state: inout ConversationState, _ snapshot: StreamSnapshot, stream: UInt64?) {
        guard let turnId = snapshot.turnId, let stream else { return }
        var index = shown(state, turnId)
        if index == nil {
            // The app attaches only to a conversation that it shows, so any other one was left.
            guard shows(state, snapshot.conversationId) else { return }
            // A snapshot of another turn is not about the live one, also in the same conversation:
            // written over the live one, it would remove that.
            let turn = ViewerTurn(
                id: String(turnId),
                turnId: turnId,
                lane: "thread",
                origin: "typed",
                status: "running",
                projectSlug: state.thread?.projectSlug,
                createdAt: "Now",
                wordCount: Self.countWords(snapshot.markdown),
                dropCapHint: state.thread?.dropCapHint ?? false
            )
            index = state.insert(ConversationTurn(key: state.takeKey(), turn: turn), beforeWaiting: true)
        }
        guard let index else { return }
        pass(&state, for: index, in: snapshot.conversationId)
        guard case .turn(var item) = state.items[index] else { return }
        // A failure can have been that of the connection only. If the snapshot is older than it, the
        // end comes on this stream too.
        let canGoOn = Self.isActive(item.turn.status) || item.turn.status == "failed" && !item.endedAtLoad
        guard item.stream?.owner == nil, !item.wasPassed, canGoOn else {
            if item.stream?.owner != nil { hear(&state, at: index) }
            // Not what was asked for, so the need has to change, or nobody would ask again.
            state.follow.tries += 1
            return
        }
        item.turn.errorMessage = nil
        item.stream = TurnStream(owner: stream)
        item.stream?.isAttached = true
        fill(&item, snapshot)
        item.queued = Self.named(item.queued, by: state.waiting, in: state.root(of: item))
        item.stream?.hasSpoken = item.turn.status != "queued"
        state.items[index] = .turn(item)
        if item.stream?.hasSpoken == true { leaveQueue(&state, item) }
    }

    /// The daemon answers one turn of a conversation at a time. If it answers one that it had not begun
    /// when the page was loaded, the one that ran then is over, also if the app was not attached when
    /// that ended. How it ended is not known here. One that has a stream hears it there.
    ///
    /// Only a snapshot and a normal end show it. A start can be that of a turn that waits, and text
    /// can be that of a follow-up which the turn before it took in, and which ends with that one. Nor
    /// do the ids say it: an ask that interrupts goes before those that wait.
    private func pass(_ state: inout ConversationState, for answered: Int, in conversationId: UInt64?) {
        guard let conversationId, case .turn(let answered) = state.items[answered], !answered.endedAtLoad,
              let index = state.firstTurn(where: {
                  $0.ranAtLoad && $0.key != answered.key && $0.stream?.owner == nil && Self.isActive($0.turn.status)
                      && state.root(of: $0) == conversationId
              })
        else { return }
        state.withTurn(at: index) {
            $0.stream = nil
            $0.wasPassed = true
        }
    }

    private func fill(_ item: inout ConversationTurn, _ snapshot: StreamSnapshot) {
        let question = snapshot.pendingQuestion.flatMap(Self.normalized)
        name(&item, snapshot.conversationId)
        item.turn.status = Self.nonEmpty(snapshot.status)?.lowercased()
            ?? (question == nil ? "running" : "needs_attention")
        if !snapshot.prompt.isEmpty { item.turn.prompt = snapshot.prompt }
        if snapshot.hidePrompt { item.turn.hidePrompt = true }
        if let profile = Self.nonEmpty(snapshot.profile) {
            item.turn.profile = profile
            item.turn.badge = profile
        }
        if let projectSlug = Self.nonEmpty(snapshot.projectSlug) { item.turn.projectSlug = projectSlug }
        item.turn.statusNotes = snapshot.statusNotes.compactMap(Self.normalized)
        item.turn.pendingQuestion = question
        item.queued = snapshot.queuedMessages.compactMap(Self.normalized)
        setAnswer(&item, markdown: snapshot.markdown, html: snapshot.html, segments: snapshot.segments)
        item.turn.widgets = snapshot.widgets
        item.stream?.label = label(for: item.turn, progress: snapshot.progress)
    }

    // MARK: - While a turn is being answered

    private func progress(_ item: inout ConversationTurn, _ status: String) {
        let text = status.trimmingCharacters(in: .whitespacesAndNewlines)
        if Self.saysWaitingForCoding(text) {
            item.turn.status = "waiting_coding"
        } else if ["queued", "needs_attention", "waiting_coding"].contains(item.turn.status) {
            item.turn.status = "running"
        }
        item.stream?.label = label(for: item.turn, progress: text)
    }

    private func add(_ item: inout ConversationTurn, _ note: StatusNote) {
        guard let note = Self.normalized(note) else { return }
        let known = item.turn.statusNotes.contains {
            $0.atMs == note.atMs && $0.kind == note.kind && $0.text == note.text
                && ($0.answer ?? "") == (note.answer ?? "")
        }
        if !known { item.turn.statusNotes.append(note) }
        if Self.saysWaitingForCoding(note.text) { item.turn.status = "waiting_coding" }
        item.stream?.label = label(for: item.turn, progress: note.text)
    }

    private func ask(_ item: inout ConversationTurn, _ question: PendingQuestion, conversationId: UInt64?) {
        name(&item, conversationId)
        guard let question = Self.normalized(question) else { return }
        item.turn.pendingQuestion = question
        item.turn.status = "needs_attention"
        item.stream?.label = .waitingForInput
    }

    private func clearQuestion(_ item: inout ConversationTurn, answer: String, nowMs: Int64) {
        let asked = item.turn.pendingQuestion
        item.turn.pendingQuestion = nil
        item.turn.status = "running"
        // The daemon keeps the answered question as a step, but sends it only with the answer.
        if let asked, !asked.question.isEmpty {
            let known = item.turn.statusNotes.contains {
                $0.kind.lowercased() == "question" && $0.text == asked.question && ($0.answer ?? "") == answer
            }
            if !known {
                item.turn.statusNotes.append(StatusNote(
                    atMs: nowMs,
                    kind: "question",
                    text: asked.question,
                    answer: answer.isEmpty ? nil : answer
                ))
            }
        }
        item.stream?.label = .resuming
    }

    private func queue(_ state: inout ConversationState, _ message: InboxMessage, stream: UInt64?) {
        guard stream != nil else {
            // This is the app's own word for a follow-up that it queued. The daemon
            // tells the stream of the running turn, and showing both would show it twice. If none
            // hears it, the page lacks a turn.
            doubt(&state)
            return
        }
        guard let index = owned(state, by: stream), let message = Self.normalized(message) else { return }
        hear(&state, at: index)
        state.withTurn(at: index) { item in
            let known = item.queued.contains {
                $0.atMs == message.atMs && $0.from == message.from && $0.text == message.text
            }
            if !known { item.queued.append(message) }
        }
        nameQueued(&state)
    }

    private func remember(_ state: inout ConversationState, _ message: InboxMessage, as turnId: UInt64, in conversation: UInt64?) {
        guard let message = Self.normalized(message), !state.waiting.contains(where: { $0.turnId == turnId }) else { return }
        let asked = state.items.lazy.compactMap { if case .turn(let turn) = $0, turn.turn.turnId == conversation { turn } else { nil } }.first
        state.waiting.append(WaitingMessage(root: asked.flatMap(state.root) ?? conversation, text: message.text, turnId: turnId))
        nameQueued(&state)
    }

    private func nameQueued(_ state: inout ConversationState) {
        for index in state.items.indices {
            guard case .turn(let item) = state.items[index], !item.queued.isEmpty else { continue }
            let queued = Self.named(item.queued, by: state.waiting, in: state.root(of: item))
            state.withTurn(at: index) { $0.queued = queued }
        }
    }

    /// The same words can wait twice. What is listed once more than it waits was taken back.
    private static func named(_ queued: [InboxMessage], by waiting: [WaitingMessage], in root: UInt64?) -> [InboxMessage] {
        let own = waiting.filter { $0.root == nil || root == nil || $0.root == root }
        var left = Dictionary(grouping: own, by: \.text)
        var listed = Dictionary(grouping: queued, by: \.text).mapValues(\.count)
        return queued.compactMap { message in
            let text = message.text, known = left[text] ?? []
            let there = known.filter { !$0.isGone }
            defer { listed[text, default: 1] -= 1 }
            if let gone = known.firstIndex(where: \.isGone), listed[text, default: 0] > there.count {
                left[text]?.remove(at: gone)
                return nil
            }
            guard let next = known.firstIndex(where: { !$0.isGone }) else { return message }
            left[text]?.remove(at: next)
            var message = message
            message.turnId = known[next].turnId
            return message
        }
    }

    private func append(_ item: inout ConversationTurn, delta: String, html: String, segments: [AnswerSegment]?) {
        let hadText = !item.turn.markdown.isEmpty || Self.hasProse(item.turn.html)
        let hasText = !(item.turn.markdown + delta).isEmpty || Self.hasProse(html)
        if hasText, item.turn.status == "waiting_coding" { item.turn.status = "running" }
        // Only the first text says so: a step that is reported later stays on the label.
        if !hadText, hasText { item.stream?.label = .streaming }
        if !html.isEmpty || !delta.isEmpty {
            // `html` is the whole answer so far, `delta` what is new of its source.
            setAnswer(&item, markdown: item.turn.markdown + delta, html: html, segments: segments)
        }
    }

    private func setAnswer(_ item: inout ConversationTurn, markdown: String, html: String, segments: [AnswerSegment]?) {
        item.turn.markdown = markdown
        item.turn.html = html
        item.segments = segments
    }

    /// The daemon takes back what it has sent of the answer, for another try. The steps, a question
    /// and what is queued stay.
    private func clearAnswer(_ item: inout ConversationTurn) {
        item.turn.markdown = ""
        item.turn.html = ""
        item.turn.widgets = []
        if item.segments != nil { item.segments = [] }
    }

    // MARK: - How a turn ends

    /// What waits for the turn goes on waiting, until the page shows what became of it.
    private static func end(_ item: inout ConversationTurn, _ status: String) {
        item.turn.status = status
        item.turn.pendingQuestion = nil
        item.stream = nil
    }

    private static func end(_ state: inout ConversationState, at index: Int, _ status: String) {
        state.withTurn(at: index) { end(&$0, status) }
    }

    /// The answer goes to its turn, whatever has become of it, also while another turn is live. An
    /// answer whose turn is not shown is of a page that was left.
    private func complete(_ state: inout ConversationState, _ done: StreamDone, stream: UInt64?) {
        guard let index = shown(state, done.turnId) else {
            // A turn of this conversation that the page does not show, or that of another page.
            if shows(state, done.conversationId) { doubt(&state) }
            return
        }
        guard case .turn(let before) = state.items[index] else { return }
        let owner = before.stream?.owner
        guard owner == nil || owner == stream else { return }
        hear(&state, at: index)
        state.follow.breaks = 0
        // A card further up can be done by now.
        if before.stream?.isAttached == true { doubt(&state) }
        let thread = state.thread
        state.withTurn(at: index) { complete(&$0, done, isOwner: owner != nil, thread: thread) }
        pass(&state, for: index, in: done.conversationId)
        if state.thread?.projectSlug == nil, case .turn(let item) = state.items[index] {
            state.thread?.projectSlug = item.turn.projectSlug
        }
    }

    /// The stored form of a turn, from what was streamed and what the last event says. The prompt and the
    /// times of the event are those of the ask of its stream, which can be another one.
    private func complete(
        _ item: inout ConversationTurn,
        _ done: StreamDone,
        isOwner: Bool,
        thread: ConversationThread?
    ) {
        Self.end(&item, "completed")
        let profile = Self.nonEmpty(done.profile)
        if let conversationId = done.conversationId { name(&item, conversationId) }
        if isOwner {
            if let prompt = done.prompt { item.turn.prompt = prompt }
            // The bridge judges a prompt by its text. A turn from the store was also judged by where it
            // came from, so what was hidden while the turn was live stays hidden.
            if let hidePrompt = done.hidePrompt { item.turn.hidePrompt = item.turn.hidePrompt || hidePrompt }
            if let durationMs = done.durationMs { item.turn.durationMs = durationMs }
            if let createdAt = Self.nonEmpty(done.createdAt) { item.turn.createdAt = createdAt }
        }
        item.turn.profile = profile ?? ""
        item.turn.badge = Self.nonEmpty(done.badge) ?? Self.nonEmpty(item.turn.badge) ?? profile ?? ""
        item.turn.errorMessage = nil
        item.turn.projectSlug = Self.nonEmpty(done.projectSlug) ?? thread?.projectSlug
        item.turn.denied = done.denied
        if let isMorningBrief = done.isMorningBrief { item.turn.isMorningBrief = isMorningBrief }
        // An empty list in the last event keeps what was streamed.
        if !done.statusNotes.isEmpty { item.turn.statusNotes = done.statusNotes.compactMap(Self.normalized) }
        if !done.widgets.isEmpty { item.turn.widgets = done.widgets }
        setAnswer(&item, markdown: done.markdown ?? item.turn.markdown, html: done.html, segments: done.segments)
        // The turn began with 0.
        item.turn.wordCount = done.wordCount ?? Self.countWords(item.turn.markdown)
        item.turn.dropCapHint = item.turn.dropCapHint || (thread?.dropCapHint ?? false)
    }

    private static func fail(_ item: inout ConversationTurn, _ message: String) {
        end(&item, isCancelled(message) ? "cancelled" : "failed")
        item.turn.errorMessage = message
    }

    /// An error ends the turn or the ask that it names, live or not. That of an ask that the bridge
    /// refused does not fail the live turn, and that of a page that was left is not shown on the one
    /// after it.
    private func fail(
        _ state: inout ConversationState,
        localId: String?,
        turnId: UInt64?,
        message: String,
        stream: UInt64?
    ) {
        let message = message.isEmpty ? "Request failed." : message
        guard turnId == nil else {
            guard let index = shown(state, turnId), case .turn(let item) = state.items[index],
                  Self.isActive(item.turn.status)
            else { return }
            // Only the stream that writes a turn can say that it failed. On another one, the daemon speaks
            // of an ask that came too late for the turn's question.
            guard let owner = item.stream?.owner, owner == stream else {
                if item.stream?.owner == nil { doubt(&state) }
                return
            }
            // The same can be said to an ask that has made the page show the turn.
            let isUnsure = item.stream?.hasSpoken != true
            if item.stream?.isAttached == true { doubt(&state) }
            return state.withTurn(at: index) {
                Self.fail(&$0, message)
                $0.isUnsure = isUnsure
            }
        }
        // The daemon never took this ask, or the bridge did not.
        if let stream = stream ?? Self.stream(of: localId) {
            if let index = owned(state, by: stream) {
                state.withTurn(at: index) { Self.fail(&$0, message) }
                // The daemon can have been too slow to say that it took the ask, and answer it all the same.
                doubt(&state)
            } else {
                // Its card has not come, or was left.
                state.asks[stream, default: BridgeAsk()].error = message
            }
        } else if let localId, let index = state.firstTurn(where: { $0.localId == localId }) {
            state.withTurn(at: index) { if Self.isActive($0.turn.status) { Self.fail(&$0, message) } }
        } else if state.live == nil {
            // An error that belongs to no turn on screen.
            state.items.append(.notice(ConversationNotice(
                key: state.takeKey(), cancelled: Self.isCancelled(message), message: message
            )))
        }
    }

    // MARK: - The label

    /// What a live turn says it is doing: its status first, then the step that was reported, then
    /// whether text has come.
    func label(for turn: ViewerTurn, progress: String?) -> StepLabel {
        let status = turn.status.isEmpty ? "running" : turn.status.lowercased()
        if status == "needs_attention" { return .waitingForInput }
        if status == "queued" { return .queued }
        let step = (progress ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        // The daemon reports thinking as a step. The profile has better words for it.
        if !step.isEmpty, step != copy.turn.thinking { return .step(step) }
        if status == "waiting_coding" { return .waitingForCoding }
        if !turn.markdown.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || Self.hasProse(turn.html) {
            return .streaming
        }
        return .thinking
    }

    // MARK: - Small rules

    static func isCancelled(_ message: String) -> Bool {
        message.range(of: "cancel", options: .caseInsensitive) != nil
    }

    static func isActive(_ status: String) -> Bool {
        ["running", "waiting_coding", "queued", "needs_attention"].contains(status.lowercased())
    }

    /// Whether rendered Markdown has anything in it.
    static func hasProse(_ html: String) -> Bool {
        let trimmed = html.trimmingCharacters(in: .whitespacesAndNewlines)
        return !trimmed.isEmpty && trimmed != #"<div class="markdown-content"></div>"#
    }

    static func saysWaitingForCoding(_ text: String) -> Bool {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
            .prefixMatch(of: #/waiting for (?:\d+\s+)?coding sessions?/#.ignoresCase()) != nil
    }

    static func countWords(_ text: String) -> Int {
        text.split(whereSeparator: \.isWhitespace).count
    }

    static func positive(_ id: UInt64?) -> UInt64? {
        id.flatMap { $0 > 0 ? $0 : nil }
    }

    static func nonEmpty(_ text: String?) -> String? {
        text.flatMap { $0.isEmpty ? nil : $0 }
    }

    static func normalized(_ note: StatusNote) -> StatusNote? {
        let text = note.text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return nil }
        return StatusNote(
            atMs: note.atMs,
            kind: note.kind.isEmpty ? "status" : note.kind.lowercased(),
            text: text,
            answer: note.answer
        )
    }

    static func normalized(_ question: PendingQuestion) -> PendingQuestion? {
        let text = question.question.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return nil }
        return PendingQuestion(
            question: text,
            kind: question.kind.isEmpty ? "open" : question.kind.lowercased(),
            askedAtMs: question.askedAtMs,
            options: question.options
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty }
        )
    }

    static func normalized(_ message: InboxMessage) -> InboxMessage? {
        let text = message.text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return nil }
        return InboxMessage(atMs: message.atMs, from: message.from.isEmpty ? "user" : message.from, text: text, turnId: message.turnId)
    }
}

extension ConversationState {
    mutating func takeKey() -> Int {
        defer { nextKey += 1 }
        return nextKey
    }

    func firstTurn(where matches: (ConversationTurn) -> Bool) -> Int? {
        items.firstIndex { if case .turn(let item) = $0 { matches(item) } else { false } }
    }

    mutating func withTurn(at index: Int, _ body: (inout ConversationTurn) -> Void) {
        guard case .turn(var item) = items[index] else { return }
        body(&item)
        items[index] = .turn(item)
    }

    /// Puts a turn after those that the daemon began before it. An ask without a turn id gets a later
    /// one than any that is known, except that of another ask.
    @discardableResult
    mutating func insert(_ new: ConversationTurn, beforeWaiting: Bool = false) -> Int {
        var index = items.endIndex
        while let turnId = new.turn.turnId, index > items.startIndex, case .turn(let before) = items[index - 1],
              before.turn.turnId.map({ $0 > turnId }) ?? (beforeWaiting && before.stream != nil)
        {
            index -= 1
        }
        items.insert(.turn(new), at: index)
        return index
    }
}
