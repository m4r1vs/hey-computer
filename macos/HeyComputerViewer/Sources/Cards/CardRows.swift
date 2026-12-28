import SwiftUI
import ViewerShared

/// Rows below each other, with a line between them.
struct RowsView: View {
    let rows: [CardRow]
    /// Of folds that stand on the card itself: closed parts of it.
    var areHeadings = false
    @Environment(\.isInRow) private var isInRow

    /// So that all titles begin in one line.
    private var hasIcons: Bool {
        rows.contains { if case .entry(let item, _, _, _) = $0 { EntryView.icon(of: item) != nil } else { false } }
    }

    /// So that all of them begin in one line too, whatever the stepper says.
    private var amountWidth: CGFloat? {
        rows.compactMap { if case .entry(let item, _, _, _) = $0 { item.portion } else { nil } }.map(AmountView.width).max()
    }

    var body: some View {
        let amountWidth = amountWidth
        // The steps of a row are a list too, but not one to look through.
        VStack(alignment: .leading, spacing: isInRow ? 3 : 0) {
            ForEach(rows.indices, id: \.self) { index in
                if index > 0, !isInRow { Hairline().padding(.leading, amountWidth == nil ? inset(rows[index]) : 0) }
                view(rows[index], amountWidth)
            }
        }
        // What is around has its own distance. Beside a list of amounts there is more to read, so it
        // keeps some of its own.
        .padding(.vertical, amountWidth == nil ? -padding : 0)
    }

    @ViewBuilder private func view(_ row: CardRow, _ amountWidth: CGFloat?) -> some View {
        switch row {
        case .input(let input):
            // Controls are higher than words. With less around them, their rows are as high.
            InputView(input: input).frame(minHeight: CardMetrics.controlHeight).padding(.vertical, max(0, padding - 3))
        case .entry(let item, let facts, let body, let buttons):
            EntryView(item: item, facts: facts, blocks: body, buttons: buttons, hasIconColumn: hasIcons, amountWidth: amountWidth)
                .padding(.vertical, amountWidth == nil ? padding : max(0, padding - 3))
        case .fold(let key, let title, let opensAtFirst, let blocks):
            FoldView(key: key, title: title, opensAtFirst: opensAtFirst, blocks: blocks, isHeading: areHeadings, padding: padding)
        }
    }

    private var padding: CGFloat { isInRow ? 0 : CardMetrics.rowPadding }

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
    /// Of the column for the amounts, if any row around has one.
    var amountWidth: CGFloat?
    /// The one thing on the card that matters most, and what it says, as large as on the card itself.
    var isHighlight = false
    var more: [CardBlock] = []
    /// Something to do, whose words are to be read and not looked through.
    var isStep = false
    @Environment(\.card) private var card
    @Environment(\.isInRow) private var isInRow

    /// None beside a checkbox, as on the other hosts.
    static func icon(of item: CardNode.Item) -> Icon? { hasCheckbox(item) ? nil : item.icon }

    /// A warning on a card that begins with its picture is about all of it.
    private var isAlarm: Bool { item.icon == .warning && item.tone == .bad && !isInRow && card?.card.cover != nil }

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
                Image(systemName: isAlarm ? "exclamationmark.triangle.fill" : icon?.symbol ?? "circle")
                    .foregroundStyle(item.tone.symbolStyle)
                    .opacity(icon == nil ? 0 : 1)
                    .accessibilityHidden(true)
                    .frame(width: width)
            }
            if let amountWidth {
                AmountView(portion: item.portion).frame(width: amountWidth, alignment: .trailing)
                    .onTapGesture { if let isOn { isOn.wrappedValue.toggle() } }
            }
            VStack(alignment: .leading, spacing: 5) {
                TitleAndMeta {
                    VStack(alignment: .leading, spacing: 2) {
                        title.font(isInRow ? .callout : .body).lineSpacing(isStep ? 2.5 : 0)
                            .fontWeight(isHighlight || isAlarm || (isStep && item.subtitle != nil) ? .semibold : nil)
                            .foregroundStyle(isHighlight ? AnyShapeStyle(.accentText) : AnyShapeStyle(.primary))
                        if let subtitle = item.subtitle, !isStep {
                            Text(subtitle).font(.callout).foregroundStyle(.smallPrint)
                        }
                    }
                    // The amount says what it says.
                    if let meta = item.meta, item.portion.flatMap({ card?.text(of: $0) }) == nil { Text(meta).cardMeta() }
                }
                if isStep, let subtitle = item.subtitle { Text(subtitle).lineSpacing(2.5).padding(.top, -2) }
                if !facts.isEmpty { FactsView(badges: facts) }
                if !blocks.isEmpty {
                    BlocksView(blocks: blocks, spacing: 6).environment(\.isInRow, true).controlSize(.small)
                }
                if !more.isEmpty { BlocksView(blocks: more).padding(.top, 4) }
                if !buttons.isEmpty { ButtonsView(buttons: buttons, areInRow: true).controlSize(.small).padding(.top, 4) }
            }
        }
        .opacity(amountWidth != nil && isOn?.wrappedValue == true ? 0.45 : 1)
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

    /// What the tone says, where no icon carries its color, or where the icon of the row took the place of that of a
    /// warning, which has the color of an accent. And no badge says it.
    private var mark: Text {
        let icon = Self.icon(of: item)
        let isHidden = icon == nil || (item.tone == .warn && icon != .warning && !facts.contains { $0.tone == .warn })
        guard isHidden, let symbol = item.tone.symbol else { return Text(verbatim: "") }
        return Text(" \(Text(Image(systemName: symbol)).foregroundStyle(item.tone.symbolStyle))")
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
    let isHeading: Bool
    let padding: CGFloat
    @Environment(\.card) private var card

    var body: some View {
        let isOpen = Binding {
            card?.input.isOpen(key, atFirst: opensAtFirst) ?? opensAtFirst
        } set: {
            card?.input.setOpen(key, $0)
        }
        // The marked column of a course reaches over its top.
        let rim: CGFloat = if case .single(.course)? = blocks.first { 12 } else { 0 }
        DisclosureGroup(isExpanded: isOpen) { BlocksView(blocks: blocks).padding(.top, rim) } label: { Text(title) }
            .disclosureGroupStyle(FoldStyle(isHeading: isHeading, padding: padding))
    }
}

/// A full row, with the chevron at its end, or a heading, with the chevron beside it. The group
/// tells VoiceOver whether it is open.
private struct FoldStyle: DisclosureGroupStyle {
    let isHeading: Bool
    let padding: CGFloat

    func makeBody(configuration: Configuration) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                configuration.isExpanded.toggle()
            } label: {
                HStack(spacing: isHeading ? 7 : 12) {
                    configuration.label.font(isHeading ? .cardHeading : nil)
                    if !isHeading { Spacer(minLength: 0) }
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.smallPrint)
                        .rotationEffect(.degrees(configuration.isExpanded ? 90 : 0))
                }
                .padding(.vertical, padding)
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            if configuration.isExpanded {
                configuration.content.padding(.top, 4).padding(.bottom, max(padding, 4) + 3)
            }
        }
    }
}
