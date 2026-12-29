import AppKit
import SwiftUI
import ViewerShared

/// Two parts, the narrower first: beside each other where both have room for their words.
struct SplitView: View {
    let parts: [[CardBlock]]

    var body: some View {
        SplitLayout { ForEach(parts.indices, id: \.self) { BlocksView(blocks: parts[$0]) } }.environment(\.splitDepth, 1)
    }
}

private struct SplitLayout: Layout {
    private func gap(_ width: CGFloat) -> CGFloat { width < 600 ? 28 : 40 }

    private func widths(_ width: CGFloat, _ count: Int) -> [CGFloat]? {
        guard count == 2, width >= 500 else { return nil }
        let gap = gap(width), first = min(262, ((width - gap) * 0.46).rounded())
        return [first, width - gap - first]
    }

    private func heights(_ width: CGFloat, _ subviews: Subviews) -> [CGFloat] {
        let widths = widths(width, subviews.count)
        return subviews.enumerated().map { $1.sizeThatFits(ProposedViewSize(width: widths?[$0] ?? width, height: nil)).height }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width.map { $0.isFinite ? $0 : 720 } ?? 720
        let heights = heights(width, subviews)
        let isBeside = widths(width, subviews.count) != nil
        return CGSize(width: width, height: isBeside ? heights.max() ?? 0 : heights.reduce(0, +) + CGFloat(heights.count - 1) * 36)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let heights = heights(bounds.width, subviews), widths = widths(bounds.width, subviews.count)
        var at = bounds.origin
        for (index, view) in subviews.enumerated() {
            view.place(at: at, proposal: ProposedViewSize(width: widths?[index] ?? bounds.width, height: heights[index]))
            if let widths { at.x += widths[index] + gap(bounds.width) } else { at.y += heights[index] + 36 }
        }
    }
}

/// How much of its row there is, in front of its title.
struct AmountView: View {
    let portion: CardNode.Portion?
    @Environment(\.card) private var card

    private static let most: CGFloat = 120

    /// The widest that it can say.
    static func width(_ portion: CardNode.Portion) -> CGFloat {
        let size = NSFont.preferredFont(forTextStyle: .body).pointSize
        let bold = NSFont.monospacedDigitSystemFont(ofSize: size, weight: .semibold), plain = NSFont.systemFont(ofSize: size)
        let widths = portion.amounts.indices.compactMap { portion.text(at: $0) }.map { amount, unit in
            (amount as NSString).size(withAttributes: [.font: bold]).width
                + ((unit.map { "\u{A0}\($0)" } ?? "") as NSString).size(withAttributes: [.font: plain]).width
        }
        return min(most, (widths.max() ?? 0).rounded(.up) + 1)
    }

    var body: some View {
        if let (amount, unit) = portion.flatMap({ card?.text(of: $0) }) {
            Text("\(Text(amount).fontWeight(.semibold))\(Text(unit.map { "\u{A0}\($0)" } ?? "").foregroundStyle(.smallPrint))")
                .monospacedDigit()
                .multilineTextAlignment(.trailing)
        } else {
            // The titles of all rows begin in one line.
            Text(verbatim: "").accessibilityHidden(true)
        }
    }
}

extension CardScope {
    /// What it is now. None if it does not go as far as its stepper.
    func text(of portion: CardNode.Portion) -> (amount: String, unit: String?)? {
        portion.text(at: portion.of.map { card.steps(with: input.values(in: card))[$0] ?? 0 } ?? 0)
    }
}

/// Its text between a minus and a plus, and as wide for all of its values, or the plus would move
/// away from under the pointer.
struct StepperView: View {
    let stepper: CardNode.Stepper
    @Environment(\.card) private var card
    @ScaledMetric(relativeTo: .callout) private var height: CGFloat = 26

    var body: some View {
        let control = CardNode.stepper(stepper)
        let level = if case .level(let level)? = card?.value(control) { level } else { stepper.value }
        let canChange = card?.canChange(control) == true
        // Over is over, and only what it was is left to say. A lock goes away again.
        let isOver = card.map { $0.standing != .live } ?? false
        func set(_ level: Int) {
            if stepper.min <= level, level <= stepper.max { card?.change(.level(level), of: control) }
        }
        return HStack(spacing: 0) {
            if !isOver { button("minus", level > stepper.min) { set(level - 1) } }
            text(level, isOver ? [] : stepper.texts).padding(.horizontal, isOver ? 0 : 2)
            if !isOver { button("plus", level < stepper.max) { set(level + 1) } }
        }
        .background(.primary.opacity(isOver ? 0 : 0.08), in: .capsule)
        .opacity(canChange || isOver ? 1 : 0.5)
        .disabled(!canChange)
        .accessibilityRepresentation {
            Stepper(stepper.label) { set(level + 1) } onDecrement: { set(level - 1) }
                .accessibilityValue(stepper.text(level)).disabled(!canChange)
        }
    }

    private func text(_ level: Int, _ all: [String]) -> some View {
        ZStack {
            ForEach(Array(Set(all.map { String($0.map { $0.isNumber ? "0" : $0 }) })), id: \.self) { Text($0).hidden() }
            Text(stepper.text(level))
        }
        .font(.callout.weight(.medium)).monospacedDigit()
        // The buttons keep their size, and a long unit has what is left.
        .lineLimit(1).minimumScaleFactor(0.75)
    }

    private func button(_ symbol: String, _ isEnabled: Bool, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).font(.caption.weight(.bold)).foregroundStyle(.accentText)
                .frame(width: 28, height: height).contentShape(.capsule)
        }
        .buttonStyle(.plain)
        .buttonRepeatBehavior(.enabled)
        .opacity(isEnabled ? 1 : 0.35)
        .disabled(!isEnabled)
    }
}

/// What to do, one after the other: large numbers at the side, and room to read from a distance.
struct StepsView: View {
    let rows: [CardRow]

    private let number = DisplayFont.font(28, .regular, isNumber: true)

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            ForEach(rows.indices, id: \.self) { index in
                HStack(alignment: .firstTextBaseline, spacing: 14) {
                    OnItsLine(above: number.capHeight + 4) { Text("\(index + 1)").font(Font(number)).foregroundStyle(.accentText) }
                        .frame(width: rows.count > 9 ? 34 : 20, alignment: .leading)
                    if case .entry(let item, let facts, let body, let buttons) = rows[index] {
                        EntryView(item: item, facts: facts, blocks: body, buttons: buttons, hasIconColumn: false, isStep: true)
                    } else {
                        RowsView(rows: [rows[index]])
                    }
                }
            }
        }
    }
}
