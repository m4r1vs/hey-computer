import SwiftUI
import ViewerCards
import ViewerLook
import ViewerShared

/// What Computer asks, in the color that is for nothing else, with large answers.
///
/// On paper it is a solid tint. Over a desktop, or in the switcher, it is tinted glass.
public struct QuestionCard: View {
    /// In a list: which conversation asks, and since when.
    public struct Heading {
        let title: String
        let time: Text

        public init(title: String, time: Text) {
            self.title = title
            self.time = time
        }
    }

    let question: PendingQuestion
    var heading: Heading?
    let choices: [String]
    /// The answer that the keys are at.
    var chosen: Int?
    /// The answer that is on its way.
    var sent: String?
    var problem: String?
    /// The digits press the answers.
    var hasKeys = false
    let copy: SharedCopy
    /// Nil on paper.
    var glass: AnyView?
    /// In a list on glass, which has it already.
    var isInGlass = false
    let answer: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    private var violet: NeedsYouColors { .colors(scheme) }

    public init(
        question: PendingQuestion, heading: Heading? = nil, choices: [String], chosen: Int? = nil, sent: String? = nil,
        problem: String? = nil, hasKeys: Bool = false, copy: SharedCopy, glass: AnyView? = nil, isInGlass: Bool = false,
        answer: @escaping (String) -> Void
    ) {
        self.question = question
        self.heading = heading
        self.choices = choices
        self.chosen = chosen
        self.sent = sent
        self.problem = problem
        self.hasKeys = hasKeys
        self.copy = copy
        self.glass = glass
        self.isInGlass = isInGlass
        self.answer = answer
    }

    public var body: some View {
        Group {
            if let sent { answered(sent) } else { asked }
        }
        .background {
            let shape = RoundedRectangle(cornerRadius: radius)
            if sent != nil, glass == nil {
                shape.fill(.quinary)
            } else if let glass {
                glass
            } else {
                // It lets nothing through on a page, so that the question is read as easily as the text around it.
                shape.fill(isInGlass ? violet.row : violet.paper)
            }
        }
        .accessibilityElement(children: .contain)
    }

    private var radius: CGFloat { glass != nil ? SheetStack.radius : heading == nil ? 24 : 26 }

    private var asked: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let heading {
                HStack(spacing: 12) {
                    Text("?")
                        .font(.system(size: 15, weight: .heavy))
                        .foregroundStyle(violet.markInk)
                        .frame(width: 30, height: 30)
                        .background { Cookie(lobes: 9).fill(violet.mark) }
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(heading.title).font(.system(size: 15, weight: .semibold)).lineLimit(1)
                        label
                    }
                    Spacer(minLength: 0)
                    heading.time.font(.system(size: 13, weight: .medium)).monospacedDigit().opacity(0.7)
                }
                .padding(.bottom, 10)
            } else {
                label.padding(.bottom, 4)
            }
            Text(question.question)
                .font(.question(question.question))
                .lineSpacing(1)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            if !choices.isEmpty { answers.padding(.top, 16) }
            if let problem { Text(problem).font(.callout).foregroundStyle(Color.failure.forWords).padding(.top, 10) }
        }
        .foregroundStyle(glass == nil && !isInGlass ? AnyShapeStyle(violet.paperInk) : AnyShapeStyle(.primary))
        .padding(20)
        .padding(.bottom, glass == nil ? 0 : SheetStack.endRoom - 20)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var label: some View {
        Text(copy.turn.needsInput).font(.system(size: 12, weight: .semibold)).opacity(0.7)
    }

    /// Two short ones lie side by side, the first twice as wide if it is a yes. Others have a line each.
    private var answers: some View {
        ViewThatFits(in: .horizontal) {
            if choices.count <= 3 { AnswerRow(firstShare: question.isYesOrNo ? 2 : 1) { buttons } }
            VStack(spacing: 8) { buttons }
        }
    }

    private var buttons: some View {
        ForEach(choices.indices, id: \.self) { index in
            Button { answer(choices[index]) } label: {
                HStack(spacing: 9) {
                    Text(choices[index]).font(.system(size: 15, weight: .semibold)).multilineTextAlignment(.center)
                    if hasKeys, index < 9 { KeyChip(name: "\(index + 1)") }
                }
                .padding(.horizontal, 20)
                .padding(.vertical, 8)
                .frame(maxWidth: .infinity, minHeight: 44)
            }
            .buttonStyle(AnswerStyle(isMain: question.isYesOrNo && index == 0, isChosen: chosen == index))
        }
    }

    private func answered(_ text: String) -> some View {
        HStack(spacing: 10) {
            Image(systemName: "checkmark").font(.system(size: 13, weight: .bold)).foregroundStyle(.accentText)
            Text(text).font(.system(size: 15, weight: .semibold)).lineLimit(1)
        }
        .padding(.horizontal, 20)
        .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
    }
}

/// A circle with waves around it: in front of a conversation that asks, and turning, of one that runs.
public struct Cookie: Shape {
    let lobes: Int

    public init(lobes: Int) { self.lobes = lobes }

    public func path(in box: CGRect) -> Path {
        Path { path in
            path.addLines((0..<144).map { step in
                let angle = CGFloat(step) / 72 * .pi
                let radius = min(box.width, box.height) / 2 * (0.92 + 0.08 * cos(CGFloat(lobes) * angle))
                return CGPoint(x: box.midX + radius * sin(angle), y: box.midY - radius * cos(angle))
            })
            path.closeSubpath()
        }
    }
}

/// A key that does the same.
public struct KeyChip: View {
    let name: String

    public init(name: String) { self.name = name }

    public var body: some View {
        Text(name)
            .font(.system(size: 11, weight: .medium))
            .padding(.horizontal, 6)
            .frame(minWidth: 20, minHeight: 20)
            .background(.primary.opacity(0.12), in: .rect(cornerRadius: 6))
            .accessibilityHidden(true)
    }
}

private struct AnswerStyle: ButtonStyle {
    let isMain: Bool
    let isChosen: Bool
    @Environment(\.colorScheme) private var scheme

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .foregroundStyle(isMain ? AnyShapeStyle(NeedsYouColors.colors(scheme).markInk) : AnyShapeStyle(.primary))
            .background {
                // The color of the card and not the accent. The others are not the primary color, which glass makes too
                // faint to see.
                if isMain { Capsule().fill(NeedsYouColors.colors(scheme).mark) } else { Capsule().fill(scheme == .dark ? .white.opacity(0.14) : .black.opacity(0.09)) }
            }
            .overlay { if isChosen { Capsule().inset(by: -4).strokeBorder(.primary, lineWidth: 2) } }
            .contentShape(.capsule)
            .scaleEffect(configuration.isPressed ? 0.97 : 1)
            .animation(.spring(response: 0.25, dampingFraction: 0.7).speed(Motion.speed), value: configuration.isPressed)
    }
}

/// Buttons side by side over the whole width. It fits only if no word is broken.
private struct AnswerRow: Layout {
    /// How much of the width the first has for one part of each other.
    let firstShare: CGFloat
    private let spacing: CGFloat = 8

    private func widths(_ width: CGFloat, _ count: Int) -> [CGFloat] {
        let part = (width - spacing * CGFloat(count - 1)) / (firstShare + CGFloat(count - 1))
        return (0..<count).map { $0 == 0 ? part * firstShare : part }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard !subviews.isEmpty else { return .zero }
        let ideal = subviews.map { $0.sizeThatFits(.unspecified).width }
        // What each needs, at its share of the width.
        let needed = max(ideal[0] / firstShare, ideal.dropFirst().max() ?? 0) * (firstShare + CGFloat(subviews.count - 1))
            + spacing * CGFloat(subviews.count - 1)
        let width = proposal.width.map { $0.isFinite ? max($0, needed) : needed } ?? needed
        let height = zip(subviews, widths(width, subviews.count))
            .map { $0.sizeThatFits(.init(width: $1, height: nil)).height }.max() ?? 0
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX
        for (view, width) in zip(subviews, widths(bounds.width, subviews.count)) {
            view.place(at: CGPoint(x: x, y: bounds.minY), proposal: .init(width: width, height: bounds.height))
            x += width + spacing
        }
    }
}
