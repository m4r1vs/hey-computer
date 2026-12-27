import Foundation
import SwiftUI
import ViewerMarkdown
import ViewerShared

/// The conversation on screen: its state, what the reader did to it, and the view
/// that shows both.
///
/// The owner passes on every event with the number of its stream (`receive`), and
/// does what `Commands` ask for. Which command that is, and when, is decided here
/// alone, from `ConversationState.need`.
@MainActor
public final class ConversationModel {
    public struct Commands {
        /// Attach to a conversation. The events of the stream follow.
        public var attach: (_ conversation: UInt64, _ turn: UInt64) async throws -> Void = { _, _ in }
        /// Load the thread again. `thread_loaded` follows, unless the task is cancelled by then.
        public var reload: (_ turn: UInt64) async throws -> Void = { _ in }
        /// Answer the question of a conversation. What it throws is shown beside it.
        public var answer: (_ conversation: UInt64, _ text: String) async throws -> Void = { _, _ in }
        public var copy: (_ text: String) -> Void = { _ in }
        /// Asks the reader, runs it, and sends `code_run_started` and `…_finished` with
        /// these numbers.
        public var run: (_ code: CodeBlock, _ turn: UInt64?, _ block: String) -> Void = { _, _, _ in }
        /// Sends `remarkable_result` with this id.
        public var sendToRemarkable: (_ url: URL, _ title: String, _ request: String) -> Void = { _, _, _ in }
        public var open: (URL) -> Void = { _ in }
        public var openProject: (String) -> Void = { _ in }
        /// Put text into the composer.
        public var compose: (_ text: String) -> Void = { _ in }

        public init() {}
    }

    public private(set) var state = ConversationState()
    public var commands = Commands()
    public let view: ConversationView
    public let cards: CardContext

    /// What the native view cannot show belongs to the web canvas, all of it.
    public private(set) var isShownNatively = false
    public var onShownNatively: ((Bool) -> Void)?

    /// A message is on its way, which nothing of the state says yet.
    public var isSending = false {
        didSet { if isSending != oldValue { show() } }
    }

    public var showsInfo: Bool {
        get { reader.showsInfo }
        set {
            guard newValue != reader.showsInfo else { return }
            reader.showsInfo = newValue
            show()
        }
    }

    /// Whether a turn on screen is written by this stream of the bridge.
    public func follows(_ stream: UInt64?) -> Bool {
        guard let stream else { return false }
        return state.items.contains { if case .turn(let turn) = $0 { turn.stream?.owner == stream } else { false } }
    }

    /// The stream of the bridge that writes the last running turn.
    public var liveStream: UInt64? { state.liveTurn?.stream?.owner }

    public func shows(turn id: UInt64) -> Bool { state.key(ofTurn: id) != nil }

    /// The words of the profiles while they think, from the boot payload.
    public var thinkingLabels: [String: String] = [:]

    private let reducer: ConversationReducer
    private let copy: SharedCopy
    private var reader = ConversationPage.Reader()
    private let parts = ConversationPage.PartCache()
    private var need: ConversationNeed?
    private var needed: Task<Void, Never>?
    private var checked: [Int: (widgets: [WidgetSpec], isShown: Bool)] = [:]
    private var updating: Task<Void, Never>?

    public init(assets: MarkdownAssets, look: PageLook, cards: CardContext, copy: SharedCopy) {
        self.copy = copy
        self.cards = cards
        reducer = ConversationReducer(copy: copy)
        view = ConversationView(assets: assets, look: look, cards: cards, copy: copy)
        view.actions.toggleSteps = { [weak self] in self?.toggleSteps($0) }
        view.actions.answer = { [weak self] in await self?.answer($0, $1) }
        view.actions.copyAnswer = { [weak self] in self?.copyAnswer($0) }
        view.actions.openProject = { [weak self] in self?.commands.openProject($0) }
        view.actions.part = { [weak self] in self?.perform($1, turn: $0) }
        cards.apply = { [weak self] in self?.apply($0) }
    }

    // MARK: Events

    /// `stream` is that of the bridge, `nil` for what the app says itself. `place` is
    /// where to go in a thread that was just loaded.
    public func receive(_ type: String, _ payload: [String: AnyCodable], stream: UInt64?, place: ConversationView.Place? = nil) {
        switch type {
        case "code_run_started", "code_run_finished": return codeRun(payload, isOver: type == "code_run_finished")
        case "remarkable_result": return sent(payload)
        case "vim_scroll":
            if isShownNatively, let action = payload["action"]?.stringValue { view.scroll(by: action) }
            return
        case "scroll_to_turn":
            if isShownNatively, let turn = payload["turnId"]?.uint64Value { view.scroll(to: .turn(turn)) }
            return
        case "scroll_to_bottom": return view.scroll(to: .end)
        default: break
        }
        if let event = ConversationEvent(type: type, payload: payload) { receive(event, stream: stream, place: place) }
    }

    public func receive(_ event: ConversationEvent, stream: UInt64?, place: ConversationView.Place? = nil) {
        let thread = state.thread?.id
        let known = Set(state.items.map(\.key))
        reducer.reduce(&state, event, stream: stream, nowMs: Int64(Date().timeIntervalSince1970 * 1000))
        for case .turn(let turn) in state.items {
            if let id = turn.turn.turnId, let local = turn.localId { cards.inputs.move(from: .local(local), to: .id(id)) }
        }
        let keys = Set(state.items.map(\.key))
        reader.parts = reader.parts.filter { keys.contains($0.key) }
        reader.steps = reader.steps.filter { keys.contains($0.key) }
        checked = checked.filter { keys.contains($0.key) }
        follow()

        if case .threadLoaded = event {
            // A thread that is loaded again stays where it is.
            show(place: place ?? (state.thread?.id == thread ? nil : .lastTurn))
        } else {
            // The words of an answer come faster than anyone sees them.
            if case .chunk = event { return showSoon() }
            // The bridge starts only what was asked for here. All else is attached to, or loaded.
            var hasSent = false
            if case .start = event { hasSent = state.items.last.map { !known.contains($0.key) } ?? false }
            show(hasSent: hasSent)
        }
    }

    /// Does what the state needs, once for each value and after its delay.
    private func follow() {
        guard state.need != need else { return }
        need = state.need
        needed?.cancel()
        needed = nil
        guard let need else { return }
        needed = Task { [weak self] in
            if need.delayMs > 0 { try? await Task.sleep(for: .milliseconds(need.delayMs)) }
            guard let self, !Task.isCancelled else { return }
            do {
                switch need.action {
                case .attach(let conversation, let turn): try await self.commands.attach(conversation, turn)
                case .reload(let turn): try await self.commands.reload(turn)
                }
            } catch {
                if self.need == need { self.receive(.needFailed, stream: nil) }
            }
        }
    }

    // MARK: Showing

    private func showSoon() {
        guard updating == nil else { return }
        updating = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(16))
            guard let self, !Task.isCancelled else { return }
            self.show()
        }
    }

    private func show(place: ConversationView.Place? = nil, hasSent: Bool = false) {
        updating?.cancel()
        updating = nil
        let isShown = canShowNatively
        if isShown {
            // Coming from the web canvas, the place is another one.
            let place = place ?? (isShownNatively ? nil : .lastTurn)
            view.show(ConversationPage(
                state: state, reader: reader, isSending: isSending, labels: { [copy, thinkingLabels] in
                    $0.stream?.label.text(copy: copy, profile: $0.turn.profile, thinkingLabels: thinkingLabels)
                }, cache: parts
            ), place: place, hasSent: hasSent)
        } else {
            view.show(ConversationPage())
        }
        view.pool.isInUse = isShown
        guard isShown != isShownNatively else { return }
        isShownNatively = isShown
        onShownNatively?(isShown)
    }

    /// A hole would be worse than the old look. An answer without segments is from an
    /// older bridge, a card without a tree from an older server.
    private var canShowNatively: Bool {
        !state.items.isEmpty && state.items.allSatisfy { item in
            guard case .turn(let turn) = item else { return true }
            let hasAnswer = !turn.turn.html.isEmpty || !turn.turn.markdown.isEmpty || !turn.turn.widgets.isEmpty
            guard turn.segments != nil || !hasAnswer else { return false }
            // Reading a tree takes time, and few events change one.
            if let known = checked[turn.key], known.widgets == turn.turn.widgets { return known.isShown }
            let isShown = turn.turn.widgets.allSatisfy(CardSegment.canShow)
            checked[turn.key] = (turn.turn.widgets, isShown)
            return isShown
        }
    }

    public func setLook(_ look: PageLook, accent: Color) {
        view.pool.look = look
        guard cards.accent != accent else { return }
        cards.accent = accent
        view.accentChanged()
    }

    /// What is selected in a part of an answer, or `nil`.
    public func selectedText() async -> String? { await view.pool.selectedText() }

    // MARK: What the reader does

    private func turn(_ key: Int) -> ConversationTurn? {
        for case .turn(let turn) in state.items where turn.key == key { return turn }
        return nil
    }

    private func toggleSteps(_ key: Int) {
        reader.steps[key] = !(reader.steps[key] ?? false)
        show()
    }

    private func copyAnswer(_ key: Int) {
        if let turn = turn(key) { commands.copy(turn.turn.markdown) }
    }

    private func answer(_ key: Int, _ text: String) async -> String? {
        guard let turn = turn(key), let conversation = turn.stream?.conversation.id ?? turn.turn.conversationId ?? turn.turn.turnId else {
            return copy.turn.failed
        }
        do {
            try await commands.answer(conversation, text)
            return nil
        } catch {
            return error.localizedDescription
        }
    }

    private func perform(_ action: PartAction, turn key: Int) {
        guard let turn = turn(key) else { return }
        switch action {
        case .copy(let code): commands.copy(code.source)
        case .run(let code): commands.run(code, turn.turn.turnId, "\(key)/\(code.number)")
        case .askAboutOutput(let code):
            guard case .finished(let result) = reader.parts[key]?.runs[code.number] else { return }
            commands.compose(Self.about(code, result))
        case .dismissOutput(let number):
            reader.parts[key]?.runs[number] = nil
            show()
        case .sendToRemarkable(let url, let title):
            reader.parts[key, default: PartState()].remarkable[url.absoluteString] = .sending
            show()
            commands.sendToRemarkable(url, title, "\(key)/\(url.absoluteString)")
        case .footnote(let label): showFootnote(label, of: turn)
        case .open(let url): commands.open(url)
        case .details(let number, let isOpen):
            reader.parts[key, default: PartState()].details[number] = isOpen
            show()
        }
    }

    private func showFootnote(_ label: String, of turn: ConversationTurn) {
        for case .markdown(let part) in turn.segments ?? [] where MarkdownSource.defines(footnote: label, in: part.html) {
            view.showFootnote(label, in: .init(item: turn.key, part: .segment(part.id)))
            return
        }
    }

    /// `3/7` is code block 7 of the turn with key 3.
    private static func split(_ id: String?) -> (key: Int, rest: String)? {
        guard let id, let slash = id.firstIndex(of: "/"), let key = Int(id[..<slash]) else { return nil }
        return (key, String(id[id.index(after: slash)...]))
    }

    private func codeRun(_ payload: [String: AnyCodable], isOver: Bool) {
        guard let (key, rest) = Self.split(payload["blockId"]?.stringValue), let number = Int(rest), turn(key) != nil else { return }
        reader.parts[key, default: PartState()].runs[number] = isOver ? .finished(.init(payload)) : .running
        show()
    }

    private func sent(_ payload: [String: AnyCodable]) {
        guard let (key, url) = Self.split(payload["requestId"]?.stringValue), turn(key) != nil else { return }
        let message = payload["message"]?.stringValue ?? payload["error"]?.stringValue ?? ""
        reader.parts[key, default: PartState()].remarkable[url] = payload["ok"]?.boolValue == true ? .sent(message) : .failed(message)
        show()
    }

    private static func about(_ code: CodeBlock, _ result: ViewerMarkdown.CodeRun.Result) -> String {
        let output = [result.stdout, result.stderr].filter { !$0.isEmpty }.joined(separator: "\n")
        return "```\(code.lang)\n\(code.source)\n```\n\n```\n\(output)\n```\n\n"
    }

    // MARK: Cards

    private func apply(_ reply: CardReply) {
        receive(.cardsReplaced(reply.replacements), stream: nil)
    }
}
