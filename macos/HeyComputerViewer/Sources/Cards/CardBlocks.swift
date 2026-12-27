import SwiftUI
import ViewerShared

/// Blocks below each other.
struct BlocksView: View {
    let blocks: [CardBlock]
    var spacing = CardMetrics.between
    @Environment(\.card) private var card
    @Environment(\.isInRow) private var isInRow
    @Environment(\.isInGroup) private var isInGroup

    /// Without what has nothing to show, and without the lines that Computer drew
    /// beside what stands apart as it is.
    private var shown: [CardBlock] {
        let blocks = blocks.compactMap { $0.shown(in: card) }
        return blocks.indices.filter { index in
            guard case .single(.divider) = blocks[index] else { return true }
            return ![index - 1, index + 1].contains { blocks.indices.contains($0) && blocks[$0].standsApart }
        }
        .map { blocks[$0] }
    }

    var body: some View {
        let shown = shown
        VStack(alignment: .leading, spacing: 0) {
            ForEach(shown.indices, id: \.self) { index in
                view(shown[index]).padding(.top, index == 0 ? 0 : space(shown[index - 1], shown[index]))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func space(_ above: CardBlock, _ below: CardBlock) -> CGFloat {
        if above.isPart || below.isPart { return max(spacing, CardMetrics.betweenParts) }
        if case .buttons = below { return isInGroup ? spacing : max(spacing, 16) }
        return spacing
    }

    @ViewBuilder private func view(_ block: CardBlock) -> some View {
        switch block {
        case .highlight(let item, let blocks): HighlightView(item: item, blocks: blocks)
        case .part(let title, let count, let blocks): PartView(title: title, count: count, blocks: blocks)
        case .rows(let rows): RowsView(rows: rows)
        case .cells(let cells):
            Tiles(spacing: 8) {
                ForEach(cells.indices, id: \.self) { index in TileView(blocks: cells[index]) }
            }
        case .facts(let badges): BadgesView(badges: badges)
        case .buttons(let buttons): ButtonsView(buttons: buttons).controlSize(isInRow ? .small : isInGroup ? .regular : .large)
        case .single(let node): SingleView(node: node)
        }
    }
}

private extension CardBlock {
    /// A card that is over has no buttons any more. What had only those is gone too, or
    /// it would be an empty box.
    @MainActor
    func shown(in card: CardScope?) -> CardBlock? {
        switch self {
        case .buttons(let buttons):
            return buttons.contains { card?.access($0.action) != .hidden } ? self : nil
        case .cells(let cells):
            let shown = cells.filter { $0.contains { $0.shown(in: card) != nil } }
            return shown.isEmpty ? nil : .cells(shown)
        case .part(_, let count, let blocks):
            return count != nil || blocks.isEmpty || blocks.contains { $0.shown(in: card) != nil } ? self : nil
        case .highlight, .rows, .facts, .single: return self
        }
    }

    var isPart: Bool { if case .part = self { true } else { false } }

    var standsApart: Bool {
        switch self {
        case .part, .rows, .cells, .highlight, .buttons: true
        case .facts, .single: false
        }
    }
}

struct PartView: View {
    let title: String?
    let count: CardNode.Count?
    let blocks: [CardBlock]

    var body: some View {
        VStack(alignment: .leading, spacing: CardMetrics.belowHeading) {
            if title != nil || count != nil {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    if let title { Text(title).font(.headline) }
                    Spacer(minLength: 0)
                    if let count { CountView(count: count) }
                }
            }
            BlocksView(blocks: blocks)
        }
    }
}

/// One cell of a grid.
struct TileView: View {
    let blocks: [CardBlock]

    var body: some View {
        if case .highlight(let item, let more)? = blocks.first, blocks.count == 1 {
            HighlightView(item: item, blocks: more, isTile: true)
        } else {
            BlocksView(blocks: blocks)
                .environment(\.isInGroup, true)
                .padding(12)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .groupFill()
        }
    }
}

/// The one thing on the card that matters most.
struct HighlightView: View {
    let item: CardNode.Item
    let blocks: [CardBlock]
    /// As high as those beside it.
    var isTile = false

    var body: some View {
        EntryView(item: item, facts: [], blocks: [], buttons: [], hasIconColumn: item.icon != nil, more: blocks)
            .padding(12)
            .frame(maxWidth: .infinity, maxHeight: isTile ? .infinity : nil, alignment: .topLeading)
            .groupFill(.tinted)
    }
}

/// The states of the card or of a part, each in a capsule.
struct BadgesView: View {
    let badges: [CardNode.Badge]

    var body: some View {
        Flow(spacing: 6) {
            ForEach(badges.indices, id: \.self) { index in
                badges[index].label
                    .font(.callout)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 4)
                    .background { fill(badges[index].tone) }
            }
        }
    }

    @ViewBuilder private func fill(_ tone: Tone) -> some View {
        if let color = tone.color {
            Capsule().fill(color.opacity(0.16))
        } else if tone == .accent {
            Capsule().fill(.tint.opacity(0.16))
        } else {
            Capsule().fill(.quaternary.opacity(0.6))
        }
    }
}

private extension CardNode.Badge {
    var label: Text {
        guard let symbol = icon?.symbol ?? tone.symbol else { return Text(text) }
        return Text("\(Text(Image(systemName: symbol)).foregroundStyle(tone.symbolStyle))  \(text)")
    }
}

/// The states of one row, in one line.
struct FactsView: View {
    let badges: [CardNode.Badge]

    var body: some View {
        badges.dropFirst().reduce(badges.first.map(text) ?? Text(verbatim: "")) { line, badge in
            Text("\(line)    \(text(badge))")
        }
        .font(.callout)
        .foregroundStyle(.smallPrint)
    }

    private func text(_ badge: CardNode.Badge) -> Text {
        guard let symbol = badge.icon?.symbol ?? badge.tone.symbol else { return Text(badge.text) }
        let image = Text(Image(systemName: symbol)).foregroundStyle(badge.tone.symbolStyle)
        // Without a color of its own it has that of the line.
        return Text("\(image) \(badge.tone.textColor.map { Text(badge.text).foregroundStyle($0) } ?? Text(badge.text))")
    }
}

struct SingleView: View {
    let node: CardNode

    var body: some View {
        switch node {
        case .text(let text, let role, let tone): words(text, role, tone)
        case .divider: Divider()
        case .count(let count): CountView(count: count)
        case .progress(let value, let max, let label):
            ProgressView(value: Double(min(value, max)), total: Double(Swift.max(max, 1))) {
                if let label { Text(label).font(.callout).monospacedDigit() }
            }
        case .image(let url, let alt, let aspect):
            ImageView(url: url, alt: alt, aspect: aspect)
        case .code(_, let lines): CodeView(lines: lines.map { DiffLine(op: .same, runs: $0) }, isDiff: false)
        case .diff(_, let lines): CodeView(lines: lines, isDiff: true)
        case .section, .row, .grid, .list, .item, .disclosure, .badge, .button, .toggle, .slider, .choice, .field,
             .option, .unknown:
            // `CardPlan` gives each of these a place of its own.
            EmptyView()
        }
    }

    @ViewBuilder private func words(_ text: String, _ role: TextRole, _ tone: Tone) -> some View {
        let words = HStack(alignment: .firstTextBaseline, spacing: 6) {
            if let symbol = tone.symbol {
                Image(systemName: symbol).foregroundStyle(tone.color ?? .secondary)
            }
            Text(text).textSelection(.enabled)
        }
        switch role {
        case .lead: words.font(.title3).lineSpacing(2)
        case .body: words
        case .note: words.font(.callout).foregroundStyle(.smallPrint)
        case .quote:
            words.foregroundStyle(.smallPrint)
                .padding(.leading, 11)
                .overlay(alignment: .leading) { Capsule().fill(.tertiary).frame(width: 3) }
        }
    }
}
