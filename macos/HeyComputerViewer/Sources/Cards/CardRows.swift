import SwiftUI
import ViewerShared

/// Rows below each other, with a line between them, and one fill for all of them.
struct RowsView: View {
    let rows: [CardRow]
    @Environment(\.isInRow) private var isInRow
    @Environment(\.isInGroup) private var isInGroup

    /// So that all titles begin in one line.
    private var hasIcons: Bool {
        rows.contains { if case .entry(let item, _, _, _) = $0 { EntryView.icon(of: item) != nil } else { false } }
    }

    var body: some View {
        // The steps of a row are a list too, but not one to look through.
        if isInRow {
            VStack(alignment: .leading, spacing: 3) { all }
        } else if isInGroup {
            VStack(alignment: .leading, spacing: 0) { all }
                // The group around has its own distance to its edge.
                .padding(.vertical, -CardMetrics.rowInset.top)
        } else {
            VStack(alignment: .leading, spacing: 0) { all }.environment(\.isInGroup, true).groupFill()
        }
    }

    private var all: some View {
        ForEach(rows.indices, id: \.self) { index in
            let row = rows[index]
            if index > 0, !isInRow {
                Divider()
                    .padding(.leading, inset(row) + side)
                    .padding(.trailing, side)
            }
            switch row {
            case .input(let input): InputView(input: input).padding(insets)
            case .entry(let item, let facts, let body, let buttons):
                EntryView(item: item, facts: facts, blocks: body, buttons: buttons, hasIconColumn: hasIcons).padding(insets)
            case .fold(let key, let title, let opensAtFirst, let blocks):
                FoldView(key: key, title: title, opensAtFirst: opensAtFirst, blocks: blocks, insets: insets)
            }
        }
    }

    private var side: CGFloat { isInGroup || isInRow ? 0 : CardMetrics.rowInset.leading }

    private var insets: EdgeInsets {
        guard !isInRow else { return EdgeInsets() }
        return EdgeInsets(top: CardMetrics.rowInset.top, leading: side, bottom: CardMetrics.rowInset.bottom, trailing: side)
    }

    private func inset(_ row: CardRow) -> CGFloat {
        guard case .entry(let item, _, _, _) = row else { return 0 }
        let width = EntryView.leadingWidth(of: item, hasIconColumn: hasIcons)
        return width == 0 ? 0 : width + EntryView.spacing
    }
}

struct EntryView: View {
    static let spacing: CGFloat = 10

    let item: CardNode.Item
    let facts: [CardNode.Badge]
    let blocks: [CardBlock]
    let buttons: [CardNode.Button]
    let hasIconColumn: Bool
    /// What a highlighted item says, as large as on the card itself.
    var more: [CardBlock] = []
    @Environment(\.card) private var card
    @Environment(\.isInRow) private var isInRow

    /// None beside a checkbox, as on the other hosts.
    static func icon(of item: CardNode.Item) -> Icon? { hasCheckbox(item) ? nil : item.icon }

    private static func hasCheckbox(_ item: CardNode.Item) -> Bool { item.name != nil && item.checked != nil }

    /// Of the checkbox, or of the icon: they share one column.
    static func leadingWidth(of item: CardNode.Item, hasIconColumn: Bool) -> CGFloat {
        hasIconColumn ? 20 : hasCheckbox(item) ? 16 : 0
    }

    private var isOn: Binding<Bool>? {
        guard Self.hasCheckbox(item) else { return nil }
        let control = CardNode.item(item)
        return Binding {
            card?.value(control) == .tick(true)
        } set: {
            card?.change(.tick($0), of: control)
        }
    }

    var body: some View {
        let width = Self.leadingWidth(of: item, hasIconColumn: hasIconColumn)
        HStack(alignment: .firstTextBaseline, spacing: Self.spacing) {
            if let isOn {
                Toggle(item.title, isOn: isOn)
                    .toggleStyle(.checkbox)
                    .labelsHidden()
                    .disabled(card?.canChange(.item(item)) != true)
                    .frame(width: width)
            } else if hasIconColumn {
                let icon = Self.icon(of: item)
                Image(systemName: icon?.symbol ?? "circle")
                    .foregroundStyle(item.tone.symbolStyle)
                    .opacity(icon == nil ? 0 : 1)
                    .accessibilityHidden(true)
                    .frame(width: width)
            }
            VStack(alignment: .leading, spacing: 4) {
                TitleAndMeta {
                    VStack(alignment: .leading, spacing: 2) {
                        title.font(isInRow ? .callout : .body)
                        if let subtitle = item.subtitle {
                            Text(subtitle).font(.callout).foregroundStyle(.smallPrint)
                        }
                    }
                    if let meta = item.meta { Text(meta).cardMeta() }
                }
                if !facts.isEmpty { FactsView(badges: facts) }
                if !blocks.isEmpty {
                    BlocksView(blocks: blocks, spacing: 6).environment(\.isInRow, true).controlSize(.small)
                }
                if !more.isEmpty { BlocksView(blocks: more).environment(\.isInGroup, true).padding(.top, 4) }
                if !buttons.isEmpty { ButtonsView(buttons: buttons).controlSize(.small).padding(.top, 4) }
            }
        }
    }

    @ViewBuilder private var title: some View {
        if let url = item.url, card?.access(.url(url)) == .ready {
            Button {
                card?.open(url)
            } label: {
                Text("\(Text(item.title))\(mark)\u{00A0}\(Text(Image(systemName: "arrow.up.forward")).font(.caption).foregroundStyle(.smallPrint))")
                    .multilineTextAlignment(.leading)
            }
            .buttonStyle(.plain)
            .pointerStyle(.link)
        } else {
            Text("\(Text(item.title))\(mark)")
                .onTapGesture {
                    if let isOn { isOn.wrappedValue.toggle() }
                }
        }
    }

    /// What the tone says, where no icon carries its color.
    private var mark: Text {
        guard Self.icon(of: item) == nil, let symbol = item.tone.symbol else { return Text(verbatim: "") }
        return Text(" \(Text(Image(systemName: symbol)).foregroundStyle(item.tone.color ?? .secondary))")
    }
}

extension EnvironmentValues {
    @Entry var isInRow = false
}

struct FoldView: View {
    let key: String
    let title: String
    let opensAtFirst: Bool
    let blocks: [CardBlock]
    let insets: EdgeInsets
    @Environment(\.card) private var card

    var body: some View {
        let isOpen = Binding {
            card?.input.isOpen(key, atFirst: opensAtFirst) ?? opensAtFirst
        } set: {
            card?.input.setOpen(key, $0)
        }
        DisclosureGroup(isExpanded: isOpen) { BlocksView(blocks: blocks) } label: { Text(title) }
            .disclosureGroupStyle(FoldStyle(insets: insets))
    }
}

/// A full row, with the chevron at its end. The group tells VoiceOver whether it is open.
private struct FoldStyle: DisclosureGroupStyle {
    let insets: EdgeInsets

    func makeBody(configuration: Configuration) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                configuration.isExpanded.toggle()
            } label: {
                HStack(spacing: 12) {
                    configuration.label
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.smallPrint)
                        .rotationEffect(.degrees(configuration.isExpanded ? 90 : 0))
                }
                .padding(insets)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            if configuration.isExpanded {
                configuration.content
                    .padding(EdgeInsets(top: 4, leading: insets.leading, bottom: max(insets.bottom, 4) + 3, trailing: insets.trailing))
            }
        }
    }
}
