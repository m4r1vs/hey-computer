import Foundation
import ViewerMarkdown
import ViewerShared

/// One piece of a conversation, from the top to the bottom. The scroller knows
/// nothing but these.
struct ConversationBlock: Equatable {
    struct ID: Hashable {
        /// `ConversationItem.key`.
        var item: Int
        var part: Part
    }

    enum Part: Hashable {
        case prompt, steps, question, banners, queue, footer, notice
        /// Above the first turn.
        case document
        /// By the id of the segment.
        case segment(String)

        /// For what is kept on disk.
        var name: String {
            if case .segment(let id) = self { "segment \(id)" } else { "\(self)" }
        }
    }

    enum Content: Equatable {
        case prompt(ViewerTurn)
        case steps([StatusNote], label: String?, isOpen: Bool)
        case markdown(MarkdownPart, PartState)
        case card(WidgetSpec, ConversationTurn)
        case question(PendingQuestion)
        case banners(ViewerTurn)
        /// `canNudge`: not while a question is open, which the daemon would take the message as an answer to.
        case queue([InboxMessage], canNudge: Bool)
        case footer(ViewerTurn, showsInfo: Bool)
        case notice(ConversationNotice)
        case document(ConversationDocument)
    }

    let id: ID
    var content: Content
    /// The room above.
    var gap: CGFloat
    /// Its answer is being written: it grows at its end, so its beginning is what
    /// has to stay in place.
    var isLive: Bool
    var turnId: UInt64? = nil

    /// What can be found in it.
    var text: String {
        switch content {
        case .prompt(let turn): turn.prompt
        case .steps(let notes, _, let isOpen): isOpen ? notes.map(\.text).joined(separator: "\n") : ""
        case .markdown(let part, _): part.text
        case .card(let widget, _): [widget.title, widget.view.map(Self.words) ?? ""].joined(separator: "\n")
        case .question(let question): question.question
        case .banners(let turn): turn.errorMessage ?? ""
        case .queue(let messages, _): messages.map(\.text).joined(separator: "\n")
        case .notice(let notice): notice.message
        case .document(let document): [document.title, document.path].joined(separator: "\n")
        case .footer: ""
        }
    }

    private static func words(in tree: AnyCodable) -> String {
        switch tree {
        case .string(let text): text
        case .array(let items): items.map(words).joined(separator: "\n")
        case .object(let fields):
            fields.filter { !["id", "type", "url", "image", "action", "icon", "group", "state"].contains($0.key) }.values
                .map(words).joined(separator: "\n")
        default: ""
        }
    }
}

/// What is shown, made from the state alone.
struct ConversationPage {
    static let gapInTurn: CGFloat = 14
    /// Between a card and the text above or below it.
    static let gapAroundCard: CGFloat = 42
    static let gapBetweenTurns: CGFloat = 44
    /// `ConversationBlock.ID.item` of what stands above the first turn.
    static let head = -1

    var state = ConversationState()
    var blocks: [ConversationBlock] = []
    /// A message is on its way, or its answer.
    var isAnswering = false

    /// What the reader did, by the key of the turn.
    struct Reader: Equatable {
        var parts: [Int: PartState] = [:]
        /// Whose steps are not as they are by themselves.
        var steps: [Int: Bool] = [:]
        var showsInfo = false
        /// Whether morning briefs have a drop cap by themselves: until the reader switches them off.
        var keepsDropCaps = true
        /// Whether a line says what a turn does. The floating prompt has its wave for that.
        var showsWork = true
    }

    /// The parts of an answer count through all of it, which takes a look at all of
    /// its HTML. So they are kept until the answer changes.
    @MainActor
    final class PartCache {
        struct Answer {
            fileprivate var source: Source
            var segments: [AnswerSegment]
            var parts: [String: MarkdownPart]
        }

        fileprivate enum Source: Equatable {
            case segments([AnswerSegment])
            /// A document.
            case html(String, cards: [String])
        }

        private var answers: [Int: Answer] = [:]

        func answer(of turn: ConversationTurn) -> Answer {
            let source = turn.segments.map(Source.segments) ?? .html(turn.turn.html, cards: turn.turn.widgets.map(\.id))
            if let known = answers[turn.key], known.source == source { return known }
            let segments: [AnswerSegment] = switch source {
            case .segments(let segments): segments
            case .html(let html, let cards): AnswerSegment.whole(html, text: MarkdownSource.text(in: html), widgets: cards)
            }
            let markdown = segments.compactMap { if case .markdown(let part) = $0 { part } else { nil } }
            let parts = Dictionary(
                zip(markdown.map(\.id), MarkdownPart.numbered(markdown.map(MarkdownPart.init))), uniquingKeysWith: { $1 }
            )
            let answer = Answer(source: source, segments: segments, parts: parts)
            answers[turn.key] = answer
            return answer
        }

        func keep(_ keys: Set<Int>) {
            answers = answers.filter { keys.contains($0.key) }
        }
    }

    @MainActor
    init(state: ConversationState, reader: Reader, isSending: Bool, labels: (ConversationTurn) -> String?, cache: PartCache) {
        self.state = state
        isAnswering = isSending || state.items.contains { item in
            if case .turn(let turn) = item { turn.stream != nil } else { false }
        }
        let canNudge = !state.isAwaitingAnswer
        func addHead(_ part: ConversationBlock.Part, _ content: ConversationBlock.Content, gap: CGFloat = 0) {
            blocks.append(.init(id: .init(item: Self.head, part: part), content: content, gap: gap, isLive: false))
        }
        if let document = state.document {
            addHead(.document, .document(document))
        }
        let isBelowHead = !blocks.isEmpty
        for item in state.items {
            let first = blocks.count
            switch item {
            case .notice(let notice):
                blocks.append(.init(id: .init(item: notice.key, part: .notice), content: .notice(notice), gap: 0, isLive: false))
            case .turn(let turn):
                blocks += Self.blocks(
                    of: turn, isDocument: state.document != nil, reader: reader, label: labels(turn), canNudge: canNudge,
                    answer: cache.answer(of: turn)
                )
            }
            if first < blocks.count {
                blocks[first].gap = first == 0 ? 0 : isBelowHead && first == 1 ? 20 : Self.gapBetweenTurns
            }
        }
        cache.keep(Set(state.items.map(\.key)))
    }

    init() {}

    /// A page has no room above its first block, so a heading that follows a card gets it
    /// here: what viewer.css gives it inside of a page, 1.8 times its size.
    static func gap(above part: MarkdownPart, isBelowCard: Bool) -> CGFloat {
        if part.after != nil { return 0 }
        let gap = isBelowCard ? gapAroundCard : gapInTurn
        guard !part.isFirst, part.html.hasPrefix("<h"), let level = part.html.dropFirst(2).first?.wholeNumberValue else {
            return gap
        }
        let sizes: [Int: CGFloat] = [1: 32, 2: 25, 3: 21, 4: 18.4, 5: 16.8, 6: 16.8]
        return max(gap, sizes[level].map { ($0 * 1.8).rounded() } ?? 0)
    }

    private static func blocks(
        of turn: ConversationTurn, isDocument: Bool, reader: Reader, label: String?, canNudge: Bool, answer: PartCache.Answer
    ) -> [ConversationBlock] {
        let isLive = turn.stream != nil
        // What the small parts show of a turn is not its answer, which changes with
        // each word.
        var about = turn.turn
        about.html = ""
        about.markdown = ""
        about.segments = nil
        about.widgets = []
        about.statusNotes = []

        var blocks: [ConversationBlock] = []
        func add(_ part: ConversationBlock.Part, _ content: ConversationBlock.Content, gap: CGFloat = gapInTurn) {
            blocks.append(.init(id: .init(item: turn.key, part: part), content: content, gap: gap, isLive: isLive, turnId: turn.turn.turnId))
        }

        if !about.hidePrompt, !about.prompt.isEmpty { add(.prompt, .prompt(about)) }
        let notes = turn.turn.statusNotes
        // The card of a question says itself what the turn waits for.
        let saysWork = isLive && reader.showsWork && turn.turn.pendingQuestion == nil
        let steps = ConversationBlock.Content.steps(notes, label: saysWork ? label : nil, isOpen: reader.steps[turn.key] ?? false)
        // Without that line, they come with the answer.
        if !notes.isEmpty, reader.showsWork || !isLive || !answer.segments.isEmpty { add(.steps, steps) }
        for (index, segment) in answer.segments.enumerated() {
            let above = index == 0 ? nil : answer.segments[index - 1]
            switch segment {
            case .markdown(let markdown):
                guard var part = answer.parts[markdown.id] else { continue }
                part.hasDropCap = reader.keepsDropCaps && (about.isMorningBrief || about.dropCapHint)
                let state = reader.parts[turn.key] ?? PartState()
                add(.segment(markdown.id), .markdown(part, state), gap: gap(above: part, isBelowCard: above?.isCard == true))
            case .card(let id, let widgetID):
                guard let widget = turn.turn.widgets.first(where: { $0.id == widgetID }) else { continue }
                add(.segment(id), .card(widget, turn.withoutAnswer), gap: above?.isCard == false ? gapAroundCard : gapInTurn)
            }
        }
        // Without steps, the line goes at the end. Above the answer, it would take the answer along.
        if saysWork, notes.isEmpty { add(.steps, steps) }
        if let question = turn.turn.pendingQuestion { add(.question, .question(question)) }
        if !TurnBanners.isEmpty(about) { add(.banners, .banners(about)) }
        if !turn.queued.isEmpty { add(.queue, .queue(turn.queued, canNudge: canNudge)) }
        // A message that another turn took in has no answer of its own.
        let isMessage = turn.turn.status == "completed" && answer.segments.isEmpty
        if !isLive, !isDocument, !isMessage { add(.footer, .footer(about, showsInfo: reader.showsInfo)) }
        return blocks
    }
}

private extension AnswerSegment {
    var isCard: Bool { if case .card = self { true } else { false } }
}

private extension ConversationTurn {
    /// A card asks for the turn's id and its cards. All else would measure it again with each step.
    var withoutAnswer: ConversationTurn {
        ConversationTurn(
            key: key,
            turn: ViewerTurn(
                id: turn.id, turnId: turn.turnId, conversationId: turn.conversationId, createdAt: turn.createdAt, widgets: turn.widgets
            ),
            localId: localId
        )
    }
}

extension MarkdownPart {
    init(_ segment: AnswerSegment.Markdown) {
        self.init(
            html: segment.html, text: segment.text, isFirst: segment.isFirst,
            // A block that is newer than this app is still one.
            after: segment.after.map { BlockKind(rawValue: $0) ?? .paragraph },
            headings: segment.headings.map { OpenHeading(level: $0.level, text: $0.text) }
        )
    }
}

extension ViewerMarkdown.CodeRun.Result {
    /// From `code_run_finished`.
    init(_ payload: [String: AnyCodable]) {
        func isSet(_ key: String) -> Bool { payload[key]?.boolValue ?? false }
        let code = payload["exitCode"]?.intValue ?? (payload["ok"]?.boolValue == false ? 1 : 0)
        let end: End = isSet("denied") ? .denied : isSet("cancelled") ? .cancelled : isSet("timedOut") ? .timedOut : .exit(code)
        var errors = [payload["stderr"]?.stringValue ?? ""]
        if let error = payload["error"]?.stringValue, error != errors[0] { errors.append(error) }
        self.init(
            end: end, stdout: payload["stdout"]?.stringValue ?? "",
            stderr: errors.filter { !$0.isEmpty }.joined(separator: "\n"), durationMs: payload["durationMs"]?.intValue
        )
    }
}
