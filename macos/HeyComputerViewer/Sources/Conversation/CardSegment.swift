import AppKit
import SwiftUI
import ViewerCards
import ViewerShared

/// What the cards of all conversations have in common, and the way from their
/// controls to the app.
@MainActor
public final class CardContext {
    public let inputs: CardInputs
    public let images: CardImageLoader
    public let copy: SharedCopy.Card
    let code: CodeColors
    /// Call `show` of the cards on screen after a change.
    public var accent: Color
    private var presses = CardPresses()
    /// How many controls have been used that start a turn, and have no answer yet.
    private var starting = 0 {
        didSet { if (starting > 0) != (oldValue > 0) { isStarting(starting > 0) } }
    }

    /// Ask Computer this in the conversation that is shown.
    public var send: (_ prompt: String) -> Void = { _ in }
    /// Put this into the composer, and send nothing.
    public var compose: (_ text: String, _ hint: String?) -> Void = { _, _ in }
    public var open: (URL) -> Void = { _ in }
    /// A command of the bridge.
    public var command: (_ name: String, _ fields: [String: AnyCodable]) async throws -> AnyCodable? = { _, _ in nil }
    /// Show the cards that a reply brings.
    public var apply: (CardReply) -> Void = { _ in }
    /// A control has started a turn. This is what the bridge says, as after `ask`.
    public var started: (AnyCodable) -> Void = { _ in }
    /// Nothing else may be sent from the use of a control until its turn is there.
    public var isStarting: (Bool) -> Void = { _ in }

    public init(
        inputs: CardInputs = CardInputs(), images: CardImageLoader = CardImageLoader(), copy: SharedCopy.Card,
        code: CodeColors, accent: Color
    ) {
        self.inputs = inputs
        self.images = images
        self.copy = copy
        self.code = code
        self.accent = accent
    }

    /// Of the photo that the daemon has for this card. It is another one with each `rev`.
    static func address(of widget: WidgetSpec, turn: UInt64?) -> String? {
        guard let turn, let rev = widget.rev else { return nil }
        var address = URLComponents()
        address.scheme = "stored"
        address.path = "/\(turn)/\(rev)/\(widget.id)"
        return address.string
    }

    func stored(_ url: URL, of widget: WidgetSpec?, turn: UInt64?) async -> NSImage? {
        guard let widget, let turn, let rev = widget.rev, Self.address(of: widget, turn: turn) == url.absoluteString else { return nil }
        return await images.stored(at: url) { [command] etag in
            var fields: [String: AnyCodable] = ["turnId": .uint(turn), "widgetId": .string(widget.id), "rev": .string(rev)]
            if let etag { fields["etag"] = .string(etag) }
            return try await command("card_picture", fields)
        }
    }

    func perform(_ request: CardRequest, on widget: WidgetSpec, turn: UInt64?) async -> CardOutcome {
        switch request.action {
        case .prompt(let text):
            send(text)
            return .accepted
        case .compose(let text, let hint):
            compose(text, hint)
            return .accepted
        case .url(let url):
            guard let link = CardLink(url) else { return .refused(copy.bad) }
            open(link.url)
            return .accepted
        case .submit, .host:
            guard let turn, var press = CardPress(request, on: widget, turn: turn) else { return .refused(copy.bad) }
            presses.identify(&press)
            if request.action.sends { starting += 1 }
            defer { if request.action.sends { starting -= 1 } }
            do {
                let data = try await command(CardPress.command, press.fields)
                let reply = CardReply(data)
                if reply.isSettled { presses.settle(press) }
                // Before the control is free again, so that nobody uses the old card.
                if !reply.replacements.isEmpty { apply(reply) }
                if reply.outcome == .started, let data { started(data) }
                return reply.result(copy)
            } catch {
                return .refused(error.localizedDescription)
            }
        case .unknown:
            return .refused(copy.bad)
        }
    }
}

/// One card of an answer, with the contract of `CardHostView`: the owner gives the
/// frame, and changes its height when `onHeight` says so.
@MainActor
public final class CardSegment: NSView {
    /// From its edge to its words.
    static let padding = CardHostView.padding

    /// Outlives the view: a control may have been used just before its card was
    /// scrolled away.
    private final class Shown {
        var widget: WidgetSpec?
        var turn: UInt64?
    }

    public var onHeight: ((CGFloat) -> Void)? {
        didSet { host.onHeight = onHeight }
    }

    private let context: CardContext
    private let shown = Shown()
    let host: CardHostView
    private var card: Card?

    public init(key: CardKey, context: CardContext) {
        self.context = context
        host = CardHostView(
            input: context.inputs.input(of: key), copy: context.copy, code: context.code,
            image: { [context, shown] url in
                guard url.scheme == "stored" else { return await context.images.image(at: url) }
                return await context.stored(url, of: shown.widget, turn: shown.turn)
            },
            perform: { [context, shown] request in
                guard let widget = shown.widget else { return .refused(context.copy.bad) }
                return await context.perform(request, on: widget, turn: shown.turn)
            }
        )
        super.init(frame: .zero)
        addSubview(host)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("never in a nib") }

    override public var isFlipped: Bool { true }

    override public func setFrameSize(_ size: NSSize) {
        super.setFrameSize(size)
        host.frame = bounds
    }

    /// For every change. `isAnswering` is about the conversation: a message is on its
    /// way, or its answer.
    public func show(_ widget: WidgetSpec, in turn: ConversationTurn, of state: ConversationState, isAnswering: Bool, isOnSheet: Bool = false) {
        // Reading a tree costs more than comparing it, and most changes are elsewhere.
        if card == nil || shown.widget?.view != widget.view || shown.widget?.rev != widget.rev {
            card = widget.card ?? Card(unavailable: widget.title, note: context.copy.unavailable)
        }
        shown.widget = widget
        shown.turn = turn.turn.turnId
        context.inputs.isAnswering = isAnswering
        guard var card else { return }
        card.stored = CardContext.address(of: widget, turn: shown.turn)
        host.show(
            card, isSuperseded: Self.isSuperseded(widget, in: turn, of: state),
            abilities: CardAbilities(
                isAnswering: isAnswering, hasTurnID: shown.turn != nil, hasDaemonActions: widget.rev != nil
            ),
            accent: context.accent, isOnSheet: isOnSheet
        )
    }

    /// False if no other day than the card's own was looked at.
    public func showOwnPage() -> Bool { host.showOwnPage() }

    /// 0 until a card was shown.
    public func height(forWidth width: CGFloat) -> CGFloat {
        card == nil ? 0 : host.height(forWidth: width)
    }

    /// The cards that no newer one has replaced, the newest first.
    static func current(in state: ConversationState) -> [(key: CardKey, widget: WidgetSpec)] {
        state.items.reversed().flatMap { item -> [(key: CardKey, widget: WidgetSpec)] in
            guard case .turn(let turn) = item else { return [] }
            return turn.turn.widgets.reversed().compactMap { widget in
                isSuperseded(widget, in: turn, of: state) ? nil : (CardKey(turn: turn.cardTurn, card: widget.id), widget)
            }
        }
    }

    /// Whether the conversation has a card of the same group further down.
    static func isSuperseded(_ widget: WidgetSpec, in turn: ConversationTurn, of state: ConversationState) -> Bool {
        guard let group = widget.view?["group"]?.stringValue else { return false }
        for item in state.items.reversed() {
            guard case .turn(let other) = item else { continue }
            for later in other.turn.widgets.reversed() {
                if other.key == turn.key, later.id == widget.id { return false }
                if later.view?["group"]?.stringValue == group { return true }
            }
            if other.key == turn.key { return false }
        }
        return false
    }
}
