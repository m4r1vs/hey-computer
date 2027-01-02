import Foundation

// What happens to a conversation, read from the events of the bridge and of the app. Only the keys that the producers write are read: the bridge
// (`make_stream_event_sink` in `src/viewer_bridge.rs`) and `AppState` itself. An id of 0 is no id.
//
// Which stream an event came on is not in it, but beside it (`BridgeEvent.streamId`). It goes to
// `ConversationReducer.reduce` with the event.

public enum ConversationEvent: Equatable, Sendable {
    case threadLoaded(ViewerThread)
    /// The conversation left the screen.
    case cleared
    case documentLoaded(ConversationDocument, html: String)
    case start(StreamStart)
    case snapshot(StreamSnapshot)
    case progress(turnId: UInt64?, status: String)
    case statusNote(turnId: UInt64?, note: StatusNote)
    case question(turnId: UInt64?, conversationId: UInt64?, question: PendingQuestion)
    case questionCleared(turnId: UInt64?, conversationId: UInt64?, answer: String)
    case queued(conversationId: UInt64?, message: InboxMessage)
    /// The message that was to become this turn does not wait any more: the running turn took it in, or it was
    /// taken back, on whichever device.
    case unqueued(turnId: UInt64, isTakenIn: Bool = false)
    /// `html` and `segments` are the whole answer so far, `delta` is what is new of its Markdown.
    case chunk(turnId: UInt64?, delta: String, html: String, segments: [AnswerSegment]? = nil)
    /// All widgets of the answer so far: the bridge has gathered them.
    case widgets(turnId: UInt64?, widgets: [WidgetSpec], segments: [AnswerSegment]? = nil)
    case reset(turnId: UInt64?)
    case done(StreamDone)
    /// With `connectionLost` only the stream has ended, and the turn may go on. Without a turn, nothing
    /// says whether the daemon took the ask.
    case failed(localId: String?, turnId: UInt64?, message: String, connectionLost: Bool = false)
    /// Also when there was nothing to attach to.
    case attachEnded(conversationId: UInt64?)
    /// An ask was no turn of its own: the running turn `by` took it, as the answer to its question.
    case taken(localId: String?, turnId: UInt64?, by: UInt64?)
    /// The app let go of the stream that the event comes with.
    case detached
    /// Cards that a control has changed, each in the place of the one it was.
    case cardsReplaced([CardReply.Replacement])
    /// Another bridge process runs. The streams of the one before are gone, and it counts from 1 again.
    case bridgeStarted
    /// What `ConversationState.need` asked for could not be done.
    case needFailed

    /// `nil` for an event that is not about the conversation, or that lacks what it is about.
    public init?(type: String, payload: [String: AnyCodable]) {
        switch type {
        case "thread_loaded":
            guard let thread = payload.model("thread", ViewerThread.self) else { return nil }
            self = .threadLoaded(thread)
        case "cleared":
            self = .cleared
        case "stream_start":
            self = .start(StreamStart(
                localId: payload.text("localId"),
                turnId: payload.id("turnId"),
                conversationId: payload.id("conversationId"),
                prompt: payload.text("prompt") ?? "",
                hidePrompt: payload.flag("hidePrompt"),
                profile: payload.text("profile"),
                badge: payload.text("badge"),
                projectSlug: payload.text("projectSlug"),
                createdAt: payload.text("createdAt")
            ))
        case "stream_snapshot":
            self = .snapshot(StreamSnapshot(
                turnId: payload.id("turnId"),
                conversationId: payload.id("conversationId"),
                status: payload.text("status"),
                prompt: payload.text("prompt") ?? "",
                hidePrompt: payload.flag("hidePrompt"),
                profile: payload.text("profile"),
                projectSlug: payload.text("projectSlug"),
                markdown: payload.text("markdown") ?? "",
                html: payload.text("html") ?? "",
                segments: payload.segments(),
                progress: payload.text("progress"),
                statusNotes: payload.models("statusNotes", StatusNote.self),
                widgets: payload.models("widgets", WidgetSpec.self),
                pendingQuestion: payload.model("pendingQuestion", PendingQuestion.self),
                queuedMessages: payload.models("queuedMessages", InboxMessage.self)
            ))
        case "stream_progress":
            self = .progress(turnId: payload.id("turnId"), status: payload.text("status") ?? "")
        case "stream_status_note":
            guard let note = payload.model("note", StatusNote.self) else { return nil }
            self = .statusNote(turnId: payload.id("turnId"), note: note)
        case "stream_question":
            guard let question = payload.model("question", PendingQuestion.self) else { return nil }
            self = .question(
                turnId: payload.id("turnId"),
                conversationId: payload.id("conversationId"),
                question: question
            )
        case "stream_question_cleared":
            self = .questionCleared(
                turnId: payload.id("turnId"),
                conversationId: payload.id("conversationId"),
                answer: payload.text("answer") ?? ""
            )
        case "stream_inbox_queued":
            guard let message = payload.model("message", InboxMessage.self) else { return nil }
            self = .queued(conversationId: payload.id("conversationId"), message: message)
        case "stream_inbox_removed":
            guard let turnId = payload.id("turnId") else { return nil }
            self = .unqueued(turnId: turnId, isTakenIn: payload.flag("takenIn"))
        case "stream_chunk":
            self = .chunk(
                turnId: payload.id("turnId"),
                delta: payload.text("delta") ?? "",
                html: payload.text("html") ?? "",
                segments: payload.segments()
            )
        case "stream_widget":
            guard payload["widgets"]?.arrayValue != nil else { return nil }
            self = .widgets(
                turnId: payload.id("turnId"),
                widgets: payload.models("widgets", WidgetSpec.self),
                segments: payload.segments()
            )
        case "stream_reset":
            self = .reset(turnId: payload.id("turnId"))
        case "stream_done":
            self = .done(StreamDone(
                turnId: payload.id("turnId"),
                conversationId: payload.id("conversationId"),
                prompt: payload.text("prompt"),
                hidePrompt: payload["hidePrompt"]?.boolValue,
                markdown: payload.text("markdown"),
                html: payload.text("html") ?? "",
                segments: payload.segments(),
                widgets: payload.models("widgets", WidgetSpec.self),
                denied: payload["denied"]?.arrayValue?.compactMap(\.stringValue) ?? [],
                profile: payload.text("profile"),
                badge: payload.text("badge"),
                projectSlug: payload.text("projectSlug"),
                statusNotes: payload.models("statusNotes", StatusNote.self),
                durationMs: payload["durationMs"]?.uint64Value,
                wordCount: payload["wordCount"]?.intValue,
                isMorningBrief: payload["isMorningBrief"]?.boolValue,
                createdAt: payload.text("createdAt")
            ))
        case "stream_error":
            self = .failed(
                localId: payload.text("localId"),
                turnId: payload.id("turnId"),
                message: payload.text("message") ?? "",
                connectionLost: payload.flag("connectionLost")
            )
        case "stream_attach_ended":
            self = .attachEnded(conversationId: payload.id("conversationId"))
        case "stream_taken":
            // `as` says how. For this ask it is the same.
            self = .taken(localId: payload.text("localId"), turnId: payload.id("turnId"), by: payload.id("takenBy"))
        case "card_action":
            let replacements = CardReply(.object(payload)).replacements
            guard !replacements.isEmpty else { return nil }
            self = .cardsReplaced(replacements)
        case "bridge_reconnected":
            self = .bridgeStarted
        default:
            return nil
        }
    }
}

/// A turn begins. It comes twice for an ask from this app: from `AppState` when the bridge has
/// taken the ask, with a local id only, and from the bridge when the daemon has given the turn its
/// id. Either can be first.
public struct StreamStart: Equatable, Sendable {
    public var localId: String?
    public var turnId: UInt64?
    /// The turn that was replied to, so a guess.
    public var conversationId: UInt64?
    public var prompt: String
    public var hidePrompt: Bool
    public var profile: String?
    public var badge: String?
    public var projectSlug: String?
    public var createdAt: String?

    public init(
        localId: String? = nil,
        turnId: UInt64? = nil,
        conversationId: UInt64? = nil,
        prompt: String = "",
        hidePrompt: Bool = false,
        profile: String? = nil,
        badge: String? = nil,
        projectSlug: String? = nil,
        createdAt: String? = nil
    ) {
        self.localId = localId
        self.turnId = turnId
        self.conversationId = conversationId
        self.prompt = prompt
        self.hidePrompt = hidePrompt
        self.profile = profile
        self.badge = badge
        self.projectSlug = projectSlug
        self.createdAt = createdAt
    }
}

/// All of a running turn, as the daemon has it when the app attaches to it.
public struct StreamSnapshot: Equatable, Sendable {
    public var turnId: UInt64?
    public var conversationId: UInt64?
    public var status: String?
    public var prompt: String
    public var hidePrompt: Bool
    public var profile: String?
    public var projectSlug: String?
    public var markdown: String
    public var html: String
    public var segments: [AnswerSegment]?
    public var progress: String?
    public var statusNotes: [StatusNote]
    public var widgets: [WidgetSpec]
    public var pendingQuestion: PendingQuestion?
    public var queuedMessages: [InboxMessage]

    public init(
        turnId: UInt64? = nil,
        conversationId: UInt64? = nil,
        status: String? = nil,
        prompt: String = "",
        hidePrompt: Bool = false,
        profile: String? = nil,
        projectSlug: String? = nil,
        markdown: String = "",
        html: String = "",
        segments: [AnswerSegment]? = nil,
        progress: String? = nil,
        statusNotes: [StatusNote] = [],
        widgets: [WidgetSpec] = [],
        pendingQuestion: PendingQuestion? = nil,
        queuedMessages: [InboxMessage] = []
    ) {
        self.turnId = turnId
        self.conversationId = conversationId
        self.status = status
        self.prompt = prompt
        self.hidePrompt = hidePrompt
        self.profile = profile
        self.projectSlug = projectSlug
        self.markdown = markdown
        self.html = html
        self.segments = segments
        self.progress = progress
        self.statusNotes = statusNotes
        self.widgets = widgets
        self.pendingQuestion = pendingQuestion
        self.queuedMessages = queuedMessages
    }
}

/// The answer is complete. `nil` is a key that the event did not have, or had as null.
public struct StreamDone: Equatable, Sendable {
    public var turnId: UInt64?
    public var conversationId: UInt64?
    public var prompt: String?
    public var hidePrompt: Bool?
    public var markdown: String?
    public var html: String
    public var segments: [AnswerSegment]?
    public var widgets: [WidgetSpec]
    public var denied: [String]
    public var profile: String?
    public var badge: String?
    public var projectSlug: String?
    public var statusNotes: [StatusNote]
    public var durationMs: UInt64?
    public var wordCount: Int?
    public var isMorningBrief: Bool?
    public var createdAt: String?

    public init(
        turnId: UInt64? = nil,
        conversationId: UInt64? = nil,
        prompt: String? = nil,
        hidePrompt: Bool? = nil,
        markdown: String? = nil,
        html: String = "",
        segments: [AnswerSegment]? = nil,
        widgets: [WidgetSpec] = [],
        denied: [String] = [],
        profile: String? = nil,
        badge: String? = nil,
        projectSlug: String? = nil,
        statusNotes: [StatusNote] = [],
        durationMs: UInt64? = nil,
        wordCount: Int? = nil,
        isMorningBrief: Bool? = nil,
        createdAt: String? = nil
    ) {
        self.turnId = turnId
        self.conversationId = conversationId
        self.prompt = prompt
        self.hidePrompt = hidePrompt
        self.markdown = markdown
        self.html = html
        self.segments = segments
        self.widgets = widgets
        self.denied = denied
        self.profile = profile
        self.badge = badge
        self.projectSlug = projectSlug
        self.statusNotes = statusNotes
        self.durationMs = durationMs
        self.wordCount = wordCount
        self.isMorningBrief = isMorningBrief
        self.createdAt = createdAt
    }
}

private extension Dictionary where Key == String, Value == AnyCodable {
    func id(_ key: String) -> UInt64? {
        // A number only: the id of an ask that has no turn yet is a string.
        switch self[key] {
        case .uint(let id): id > 0 ? id : nil
        case .int(let id): id > 0 ? UInt64(id) : nil
        default: nil
        }
    }

    func text(_ key: String) -> String? {
        self[key]?.stringValue
    }

    func flag(_ key: String) -> Bool {
        self[key]?.boolValue ?? false
    }

    func model<T: Decodable>(_ key: String, _ type: T.Type) -> T? {
        guard let value = self[key], !value.isNull else { return nil }
        return try? value.decode(type)
    }

    /// The bridge names every card of the answer in them, so none can be missing.
    func segments() -> [AnswerSegment]? {
        let cards = self["segments"]?.arrayValue?.compactMap { $0["widgetId"]?.stringValue } ?? []
        return AnswerSegment.list(self["segments"], widgets: cards)
    }

    /// One that cannot be read does not cost the others.
    func models<T: Decodable>(_ key: String, _ type: T.Type) -> [T] {
        self[key]?.arrayValue?.compactMap { try? $0.decode(type) } ?? []
    }
}
