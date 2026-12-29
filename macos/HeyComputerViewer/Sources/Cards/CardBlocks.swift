import SwiftUI
import ViewerShared

extension Font {
    static let cardHeading = Font.title3.weight(.semibold)
}

/// Blocks below each other.
struct BlocksView: View {
    let blocks: [CardBlock]
    var spacing = CardMetrics.between
    /// All that the card has below its title.
    var isWholeCard = false
    @Environment(\.card) private var card
    @Environment(\.isInRow) private var isInRow
    @Environment(\.splitDepth) private var splitDepth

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
                let above = index == 0 ? nil : shown[index - 1]
                if let above, areOneList(above, shown[index]) { Hairline().padding(.top, CardMetrics.rowPadding) }
                view(shown[index]).padding(.top, space(above, shown[index]))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func space(_ above: CardBlock?, _ below: CardBlock) -> CGFloat {
        // A heading right below the title is one level down, and not its next line.
        guard let above else { return isWholeCard && hasHeading(below) ? 8 : 0 }
        if splitDepth > 1, hasHeading(above) || hasHeading(below) { return 22 }
        if hasHeading(above) || hasHeading(below) { return isInRow ? 16 : CardMetrics.betweenParts }
        if isInRow { return spacing }
        if above.isList, case .single(.course) = below { return CardMetrics.betweenGroups + 10 }
        if areOneList(above, below) { return CardMetrics.rowPadding }
        if above.isList || below.isList { return CardMetrics.betweenGroups }
        if case .buttons = below { return max(spacing, 16) }
        return spacing
    }

    /// Without a heading between them, two lists are one.
    private func areOneList(_ above: CardBlock, _ below: CardBlock) -> Bool {
        !isInRow && above.isList && below.isList && !hasHeading(above) && !hasHeading(below)
    }

    private func hasHeading(_ block: CardBlock) -> Bool {
        switch block {
        case .part: true
        case .cells(let cells), .split(let cells): cells.haveHeadings
        case .rows(let rows): isWholeCard && rows.areFolds
        case .highlight, .steps, .facts, .buttons, .single, .pages: false
        }
    }

    @ViewBuilder private func view(_ block: CardBlock) -> some View {
        switch block {
        case .highlight(let item, let blocks):
            EntryView(
                item: item, facts: [], blocks: [], buttons: [], hasIconColumn: item.icon != nil, isHighlight: true, more: blocks
            )
        case .part(let title, let count, let blocks): PartView(title: title, count: count, blocks: blocks)
        case .rows(let rows): RowsView(rows: rows, areHeadings: hasHeading(block))
        case .cells(let cells): TilesView(cells: cells)
        case .split(let parts): SplitView(parts: parts)
        case .pages(let pages): PagesView(pages: pages)
        case .steps(let rows): StepsView(rows: rows)
        case .facts(let badges): FactsView(badges: badges)
        case .buttons(let buttons): ButtonsView(buttons: buttons).controlSize(isInRow ? .small : .large)
        case .single(let node): SingleView(node: node)
        }
    }
}

private extension [CardRow] {
    var areFolds: Bool { allSatisfy { if case .fold = $0 { true } else { false } } }
}

private extension [[CardBlock]] {
    var haveHeadings: Bool { contains { if case .part? = $0.first { true } else { false } } }
}

private extension CardBlock {
    /// A card that is over has no buttons any more. What had only those is gone too, or
    /// it would be an empty place.
    @MainActor
    func shown(in card: CardScope?) -> CardBlock? {
        switch self {
        case .buttons(let buttons):
            return buttons.contains { card?.access($0.action) != .hidden } ? self : nil
        case .cells(let cells):
            let shown = cells.filter { $0.contains { $0.shown(in: card) != nil } }
            return shown.isEmpty ? nil : .cells(shown)
        case .split(let parts):
            let shown = parts.filter { $0.contains { $0.shown(in: card) != nil } }
            return shown.isEmpty ? nil : .split(shown)
        case .part(_, let count, let blocks):
            return count != nil || blocks.isEmpty || blocks.contains { $0.shown(in: card) != nil } ? self : nil
        case .highlight, .rows, .steps, .facts, .single, .pages: return self
        }
    }

    var isList: Bool {
        switch self {
        case .rows, .steps, .cells: true
        case .part, .split, .highlight, .facts, .buttons, .single, .pages: false
        }
    }

    var standsApart: Bool {
        switch self {
        case .part, .rows, .steps, .cells, .split, .highlight, .buttons, .pages: true
        case .facts, .single: false
        }
    }
}

extension EnvironmentValues {
    /// How many parts are around, from a `split` on: 0 outside of one, 1 right in it.
    @Entry var splitDepth = 0
}

struct PartView: View {
    let title: String?
    let count: CardNode.Count?
    let blocks: [CardBlock]
    @Environment(\.splitDepth) private var splitDepth

    /// One that a part begins with is about all of it, and stands in its heading.
    private var stepper: CardNode.Stepper? {
        guard title != nil, case .rows(let rows)? = blocks.first, case .input(.stepper(let stepper))? = rows.first else { return nil }
        return stepper
    }

    private var rest: [CardBlock] {
        guard stepper != nil, case .rows(let rows)? = blocks.first else { return blocks }
        return (rows.count > 1 ? [.rows(Array(rows.dropFirst()))] : []) + blocks.dropFirst()
    }

    var body: some View {
        // The groups of one half of a card are below its heading, and small.
        let isSmall = splitDepth > 1
        VStack(alignment: .leading, spacing: isSmall ? 8 : CardMetrics.belowHeading) {
            if title != nil || count != nil {
                if let title, let stepper {
                    ViewThatFits(in: .horizontal) {
                        HStack(alignment: .firstTextBaseline, spacing: 0) {
                            heading(title, isSmall).fixedSize()
                            Spacer(minLength: 12)
                            end(stepper)
                        }
                        VStack(alignment: .leading, spacing: 8) {
                            heading(title, isSmall)
                            end(stepper)
                        }
                    }
                } else {
                    HStack(alignment: .firstTextBaseline, spacing: 12) {
                        if let title { heading(title, isSmall) }
                        Spacer(minLength: 0)
                        if let count { CountView(count: count) }
                    }
                }
            }
            BlocksView(blocks: rest).environment(\.splitDepth, splitDepth == 0 ? 0 : splitDepth + 1)
        }
    }

    private func heading(_ title: String, _ isSmall: Bool) -> some View {
        Text(title).font(isSmall ? .callout.weight(.medium) : .cardHeading)
            .foregroundStyle(isSmall ? AnyShapeStyle(.smallPrint) : AnyShapeStyle(.primary))
            .accessibilityAddTraits(.isHeader)
    }

    private func end(_ stepper: CardNode.Stepper) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            if let count { CountView(count: count) }
            StepperView(stepper: stepper)
        }
    }
}

/// The cells of a grid, with a line between those above each other.
private struct TilesView: View {
    let cells: [[CardBlock]]

    var body: some View {
        // With headings, each is a group, and those have space between them.
        let areGroups = cells.haveHeadings
        Tiles(spacing: 28, lineSpacing: areGroups ? CardMetrics.betweenParts : CardMetrics.betweenGroups) {
            ForEach(cells.indices, id: \.self) { index in BlocksView(blocks: cells[index]) }
            if !areGroups {
                ForEach(cells.indices.dropFirst(), id: \.self) { _ in Hairline().layoutValue(key: IsTileLine.self, value: true) }
            }
        }
    }
}

/// The states of the card, of a part or of a row. In capsules they would look like buttons.
struct FactsView: View {
    let badges: [CardNode.Badge]

    var body: some View {
        Flow(spacing: 16, lineSpacing: 5) {
            ForEach(badges.indices, id: \.self) { index in text(badges[index]) }
        }
        .font(.callout)
        .foregroundStyle(.smallPrint)
        .accessibilityElement(children: .combine)
    }

    /// Only a failure and a success have words in a color. In the accent, words are something to click on.
    private func text(_ badge: CardNode.Badge) -> Text {
        guard let symbol = badge.icon?.symbol ?? badge.tone.symbol else { return Text(badge.text) }
        let image = Text(Image(systemName: symbol)).foregroundStyle(badge.tone.symbolStyle)
        return Text("\(image) \(badge.tone.textColor.map { Text(badge.text).foregroundStyle($0) } ?? Text(badge.text))")
    }
}

struct SingleView: View {
    let node: CardNode

    var body: some View {
        switch node {
        case .text(let text, let role, let tone): words(text, role, tone)
        case .divider: Hairline()
        case .count(let count): CountView(count: count)
        case .progress(let value, let max, let label):
            ProgressView(value: Double(min(value, max)), total: Double(Swift.max(max, 1))) {
                if let label { Text(label).font(.callout).monospacedDigit() }
            }
        case .image(let url, let alt, let aspect):
            ImageView(url: url, alt: alt, aspect: aspect)
        case .code(_, let lines): CodeView(lines: lines.map { DiffLine(op: .same, runs: $0) }, isDiff: false)
        case .diff(_, let lines): CodeView(lines: lines, isDiff: true)
        case .course(let course): CourseView(course: course)
        case .agenda(let entries): AgendaView(entries: entries)
        case .people(let groups): PeopleView(groups: groups)
        // Only the first child of a card is on its picture.
        case .cover(let cover): FiguresView(figures: cover.figures)
        case .section, .row, .grid, .split, .list, .item, .disclosure, .badge, .button, .toggle, .slider, .stepper, .choice, .field,
             .option, .unknown, .pages:
            // `CardPlan` gives each of these a place of its own.
            EmptyView()
        }
    }

    @ViewBuilder private func words(_ text: String, _ role: TextRole, _ tone: Tone) -> some View {
        let words = HStack(alignment: .firstTextBaseline, spacing: 6) {
            if let symbol = tone.symbol {
                Image(systemName: symbol).foregroundStyle(tone.symbolStyle)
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
