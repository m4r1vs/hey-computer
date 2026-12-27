import Foundation
import ViewerShared
import XCTest

/// A hand-written run of events from `Fixtures/Conversation`, with what is shown at its end.
///
/// `events` are what `AppState.dispatchCanvasEvent` passes on, `type` included. `expect` is the
/// conversation in the words of `ConversationSequence.shown`. A sequence that `assets/canvas.js`
/// ends differently says so in `divergence`: what canvas.js shows, and why this is not copied.
/// A `note` is a remark for the reader.
///
/// An event has the number of its stream as `stream`, `null` for one of the app. Without it, it is of
/// the stream that began its turn (`StreamGuess`).
struct ConversationSequence {
    static let nowMs: Int64 = 1000

    let name: String
    let divergence: String?
    let events: [[String: AnyCodable]]
    let expect: AnyCodable

    static let directory = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()
        .appendingPathComponent("Fixtures/Conversation", isDirectory: true)

    static func all() throws -> [ConversationSequence] {
        try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "json" }
            .sorted { $0.lastPathComponent < $1.lastPathComponent }
            .map(load)
    }

    static func named(_ name: String) throws -> ConversationSequence {
        try load(directory.appendingPathComponent(name + ".json"))
    }

    private static func load(_ file: URL) throws -> ConversationSequence {
        let root = try JSONDecoder().decode(AnyCodable.self, from: Data(contentsOf: file))
        return ConversationSequence(
            name: file.deletingPathExtension().lastPathComponent,
            divergence: root["divergence"]?.stringValue,
            events: (root["events"]?.arrayValue ?? []).compactMap(\.objectValue),
            expect: root["expect"] ?? .null
        )
    }

    /// The state after all events, each of which has to be one that the reducer reads.
    func run(file: StaticString = #filePath, line: UInt = #line) -> ConversationState {
        var state = ConversationState()
        let reducer = ConversationReducer()
        var guess = StreamGuess()
        for payload in events {
            let type = payload["type"]?.stringValue ?? ""
            guard let event = ConversationEvent(type: type, payload: payload) else {
                XCTFail("\(name): cannot read the event \(type)", file: file, line: line)
                continue
            }
            reducer.reduce(&state, event, stream: guess.stream(of: event, given: payload["stream"]), nowMs: Self.nowMs)
        }
        return state
    }

    /// Which stream an event is of, where a test does not say it.
    struct StreamGuess {
        var ofTurn: [UInt64: UInt64] = [:]
        var last: UInt64?
        /// Not a number that an ask of a fixture has.
        var attached: UInt64 = 100

        mutating func stream(of event: ConversationEvent, given: AnyCodable? = nil) -> UInt64? {
            switch event {
            case .start(let start):
                guard let number = start.localId.flatMap({ $0.hasPrefix("stream-") ? UInt64($0.dropFirst(7)) : nil })
                else { return nil }
                last = number
                if let turnId = start.turnId, ofTurn[turnId] == nil { ofTurn[turnId] = number }
                return number
            case .snapshot(let snapshot):
                attached += 1
                last = given?.uint64Value ?? attached
                if let turnId = snapshot.turnId { ofTurn[turnId] = last }
                return last
            default:
                if let given { return given.uint64Value }
                switch event {
                case .attachEnded: return attached > 100 ? attached : 99
                case .failed(let localId?, _, _, _), .taken(let localId?, _, _):
                    return localId.hasPrefix("stream-") ? UInt64(localId.dropFirst(7)) : nil
                default: break
                }
                guard let turnId = Self.turnId(event) else { return last }
                // Of a turn that nothing here began.
                return ofTurn[turnId] ?? 98
            }
        }

        private static func turnId(_ event: ConversationEvent) -> UInt64? {
            switch event {
            case .progress(let id, _), .statusNote(let id, _), .question(let id, _, _), .questionCleared(let id, _, _),
                 .chunk(let id, _, _, _), .widgets(let id, _, _), .reset(let id), .failed(_, let id, _, _): id
            case .done(let done): done.turnId
            default: nil
            }
        }
    }

    /// Passes hand-made events on, each on the stream that began its turn.
    static func play(_ events: [ConversationEvent], from state: ConversationState = ConversationState(), nowMs: Int64 = nowMs) -> ConversationState {
        var state = state
        var guess = StreamGuess()
        for event in events {
            ConversationReducer().reduce(&state, event, stream: guess.stream(of: event), nowMs: nowMs)
        }
        return state
    }

    // MARK: - What is shown, in the words of the fixtures

    /// Leaves out what is empty, so that a fixture says only what matters.
    static func shown(_ state: ConversationState, copy: SharedCopy = .fallback) -> AnyCodable {
        var root: [String: AnyCodable] = [:]
        if let thread = state.thread {
            root["thread"] = record([
                ("id", .string(thread.id)),
                ("title", .string(thread.title)),
                ("badge", .string(thread.badge)),
                ("createdAt", .string(thread.createdAt)),
                ("projectSlug", text(thread.projectSlug)),
                ("activeConversationId", number(thread.activeConversationId)),
                ("dropCap", .bool(thread.dropCapHint)),
            ])
        }
        if let live = state.live, let index = state.items.firstIndex(where: { $0.key == live.key }),
           let turn = state.liveTurn?.turn
        {
            root["live"] = record([
                ("item", .int(Int64(index))),
                ("conversationId", number(live.conversation.id)),
                ("label", .string(live.label.text(copy: copy, profile: turn.profile.isEmpty ? turn.badge : turn.profile))),
            ], keeping: ["item"])
        }
        root["items"] = .array(state.items.map { item in
            switch item {
            case .turn(let shown):
                .object(["turn": turn(shown)])
            case .notice(let notice):
                .object(["notice": record([
                    ("cancelled", .bool(notice.cancelled)),
                    ("message", .string(notice.message)),
                ])])
            }
        })
        if let need = state.need {
            root["need"] = record([
                ("reason", .string("\(need.reason)")),
                ("attach", { if case .attach(let id, _) = need.action { number(id) } else { .null } }()),
                ("reload", { if case .reload(let id) = need.action { number(id) } else { .null } }()),
                ("tries", .int(Int64(need.tries))),
            ])
        }
        return .object(root)
    }

    private static func turn(_ shown: ConversationTurn) -> AnyCodable {
        let turn = shown.turn
        return record([
            ("id", .string(turn.id)),
            ("turnId", number(turn.turnId)),
            ("localId", text(shown.localId)),
            ("conversationId", number(turn.conversationId)),
            ("status", .string(turn.status)),
            ("origin", .string(turn.origin)),
            // The prompt as it is shown.
            ("prompt", .string(turn.hidePrompt ? "" : turn.prompt)),
            ("profile", .string(turn.profile)),
            ("badge", .string(turn.badge)),
            ("projectSlug", text(turn.projectSlug)),
            ("createdAt", .string(turn.createdAt)),
            ("markdown", .string(turn.markdown)),
            ("html", .string(turn.html)),
            ("wordCount", .int(Int64(turn.wordCount))),
            ("durationMs", number(turn.durationMs)),
            ("widgets", .array(turn.widgets.map { .string($0.id) })),
            ("steps", .array(turn.statusNotes.map { note in
                record([
                    ("kind", .string(note.kind)),
                    ("text", .string(note.text)),
                    ("answer", text(note.answer)),
                    ("atMs", .int(note.atMs)),
                ])
            })),
            ("question", turn.pendingQuestion.map { question in
                record([
                    ("question", .string(question.question)),
                    ("kind", .string(question.kind)),
                    ("options", .array(question.options.map(AnyCodable.string))),
                    ("askedAtMs", .int(question.askedAtMs)),
                ])
            } ?? .null),
            ("queued", .array(shown.queued.map { message in
                record([
                    ("from", .string(message.from)),
                    ("text", .string(message.text)),
                    ("atMs", .int(message.atMs)),
                ])
            })),
            ("error", text(turn.errorMessage)),
            ("denied", .array(turn.denied.map(AnyCodable.string))),
            ("morningBrief", .bool(turn.isMorningBrief)),
            ("dropCap", .bool(turn.dropCapHint)),
        ])
    }

    private static func record(_ pairs: [(String, AnyCodable)], keeping kept: Set<String> = []) -> AnyCodable {
        var out: [String: AnyCodable] = [:]
        for (key, value) in pairs where kept.contains(key) || !isEmpty(value) {
            out[key] = value
        }
        return .object(out)
    }

    private static func isEmpty(_ value: AnyCodable) -> Bool {
        switch value {
        case .null: true
        case .bool(let flag): !flag
        case .int(let number): number == 0
        case .uint(let number): number == 0
        case .string(let text): text.isEmpty
        case .array(let list): list.isEmpty
        case .double, .object: false
        }
    }

    private static func number(_ value: UInt64?) -> AnyCodable {
        value.map { .int(Int64($0)) } ?? .null
    }

    private static func text(_ value: String?) -> AnyCodable {
        value.map(AnyCodable.string) ?? .null
    }

    static func json(_ value: AnyCodable) -> String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        return (try? encoder.encode(value)).map { String(decoding: $0, as: UTF8.self) } ?? ""
    }
}
