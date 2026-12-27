import Foundation
import ViewerShared

/// How a card is laid out: all that can be decided without drawing.
struct CardPlan: Equatable {
    /// Beside the title.
    var count: CardNode.Count?
    /// What the card is about, if that is one thing with a name of its own, like an
    /// album: it is the headline then, and the card's title a small line above.
    var headline: Headline?
    var blocks: [CardBlock]
    /// The name of the one button with the most weight, if there is one.
    var prominent: String?

    struct Headline: Equatable {
        var title: String
        /// A picture of it: its address, and what is on it.
        var image: (url: String, alt: String)?
        /// The first line of small print.
        var note: String?

        static func == (a: Headline, b: Headline) -> Bool {
            a.title == b.title && a.image?.url == b.image?.url && a.image?.alt == b.image?.alt && a.note == b.note
        }
    }

    init(_ card: Card) {
        var planner = Planner()
        var children = card.children
        if let headline = Headline(taking: &children) { self.headline = headline }
        count = children.firstCount
        blocks = planner.blocks(children, skipping: count, scope: "")
        prominent = blocks.firstAccent?.name
    }
}

private extension CardPlan.Headline {
    init?(taking nodes: inout [CardNode]) {
        var rest = nodes[...]
        if case .image(let url, let alt, let aspect)? = rest.first, aspect != .wide {
            image = (url, alt)
            rest = rest.dropFirst()
        }
        guard rest.count == 1, case .section(let title?, var children)? = rest.first,
              !children.contains(where: { if case .list = $0 { true } else { false } })
        else { return nil }
        self.title = title
        if case .text(let text, role: .note, tone: .neutral)? = children.first {
            note = text
            children.removeFirst()
        }
        nodes = children
    }
}

/// What stands below each other in a card.
indirect enum CardBlock: Equatable {
    /// The one thing that stands out: an item with the tone `accent` that is in no list.
    case highlight(CardNode.Item, [CardBlock])
    /// With a heading of its own, and at its end a count and a switch for all of it.
    case part(title: String?, count: CardNode.Count?, toggle: CardNode.Toggle?, [CardBlock])
    /// Rows that belong together.
    case rows([CardRow])
    /// Beside each other where there is room.
    case cells([[CardBlock]])
    /// Badges, in one line.
    case facts([CardNode.Badge])
    case buttons([CardNode.Button])
    /// An element that stands for itself.
    case single(CardNode)
}

indirect enum CardRow: Equatable {
    /// Badges and buttons of an item have places of their own in it, wherever they stood.
    case entry(CardNode.Item, facts: [CardNode.Badge], body: [CardBlock], buttons: [CardNode.Button])
    /// A toggle, a slider or a choice.
    case input(CardNode)
    /// `key` is its name in `CardInput`.
    case fold(key: String, title: String, opensAtFirst: Bool, [CardBlock])
}

private extension [CardNode] {
    var firstCount: CardNode.Count? {
        lazy.compactMap { if case .count(let count) = $0 { count } else { nil } }.first
    }

    /// Its name is enough to say what it switches, if the heading says the rest.
    var onlyToggle: CardNode.Toggle? {
        let toggles = compactMap { node -> CardNode.Toggle? in
            if case .toggle(let toggle) = node { toggle } else { nil }
        }
        return toggles.count == 1 ? toggles[0] : nil
    }
}

private extension [CardBlock] {
    var firstAccent: CardNode.Button? {
        for block in self {
            let found: CardNode.Button? = switch block {
            case .buttons(let buttons): buttons.first { $0.tone == .accent && $0.action != nil }
            case .part(_, _, _, let blocks), .highlight(_, let blocks): blocks.firstAccent
            case .cells(let cells): cells.lazy.compactMap(\.firstAccent).first
            // A button of one row is about that row, not about the card.
            case .rows, .facts, .single: nil
            }
            if let found { return found }
        }
        return nil
    }
}

private struct Planner {
    private var foldKeys: [String: Int] = [:]

    mutating func blocks(
        _ nodes: [CardNode], skipping count: CardNode.Count? = nil, toggle: CardNode.Toggle? = nil, isList: Bool = false,
        scope: String
    ) -> [CardBlock] {
        var blocks: [CardBlock] = []
        var skipped = (count: count, toggle: toggle)
        // Rows of one parent join, two lists beside each other stay two.
        var open: [CardRow] = []
        func close() {
            if !open.isEmpty { blocks.append(.rows(open)) }
            open = []
        }
        func add(buttons: [CardNode.Button]) {
            guard !buttons.isEmpty else { return }
            close()
            if case .buttons(let before)? = blocks.last {
                blocks[blocks.count - 1] = .buttons(before + buttons)
            } else {
                blocks.append(.buttons(buttons))
            }
        }
        func add(facts: [CardNode.Badge]) {
            guard !facts.isEmpty else { return }
            close()
            blocks.append(.facts(facts))
        }

        func add(_ node: CardNode, _ planner: inout Planner) {
            switch node {
            case .item(let item) where item.tone == .accent && item.checked == nil && !isList:
                close()
                var alone = item
                alone.children = []
                blocks.append(.highlight(alone, planner.blocks(item.children, scope: "\(scope)\(item.title)/")))
            case .item(let item): open.append(planner.entry(item, scope: scope))
            case .toggle(let toggle) where toggle == skipped.toggle: skipped.toggle = nil
            case .toggle, .slider, .choice: open.append(.input(node))
            case .disclosure(let title, let isOpen, let children):
                let key = planner.foldKey(scope + title)
                open.append(.fold(
                    key: key, title: title, opensAtFirst: isOpen, planner.blocks(children, scope: key + "/")
                ))
            case .list(let children):
                close()
                blocks += planner.blocks(children, isList: true, scope: scope)
            case .row(let children):
                add(facts: children.compactMap(\.badge))
                for child in children where child.badge == nil && child.button == nil { add(child, &planner) }
                // Each row of buttons is a line of its own.
                let buttons = children.compactMap(\.button)
                if !buttons.isEmpty {
                    close()
                    blocks.append(.buttons(buttons))
                }
            case .section(let title, let children):
                close()
                let count = children.firstCount
                let toggle = title == nil ? nil : children.onlyToggle
                let inner = planner.blocks(children, skipping: count, toggle: toggle, scope: "\(scope)\(title ?? "")/")
                blocks.append(.part(title: title, count: count, toggle: toggle, inner))
            case .grid(let children):
                close()
                let cells = children.map { planner.blocks([$0], scope: scope) }.filter { !$0.isEmpty }
                if !cells.isEmpty { blocks.append(.cells(cells)) }
            case .badge(let badge): add(facts: [badge])
            case .button(let button): add(buttons: [button])
            case .unknown(let children): for child in children { add(child, &planner) }
            // Only a choice has options.
            case .option: break
            case .count(let count) where count == skipped.count: skipped.count = nil
            case .text, .code, .diff, .progress, .image, .count, .field, .divider:
                close()
                blocks.append(.single(node))
            }
        }
        for node in nodes { add(node, &self) }
        close()
        return blocks
    }

    private mutating func entry(_ item: CardNode.Item, scope: String) -> CardRow {
        var facts: [CardNode.Badge] = []
        var buttons: [CardNode.Button] = []
        var rest: [CardNode] = []
        func sort(_ nodes: [CardNode]) {
            for node in nodes {
                switch node {
                case .badge(let badge): facts.append(badge)
                case .button(let button): buttons.append(button)
                case .row(let children), .unknown(let children): sort(children)
                default: rest.append(node)
                }
            }
        }
        sort(item.children)
        return .entry(
            item, facts: facts, body: blocks(rest, scope: "\(scope)\(item.name ?? item.title)/"), buttons: buttons
        )
    }

    /// By titles and not by position, so that a part stays open when the daemon adds
    /// one above it.
    private mutating func foldKey(_ key: String) -> String {
        let before = foldKeys[key, default: 0]
        foldKeys[key] = before + 1
        return before == 0 ? key : "\(key)#\(before)"
    }
}

private extension CardNode {
    var badge: Badge? { if case .badge(let badge) = self { badge } else { nil } }
    var button: Button? { if case .button(let button) = self { button } else { nil } }
}
