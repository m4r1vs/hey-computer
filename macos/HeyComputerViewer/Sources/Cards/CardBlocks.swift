import SwiftUI
import ViewerShared

/// Blocks below each other.
struct BlocksView: View {
    let blocks: [CardBlock]
    /// Directly in a card.
    var isTop = false

    /// A single input takes the buttons after it into its line, where they fit.
    private enum Line {
        case block(CardBlock)
        case inputAndButtons(CardNode, [CardNode.Button])
    }

    private var lines: [Line] {
        var lines: [Line] = []
        for block in blocks {
            if case .buttons(let buttons) = block, case .block(.rows(let rows))? = lines.last,
               rows.count == 1, case .input(let input) = rows[0] {
                lines[lines.count - 1] = .inputAndButtons(input, buttons)
            } else {
                lines.append(.block(block))
            }
        }
        return lines
    }

    var body: some View {
        let lines = lines
        ForEach(lines.indices, id: \.self) { index in
            switch lines[index] {
            case .inputAndButtons(let input, let buttons):
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        InputsView(inputs: [input])
                        Spacer(minLength: 16)
                        ButtonsView(buttons: buttons, isWrapping: false)
                    }
                    VStack(alignment: .leading, spacing: 10) {
                        InputsView(inputs: [input])
                        ButtonsView(buttons: buttons)
                    }
                }
            case .block(let block):
                if case .part = block, index > 0, !isApart(lines[index - 1]) { Divider() }
                view(block).padding(.top, index > 0 && isEnd(block, index, lines.count) ? 14 : 0)
            }
        }
    }

    /// Whether what comes after it needs no line to be told from it.
    private func isApart(_ line: Line) -> Bool {
        switch line {
        case .block(.highlight), .block(.single(.divider)): true
        default: false
        }
    }

    /// The buttons of the whole card, which do not belong to the part above them.
    private func isEnd(_ block: CardBlock, _ index: Int, _ count: Int) -> Bool {
        if case .buttons = block { isTop && index == count - 1 } else { false }
    }

    @ViewBuilder private func view(_ block: CardBlock) -> some View {
        switch block {
        case .highlight(let item, let blocks): HighlightView(item: item, blocks: blocks)
        case .part(let title, let count, let toggle, let blocks):
            PartView(title: title, count: count, toggle: toggle, blocks: blocks)
        case .rows(let rows): RowsView(rows: rows)
        case .cells(let cells):
            Columns(minWidth: 260, spacing: 28, lineSpacing: 26) {
                ForEach(cells.indices, id: \.self) { index in
                    VStack(alignment: .leading, spacing: 10) { BlocksView(blocks: cells[index]) }
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                }
            }
        case .facts(let badges): FactsView(badges: badges)
        case .buttons(let buttons): ButtonsView(buttons: buttons)
        case .single(let node): SingleView(node: node)
        }
    }
}

struct PartView: View {
    let title: String?
    let count: CardNode.Count?
    let toggle: CardNode.Toggle?
    let blocks: [CardBlock]

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if title != nil || count != nil {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    if let title { Text(title).font(.headline) }
                    Spacer(minLength: 0)
                    if let count { CountView(count: count) }
                    if let toggle { SwitchView(toggle: toggle, isInHeading: true) }
                }
            }
            VStack(alignment: .leading, spacing: 10) { BlocksView(blocks: blocks) }
        }
    }
}

struct HighlightView: View {
    let item: CardNode.Item
    let blocks: [CardBlock]
    @Environment(\.card) private var card

    @ViewBuilder private var title: some View {
        let words = item.icon.map { Text("\(Text(Image(systemName: $0.symbol))) \(item.title)") } ?? Text(item.title)
        if let url = item.url, card?.access(.url(url)) == .ready {
            Button { card?.open(url) } label: {
                Text("\(words) \(Text(Image(systemName: "arrow.up.forward")).font(.caption))").multilineTextAlignment(.leading)
            }
            .buttonStyle(.plain)
            .pointerStyle(.link)
        } else {
            words
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                title.font(.subheadline.weight(.semibold)).foregroundStyle(.tint)
                Spacer(minLength: 0)
                if let meta = item.meta { Text(meta).cardMeta() }
            }
            if let subtitle = item.subtitle { Text(subtitle).foregroundStyle(.secondary) }
            BlocksView(blocks: blocks)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.tint.opacity(0.14), in: .rect(cornerRadius: 8))
    }
}

struct FactsView: View {
    let badges: [CardNode.Badge]

    var body: some View {
        badges.dropFirst().reduce(badges.first.map(text) ?? Text(verbatim: "")) { line, badge in
            Text("\(line)  ·  \(text(badge))")
        }
        .font(.callout)
        .foregroundStyle(.secondary)
    }

    private func text(_ badge: CardNode.Badge) -> Text {
        guard let symbol = badge.icon?.symbol ?? badge.tone.symbol else { return Text(badge.text) }
        let image = Text(Image(systemName: symbol)).foregroundStyle(badge.tone.color ?? .secondary)
        return Text("\(image) \(badge.text)")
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
                .frame(maxWidth: aspect == .wide ? .infinity : aspect == .tall ? 200 : 260)
        case .code(_, let lines): CodeView(lines: lines.map { DiffLine(op: .same, runs: $0) }, isDiff: false)
        case .diff(_, let lines): CodeView(lines: lines, isDiff: true)
        case .field(let field): FieldView(field: field)
        case .section, .row, .grid, .list, .item, .disclosure, .badge, .button, .toggle, .slider, .choice, .option,
             .unknown:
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
        case .lead: words.font(.title3.weight(.medium))
        case .body: words
        case .note: words.font(.callout).foregroundStyle(.secondary)
        case .quote:
            words.foregroundStyle(.secondary)
                .padding(.leading, 11)
                .overlay(alignment: .leading) { Capsule().fill(.tertiary).frame(width: 3) }
        }
    }
}
