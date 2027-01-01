import Foundation

// What a conversation shows, as a value: the turns from the store, the turn that is being
// answered, and what is left of turns whose stream has gone. `ConversationReducer` is the only
// thing that changes it.
//
// Invariants:
// - `items` is everything on screen, in order. A turn stays in it when its stream ends, fails or is
//   replaced, so a turn can be shown without being live and without being stored.
// - No two turns have the same `turnId`, and no two the same `localId`.
// - Each turn that is being answered has its own `stream`, because an ask does not end the one before
//   it. The live turn is the last of them. Whether a turn is live is not what its `status` says: a
//   turn whose stream broke off keeps the status it had.
// - A turn is written by one stream of the bridge at a time, its `stream.owner`, and a stream owns one
//   turn at most.
// - A `key` is given once and never again in the life of a state. It stays while a turn goes from
//   the local id of the ask to the id from the daemon and on to the stored turn, also through another
//   load, so a view can hold
//   on to it.

public struct ConversationState: Equatable, Sendable {
    /// `nil` while no conversation is shown: a document, or nothing.
    public internal(set) var thread: ConversationThread?
    /// What is read in place of a conversation. Its text is the one turn of the page.
    public internal(set) var document: ConversationDocument?
    public internal(set) var items: [ConversationItem]
    var nextKey: Int
    /// The asks of this app by the number of their stream. It outlives the page, because the events of
    /// an ask can come after its page was left, and ends with the bridge, which then counts from 1.
    var asks: [UInt64: BridgeAsk]
    /// What `need` is derived from, beside the turns.
    var follow: FollowUp
    /// What this app has queued. The daemon tells of a message that waits without its turn, which is what
    /// takes it back. It outlives the page, as the messages do.
    var waiting: [WaitingMessage] = []

    public init() {
        thread = nil
        document = nil
        items = []
        nextKey = 1
        asks = [:]
        follow = FollowUp()
    }

    public var liveTurn: ConversationTurn? {
        for case .turn(let turn) in items.reversed() where turn.stream != nil {
            return turn
        }
        return nil
    }

    public var live: LiveStream? {
        guard let turn = liveTurn, let stream = turn.stream else { return nil }
        return LiveStream(key: turn.key, conversation: stream.conversation, label: stream.label)
    }
}

struct WaitingMessage: Equatable, Sendable {
    /// Of the conversation, as far as it is known.
    var root: UInt64?
    var text: String
    var turnId: UInt64
    /// Taken back. The daemon may still tell of it.
    var isGone = false
}

struct BridgeAsk: Equatable, Sendable {
    /// Whether the app's own start has come.
    var isShown = false
    /// The turn that the daemon took it for: its own, or the one whose question it answers.
    var turnId: UInt64?
    /// The daemon never took it.
    var error: String?
}

/// A file of the vault.
public struct ConversationDocument: Equatable, Sendable {
    public var title: String
    public var path: String

    public init(title: String, path: String) {
        self.title = title
        self.path = path
    }
}

public struct ConversationThread: Equatable, Sendable {
    public var id: String
    public var title: String
    public var badge: String
    public var createdAt: String
    public var projectSlug: String?
    /// May be a guess, as in `ConversationTurn.turn.conversationId`. `LiveStream.conversation`
    /// says which.
    public var activeConversationId: UInt64?
    public var dropCapHint: Bool

    public init(
        id: String,
        title: String,
        badge: String = "",
        createdAt: String = "",
        projectSlug: String? = nil,
        activeConversationId: UInt64? = nil,
        dropCapHint: Bool = false
    ) {
        self.id = id
        self.title = title
        self.badge = badge
        self.createdAt = createdAt
        self.projectSlug = projectSlug
        self.activeConversationId = activeConversationId
        self.dropCapHint = dropCapHint
    }
}

public enum ConversationItem: Equatable, Sendable, Identifiable {
    case turn(ConversationTurn)
    /// An error that belongs to no turn on screen.
    case notice(ConversationNotice)

    public var key: Int {
        switch self {
        case .turn(let turn): turn.key
        case .notice(let notice): notice.key
        }
    }

    public var id: Int { key }
}

public struct ConversationTurn: Equatable, Sendable, Identifiable {
    public let key: Int
    /// The answer is `turn.markdown`, `turn.html` and `turn.widgets`, or `segments`. Until the daemon
    /// names the conversation, `turn.conversationId` is the turn that was replied to.
    public var turn: ViewerTurn
    /// The answer in its order, or `nil` if the bridge does not send it so.
    public var segments: [AnswerSegment]?
    /// The id that the ask got before the daemon gave the turn one.
    public var localId: String?
    /// Follow-ups that wait for this turn to end. They stay when it has, until the page shows what
    /// became of them.
    public var queued: [InboxMessage]
    /// Set while the turn is being answered here.
    public internal(set) var stream: TurnStream?
    /// The conversation, once the daemon has named it.
    var root: UInt64?
    /// Whether the daemon was answering this turn when the page was loaded.
    var ranAtLoad = false
    /// Whether it was over then. What still comes for it is older than the page.
    var endedAtLoad = false
    /// It failed, but this may have been said about something else. The store knows.
    var isUnsure = false
    /// Set when it was seen to answer another turn of the conversation since.
    var wasPassed = false

    public var id: Int { key }

    public init(
        key: Int,
        turn: ViewerTurn,
        segments: [AnswerSegment]? = nil,
        localId: String? = nil,
        queued: [InboxMessage] = [],
        stream: TurnStream? = nil
    ) {
        self.key = key
        self.turn = turn
        self.segments = segments
        self.localId = localId
        self.queued = queued
        self.stream = stream
    }
}

public struct TurnStream: Equatable, Sendable {
    public var conversation: ConversationRef
    /// What the turn is doing, beside its steps.
    public var label: StepLabel
    /// The number of the bridge's stream that writes the turn. `nil` while there is none: the turn
    /// came from the store.
    public internal(set) var owner: UInt64?
    /// Whether the owner has shown that the daemon answers this turn. It may also wait.
    var hasSpoken = false
    /// The app did not start the turn, or lost its stream since. What the turn did elsewhere on the
    /// page is told only to whoever started it.
    var isAttached = false

    public init(conversation: ConversationRef = .unknown, label: StepLabel = .thinking, owner: UInt64? = nil) {
        self.conversation = conversation
        self.label = label
        self.owner = owner
    }
}

public struct ConversationNotice: Equatable, Sendable, Identifiable {
    public let key: Int
    public var cancelled: Bool
    public var message: String

    public var id: Int { key }

    public init(key: Int, cancelled: Bool, message: String) {
        self.key = key
        self.cancelled = cancelled
        self.message = message
    }
}

public extension ConversationState {
    /// A turn has asked something and goes on only after an answer, whether or not a stream tells of it.
    var isAwaitingAnswer: Bool {
        items.contains {
            guard case .turn(let turn) = $0 else { return false }
            return turn.turn.pendingQuestion != nil && !turn.wasPassed && ConversationReducer.isActive(turn.turn.status)
        }
    }
}

/// The stream of the live turn.
public struct LiveStream: Equatable, Sendable {
    /// The `key` of the live turn.
    public var key: Int
    public var conversation: ConversationRef
    /// What the turn is doing, beside its steps.
    public var label: StepLabel

    public init(key: Int, conversation: ConversationRef = .unknown, label: StepLabel = .thinking) {
        self.key = key
        self.conversation = conversation
        self.label = label
    }
}

/// Which conversation a turn with a stream belongs to, and how sure that is. A start names the turn
/// that was replied to, which is the conversation only for the second turn of one. Only the daemon's
/// word is `named`.
public enum ConversationRef: Equatable, Sendable {
    case unknown
    case guess(UInt64)
    case named(UInt64)

    public var id: UInt64? {
        switch self {
        case .unknown: nil
        case .guess(let id), .named(let id): id
        }
    }
}

public enum StepLabel: Equatable, Sendable {
    /// Nothing has come yet. The words depend on the profile.
    case thinking
    case streaming
    case queued
    case waitingForInput
    case waitingForCoding
    case resuming
    case retrying
    /// The step that the daemon reports, in its words.
    case step(String)

    /// The words for the label. `thinkingLabels` are those of the profiles, from the boot payload.
    public func text(
        copy: SharedCopy = .fallback,
        profile: String = "",
        thinkingLabels: [String: String] = [:]
    ) -> String {
        switch self {
        case .thinking:
            let raw = profile.trimmingCharacters(in: .whitespacesAndNewlines)
            let lower = raw.lowercased()
            for name in [raw, lower] where !name.isEmpty {
                if let label = thinkingLabels[name],
                   !label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                {
                    return label
                }
            }
            if lower == "carbon" { return copy.thinking.carbon }
            if lower == "deep" { return copy.thinking.deep }
            return copy.turn.thinking
        case .streaming: return copy.turn.streaming
        case .queued: return copy.turn.queued
        case .waitingForInput: return copy.turn.waitingForInput
        case .waitingForCoding: return copy.turn.waitingForCoding
        case .resuming: return copy.turn.resuming
        case .retrying: return copy.turn.retrying
        case .step(let text): return text
        }
    }
}
