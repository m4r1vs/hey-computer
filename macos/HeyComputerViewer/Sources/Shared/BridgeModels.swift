import Foundation

// MARK: - Internal Flexible Coding Helper

private struct FlexKey: CodingKey {
    var stringValue: String
    var intValue: Int?

    init(_ string: String) {
        self.stringValue = string
        self.intValue = nil
    }

    init?(stringValue: String) {
        self.stringValue = stringValue
        self.intValue = nil
    }

    init?(intValue: Int) {
        self.stringValue = String(intValue)
        self.intValue = intValue
    }
}

private extension KeyedDecodingContainer where Key == FlexKey {
    func decodeFlex<T: Decodable>(_ type: T.Type, _ keys: String...) throws -> T {
        for key in keys {
            if let value = try decodeIfPresent(type, forKey: FlexKey(key)) {
                return value
            }
        }
        return try decode(type, forKey: FlexKey(keys[0]))
    }

    func decodeFlexIfPresent<T: Decodable>(_ type: T.Type, _ keys: String...) throws -> T? {
        for key in keys {
            if let value = try decodeIfPresent(type, forKey: FlexKey(key)) {
                return value
            }
        }
        return nil
    }
}

// MARK: - AnyCodable

/// Lightweight recursive JSON value that is strictly `Sendable` under Swift 6.
public enum AnyCodable: Codable, Equatable, Hashable, Sendable {
    case null
    case bool(Bool)
    case int(Int64)
    case uint(UInt64)
    case double(Double)
    case string(String)
    case array([AnyCodable])
    case object([String: AnyCodable])

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .null
        } else if let b = try? container.decode(Bool.self) {
            self = .bool(b)
        } else if let i = try? container.decode(Int64.self) {
            self = .int(i)
        } else if let u = try? container.decode(UInt64.self) {
            self = .uint(u)
        } else if let d = try? container.decode(Double.self) {
            self = .double(d)
        } else if let s = try? container.decode(String.self) {
            self = .string(s)
        } else if let arr = try? container.decode([AnyCodable].self) {
            self = .array(arr)
        } else if let obj = try? container.decode([String: AnyCodable].self) {
            self = .object(obj)
        } else {
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "Unsupported JSON value for AnyCodable"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .null:
            try container.encodeNil()
        case .bool(let b):
            try container.encode(b)
        case .int(let i):
            try container.encode(i)
        case .uint(let u):
            try container.encode(u)
        case .double(let d):
            try container.encode(d)
        case .string(let s):
            try container.encode(s)
        case .array(let arr):
            try container.encode(arr)
        case .object(let obj):
            try container.encode(obj)
        }
    }

    public var isNull: Bool {
        if case .null = self { return true }
        return false
    }

    public var boolValue: Bool? {
        if case .bool(let b) = self { return b }
        return nil
    }

    public var intValue: Int? {
        switch self {
        case .int(let i): return Int(exactly: i)
        case .uint(let u): return Int(exactly: u)
        default: return nil
        }
    }

    public var uint64Value: UInt64? {
        switch self {
        case .uint(let u): return u
        case .int(let i): return i >= 0 ? UInt64(i) : nil
        case .string(let s): return UInt64(s.trimmingCharacters(in: .whitespacesAndNewlines))
        default: return nil
        }
    }

    public var doubleValue: Double? {
        switch self {
        case .double(let d): return d
        case .int(let i): return Double(i)
        case .uint(let u): return Double(u)
        default: return nil
        }
    }

    public var stringValue: String? {
        if case .string(let s) = self { return s }
        return nil
    }

    public var arrayValue: [AnyCodable]? {
        if case .array(let arr) = self { return arr }
        return nil
    }

    public var objectValue: [String: AnyCodable]? {
        if case .object(let obj) = self { return obj }
        return nil
    }

    public subscript(_ key: String) -> AnyCodable? {
        if case .object(let obj) = self {
            return obj[key]
        }
        return nil
    }

    /// Decode this JSON value into a strongly-typed `Decodable` model.
    public func decode<T: Decodable>(_ type: T.Type) throws -> T {
        let data = try JSONEncoder().encode(self)
        return try JSONDecoder().decode(type, from: data)
    }

    /// Encode any `Encodable` model into an `AnyCodable`.
    public static func fromEncodable<T: Encodable>(_ value: T) throws -> AnyCodable {
        let data = try JSONEncoder().encode(value)
        return try JSONDecoder().decode(AnyCodable.self, from: data)
    }

    /// Convert to Foundation JSON objects (`NSNull`, `Bool`, `NSNumber`, `String`, `[Any]`, `[String: Any]`).
    public func toFoundationObject() -> Any {
        switch self {
        case .null:
            return NSNull()
        case .bool(let b):
            return b
        case .int(let i):
            return NSNumber(value: i)
        case .uint(let u):
            return NSNumber(value: u)
        case .double(let d):
            return NSNumber(value: d)
        case .string(let s):
            return s
        case .array(let arr):
            return arr.map { $0.toFoundationObject() }
        case .object(let obj):
            var result: [String: Any] = [:]
            result.reserveCapacity(obj.count)
            for (k, v) in obj {
                result[k] = v.toFoundationObject()
            }
            return result
        }
    }

    /// Convert a Foundation JSON object (from `JSONSerialization` / `WKScriptMessage`) into `AnyCodable`.
    public static func from(foundationObject value: Any?) -> AnyCodable {
        guard let value else { return .null }
        if value is NSNull {
            return .null
        }
        if let num = value as? NSNumber {
            if CFGetTypeID(num) == CFBooleanGetTypeID() {
                return .bool(num.boolValue)
            }
            let objCType = String(cString: num.objCType)
            if objCType == "f" || objCType == "d" {
                return .double(num.doubleValue)
            }
            if objCType == "Q" {
                return .uint(num.uint64Value)
            }
            return .int(num.int64Value)
        }
        if let b = value as? Bool {
            return .bool(b)
        }
        if let s = value as? String {
            return .string(s)
        }
        if let arr = value as? [Any] {
            return .array(arr.map { from(foundationObject: $0) })
        }
        if let dict = value as? [String: Any] {
            var out: [String: AnyCodable] = [:]
            out.reserveCapacity(dict.count)
            for (k, v) in dict {
                out[k] = from(foundationObject: v)
            }
            return .object(out)
        }
        return .string(String(describing: value))
    }
}

extension AnyCodable: ExpressibleByNilLiteral {
    public init(nilLiteral: ()) { self = .null }
}

extension AnyCodable: ExpressibleByBooleanLiteral {
    public init(booleanLiteral value: Bool) { self = .bool(value) }
}

extension AnyCodable: ExpressibleByIntegerLiteral {
    public init(integerLiteral value: Int64) { self = .int(value) }
}

extension AnyCodable: ExpressibleByFloatLiteral {
    public init(floatLiteral value: Double) { self = .double(value) }
}

extension AnyCodable: ExpressibleByStringLiteral {
    public init(stringLiteral value: String) { self = .string(value) }
}

extension AnyCodable: ExpressibleByArrayLiteral {
    public init(arrayLiteral elements: AnyCodable...) { self = .array(elements) }
}

extension AnyCodable: ExpressibleByDictionaryLiteral {
    public init(dictionaryLiteral elements: (String, AnyCodable)...) {
        self = .object(Dictionary(uniqueKeysWithValues: elements))
    }
}

// MARK: - Protocol Primitives (StatusNote, PendingQuestion, InboxMessage, WidgetSpec)

public struct StatusNote: Codable, Equatable, Sendable {
    public var atMs: Int64
    public var kind: String
    public var text: String
    public var answer: String?

    public init(atMs: Int64, kind: String, text: String, answer: String? = nil) {
        self.atMs = atMs
        self.kind = kind
        self.text = text
        self.answer = answer
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.atMs = try c.decodeFlexIfPresent(Int64.self, "at_ms", "atMs") ?? 0
        self.kind = try c.decodeFlexIfPresent(String.self, "kind") ?? "status"
        self.text = try c.decodeFlexIfPresent(String.self, "text") ?? ""
        self.answer = try c.decodeFlexIfPresent(String.self, "answer")
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: FlexKey.self)
        try c.encode(atMs, forKey: FlexKey("at_ms"))
        try c.encode(kind, forKey: FlexKey("kind"))
        try c.encode(text, forKey: FlexKey("text"))
        try c.encodeIfPresent(answer, forKey: FlexKey("answer"))
    }
}

public struct PendingQuestion: Codable, Equatable, Sendable {
    public var question: String
    public var kind: String
    public var askedAtMs: Int64
    public var options: [String]

    public init(question: String, kind: String = "open", askedAtMs: Int64 = 0, options: [String] = []) {
        self.question = question
        self.kind = kind
        self.askedAtMs = askedAtMs
        self.options = options
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.question = try c.decodeFlex(String.self, "question", "prompt", "text")
        self.kind = try c.decodeFlexIfPresent(String.self, "kind") ?? "open"
        self.askedAtMs = try c.decodeFlexIfPresent(Int64.self, "asked_at_ms", "askedAtMs") ?? 0
        self.options = try c.decodeFlexIfPresent([String].self, "options") ?? []
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: FlexKey.self)
        try c.encode(question, forKey: FlexKey("question"))
        try c.encode(kind, forKey: FlexKey("kind"))
        try c.encode(askedAtMs, forKey: FlexKey("asked_at_ms"))
        if !options.isEmpty {
            try c.encode(options, forKey: FlexKey("options"))
        }
    }
}

public struct InboxMessage: Codable, Equatable, Identifiable, Sendable {
    public var id: String { "\(atMs)-\(from)-\(text.prefix(24))" }
    public var atMs: Int64
    public var from: String
    public var text: String

    public init(atMs: Int64 = 0, from: String = "user", text: String) {
        self.atMs = atMs
        self.from = from
        self.text = text
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.atMs = try c.decodeFlexIfPresent(Int64.self, "at_ms", "atMs") ?? 0
        self.from = try c.decodeFlexIfPresent(String.self, "from") ?? "user"
        self.text = try c.decodeFlex(String.self, "text", "prompt")
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: FlexKey.self)
        try c.encode(atMs, forKey: FlexKey("at_ms"))
        try c.encode(from, forKey: FlexKey("from"))
        try c.encode(text, forKey: FlexKey("text"))
    }
}

public struct WidgetSpec: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    /// The name in the answer's `::widget[...]` line, where it is not the `id`.
    public var slot: String?
    public var kind: String
    public var title: String
    public var data: AnyCodable
    /// The card as a tree of elements, or `nil` from an older daemon. Raw, so that a tree this app
    /// cannot read costs one card and not the thread.
    public var view: AnyCodable?
    /// Which version of the card `view` shows. See `CardPress`.
    public var rev: String?

    public init(
        id: String, slot: String? = nil, kind: String, title: String, data: AnyCodable = .null,
        view: AnyCodable? = nil, rev: String? = nil
    ) {
        self.id = id
        self.slot = slot
        self.kind = kind
        self.title = title
        self.data = data
        self.view = view
        self.rev = rev
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.id = try c.decodeFlexIfPresent(String.self, "id") ?? UUID().uuidString
        self.slot = try c.decodeFlexIfPresent(String.self, "slot")
        self.kind = try c.decodeFlex(String.self, "kind")
        self.title = try c.decodeFlexIfPresent(String.self, "title") ?? ""
        self.data = try c.decodeFlexIfPresent(AnyCodable.self, "data") ?? .null
        self.view = try c.decodeFlexIfPresent(AnyCodable.self, "view")
        self.rev = try c.decodeFlexIfPresent(String.self, "rev")
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: FlexKey.self)
        try c.encode(id, forKey: FlexKey("id"))
        try c.encodeIfPresent(slot, forKey: FlexKey("slot"))
        try c.encode(kind, forKey: FlexKey("kind"))
        try c.encode(title, forKey: FlexKey("title"))
        try c.encode(data, forKey: FlexKey("data"))
        try c.encodeIfPresent(view, forKey: FlexKey("view"))
        try c.encodeIfPresent(rev, forKey: FlexKey("rev"))
    }
}

// MARK: - Threads & History (matches Rust viewer_core::loader camelCase JSON)

public struct ViewerTurn: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var turnId: UInt64?
    public var conversationId: UInt64?
    public var prompt: String
    public var hidePrompt: Bool
    public var badge: String
    public var profile: String
    public var lane: String
    public var origin: String
    public var status: String
    public var errorMessage: String?
    public var failReason: String?
    public var suppressedToken: String?
    public var scheduleId: UInt64?
    public var scheduleName: String?
    public var projectSlug: String?
    public var createdAt: String
    public var durationMs: UInt64?
    public var readingTime: String
    public var wordCount: Int
    public var denied: [String]
    public var widgets: [WidgetSpec]
    public var statusNotes: [StatusNote]
    public var pendingQuestion: PendingQuestion?
    public var toolIcons: [String]
    public var markdown: String
    public var html: String
    /// As the bridge sent them, read by `AnswerSegment.list`.
    public var segments: AnyCodable?
    public var isMorningBrief: Bool
    public var dropCapHint: Bool

    public init(
        id: String,
        turnId: UInt64? = nil,
        conversationId: UInt64? = nil,
        prompt: String = "",
        hidePrompt: Bool = false,
        badge: String = "",
        profile: String = "",
        lane: String = "thread",
        origin: String = "cli",
        status: String = "completed",
        errorMessage: String? = nil,
        failReason: String? = nil,
        suppressedToken: String? = nil,
        scheduleId: UInt64? = nil,
        scheduleName: String? = nil,
        projectSlug: String? = nil,
        createdAt: String = "",
        durationMs: UInt64? = nil,
        readingTime: String = "",
        wordCount: Int = 0,
        denied: [String] = [],
        widgets: [WidgetSpec] = [],
        statusNotes: [StatusNote] = [],
        pendingQuestion: PendingQuestion? = nil,
        toolIcons: [String] = [],
        markdown: String = "",
        html: String = "",
        segments: AnyCodable? = nil,
        isMorningBrief: Bool = false,
        dropCapHint: Bool = false
    ) {
        self.id = id
        self.turnId = turnId
        self.conversationId = conversationId
        self.prompt = prompt
        self.hidePrompt = hidePrompt
        self.badge = badge
        self.profile = profile
        self.lane = lane
        self.origin = origin
        self.status = status
        self.errorMessage = errorMessage
        self.failReason = failReason
        self.suppressedToken = suppressedToken
        self.scheduleId = scheduleId
        self.scheduleName = scheduleName
        self.projectSlug = projectSlug
        self.createdAt = createdAt
        self.durationMs = durationMs
        self.readingTime = readingTime
        self.wordCount = wordCount
        self.denied = denied
        self.widgets = widgets
        self.statusNotes = statusNotes
        self.pendingQuestion = pendingQuestion
        self.toolIcons = toolIcons
        self.markdown = markdown
        self.html = html
        self.segments = segments
        self.isMorningBrief = isMorningBrief
        self.dropCapHint = dropCapHint
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.id = try c.decodeFlexIfPresent(String.self, "id") ?? ""
        self.turnId = try c.decodeFlexIfPresent(UInt64.self, "turnId", "turn_id")
        self.conversationId = try c.decodeFlexIfPresent(UInt64.self, "conversationId", "conversation_id")
        self.prompt = try c.decodeFlexIfPresent(String.self, "prompt") ?? ""
        self.hidePrompt = try c.decodeFlexIfPresent(Bool.self, "hidePrompt", "hide_prompt") ?? false
        self.badge = try c.decodeFlexIfPresent(String.self, "badge") ?? ""
        self.profile = try c.decodeFlexIfPresent(String.self, "profile") ?? ""
        self.lane = try c.decodeFlexIfPresent(String.self, "lane") ?? "thread"
        self.origin = try c.decodeFlexIfPresent(String.self, "origin") ?? "cli"
        self.status = try c.decodeFlexIfPresent(String.self, "status") ?? "completed"
        self.errorMessage = try c.decodeFlexIfPresent(String.self, "errorMessage", "error_message")
        self.failReason = try c.decodeFlexIfPresent(String.self, "failReason", "fail_reason")
        self.suppressedToken = try c.decodeFlexIfPresent(String.self, "suppressedToken", "suppressed_token")
        self.scheduleId = try c.decodeFlexIfPresent(UInt64.self, "scheduleId", "schedule_id")
        self.scheduleName = try c.decodeFlexIfPresent(String.self, "scheduleName", "schedule_name")
        self.projectSlug = try c.decodeFlexIfPresent(String.self, "projectSlug", "project_slug")
        self.createdAt = try c.decodeFlexIfPresent(String.self, "createdAt", "created_at") ?? ""
        self.durationMs = try c.decodeFlexIfPresent(UInt64.self, "durationMs", "duration_ms")
        self.readingTime = try c.decodeFlexIfPresent(String.self, "readingTime", "reading_time") ?? ""
        self.wordCount = try c.decodeFlexIfPresent(Int.self, "wordCount", "word_count") ?? 0
        self.denied = try c.decodeFlexIfPresent([String].self, "denied") ?? []
        self.widgets = try c.decodeFlexIfPresent([WidgetSpec].self, "widgets") ?? []
        self.statusNotes = try c.decodeFlexIfPresent([StatusNote].self, "statusNotes", "status_notes") ?? []
        self.pendingQuestion = try c.decodeFlexIfPresent(PendingQuestion.self, "pendingQuestion", "pending_question")
        self.toolIcons = try c.decodeFlexIfPresent([String].self, "toolIcons", "tool_icons") ?? []
        self.markdown = try c.decodeFlexIfPresent(String.self, "markdown") ?? ""
        self.html = try c.decodeFlexIfPresent(String.self, "html") ?? ""
        self.segments = try c.decodeFlexIfPresent(AnyCodable.self, "segments")
        self.isMorningBrief = try c.decodeFlexIfPresent(Bool.self, "isMorningBrief", "is_morning_brief") ?? false
        self.dropCapHint = try c.decodeFlexIfPresent(Bool.self, "dropCapHint", "drop_cap_hint") ?? false
    }
}

public struct ViewerThread: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var title: String
    public var badge: String
    public var createdAt: String
    public var projectSlug: String?
    public var activeConversationId: UInt64?
    public var dropCapHint: Bool
    public var turns: [ViewerTurn]

    public init(
        id: String,
        title: String,
        badge: String = "",
        createdAt: String = "",
        projectSlug: String? = nil,
        activeConversationId: UInt64? = nil,
        dropCapHint: Bool = false,
        turns: [ViewerTurn] = []
    ) {
        self.id = id
        self.title = title
        self.badge = badge
        self.createdAt = createdAt
        self.projectSlug = projectSlug
        self.activeConversationId = activeConversationId
        self.dropCapHint = dropCapHint
        self.turns = turns
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.id = try c.decodeFlexIfPresent(String.self, "id") ?? "thread"
        self.title = try c.decodeFlexIfPresent(String.self, "title") ?? SharedCopy.fallback.brand.app
        self.badge = try c.decodeFlexIfPresent(String.self, "badge") ?? ""
        self.createdAt = try c.decodeFlexIfPresent(String.self, "createdAt", "created_at") ?? ""
        self.projectSlug = try c.decodeFlexIfPresent(String.self, "projectSlug", "project_slug")
        self.activeConversationId = try c.decodeFlexIfPresent(UInt64.self, "activeConversationId", "active_conversation_id")
        self.dropCapHint = try c.decodeFlexIfPresent(Bool.self, "dropCapHint", "drop_cap_hint") ?? false
        self.turns = try c.decodeFlexIfPresent([ViewerTurn].self, "turns") ?? []
    }

    public var primaryConversationId: UInt64? {
        if let cid = activeConversationId, cid > 0 { return cid }
        for turn in turns {
            if let cid = turn.conversationId, cid > 0 { return cid }
            if let tid = turn.turnId, tid > 0 { return tid }
        }
        return nil
    }

    public var latestTurnId: UInt64? {
        for turn in turns.reversed() {
            if let tid = turn.turnId, tid > 0 { return tid }
        }
        return nil
    }
}

public struct ViewerActiveThread: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var turnId: UInt64
    public var conversationId: UInt64
    public var lane: String
    public var status: String
    public var profile: String
    public var projectSlug: String?
    public var elapsedSecs: UInt64
    public var title: String
    public var request: String
    public var latestStatus: String?
    public var pendingQuestion: PendingQuestion?
    public var createdAt: String
    public var isStt: Bool

    public init(
        id: String,
        turnId: UInt64,
        conversationId: UInt64,
        lane: String = "thread",
        status: String = "running",
        profile: String = "",
        projectSlug: String? = nil,
        elapsedSecs: UInt64 = 0,
        title: String = "",
        request: String = "",
        latestStatus: String? = nil,
        pendingQuestion: PendingQuestion? = nil,
        createdAt: String = "",
        isStt: Bool = false
    ) {
        self.id = id
        self.turnId = turnId
        self.conversationId = conversationId
        self.lane = lane
        self.status = status
        self.profile = profile
        self.projectSlug = projectSlug
        self.elapsedSecs = elapsedSecs
        self.title = title
        self.request = request
        self.latestStatus = latestStatus
        self.pendingQuestion = pendingQuestion
        self.createdAt = createdAt
        self.isStt = isStt
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        let tid = try c.decodeFlex(UInt64.self, "turnId", "turn_id")
        self.turnId = tid
        self.id = try c.decodeFlexIfPresent(String.self, "id") ?? "turn-\(tid)"
        self.conversationId = try c.decodeFlexIfPresent(UInt64.self, "conversationId", "conversation_id") ?? tid
        self.lane = try c.decodeFlexIfPresent(String.self, "lane") ?? "thread"
        self.status = try c.decodeFlexIfPresent(String.self, "status") ?? "running"
        self.profile = try c.decodeFlexIfPresent(String.self, "profile") ?? ""
        self.projectSlug = try c.decodeFlexIfPresent(String.self, "projectSlug", "project_slug")
        if let secs = (try? c.decodeFlexIfPresent(UInt64.self, "elapsedSecs", "elapsed_secs")) {
            self.elapsedSecs = secs
        } else if let d = try c.decodeFlexIfPresent(Double.self, "elapsedSecs", "elapsed_secs") {
            self.elapsedSecs = UInt64(max(0, d))
        } else {
            self.elapsedSecs = 0
        }
        self.title = try c.decodeFlexIfPresent(String.self, "title") ?? ""
        self.request = try c.decodeFlexIfPresent(String.self, "request") ?? ""
        self.latestStatus = try c.decodeFlexIfPresent(String.self, "latestStatus", "latest_status")
        self.pendingQuestion = try c.decodeFlexIfPresent(PendingQuestion.self, "pendingQuestion", "pending_question")
        self.createdAt = try c.decodeFlexIfPresent(String.self, "createdAt", "created_at") ?? ""
        self.isStt = try c.decodeFlexIfPresent(Bool.self, "isStt", "is_stt") ?? false
    }
}

public struct HistoryEntry: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var turnId: UInt64
    public var conversationId: UInt64
    public var turnCount: Int
    public var title: String
    public var request: String
    public var prompt: String
    public var snippet: String
    public var answerSnippet: String
    public var badge: String
    public var profile: String
    public var lane: String
    public var origin: String
    public var isAutomated: Bool
    public var isStt: Bool
    public var createdAtMs: Int64
    public var createdDate: String
    public var createdAt: String
    public var projectSlug: String?

    public init(
        id: String,
        turnId: UInt64,
        conversationId: UInt64 = 0,
        turnCount: Int = 1,
        title: String = "",
        request: String = "",
        prompt: String = "",
        snippet: String = "",
        answerSnippet: String = "",
        badge: String = "",
        profile: String = "",
        lane: String = "thread",
        origin: String = "",
        isAutomated: Bool = false,
        isStt: Bool = false,
        createdAtMs: Int64 = 0,
        createdDate: String = "",
        createdAt: String = "",
        projectSlug: String? = nil
    ) {
        self.id = id
        self.turnId = turnId
        self.conversationId = conversationId
        self.turnCount = turnCount
        self.title = title
        self.request = request
        self.prompt = prompt
        self.snippet = snippet
        self.answerSnippet = answerSnippet
        self.badge = badge
        self.profile = profile
        self.lane = lane
        self.origin = origin
        self.isAutomated = isAutomated
        self.isStt = isStt
        self.createdAtMs = createdAtMs
        self.createdDate = createdDate
        self.createdAt = createdAt
        self.projectSlug = projectSlug
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        let tid = try c.decodeFlex(UInt64.self, "turnId", "turn_id")
        self.turnId = tid
        self.id = try c.decodeFlexIfPresent(String.self, "id") ?? "turn-\(tid)"
        self.conversationId = try c.decodeFlexIfPresent(UInt64.self, "conversationId", "conversation_id") ?? 0
        self.turnCount = try c.decodeFlexIfPresent(Int.self, "turnCount", "turn_count") ?? 1
        self.title = try c.decodeFlexIfPresent(String.self, "title") ?? ""
        self.request = try c.decodeFlexIfPresent(String.self, "request") ?? ""
        self.prompt = try c.decodeFlexIfPresent(String.self, "prompt") ?? ""
        self.snippet = try c.decodeFlexIfPresent(String.self, "snippet") ?? ""
        self.answerSnippet = try c.decodeFlexIfPresent(String.self, "answerSnippet", "answer_snippet") ?? ""
        self.badge = try c.decodeFlexIfPresent(String.self, "badge") ?? ""
        self.profile = try c.decodeFlexIfPresent(String.self, "profile") ?? ""
        self.lane = try c.decodeFlexIfPresent(String.self, "lane") ?? "thread"
        self.origin = try c.decodeFlexIfPresent(String.self, "origin") ?? ""
        self.isAutomated = try c.decodeFlexIfPresent(Bool.self, "isAutomated", "is_automated") ?? false
        self.isStt = try c.decodeFlexIfPresent(Bool.self, "isStt", "is_stt") ?? false
        self.createdAtMs = try c.decodeFlexIfPresent(Int64.self, "createdAtMs", "created_at_ms") ?? 0
        self.createdDate = try c.decodeFlexIfPresent(String.self, "createdDate", "created_date") ?? ""
        self.createdAt = try c.decodeFlexIfPresent(String.self, "createdAt", "created_at") ?? ""
        self.projectSlug = try c.decodeFlexIfPresent(String.self, "projectSlug", "project_slug")
    }
}

public struct ViewerHistoryFeed: Codable, Equatable, Sendable {
    public var activeThreads: [ViewerActiveThread]
    public var items: [HistoryEntry]

    public init(activeThreads: [ViewerActiveThread] = [], items: [HistoryEntry] = []) {
        self.activeThreads = activeThreads
        self.items = items
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.activeThreads = try c.decodeFlexIfPresent([ViewerActiveThread].self, "activeThreads", "active_threads") ?? []
        self.items = try c.decodeFlexIfPresent([HistoryEntry].self, "items") ?? []
    }
}

// MARK: - Memory & Projects

public struct ReadOnlyMemoryFile: Codable, Equatable, Identifiable, Sendable {
    public var id: String { path }
    public var path: String
    public var content: String
    public var chars: Int

    public init(path: String, content: String, chars: Int) {
        self.path = path
        self.content = content
        self.chars = chars
    }
}

public struct MemorySnapshot: Codable, Equatable, Sendable {
    public var readOnly: [ReadOnlyMemoryFile]
    public var targetFile: String
    public var targetContent: String
    public var targetUsedChars: Int
    public var targetMaxChars: Int
    public var combinedUsedChars: Int
    public var maxChars: Int

    public init(
        readOnly: [ReadOnlyMemoryFile] = [],
        targetFile: String = "",
        targetContent: String = "",
        targetUsedChars: Int = 0,
        targetMaxChars: Int = 0,
        combinedUsedChars: Int = 0,
        maxChars: Int = 0
    ) {
        self.readOnly = readOnly
        self.targetFile = targetFile
        self.targetContent = targetContent
        self.targetUsedChars = targetUsedChars
        self.targetMaxChars = targetMaxChars
        self.combinedUsedChars = combinedUsedChars
        self.maxChars = maxChars
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.readOnly = try c.decodeFlexIfPresent([ReadOnlyMemoryFile].self, "readOnly", "read_only") ?? []
        self.targetFile = try c.decodeFlexIfPresent(String.self, "targetFile", "target_file") ?? ""
        self.targetContent = try c.decodeFlexIfPresent(String.self, "targetContent", "target_content") ?? ""
        self.targetUsedChars = try c.decodeFlexIfPresent(Int.self, "targetUsedChars", "target_used_chars") ?? 0
        self.targetMaxChars = try c.decodeFlexIfPresent(Int.self, "targetMaxChars", "target_max_chars") ?? 0
        self.combinedUsedChars = try c.decodeFlexIfPresent(Int.self, "combinedUsedChars", "combined_used_chars") ?? 0
        self.maxChars = try c.decodeFlexIfPresent(Int.self, "maxChars", "max_chars") ?? 0
    }
}

public struct ProjectSummary: Codable, Equatable, Identifiable, Sendable {
    public var id: String { slug }
    public var slug: String
    public var title: String
    public var status: String
    public var pinned: Bool
    public var completedAt: String?
    public var work: Bool?
    public var hubPath: String
    public var hubRelPath: String
    public var projectDir: String
    public var projectDirRel: String
    public var linearProject: [String]
    public var linearIssues: [String]
    public var repos: [String]
    public var paths: [String]
    public var expandedPaths: [String]
    public var tags: [String]
    public var aliases: [String]
    public var fingerprint: [UInt64]
    public var mtimeMs: Int64

    public init(
        slug: String,
        title: String,
        status: String = "active",
        pinned: Bool = false,
        completedAt: String? = nil,
        work: Bool? = nil,
        hubPath: String = "",
        hubRelPath: String = "",
        projectDir: String = "",
        projectDirRel: String = "",
        linearProject: [String] = [],
        linearIssues: [String] = [],
        repos: [String] = [],
        paths: [String] = [],
        expandedPaths: [String] = [],
        tags: [String] = [],
        aliases: [String] = [],
        fingerprint: [UInt64] = [],
        mtimeMs: Int64 = 0
    ) {
        self.slug = slug
        self.title = title
        self.status = status
        self.pinned = pinned
        self.completedAt = completedAt
        self.work = work
        self.hubPath = hubPath
        self.hubRelPath = hubRelPath
        self.projectDir = projectDir
        self.projectDirRel = projectDirRel
        self.linearProject = linearProject
        self.linearIssues = linearIssues
        self.repos = repos
        self.paths = paths
        self.expandedPaths = expandedPaths
        self.tags = tags
        self.aliases = aliases
        self.fingerprint = fingerprint
        self.mtimeMs = mtimeMs
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.slug = try c.decodeFlex(String.self, "slug")
        self.title = try c.decodeFlexIfPresent(String.self, "title") ?? self.slug
        self.status = try c.decodeFlexIfPresent(String.self, "status") ?? "active"
        self.pinned = try c.decodeFlexIfPresent(Bool.self, "pinned") ?? false
        self.completedAt = try c.decodeFlexIfPresent(String.self, "completedAt", "completed_at")
        self.work = try c.decodeFlexIfPresent(Bool.self, "work")
        self.hubPath = try c.decodeFlexIfPresent(String.self, "hubPath", "hub_path") ?? ""
        self.hubRelPath = try c.decodeFlexIfPresent(String.self, "hubRelPath", "hub_rel_path") ?? ""
        self.projectDir = try c.decodeFlexIfPresent(String.self, "projectDir", "project_dir") ?? ""
        self.projectDirRel = try c.decodeFlexIfPresent(String.self, "projectDirRel", "project_dir_rel") ?? ""
        self.linearProject = try c.decodeFlexIfPresent([String].self, "linearProject", "linear_project") ?? []
        self.linearIssues = try c.decodeFlexIfPresent([String].self, "linearIssues", "linear_issues") ?? []
        self.repos = try c.decodeFlexIfPresent([String].self, "repos") ?? []
        self.paths = try c.decodeFlexIfPresent([String].self, "paths") ?? []
        self.expandedPaths = try c.decodeFlexIfPresent([String].self, "expandedPaths", "expanded_paths") ?? []
        self.tags = try c.decodeFlexIfPresent([String].self, "tags") ?? []
        self.aliases = try c.decodeFlexIfPresent([String].self, "aliases") ?? []
        self.fingerprint = try c.decodeFlexIfPresent([UInt64].self, "fingerprint") ?? []
        self.mtimeMs = try c.decodeFlexIfPresent(Int64.self, "mtimeMs", "mtime_ms") ?? 0
    }
}

public struct ProjectSubpage: Codable, Equatable, Identifiable, Sendable {
    public var id: String { relPath }
    public var name: String
    public var title: String
    public var relPath: String
    public var path: String
    public var mtimeMs: Int64
    public var bytes: UInt64

    public init(
        name: String,
        title: String,
        relPath: String,
        path: String = "",
        mtimeMs: Int64 = 0,
        bytes: UInt64 = 0
    ) {
        self.name = name
        self.title = title
        self.relPath = relPath
        self.path = path
        self.mtimeMs = mtimeMs
        self.bytes = bytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.name = try c.decodeFlex(String.self, "name")
        self.title = try c.decodeFlexIfPresent(String.self, "title") ?? self.name
        self.relPath = try c.decodeFlexIfPresent(String.self, "relPath", "rel_path") ?? self.name
        self.path = try c.decodeFlexIfPresent(String.self, "path") ?? ""
        self.mtimeMs = try c.decodeFlexIfPresent(Int64.self, "mtimeMs", "mtime_ms") ?? 0
        self.bytes = try c.decodeFlexIfPresent(UInt64.self, "bytes") ?? 0
    }
}

public struct AgentProjectConfig: Codable, Equatable, Sendable {
    public var schemaVersion: UInt32
    public var preferredCli: String?
    public var routingTags: [String]
    public var workflowInstructions: String
    public var defaultCwd: String?
    public var memoryMaxChars: Int?

    public init(
        schemaVersion: UInt32 = 1,
        preferredCli: String? = nil,
        routingTags: [String] = [],
        workflowInstructions: String = "",
        defaultCwd: String? = nil,
        memoryMaxChars: Int? = nil
    ) {
        self.schemaVersion = schemaVersion
        self.preferredCli = preferredCli
        self.routingTags = routingTags
        self.workflowInstructions = workflowInstructions
        self.defaultCwd = defaultCwd
        self.memoryMaxChars = memoryMaxChars
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.schemaVersion = try c.decodeFlexIfPresent(UInt32.self, "schemaVersion", "schema_version") ?? 1
        self.preferredCli = try c.decodeFlexIfPresent(String.self, "preferredCli", "preferred_cli")
        self.routingTags = try c.decodeFlexIfPresent([String].self, "routingTags", "routing_tags") ?? []
        self.workflowInstructions = try c.decodeFlexIfPresent(String.self, "workflowInstructions", "workflow_instructions") ?? ""
        self.defaultCwd = try c.decodeFlexIfPresent(String.self, "defaultCwd", "default_cwd")
        self.memoryMaxChars = try c.decodeFlexIfPresent(Int.self, "memoryMaxChars", "memory_max_chars")
    }
}

public struct ViewerProjectSummary: Codable, Equatable, Identifiable, Sendable {
    public var id: String { summary.slug }
    public var summary: ProjectSummary
    public var threadCount: Int
    public var activeCodingCount: Int

    public init(summary: ProjectSummary, threadCount: Int = 0, activeCodingCount: Int = 0) {
        self.summary = summary
        self.threadCount = threadCount
        self.activeCodingCount = activeCodingCount
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.summary = try c.decodeFlex(ProjectSummary.self, "summary")
        self.threadCount = try c.decodeFlexIfPresent(Int.self, "threadCount", "thread_count") ?? 0
        self.activeCodingCount = try c.decodeFlexIfPresent(Int.self, "activeCodingCount", "active_coding_count") ?? 0
    }
}

public struct ViewerProjectDetail: Codable, Equatable, Identifiable, Sendable {
    public var id: String { summary.slug }
    public var summary: ProjectSummary
    public var hubHtml: String
    public var subpages: [ProjectSubpage]
    public var agent: AgentProjectConfig
    public var memory: MemorySnapshot
    public var docs: [String]
    public var threads: [HistoryEntry]
    public var codingSessions: [CodingSessionItem]

    public init(
        summary: ProjectSummary,
        hubHtml: String = "",
        subpages: [ProjectSubpage] = [],
        agent: AgentProjectConfig = AgentProjectConfig(),
        memory: MemorySnapshot = MemorySnapshot(),
        docs: [String] = [],
        threads: [HistoryEntry] = [],
        codingSessions: [CodingSessionItem] = []
    ) {
        self.summary = summary
        self.hubHtml = hubHtml
        self.subpages = subpages
        self.agent = agent
        self.memory = memory
        self.docs = docs
        self.threads = threads
        self.codingSessions = codingSessions
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.summary = try c.decodeFlex(ProjectSummary.self, "summary")
        self.hubHtml = try c.decodeFlexIfPresent(String.self, "hubHtml", "hub_html") ?? ""
        self.subpages = try c.decodeFlexIfPresent([ProjectSubpage].self, "subpages") ?? []
        self.agent = try c.decodeFlexIfPresent(AgentProjectConfig.self, "agent") ?? AgentProjectConfig()
        self.memory = try c.decodeFlexIfPresent(MemorySnapshot.self, "memory") ?? MemorySnapshot()
        self.docs = try c.decodeFlexIfPresent([String].self, "docs") ?? []
        self.threads = try c.decodeFlexIfPresent([HistoryEntry].self, "threads") ?? []
        self.codingSessions = try c.decodeFlexIfPresent([CodingSessionItem].self, "codingSessions", "coding_sessions") ?? []
    }
}

public struct ProjectPagePreview: Codable, Equatable, Sendable {
    public var title: String
    public var relPath: String
    public var html: String

    public init(title: String, relPath: String, html: String) {
        self.title = title
        self.relPath = relPath
        self.html = html
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.title = try c.decodeFlexIfPresent(String.self, "title") ?? ""
        self.relPath = try c.decodeFlexIfPresent(String.self, "relPath", "rel_path") ?? ""
        self.html = try c.decodeFlexIfPresent(String.self, "html") ?? ""
    }
}

// MARK: - Schedules

public struct ViewerScheduleSummary: Codable, Equatable, Identifiable, Sendable {
    public var id: UInt64
    public var name: String
    public var title: String
    public var enabled: Bool
    public var managed: Bool
    public var running: Bool
    public var status: String
    public var mode: String
    public var scheduleSpec: String
    public var humanSchedule: String
    public var profile: String
    public var runCount: UInt64
    public var consecutiveFailures: UInt64
    public var nextRunLocal: String?
    public var lastRunLocal: String?
    public var lastStatus: String?
    public var lastError: String?
    public var latestTurnId: UInt64?

    public init(
        id: UInt64,
        name: String,
        title: String,
        enabled: Bool = true,
        managed: Bool = false,
        running: Bool = false,
        status: String = "idle",
        mode: String = "agent",
        scheduleSpec: String = "",
        humanSchedule: String = "",
        profile: String = "",
        runCount: UInt64 = 0,
        consecutiveFailures: UInt64 = 0,
        nextRunLocal: String? = nil,
        lastRunLocal: String? = nil,
        lastStatus: String? = nil,
        lastError: String? = nil,
        latestTurnId: UInt64? = nil
    ) {
        self.id = id
        self.name = name
        self.title = title
        self.enabled = enabled
        self.managed = managed
        self.running = running
        self.status = status
        self.mode = mode
        self.scheduleSpec = scheduleSpec
        self.humanSchedule = humanSchedule
        self.profile = profile
        self.runCount = runCount
        self.consecutiveFailures = consecutiveFailures
        self.nextRunLocal = nextRunLocal
        self.lastRunLocal = lastRunLocal
        self.lastStatus = lastStatus
        self.lastError = lastError
        self.latestTurnId = latestTurnId
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.id = try c.decodeFlex(UInt64.self, "id")
        self.name = try c.decodeFlex(String.self, "name")
        self.title = try c.decodeFlexIfPresent(String.self, "title") ?? self.name
        self.enabled = try c.decodeFlexIfPresent(Bool.self, "enabled") ?? true
        self.managed = try c.decodeFlexIfPresent(Bool.self, "managed") ?? false
        self.running = try c.decodeFlexIfPresent(Bool.self, "running") ?? false
        self.status = try c.decodeFlexIfPresent(String.self, "status") ?? "idle"
        self.mode = try c.decodeFlexIfPresent(String.self, "mode") ?? "agent"
        self.scheduleSpec = try c.decodeFlexIfPresent(String.self, "scheduleSpec", "schedule_spec") ?? ""
        self.humanSchedule = try c.decodeFlexIfPresent(String.self, "humanSchedule", "human_schedule") ?? ""
        self.profile = try c.decodeFlexIfPresent(String.self, "profile") ?? ""
        self.runCount = try c.decodeFlexIfPresent(UInt64.self, "runCount", "run_count") ?? 0
        self.consecutiveFailures = try c.decodeFlexIfPresent(UInt64.self, "consecutiveFailures", "consecutive_failures") ?? 0
        self.nextRunLocal = try c.decodeFlexIfPresent(String.self, "nextRunLocal", "next_run_local")
        self.lastRunLocal = try c.decodeFlexIfPresent(String.self, "lastRunLocal", "last_run_local")
        self.lastStatus = try c.decodeFlexIfPresent(String.self, "lastStatus", "last_status")
        self.lastError = try c.decodeFlexIfPresent(String.self, "lastError", "last_error")
        self.latestTurnId = try c.decodeFlexIfPresent(UInt64.self, "latestTurnId", "latest_turn_id")
    }
}

public struct ViewerScheduleRun: Codable, Equatable, Identifiable, Sendable {
    public var id: UInt64 { turnId }
    public var turnId: UInt64
    public var status: String
    public var createdAt: String
    public var durationMs: UInt64?
    public var headline: String
    public var suppressedToken: String?
    public var failReason: String?
    public var errorMessage: String?
    public var widgetCount: Int

    public init(
        turnId: UInt64,
        status: String = "completed",
        createdAt: String = "",
        durationMs: UInt64? = nil,
        headline: String = "",
        suppressedToken: String? = nil,
        failReason: String? = nil,
        errorMessage: String? = nil,
        widgetCount: Int = 0
    ) {
        self.turnId = turnId
        self.status = status
        self.createdAt = createdAt
        self.durationMs = durationMs
        self.headline = headline
        self.suppressedToken = suppressedToken
        self.failReason = failReason
        self.errorMessage = errorMessage
        self.widgetCount = widgetCount
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.turnId = try c.decodeFlex(UInt64.self, "turnId", "turn_id")
        self.status = try c.decodeFlexIfPresent(String.self, "status") ?? "completed"
        self.createdAt = try c.decodeFlexIfPresent(String.self, "createdAt", "created_at") ?? ""
        self.durationMs = try c.decodeFlexIfPresent(UInt64.self, "durationMs", "duration_ms")
        self.headline = try c.decodeFlexIfPresent(String.self, "headline") ?? ""
        self.suppressedToken = try c.decodeFlexIfPresent(String.self, "suppressedToken", "suppressed_token")
        self.failReason = try c.decodeFlexIfPresent(String.self, "failReason", "fail_reason")
        self.errorMessage = try c.decodeFlexIfPresent(String.self, "errorMessage", "error_message")
        self.widgetCount = try c.decodeFlexIfPresent(Int.self, "widgetCount", "widget_count") ?? 0
    }
}

public struct ViewerScheduleDetail: Codable, Equatable, Identifiable, Sendable {
    public var id: UInt64 { summary.id }
    public var summary: ViewerScheduleSummary
    public var prompt: String
    public var script: String
    public var noAgent: Bool
    public var suppressToken: String?
    public var failureDeliver: String
    public var maxRuns: UInt64?
    public var expiresAtLocal: String?
    public var recentRuns: [ViewerScheduleRun]
    public var latestTurn: ViewerTurn?

    public init(
        summary: ViewerScheduleSummary,
        prompt: String = "",
        script: String = "",
        noAgent: Bool = false,
        suppressToken: String? = nil,
        failureDeliver: String = "notify",
        maxRuns: UInt64? = nil,
        expiresAtLocal: String? = nil,
        recentRuns: [ViewerScheduleRun] = [],
        latestTurn: ViewerTurn? = nil
    ) {
        self.summary = summary
        self.prompt = prompt
        self.script = script
        self.noAgent = noAgent
        self.suppressToken = suppressToken
        self.failureDeliver = failureDeliver
        self.maxRuns = maxRuns
        self.expiresAtLocal = expiresAtLocal
        self.recentRuns = recentRuns
        self.latestTurn = latestTurn
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.summary = try c.decodeFlex(ViewerScheduleSummary.self, "summary")
        self.prompt = try c.decodeFlexIfPresent(String.self, "prompt") ?? ""
        self.script = try c.decodeFlexIfPresent(String.self, "script") ?? ""
        self.noAgent = try c.decodeFlexIfPresent(Bool.self, "noAgent", "no_agent") ?? false
        self.suppressToken = try c.decodeFlexIfPresent(String.self, "suppressToken", "suppress_token")
        self.failureDeliver = try c.decodeFlexIfPresent(String.self, "failureDeliver", "failure_deliver") ?? "notify"
        self.maxRuns = try c.decodeFlexIfPresent(UInt64.self, "maxRuns", "max_runs")
        self.expiresAtLocal = try c.decodeFlexIfPresent(String.self, "expiresAtLocal", "expires_at_local")
        self.recentRuns = try c.decodeFlexIfPresent([ViewerScheduleRun].self, "recentRuns", "recent_runs") ?? []
        self.latestTurn = try c.decodeFlexIfPresent(ViewerTurn.self, "latestTurn", "latest_turn")
    }
}

// MARK: - Coding Sessions, Resume State, Boot, Status & Bridge Helpers

public struct CodingSessionItem: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var cli: String
    public var convId: String?
    public var projectSlug: String?
    public var cwd: String
    public var title: String
    public var model: String
    public var owner: String
    public var status: String
    public var tmuxPane: String?
    public var tmuxWindow: String?
    public var handbackRequested: Bool
    public var createdAtMs: Int64
    public var updatedAtMs: Int64
    public var handedOffAtMs: Int64?
    public var lastSummary: String
    public var lastError: String?
    public var parentTurnId: UInt64?
    public var pendingQuestion: AnyCodable?
    public var lastOutputPath: String?
    public var targetHost: String
    public var sandboxId: String?

    public init(
        id: String,
        cli: String,
        convId: String? = nil,
        projectSlug: String? = nil,
        cwd: String = "",
        title: String = "",
        model: String = "",
        owner: String = "agent",
        status: String = "idle",
        tmuxPane: String? = nil,
        tmuxWindow: String? = nil,
        handbackRequested: Bool = false,
        createdAtMs: Int64 = 0,
        updatedAtMs: Int64 = 0,
        handedOffAtMs: Int64? = nil,
        lastSummary: String = "",
        lastError: String? = nil,
        parentTurnId: UInt64? = nil,
        pendingQuestion: AnyCodable? = nil,
        lastOutputPath: String? = nil,
        targetHost: String = "local",
        sandboxId: String? = nil
    ) {
        self.id = id
        self.cli = cli
        self.convId = convId
        self.projectSlug = projectSlug
        self.cwd = cwd
        self.title = title
        self.model = model
        self.owner = owner
        self.status = status
        self.tmuxPane = tmuxPane
        self.tmuxWindow = tmuxWindow
        self.handbackRequested = handbackRequested
        self.createdAtMs = createdAtMs
        self.updatedAtMs = updatedAtMs
        self.handedOffAtMs = handedOffAtMs
        self.lastSummary = lastSummary
        self.lastError = lastError
        self.parentTurnId = parentTurnId
        self.pendingQuestion = pendingQuestion
        self.lastOutputPath = lastOutputPath
        self.targetHost = targetHost
        self.sandboxId = sandboxId
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.id = try c.decodeFlex(String.self, "id")
        self.cli = try c.decodeFlexIfPresent(String.self, "cli") ?? ""
        self.convId = try c.decodeFlexIfPresent(String.self, "convId", "conv_id")
        self.projectSlug = try c.decodeFlexIfPresent(String.self, "projectSlug", "project_slug")
        self.cwd = try c.decodeFlexIfPresent(String.self, "cwd") ?? ""
        self.title = try c.decodeFlexIfPresent(String.self, "title") ?? ""
        self.model = try c.decodeFlexIfPresent(String.self, "model") ?? ""
        self.owner = try c.decodeFlexIfPresent(String.self, "owner") ?? "agent"
        self.status = try c.decodeFlexIfPresent(String.self, "status") ?? "idle"
        self.tmuxPane = try c.decodeFlexIfPresent(String.self, "tmuxPane", "tmux_pane")
        self.tmuxWindow = try c.decodeFlexIfPresent(String.self, "tmuxWindow", "tmux_window")
        self.handbackRequested = try c.decodeFlexIfPresent(Bool.self, "handbackRequested", "handback_requested") ?? false
        self.createdAtMs = try c.decodeFlexIfPresent(Int64.self, "createdAtMs", "created_at_ms") ?? 0
        self.updatedAtMs = try c.decodeFlexIfPresent(Int64.self, "updatedAtMs", "updated_at_ms") ?? 0
        self.handedOffAtMs = try c.decodeFlexIfPresent(Int64.self, "handedOffAtMs", "handed_off_at_ms")
        self.lastSummary = try c.decodeFlexIfPresent(String.self, "lastSummary", "last_summary") ?? ""
        self.lastError = try c.decodeFlexIfPresent(String.self, "lastError", "last_error")
        self.parentTurnId = try c.decodeFlexIfPresent(UInt64.self, "parentTurnId", "parent_turn_id")
        self.pendingQuestion = try c.decodeFlexIfPresent(AnyCodable.self, "pendingQuestion", "pending_question")
        self.lastOutputPath = try c.decodeFlexIfPresent(String.self, "lastOutputPath", "last_output_path")
        self.targetHost = try c.decodeFlexIfPresent(String.self, "targetHost", "target_host") ?? "local"
        self.sandboxId = try c.decodeFlexIfPresent(String.self, "sandboxId", "sandbox_id")
    }
}

public struct ViewerResumeState: Codable, Equatable, Sendable {
    public var viewMode: String
    public var turnId: UInt64?
    public var file: String?
    public var scheduleTarget: String?
    public var projectSlug: String?
    public var scrollY: Double

    public init(
        viewMode: String = "thread",
        turnId: UInt64? = nil,
        file: String? = nil,
        scheduleTarget: String? = nil,
        projectSlug: String? = nil,
        scrollY: Double = 0
    ) {
        self.viewMode = viewMode
        self.turnId = turnId
        self.file = file
        self.scheduleTarget = scheduleTarget
        self.projectSlug = projectSlug
        self.scrollY = scrollY
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.viewMode = try c.decodeFlexIfPresent(String.self, "viewMode", "view_mode") ?? "thread"
        self.turnId = try c.decodeFlexIfPresent(UInt64.self, "turnId", "turn_id")
        self.file = try c.decodeFlexIfPresent(String.self, "file")
        self.scheduleTarget = try c.decodeFlexIfPresent(String.self, "scheduleTarget", "schedule_target")
        self.projectSlug = try c.decodeFlexIfPresent(String.self, "projectSlug", "project_slug")
        self.scrollY = try c.decodeFlexIfPresent(Double.self, "scrollY", "scroll_y") ?? 0
    }
}

public struct WallpaperPalette: Codable, Equatable, Sendable {
    public var primaryHex: String
    public var secondaryHex: String
    public var primaryRgb: String
    public var secondaryRgb: String
    public var onPrimaryHex: String

    public init(
        primaryHex: String,
        secondaryHex: String,
        primaryRgb: String,
        secondaryRgb: String,
        onPrimaryHex: String
    ) {
        self.primaryHex = primaryHex
        self.secondaryHex = secondaryHex
        self.primaryRgb = primaryRgb
        self.secondaryRgb = secondaryRgb
        self.onPrimaryHex = onPrimaryHex
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.primaryHex = try c.decodeFlex(String.self, "primaryHex", "primary_hex")
        self.secondaryHex = try c.decodeFlex(String.self, "secondaryHex", "secondary_hex")
        self.primaryRgb = try c.decodeFlex(String.self, "primaryRgb", "primary_rgb")
        self.secondaryRgb = try c.decodeFlex(String.self, "secondaryRgb", "secondary_rgb")
        // `~/.theme/palette.json` names only the two colors, so the text color is worked out here.
        self.onPrimaryHex = try c.decodeFlexIfPresent(String.self, "onPrimaryHex", "on_primary_hex")
            ?? Self.onPrimaryHex(forRgb: primaryRgb)
    }

    /// The Flexoki ink or paper that reads better on `rgb` ("104, 38, 5"), chosen as `palette.rs` does.
    public static func onPrimaryHex(forRgb rgb: String) -> String {
        guard let (r, g, b) = parseRgbTriplet(rgb) else { return "#FFFCF0" }
        return relativeLuminance(r: r, g: g, b: b) > 0.179 ? "#100F0F" : "#FFFCF0"
    }

    public static func parseRgbTriplet(_ raw: String) -> (UInt8, UInt8, UInt8)? {
        let parts = raw.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        guard parts.count == 3,
              let r = UInt8(parts[0]),
              let g = UInt8(parts[1]),
              let b = UInt8(parts[2])
        else {
            return nil
        }
        return (r, g, b)
    }

    private static func srgbChannelLinear(_ c: UInt8) -> Double {
        let v = Double(c) / 255.0
        if v <= 0.04045 {
            return v / 12.92
        }
        return pow((v + 0.055) / 1.055, 2.4)
    }

    private static func relativeLuminance(r: UInt8, g: UInt8, b: UInt8) -> Double {
        0.2126 * srgbChannelLinear(r)
            + 0.7152 * srgbChannelLinear(g)
            + 0.0722 * srgbChannelLinear(b)
    }
}

public struct BootPayload: Codable, Equatable, Sendable {
    public var availableProfiles: [String]
    public var profileThinkingLabels: [String: String]
    public var defaultProfile: String?
    public var vaultConfigured: Bool
    public var skillsDirConfigured: Bool
    public var stateDirConfigured: Bool
    public var remarkableAvailable: Bool
    public var remarkableDir: String
    public var todayJournalPath: String
    public var activatedDayPlanDates: [String]
    public var assetsDir: String?
    public var startBridgeJs: String?
    public var palette: WallpaperPalette?
    public var systemDark: Bool?
    public var dropCap: Bool
    public var resumeState: ViewerResumeState?
    public var initialView: String?
    public var thread: ViewerThread?
    public var history: ViewerHistoryFeed?
    public var projects: [ViewerProjectSummary]
    public var projectDetail: ViewerProjectDetail?
    public var schedules: [ViewerScheduleSummary]
    public var scheduleDetail: ViewerScheduleDetail?
    public var memory: MemorySnapshot?
    public var vaultDir: String?
    public var stateDir: String?
    public var remoteMode: Bool

    public init(
        availableProfiles: [String] = ["fast", "deep"],
        profileThinkingLabels: [String: String] = SharedCopy.fallback.defaultThinkingLabels,
        defaultProfile: String? = nil,
        vaultConfigured: Bool = false,
        skillsDirConfigured: Bool = false,
        stateDirConfigured: Bool = false,
        remarkableAvailable: Bool = false,
        remarkableDir: String = "/Reading/Morning Brief",
        todayJournalPath: String = "",
        activatedDayPlanDates: [String] = [],
        assetsDir: String? = nil,
        startBridgeJs: String? = nil,
        palette: WallpaperPalette? = nil,
        systemDark: Bool? = nil,
        dropCap: Bool = false,
        resumeState: ViewerResumeState? = nil,
        initialView: String? = nil,
        thread: ViewerThread? = nil,
        history: ViewerHistoryFeed? = nil,
        projects: [ViewerProjectSummary] = [],
        projectDetail: ViewerProjectDetail? = nil,
        schedules: [ViewerScheduleSummary] = [],
        scheduleDetail: ViewerScheduleDetail? = nil,
        memory: MemorySnapshot? = nil,
        vaultDir: String? = nil,
        stateDir: String? = nil,
        remoteMode: Bool = false
    ) {
        self.availableProfiles = availableProfiles
        self.profileThinkingLabels = profileThinkingLabels
        self.defaultProfile = defaultProfile
        self.vaultConfigured = vaultConfigured
        self.skillsDirConfigured = skillsDirConfigured
        self.stateDirConfigured = stateDirConfigured
        self.remarkableAvailable = remarkableAvailable
        self.remarkableDir = remarkableDir
        self.todayJournalPath = todayJournalPath
        self.activatedDayPlanDates = activatedDayPlanDates
        self.assetsDir = assetsDir
        self.startBridgeJs = startBridgeJs
        self.palette = palette
        self.systemDark = systemDark
        self.dropCap = dropCap
        self.resumeState = resumeState
        self.initialView = initialView
        self.thread = thread
        self.history = history
        self.projects = projects
        self.projectDetail = projectDetail
        self.schedules = schedules
        self.scheduleDetail = scheduleDetail
        self.memory = memory
        self.vaultDir = vaultDir
        self.stateDir = stateDir
        self.remoteMode = remoteMode
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.availableProfiles = try c.decodeFlexIfPresent([String].self, "availableProfiles", "available_profiles") ?? ["fast", "deep"]
        self.profileThinkingLabels = try c.decodeFlexIfPresent([String: String].self, "profileThinkingLabels", "profile_thinking_labels") ?? [:]
        self.defaultProfile = try c.decodeFlexIfPresent(String.self, "defaultProfile", "default_profile")
        self.vaultConfigured = try c.decodeFlexIfPresent(Bool.self, "vaultConfigured", "vault_configured") ?? false
        self.skillsDirConfigured = try c.decodeFlexIfPresent(Bool.self, "skillsDirConfigured", "skills_dir_configured") ?? false
        self.stateDirConfigured = try c.decodeFlexIfPresent(Bool.self, "stateDirConfigured", "state_dir_configured") ?? false
        self.remarkableAvailable = try c.decodeFlexIfPresent(Bool.self, "remarkableAvailable", "remarkable_available") ?? false
        self.remarkableDir = try c.decodeFlexIfPresent(String.self, "remarkableDir", "remarkable_dir") ?? "/Reading/Morning Brief"
        self.todayJournalPath = try c.decodeFlexIfPresent(String.self, "todayJournalPath", "today_journal_path") ?? ""
        self.activatedDayPlanDates = try c.decodeFlexIfPresent([String].self, "activatedDayPlanDates", "activated_day_plan_dates") ?? []
        self.assetsDir = try c.decodeFlexIfPresent(String.self, "assetsDir", "assets_dir")
        self.startBridgeJs = try c.decodeFlexIfPresent(String.self, "startBridgeJs", "start_bridge_js")
        self.palette = try c.decodeFlexIfPresent(WallpaperPalette.self, "palette")
        self.systemDark = try c.decodeFlexIfPresent(Bool.self, "systemDark", "system_dark")
        self.dropCap = try c.decodeFlexIfPresent(Bool.self, "dropCap", "drop_cap") ?? false
        self.resumeState = try c.decodeFlexIfPresent(ViewerResumeState.self, "resumeState", "resume_state")
        self.initialView = try c.decodeFlexIfPresent(String.self, "initialView", "initial_view")
        self.thread = try c.decodeFlexIfPresent(ViewerThread.self, "thread")
        self.history = try c.decodeFlexIfPresent(ViewerHistoryFeed.self, "history")
        self.projects = try c.decodeFlexIfPresent([ViewerProjectSummary].self, "projects") ?? []
        self.projectDetail = try c.decodeFlexIfPresent(ViewerProjectDetail.self, "projectDetail", "project_detail")
        self.schedules = try c.decodeFlexIfPresent([ViewerScheduleSummary].self, "schedules") ?? []
        self.scheduleDetail = try c.decodeFlexIfPresent(ViewerScheduleDetail.self, "scheduleDetail", "schedule_detail")
        self.memory = try c.decodeFlexIfPresent(MemorySnapshot.self, "memory")
        self.vaultDir = try c.decodeFlexIfPresent(String.self, "vaultDir", "vault_dir")
        self.stateDir = try c.decodeFlexIfPresent(String.self, "stateDir", "state_dir")
        self.remoteMode = try c.decodeFlexIfPresent(Bool.self, "remoteMode", "remote_mode") ?? false
    }
}

public struct BridgeStatus: Codable, Equatable, Sendable {
    public var daemonConnected: Bool
    public var remoteMode: Bool
    public var activeThreads: [ViewerActiveThread]
    public var queuedThreads: Int
    public var runningScheduleIds: [UInt64]
    public var codingSessionsCount: Int
    public var pendingQuestionsCount: Int
    public var speaking: Bool
    public var speakingTurnId: UInt64?
    public var handled: UInt64
    public var mcpOauthWarnings: [String]
    public var summaryText: String?

    public init(
        daemonConnected: Bool = false,
        remoteMode: Bool = false,
        activeThreads: [ViewerActiveThread] = [],
        queuedThreads: Int = 0,
        runningScheduleIds: [UInt64] = [],
        codingSessionsCount: Int = 0,
        pendingQuestionsCount: Int = 0,
        speaking: Bool = false,
        speakingTurnId: UInt64? = nil,
        handled: UInt64 = 0,
        mcpOauthWarnings: [String] = [],
        summaryText: String? = nil
    ) {
        self.daemonConnected = daemonConnected
        self.remoteMode = remoteMode
        self.activeThreads = activeThreads
        self.queuedThreads = queuedThreads
        self.runningScheduleIds = runningScheduleIds
        self.codingSessionsCount = codingSessionsCount
        self.pendingQuestionsCount = pendingQuestionsCount
        self.speaking = speaking
        self.speakingTurnId = speakingTurnId
        self.handled = handled
        self.mcpOauthWarnings = mcpOauthWarnings
        self.summaryText = summaryText
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.daemonConnected = try c.decodeFlexIfPresent(Bool.self, "daemonConnected", "daemon_connected", "connected", "running", "ok") ?? true
        self.remoteMode = try c.decodeFlexIfPresent(Bool.self, "remoteMode", "remote_mode") ?? false
        let threads = try c.decodeFlexIfPresent([ViewerActiveThread].self, "activeThreads", "active_threads") ?? []
        self.activeThreads = threads
        self.queuedThreads = try c.decodeFlexIfPresent(Int.self, "queuedThreads", "queued_threads") ?? 0
        self.runningScheduleIds = try c.decodeFlexIfPresent([UInt64].self, "runningScheduleIds", "running_schedule_ids", "runningSchedules", "running_schedules") ?? []
        self.codingSessionsCount = try c.decodeFlexIfPresent(Int.self, "codingSessionsCount", "coding_sessions_count") ?? 0
        let derivedPending = threads.filter { $0.status == "needs_attention" || $0.pendingQuestion != nil }.count
        self.pendingQuestionsCount = try c.decodeFlexIfPresent(Int.self, "pendingQuestionsCount", "pending_questions_count", "needsAttentionCount", "needs_attention_count") ?? derivedPending
        self.speaking = try c.decodeFlexIfPresent(Bool.self, "speaking") ?? false
        self.speakingTurnId = try c.decodeFlexIfPresent(UInt64.self, "speakingTurnId", "speaking_turn_id")
        self.handled = try c.decodeFlexIfPresent(UInt64.self, "handled") ?? 0
        self.mcpOauthWarnings = try c.decodeFlexIfPresent([String].self, "mcpOauthWarnings", "mcp_oauth_warnings") ?? []
        self.summaryText = try c.decodeFlexIfPresent(String.self, "summaryText", "summary_text", "summary")
    }
}

public struct SnippetConfirmInfo: Codable, Equatable, Sendable {
    public var needsConfirm: Bool
    public var denied: Bool
    public var heading: String
    public var lang: String
    public var code: String
    public var preview: String
    public var codeIndex: Int?
    public var turnId: UInt64?
    public var blockId: String?
    public var deniedReason: String?

    public init(
        needsConfirm: Bool = true,
        denied: Bool = false,
        heading: String = "Run code snippet?",
        lang: String,
        code: String,
        preview: String,
        codeIndex: Int? = nil,
        turnId: UInt64? = nil,
        blockId: String? = nil,
        deniedReason: String? = nil
    ) {
        self.needsConfirm = needsConfirm
        self.denied = denied
        self.heading = heading
        self.lang = lang
        self.code = code
        self.preview = preview
        self.codeIndex = codeIndex
        self.turnId = turnId
        self.blockId = blockId
        self.deniedReason = deniedReason
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.needsConfirm = try c.decodeFlexIfPresent(Bool.self, "needsConfirm", "needs_confirm", "needsConfirmation", "needs_confirmation") ?? false
        self.denied = try c.decodeFlexIfPresent(Bool.self, "denied") ?? false
        self.heading = try c.decodeFlexIfPresent(String.self, "heading") ?? "Run code snippet?"
        self.lang = try c.decodeFlexIfPresent(String.self, "lang") ?? "sh"
        self.code = try c.decodeFlexIfPresent(String.self, "code") ?? ""
        self.preview = try c.decodeFlexIfPresent(String.self, "preview", "confirmPreview", "confirm_preview") ?? self.code
        self.codeIndex = try c.decodeFlexIfPresent(Int.self, "codeIndex", "code_index")
        self.turnId = try c.decodeFlexIfPresent(UInt64.self, "turnId", "turn_id")
        self.blockId = try c.decodeFlexIfPresent(String.self, "blockId", "block_id")
        self.deniedReason = try c.decodeFlexIfPresent(String.self, "denyReason", "deny_reason", "deniedReason", "denied_reason")
    }
}

public struct ExportResult: Codable, Equatable, Sendable {
    public var ok: Bool
    public var path: String?
    public var format: String?
    public var bytes: Int?
    public var message: String?

    public init(ok: Bool = true, path: String? = nil, format: String? = nil, bytes: Int? = nil, message: String? = nil) {
        self.ok = ok
        self.path = path
        self.format = format
        self.bytes = bytes
        self.message = message
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.ok = try c.decodeFlexIfPresent(Bool.self, "ok") ?? true
        self.path = try c.decodeFlexIfPresent(String.self, "path")
        self.format = try c.decodeFlexIfPresent(String.self, "format")
        self.bytes = try c.decodeFlexIfPresent(Int.self, "bytes")
        self.message = try c.decodeFlexIfPresent(String.self, "message")
    }
}

public struct LocalImageResult: Codable, Equatable, Sendable {
    public var path: String?
    public var mime: String
    public var dataBase64: String?
    public var bytes: Int?

    public init(path: String? = nil, mime: String, dataBase64: String? = nil, bytes: Int? = nil) {
        self.path = path
        self.mime = mime
        self.dataBase64 = dataBase64
        self.bytes = bytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.path = try c.decodeFlexIfPresent(String.self, "path")
        self.mime = try c.decodeFlex(String.self, "mime", "mimeType", "mime_type")
        self.dataBase64 = try c.decodeFlexIfPresent(String.self, "dataBase64", "data_base64", "base64")
        self.bytes = try c.decodeFlexIfPresent(Int.self, "bytes")
    }
}

// MARK: - viewer-bridge NDJSON Framing

public struct BridgeRequestEnvelope: Codable, Equatable, Sendable {
    public let id: UInt64
    public let cmd: AnyCodable

    public init(id: UInt64, cmd: AnyCodable) {
        self.id = id
        self.cmd = cmd
    }

    public static func command(
        id: UInt64,
        type: String,
        fields: [String: AnyCodable] = [:]
    ) -> BridgeRequestEnvelope {
        var payload = fields
        payload["type"] = .string(type)
        return BridgeRequestEnvelope(id: id, cmd: .object(payload))
    }
}

public struct BridgeReply: Codable, Equatable, Sendable {
    public let id: UInt64
    public let ok: Bool
    public let data: AnyCodable?
    public let error: String?

    public init(id: UInt64, ok: Bool, data: AnyCodable? = nil, error: String? = nil) {
        self.id = id
        self.ok = ok
        self.data = data
        self.error = error
    }
}

public struct BridgeEvent: Codable, Equatable, Sendable {
    public let event: String
    public let streamId: String?
    public let data: AnyCodable?
    /// Which process of the bridge has said it. The number of a stream is only of that one. 0 is the app.
    public var bridge: UInt64 = 0

    public init(event: String, streamId: String? = nil, data: AnyCodable? = nil) {
        self.event = event
        self.streamId = streamId
        self.data = data
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        self.event = try c.decodeFlex(String.self, "event")
        if let strId = (try? c.decodeFlexIfPresent(String.self, "stream_id", "streamId")) {
            self.streamId = strId
        } else if let numId = try c.decodeFlexIfPresent(UInt64.self, "stream_id", "streamId") {
            self.streamId = String(numId)
        } else {
            self.streamId = nil
        }
        self.data = try c.decodeFlexIfPresent(AnyCodable.self, "data")
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: FlexKey.self)
        try c.encode(event, forKey: FlexKey("event"))
        try c.encodeIfPresent(streamId, forKey: FlexKey("stream_id"))
        try c.encodeIfPresent(data, forKey: FlexKey("data"))
    }
}

public enum BridgeIncomingLine: Decodable, Equatable, Sendable {
    case reply(BridgeReply)
    case event(BridgeEvent)

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: FlexKey.self)
        if c.contains(FlexKey("event")) {
            self = .event(try BridgeEvent(from: decoder))
        } else {
            self = .reply(try BridgeReply(from: decoder))
        }
    }
}
