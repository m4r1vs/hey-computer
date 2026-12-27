import SwiftUI
import ViewerShared

/// Rows below each other. Inputs that follow each other share their columns.
struct RowsView: View {
    let rows: [CardRow]
    @Environment(\.isInRow) private var isInRow

    private enum Group {
        case inputs([CardNode])
        case row(CardRow)
    }

    private var groups: [Group] {
        rows.reduce(into: []) { groups, row in
            guard case .input(let input) = row else { return groups.append(.row(row)) }
            if case .inputs(let before)? = groups.last {
                groups[groups.count - 1] = .inputs(before + [input])
            } else {
                groups.append(.inputs([input]))
            }
        }
    }

    /// So that all titles begin in one line.
    private var hasIcons: Bool {
        rows.contains { if case .entry(let item, _, _, _) = $0 { item.icon != nil } else { false } }
    }

    var body: some View {
        let groups = groups
        // The steps of a row are a list too, but not one to look through.
        VStack(alignment: .leading, spacing: isInRow ? 3 : 8) {
            ForEach(groups.indices, id: \.self) { index in
                if index > 0, !isInRow { Divider().padding(.leading, inset(groups[index])) }
                switch groups[index] {
                case .inputs(let inputs): InputsView(inputs: inputs)
                case .row(.entry(let item, let facts, let body, let buttons)):
                    EntryView(item: item, facts: facts, blocks: body, buttons: buttons, hasIconColumn: hasIcons)
                case .row(.fold(let key, let title, let opensAtFirst, let blocks)):
                    FoldView(key: key, title: title, opensAtFirst: opensAtFirst, blocks: blocks)
                case .row(.input): EmptyView()
                }
            }
        }
    }

    private func inset(_ group: Group) -> CGFloat {
        guard case .row(.entry(let item, _, _, _)) = group else { return 0 }
        return (item.checked != nil ? EntryView.checkboxWidth + EntryView.spacing : 0)
            + (hasIcons ? EntryView.iconWidth + EntryView.spacing : 0)
    }
}

struct EntryView: View {
    static let checkboxWidth: CGFloat = 16
    static let iconWidth: CGFloat = 18
    static let spacing: CGFloat = 8

    let item: CardNode.Item
    let facts: [CardNode.Badge]
    let blocks: [CardBlock]
    let buttons: [CardNode.Button]
    let hasIconColumn: Bool
    @Environment(\.card) private var card
    @Environment(\.isInRow) private var isInRow

    private var isOn: Binding<Bool>? {
        guard item.name != nil, item.checked != nil else { return nil }
        let control = CardNode.item(item)
        return Binding {
            card?.value(control) == .tick(true)
        } set: {
            card?.change(.tick($0), of: control)
        }
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Self.spacing) {
            if let isOn {
                Toggle(item.title, isOn: isOn)
                    .toggleStyle(.checkbox)
                    .labelsHidden()
                    .disabled(card?.canChange(.item(item)) != true)
                    .frame(width: Self.checkboxWidth)
            }
            if hasIconColumn {
                Image(systemName: item.icon?.symbol ?? "circle")
                    .foregroundStyle(item.tone.color ?? .secondary)
                    .opacity(item.icon == nil ? 0 : 1)
                    .accessibilityHidden(true)
                    .frame(width: Self.iconWidth)
            }
            VStack(alignment: .leading, spacing: 4) {
                TitleAndMeta {
                    VStack(alignment: .leading, spacing: 2) {
                        title.font(isInRow ? .callout : .body)
                        if let subtitle = item.subtitle {
                            Text(subtitle).font(.callout).foregroundStyle(.secondary)
                        }
                    }
                    if item.meta != nil || facts.count == 1 {
                        VStack(alignment: .trailing, spacing: 2) {
                            if let meta = item.meta { Text(meta).cardMeta() }
                            if facts.count == 1 { StatusView(badge: facts[0]) }
                        }
                    }
                }
                if facts.count > 1 { FactsView(badges: facts) }
                BlocksView(blocks: blocks).environment(\.isInRow, true).controlSize(.small)
                if !buttons.isEmpty { ButtonsView(buttons: buttons).controlSize(.small).padding(.top, 4) }
            }
        }
    }

    @ViewBuilder private var title: some View {
        if let url = item.url, card?.access(.url(url)) == .ready {
            Button {
                card?.open(url)
            } label: {
                Text("\(Text(item.title))\(mark) \(Text(Image(systemName: "arrow.up.forward")).font(.caption).foregroundStyle(.secondary))")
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
        guard item.icon == nil, let symbol = item.tone.symbol else { return Text(verbatim: "") }
        return Text(" \(Text(Image(systemName: symbol)).foregroundStyle(item.tone.color ?? .secondary))")
    }
}

/// The one state of a row, below what is at its end.
struct StatusView: View {
    let badge: CardNode.Badge

    var body: some View {
        Text(badge.text).font(.callout.weight(.medium)).foregroundStyle(badge.tone.textColor ?? .secondary)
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
    @Environment(\.card) private var card

    var body: some View {
        DisclosureGroup(isExpanded: Binding {
            card?.input.isOpen(key, atFirst: opensAtFirst) ?? opensAtFirst
        } set: {
            card?.input.setOpen(key, $0)
        }) {
            VStack(alignment: .leading, spacing: 8) { BlocksView(blocks: blocks) }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, 6)
        } label: {
            Text(title)
        }
    }
}
