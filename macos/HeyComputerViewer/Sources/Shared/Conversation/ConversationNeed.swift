import Foundation

// What the app has to fetch so that the page tells the truth. The events do not say everything: a
// conversation whose follow-up waits in the queue sends nothing, and a stream can break off. The app
// does what `ConversationState.need` says, after its delay, each time that the value changes, and
// decides nothing itself.
//
// The value changes with each answer to it, because the count is part of it. So nothing is asked for
// twice while the first is under way, and nothing that does not help is asked for without a pause.

public struct ConversationNeed: Equatable, Sendable {
    public enum Action: Equatable, Sendable {
        /// Attach to a conversation, in which the turn runs.
        case attach(conversationId: UInt64, turnId: UInt64)
        /// Load the thread again, by one of its turns.
        case reload(turnId: UInt64)
    }

    public enum Reason: Equatable, Sendable {
        /// A turn runs, and no stream tells of it.
        case unheard
        /// The daemon had nothing to attach to, so the turn has ended or waits.
        case nothingToAttachTo
        /// Follow-ups wait. Nothing tells when their turn comes.
        case waiting
        /// A turn has ended, and nothing said how.
        case unknownEnd
        /// The daemon has something that the page does not show, or can have.
        case missing
    }

    public var action: Action
    public var reason: Reason
    /// How often this has not helped.
    public var tries: Int
    /// Tells two loads apart that are needed for the same reason, one after the other.
    var load = 0

    /// None at first, then twice as long each time, up to 10 seconds.
    public var delayMs: Int {
        tries == 0 ? 0 : min(500 << min(tries - 1, 5), 10_000)
    }
}

/// What came of the last need.
struct FollowUp: Equatable, Sendable {
    var tries = 0
    var couldNotAttach = false
    /// How many loads it takes until the page can be sure to have what it lacks.
    var loadsMissing = 0
    /// The turns of the last load, to see whether another one says anything new.
    var loaded: [LoadedTurn] = []
    /// How many streams have broken off since an answer came to its end.
    var breaks = 0
    var mayBeLoading = false
    /// How many loads there were.
    var loads = 0

    struct LoadedTurn: Equatable, Sendable {
        var turnId: UInt64?
        var status: String
    }

    /// Something came, so the next need is a new one.
    mutating func heard() {
        tries = 0
        couldNotAttach = false
    }
}

public extension ConversationState {
    var need: ConversationNeed? {
        let turns = items.compactMap { item in
            if case .turn(let turn) = item { turn } else { nil }
        }
        guard let last = turns.last(where: { $0.turn.turnId != nil })?.turn.turnId else { return nil }
        func need(_ action: ConversationNeed.Action, _ reason: ConversationNeed.Reason) -> ConversationNeed {
            var need = ConversationNeed(action: action, reason: reason, tries: follow.tries)
            if case .reload = action { need.load = follow.loads }
            return need
        }
        let isActive = { (turn: ConversationTurn) in ConversationReducer.isActive(turn.turn.status) }

        // The daemon answers one turn of a conversation at a time, so a stream that has spoken tells
        // of all there is to hear, also when it is not that of the turn that seems to run.
        let running = turns.first { turn in
            turn.turn.turnId != nil && turn.stream?.owner == nil && !turn.wasPassed
                && isActive(turn) && turn.turn.status != "queued"
                && !turns.contains { $0.stream?.hasSpoken == true && root(of: $0) == root(of: turn) }
        }
        if let running, let turnId = running.turn.turnId {
            if !follow.couldNotAttach, let conversationId = root(of: running) {
                return need(.attach(conversationId: conversationId, turnId: turnId), .unheard)
            }
            return need(.reload(turnId: turnId), .nothingToAttachTo)
        }
        // The rest can wait for the end of what is under way, which a load would interrupt.
        guard !turns.contains(where: { $0.stream?.owner != nil }) else { return nil }
        // A turn that has failed is only in a load that asks for it.
        let open = turns.filter { $0.turn.turnId != nil && (isActive($0) || $0.isUnsure) }
        let asked = open.first { turn in !follow.loaded.contains { $0.turnId == turn.turn.turnId } } ?? open.first
        let reload = ConversationNeed.Action.reload(turnId: asked?.turn.turnId ?? last)
        if follow.loadsMissing > 0 || turns.contains(where: { $0.turn.turnId != nil && $0.isUnsure }) { return need(reload, .missing) }
        if turns.contains(where: { isActive($0) && $0.wasPassed }) { return need(reload, .unknownEnd) }
        if !open.isEmpty || turns.contains(where: { !$0.queued.isEmpty }) { return need(reload, .waiting) }
        return nil
    }

    /// The conversation of a turn: the daemon's word, or that of the turn it replies to. A turn that
    /// is no reply begins a conversation, which has its number.
    internal func root(of item: ConversationTurn) -> UInt64? {
        var item = item
        var seen: Set<Int> = []
        while seen.insert(item.key).inserted {
            if let root = item.root { return root }
            guard let before = item.turn.conversationId, before != item.turn.turnId else { return item.turn.turnId }
            guard let index = firstTurn(where: { $0.turn.turnId == before }), case .turn(let next) = items[index] else { return nil }
            item = next
        }
        return nil
    }
}
