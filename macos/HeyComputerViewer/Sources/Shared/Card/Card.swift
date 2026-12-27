import Foundation

/// A card as the tree of elements that the daemon makes of it: `src/widget/tree.rs`.
/// The daemon has its limits for size and depth, and checked what Computer wrote.
/// `Card.init?(view:)` reads one.
public struct Card: Equatable, Sendable {
    public var title: String
    public var subtitle: String?
    /// Of the cards of one group in a conversation only the newest is live.
    public var group: String?
    /// Otherwise it is done: what it was for has happened. Then its inputs are
    /// read-only, and a button works if, and only if, it still has an action.
    public var isActive: Bool
    public var children: [CardNode]
    /// `WidgetSpec.rev`. The names of controls are positions in this one card, so it
    /// goes along with what is drawn, and with each press on it.
    public var rev: String?

    /// Every element below the card, parents before their children.
    public func walk(_ visit: (CardNode) -> Void) {
        func go(_ nodes: [CardNode]) {
            for node in nodes {
                visit(node)
                go(node.children)
            }
        }
        go(children)
    }
}

public indirect enum CardNode: Equatable, Sendable {
    /// A part of the card with a heading of its own.
    case section(title: String?, [CardNode])
    /// Side by side, wrapping when there is no room.
    case row([CardNode])
    /// Cells of equal width.
    case grid([CardNode])
    /// Below each other, usually items.
    case list([CardNode])
    case item(Item)
    /// Folded away until asked for.
    case disclosure(title: String, isOpen: Bool, [CardNode])
    case text(String, role: TextRole, tone: Tone)
    case badge(Badge)
    case code(lang: String?, lines: [[CodeRun]])
    /// What goes, then what comes.
    case diff(lang: String?, lines: [DiffLine])
    case progress(value: Int, max: Int, label: String?)
    case image(url: String, alt: String, aspect: Aspect)
    case divider
    case count(Count)
    case button(Button)
    case toggle(Toggle)
    case slider(Slider)
    case choice(Choice)
    case option(Option)
    case field(Field)
    /// An element this app does not know or could not read. Its children are
    /// shown, and nothing of its own.
    case unknown([CardNode])

    /// One row. With `name` and `checked` it can be ticked, and its action runs
    /// when the tick changes.
    public struct Item: Equatable, Sendable {
        public var title: String
        public var subtitle: String?
        /// Short and set apart: a time, a reference, a count.
        public var meta: String?
        public var icon: Icon?
        public var tone = Tone.neutral
        public var url: String?
        public var name: String?
        public var checked: Bool?
        public var action: CardAction?
        public var children: [CardNode] = []
    }

    public struct Badge: Equatable, Sendable {
        public var text: String
        public var tone = Tone.neutral
        public var icon: Icon?
    }

    /// How many of the controls that can be ticked and whose name starts with the
    /// segment `of` are ticked.
    public struct Count: Equatable, Sendable {
        public var of: String
        public var label: String
    }

    public struct Button: Equatable, Sendable {
        public var name: String
        public var label: String
        public var tone = Tone.neutral
        public var icon: Icon?
        public var action: CardAction?
    }

    public struct Toggle: Equatable, Sendable {
        public var name: String
        public var label: String
        public var checked: Bool
        public var action: CardAction?
    }

    public struct Slider: Equatable, Sendable {
        public var name: String
        public var label: String
        public var min: Int
        public var max: Int
        public var step: Int
        public var value: Int
        public var unit: String?
        public var action: CardAction?
    }

    public struct Choice: Equatable, Sendable {
        public var name: String
        public var label: String
        /// That of the chosen option.
        public var value: String?
        public var action: CardAction?
        public var options: [Option]
    }

    public struct Option: Equatable, Sendable {
        public var value: String
        public var label: String
    }

    /// A line of text to type. Its action runs when the line is sent.
    public struct Field: Equatable, Sendable {
        public var name: String
        public var label: String
        public var value: String?
        public var action: CardAction?
    }

    public var children: [CardNode] {
        switch self {
        case .section(_, let children), .row(let children), .grid(let children), .list(let children),
             .disclosure(_, _, let children), .unknown(let children):
            children
        case .item(let item): item.children
        case .choice(let choice): choice.options.map(CardNode.option)
        case .text, .badge, .code, .diff, .progress, .image, .divider, .count, .button, .toggle, .slider,
             .option, .field:
            []
        }
    }

    /// Of a control, also of an item that can be ticked. A card has each only once.
    public var name: String? {
        switch self {
        case .item(let item): item.name
        case .button(let button): button.name
        case .toggle(let toggle): toggle.name
        case .slider(let slider): slider.name
        case .choice(let choice): choice.name
        case .field(let field): field.name
        default: nil
        }
    }

    public var action: CardAction? {
        switch self {
        case .item(let item): item.action
        case .button(let button): button.action
        case .toggle(let toggle): toggle.action
        case .slider(let slider): slider.action
        case .choice(let choice): choice.action
        case .field(let field): field.action
        default: nil
        }
    }
}

/// What a control does. The text is what the person sees happen.
public enum CardAction: Equatable, Sendable {
    /// Asks Computer this.
    case prompt(String)
    /// Puts the text into the composer and sends nothing. `hint` is only the
    /// composer's placeholder.
    case compose(String, hint: String?)
    /// Opens the page.
    case url(String)
    /// Asks Computer this, together with what the inputs of the card hold.
    case submit(String)
    /// Something the daemon does itself. What it is, only the daemon knows.
    /// `sends`: it starts a turn, as a message would.
    case host(id: String, sends: Bool)
    /// An action this app does not know. The control cannot be used.
    case unknown

    /// Whether it starts a turn.
    public var sends: Bool {
        switch self {
        case .prompt, .submit: true
        case .host(_, let sends): sends
        case .compose, .url, .unknown: false
        }
    }
}

/// What something means, never a color.
public enum Tone: String, CaseIterable, Sendable {
    case neutral, accent, good, warn, bad
}

public enum TextRole: String, CaseIterable, Sendable {
    case body
    /// The one sentence the card is about.
    case lead
    /// Beside the point: a remark, a reason, what was left out.
    case note
    /// Somebody else's words.
    case quote
}

public enum Aspect: String, CaseIterable, Sendable {
    case square, wide, tall
}

public enum Icon: String, CaseIterable, Sendable {
    case calendar, clock, place, person, chat, mail, video, train, bus, task, check, warning, error, info
    case light, music, play, link, code, branch, memory, note
}

/// Neighbouring characters of one line that are colored alike.
public struct CodeRun: Equatable, Sendable {
    public var token: CodeToken
    public var text: String
}

/// The names of `hc_markdown::highlight::Token`.
public enum CodeToken: String, CaseIterable, Sendable {
    case fg, comment, doc, kw, op, str, fn, entity, type, prop, num, meta
}

public struct DiffLine: Equatable, Sendable {
    public enum Op: String, CaseIterable, Sendable {
        case same, del, add
    }

    public var op: Op
    public var runs: [CodeRun]

    public init(op: Op, runs: [CodeRun]) {
        self.op = op
        self.runs = runs
    }
}
