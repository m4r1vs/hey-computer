import Foundation
import ViewerShared

/// How a card is laid out: all that can be decided without drawing.
struct CardPlan: Equatable {
    /// Beside the title.
    var count: CardNode.Count?
    /// What the card is about, if that is one thing with a name of its own, like an
    /// album: it is the headline then, and the card's title a small line above.
    var headline: Headline?
    /// A wide picture that the card begins with.
    var hero: (url: String, alt: String)?
    /// Whether the card begins with a cover, which says what its title says.
    var hasCover = false
    var blocks: [CardBlock]
    /// The name of the one button with the most weight, if there is one.
    var prominent: String?

    static func == (a: CardPlan, b: CardPlan) -> Bool {
        a.count == b.count && a.headline == b.headline && a.hero?.url == b.hero?.url && a.hero?.alt == b.hero?.alt
            && a.hasCover == b.hasCover && a.blocks == b.blocks && a.prominent == b.prominent
    }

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
        if card.cover != nil {
            hasCover = true
            children.removeFirst()
        } else if let headline = Headline(taking: &children) {
            self.headline = headline
        } else if case .image(let url, let alt, .wide)? = children.first {
            hero = (url, alt)
            children.removeFirst()
        }
        // Beside a title that is not there, nobody would see it.
        count = hasCover ? nil : children.firstCount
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
    /// With a heading of its own, and at its end a count.
    case part(title: String?, count: CardNode.Count?, [CardBlock])
    /// Rows that belong together.
    case rows([CardRow])
    /// Beside each other where there is room.
    case cells([[CardBlock]])
    /// The same with two parts, the narrow one first.
    case split([[CardBlock]])
    /// One of them is there.
    case pages([[CardBlock]])
    /// Entries that are done one after the other.
    case steps([CardRow])
    /// Badges, in one line.
    case facts([CardNode.Badge])
    case buttons([CardNode.Button])
    /// An element that stands for itself.
    case single(CardNode)
}

indirect enum CardRow: Equatable {
    /// Badges and buttons of an item have places of their own in it, wherever they stood.
    case entry(CardNode.Item, facts: [CardNode.Badge], body: [CardBlock], buttons: [CardNode.Button])
    /// A toggle, a slider, a stepper, a choice or a field.
    case input(CardNode)
    /// `key` is its name in `CardInput`.
    case fold(key: String, title: String, opensAtFirst: Bool, [CardBlock])
}

private extension [CardNode] {
    var firstCount: CardNode.Count? {
        lazy.compactMap { if case .count(let count) = $0 { count } else { nil } }.first
    }
}

private extension [CardBlock] {
    var firstAccent: CardNode.Button? {
        for block in self {
            let found: CardNode.Button? = switch block {
            case .buttons(let buttons): buttons.first { $0.tone == .accent && $0.action != nil }
            case .part(_, _, let blocks), .highlight(_, let blocks): blocks.firstAccent
            case .cells(let cells), .split(let cells), .pages(let cells): cells.lazy.compactMap(\.firstAccent).first
            // A button of one row is about that row, not about the card.
            case .rows, .steps, .facts, .single: nil
            }
            if let found { return found }
        }
        return nil
    }
}

private struct Planner {
    private var foldKeys: [String: Int] = [:]

    mutating func blocks(
        _ nodes: [CardNode], skipping count: CardNode.Count? = nil, isList: Bool = false, scope: String
    ) -> [CardBlock] {
        var blocks: [CardBlock] = []
        var skipped = count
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
            case .toggle, .slider, .stepper, .choice, .field: open.append(.input(node))
            case .disclosure(let title, let isOpen, let children):
                let key = planner.foldKey(scope + title)
                open.append(.fold(
                    key: key, title: title, opensAtFirst: isOpen, planner.blocks(children, scope: key + "/")
                ))
            case .list(let isNumbered, let children):
                close()
                let list = planner.blocks(children, isList: true, scope: scope)
                blocks += isNumbered ? list.map { if case .rows(let rows) = $0 { .steps(rows) } else { $0 } } : list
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
                let inner = planner.blocks(children, skipping: count, scope: "\(scope)\(title ?? "")/")
                blocks.append(.part(title: title, count: count, inner))
            case .grid(let children):
                close()
                let cells = children.map { planner.blocks([$0], scope: scope) }.filter { !$0.isEmpty }
                if !cells.isEmpty { blocks.append(.cells(cells)) }
            case .split(let children):
                close()
                let parts = children.map { planner.blocks([$0], scope: scope) }.filter { !$0.isEmpty }
                if !parts.isEmpty { blocks.append(.split(parts)) }
            case .pages(let pages):
                close()
                blocks.append(.pages(pages.pages.map { planner.blocks($0, scope: scope) }))
            case .badge(let badge): add(facts: [badge])
            case .button(let button): add(buttons: [button])
            case .unknown(let children): for child in children { add(child, &planner) }
            // Only a choice has options.
            case .option: break
            case .count(let count) where count == skipped: skipped = nil
            case .text, .code, .diff, .progress, .image, .count, .divider, .cover, .course, .agenda, .people:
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
