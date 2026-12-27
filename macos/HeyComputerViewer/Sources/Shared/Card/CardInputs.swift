import Foundation
import Observation

/// One card, wherever it is shown.
public struct CardKey: Hashable, Sendable {
    public enum Turn: Hashable, Sendable {
        case id(UInt64)
        /// While it is being asked, a turn may have no id yet.
        case local(String)
    }

    public var turn: Turn
    public var card: String

    public init(turn: Turn, card: String) {
        self.turn = turn
        self.card = card
    }
}

/// What the reader has done to the cards and not sent yet: ticks, levels, typed
/// text, unfolded parts. It lives outside of the views, which come and go while
/// the conversation scrolls. It can be typed text, so it is not written to a file
/// and not logged.
@MainActor
public final class CardInputs {
    private var cards: [CardKey: CardInput] = [:]

    /// Whether an answer is on its way in the conversation on screen. The card that
    /// asked for it is locked until it is there.
    public var isAnswering = false {
        didSet { for input in cards.values { input.isAnswering = isAnswering } }
    }

    public init() {}

    /// The same object for as long as the card is there, so that a change to one
    /// card draws no other.
    public func input(of key: CardKey) -> CardInput {
        if let input = cards[key] { return input }
        let input = CardInput()
        input.isAnswering = isAnswering
        cards[key] = input
        return input
    }

    /// The turn has got its id.
    public func move(from old: CardKey.Turn, to new: CardKey.Turn) {
        for (key, input) in cards where key.turn == old {
            cards[key] = nil
            cards[CardKey(turn: new, card: key.card)] = input
        }
    }

    /// For another server, whose turns have the same numbers.
    public func removeAll() {
        cards = [:]
    }
}

/// What the owner of a card is asked to do.
public struct CardRequest: Equatable, Sendable {
    /// The name of the control. `nil` for a row that is a link itself.
    public var control: String?
    public var action: CardAction
    /// Those of all inputs of the card, as the daemon wants them.
    public var values: [String: InputValue]
    /// Of the card that the reader has seen. A newer one may be there by now.
    public var rev: String?

    public init(control: String?, action: CardAction, values: [String: InputValue], rev: String? = nil) {
        self.control = control
        self.action = action
        self.values = values
        self.rev = rev
    }
}

public enum CardOutcome: Equatable, Sendable {
    case accepted
    /// Nothing has happened. The text is shown on the card.
    case refused(String)
}

public typealias CardPerform = @MainActor (CardRequest) async -> CardOutcome

/// Of one card. It holds only what differs from the card. When the daemon changes
/// what an input holds, or what its row says, that wins, but a card that arrives
/// again unchanged takes nothing back.
@MainActor
@Observable
public final class CardInput {
    private struct Edit {
        var value: InputValue
        /// What the card held then.
        var over: InputValue?
        /// What the input was about then.
        var about: [String]
    }

    private var edits: [String: Edit] = [:]
    private var folds: [String: Bool] = [:]
    /// What the daemon has taken last. A change that it refuses goes back to this.
    @ObservationIgnored private var taken: [String: Edit] = [:]

    /// The controls whose action is on its way.
    public private(set) var running: Set<String> = []
    /// Those of them that all inputs of the card have gone along with. What is shown is
    /// what is being done, so nothing can be changed.
    private var carrying: Set<String> = []
    /// The same for as long as the turn runs that one of them has started.
    private var isInTurn = false
    /// See `CardInputs`.
    @ObservationIgnored var isAnswering = false {
        didSet { if !isAnswering, isInTurn { isInTurn = false } }
    }
    /// Why the last action did not happen.
    public private(set) var problem: String?

    public init() {}

    /// Whether `control` has to wait for an answer: for its own, for any if it starts
    /// a turn, and as an input for what it went along with.
    public func isLocked(_ control: CardNode) -> Bool {
        if control.name.map(running.contains) == true || (control.action?.sends == true && !running.isEmpty) { return true }
        if case .button = control { return false }
        return isInTurn || !carrying.isEmpty
    }

    /// An input that acts by itself says nothing about the others, unless it starts a turn.
    private static func carriesAll(_ control: CardNode, _ action: CardAction) -> Bool {
        switch action {
        case .submit: true
        case .host(_, let sends): if case .button = control { true } else { sends }
        case .prompt, .compose, .url, .unknown: false
        }
    }

    /// What `control` holds, as it is shown.
    public func value(of control: CardNode, in card: Card) -> InputValue? {
        let own = control.initialValue
        guard card.isActive, let name = control.name, let edit = edits[name], edit.over == own,
              control.accepts(edit.value)
        else { return own }
        return edit.value
    }

    /// What every input of `card` holds, as it is shown and as it is sent.
    public func values(in card: Card) -> [String: InputValue] {
        var values: [String: InputValue] = [:]
        card.walk { node in
            if let name = node.name, let value = value(of: node, in: card) { values[name] = value }
        }
        return values
    }

    /// Changes nothing if the daemon would refuse `value`, or if the card is done.
    public func set(_ value: InputValue, of control: CardNode, in card: Card) {
        guard card.isActive, !isLocked(control), control.accepts(value) else { return }
        if problem != nil { problem = nil }
        put(value, of: control, in: card)
    }

    private func put(_ value: InputValue, of control: CardNode, in card: Card) {
        guard let name = control.name else { return }
        let over = control.initialValue
        guard value != over else {
            edits[name] = nil
            return
        }
        let about = card.inputs.first { $0.name == name }?.about ?? []
        edits[name] = Edit(value: value, over: over, about: about)
    }

    /// Runs the action of `control`, unless it is locked.
    public func run(
        _ control: CardNode, in card: Card, copy: SharedCopy.Card, perform: @escaping CardPerform
    ) {
        guard let name = control.name, var action = control.action, !isLocked(control) else { return }
        if case .compose(let text, let hint) = action {
            action = .compose(
                [text, changes(in: card, title: copy.changes)].filter { !$0.isEmpty }.joined(separator: "\n\n"), hint: hint
            )
        }
        let request = CardRequest(control: name, action: action, values: values(in: card), rev: card.rev)
        let carriesAll = Self.carriesAll(control, action)
        running.insert(name)
        if carriesAll { carrying.insert(name) }
        problem = nil
        Task {
            let outcome = await perform(request)
            running.remove(name)
            carrying.remove(name)
            if carriesAll, action.sends, isAnswering, outcome == .accepted { isInTurn = true }
            switch (outcome, control) {
            case (.accepted, .field):
                // The line has been sent. The next one starts empty.
                put(.text(""), of: control, in: card)
            case (.accepted, _):
                taken[name] = edits[name]
            case (.refused(let why), .field):
                problem = why
            case (.refused(let why), _):
                problem = why
                edits[name] = taken[name]
            }
        }
    }

    /// For every new copy of the card. What the daemon has overruled is forgotten
    /// here, or it would come back when an input happens to hold its old value again.
    public func cardChanged(to card: Card, from old: Card? = nil) {
        // It was about the card before. The first one of a new view is the same card.
        if old != nil, problem != nil { problem = nil }
        guard !edits.isEmpty || !taken.isEmpty else { return }
        var inputs: [String: (control: CardNode, about: [String])] = [:]
        for input in card.inputs { inputs[input.name] = (input.control, input.about) }
        func isKept(_ name: String, _ edit: Edit) -> Bool {
            guard card.isActive, let (control, about) = inputs[name] else { return false }
            return edit.over == control.initialValue && edit.about == about && control.accepts(edit.value)
        }
        taken = taken.filter(isKept)
        let kept = edits.filter(isKept)
        if kept.count != edits.count { edits = kept }
    }

    /// `fold` is the name that `CardPlan` gives it.
    public func isOpen(_ fold: String, atFirst: Bool) -> Bool { folds[fold] ?? atFirst }

    public func setOpen(_ fold: String, _ isOpen: Bool) { folds[fold] = isOpen }

    /// A line for each input that differs from the card. It goes into the composer,
    /// where the reader sees it and can change it.
    private func changes(in card: Card, title: String) -> String {
        let lines = card.inputs.compactMap { input -> String? in
            guard let value = value(of: input.control, in: card), value != input.control.initialValue else { return nil }
            return switch (input.control, value) {
            case (.item(let item), .tick(let isOn)): "\(isOn ? "✓" : "✗") \(item.title)"
            case (.toggle(let toggle), .tick(let isOn)): "\(isOn ? "✓" : "✗") \(toggle.label)"
            case (.slider(let slider), .level(let level)): "\(slider.label): \(slider.text(level))"
            case (.choice(let choice), .text(let text)):
                "\(choice.label): \(choice.options.first { .text($0.value) == value }?.label ?? text)"
            case (.field(let field), .text(let text)): "\(field.label): \(text)"
            default: nil
            }
        }
        return lines.isEmpty ? "" : ([title] + lines).joined(separator: "\n")
    }
}
