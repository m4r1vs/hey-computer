import AppKit
import SwiftUI
import ViewerCards

/// Where the blocks are in the floating prompt, which has no page around them: what was asked is a
/// bubble at the right, and all of its answer, with the cards, lies on one sheet at the left.
public struct SheetStack: Equatable {
    /// The room of the text on a sheet, above and below.
    struct Padding: Equatable {
        var top: CGFloat
        var bottom: CGFloat
    }

    struct Item: Equatable {
        enum Kind { case prompt, card, text, line, question }

        var kind: Kind
        /// Those of one turn lie on one sheet.
        var turn = 0
        var gap: CGFloat
        var height: CGFloat

        /// It lies on a sheet of its own.
        var isAlone: Bool { kind == .prompt || kind == .question }
    }

    struct Sheet: Equatable {
        var blocks: Range<Int>
        var isPrompt: Bool
        var isQuestion = false
        var top: CGFloat
        var height: CGFloat
    }

    /// As between the answer and the composer.
    static let gap: CGFloat = ConversationView.composerGap
    /// From an answer to the next question.
    static let gapBetweenTurns: CGFloat = 24
    /// Of a card in the window too.
    public static let radius: CGFloat = 30
    /// Of what was asked: a line of it is a capsule.
    static let promptRadius: CGFloat = 20
    /// How far from the left edge of the composer an answer begins, and from its right one what was asked ends.
    static let inset: CGFloat = 12
    /// How much less wide than the composer an answer is.
    static let shift: CGFloat = 40
    /// From a text to a card on the same sheet, which has room of its own inside.
    static let gapAtCard: CGFloat = 10
    /// Below the end of the newest answer or question: the face of the composer stands in front of it there.
    static let endRoom: CGFloat = 36
    /// Of a sheet with nothing but a line of small print, as below a last card.
    static let slim = Padding(top: 10, bottom: 10)

    private(set) var tops: [CGFloat] = []
    private(set) var sheets: [Sheet] = []
    private(set) var height: CGFloat = 0

    static func runs(of items: [Item]) -> [Range<Int>] {
        var runs: [Range<Int>] = []
        for index in items.indices {
            if let last = runs.last, !items[index].isAlone, !items[index - 1].isAlone, items[index].turn == items[index - 1].turn {
                runs[runs.count - 1] = last.lowerBound..<index + 1
            } else {
                runs.append(index..<index + 1)
            }
        }
        return runs
    }

    init(_ items: [Item], padding: Padding) {
        tops.reserveCapacity(items.count)
        for run in Self.runs(of: items) {
            guard items[run].contains(where: { $0.height > 0 }) else {
                tops += run.map { _ in height }
                continue
            }
            let isPrompt = items[run.lowerBound].kind == .prompt
            var padding = items[run.lowerBound].isAlone ? Padding(top: 0, bottom: 0) : items[run].allSatisfy { $0.kind == .line } ? Self.slim : padding
            // A card has its own room at its edges.
            if items[run.lowerBound].kind == .card { padding.top = 0 }
            if items[run.upperBound - 1].kind == .card { padding.bottom = 0 }
            let isNextTurn = run.lowerBound > 0 && items[run.lowerBound].turn != items[run.lowerBound - 1].turn
            let top = sheets.isEmpty ? 0 : height + (isNextTurn ? Self.gapBetweenTurns : Self.gap)
            var y = top + padding.top
            for index in run {
                if index > run.lowerBound { y += Self.gap(above: items[index], below: items[index - 1]) }
                tops.append(y)
                y += items[index].height
            }
            height = y + padding.bottom
            sheets.append(Sheet(blocks: run, isPrompt: isPrompt, isQuestion: items[run.lowerBound].kind == .question, top: top, height: height - top))
        }
        // A question has it inside.
        guard let last = sheets.last, !last.isPrompt, !last.isQuestion else { return }
        let end = last.blocks.upperBound - 1
        let has = items[end].kind == .card ? CardMetrics.padding : height - tops[end] - items[end].height
        sheets[sheets.count - 1].height += Self.endRoom - has
        height += Self.endRoom - has
    }

    private static func gap(above item: Item, below last: Item) -> CGFloat {
        if item.kind == .line, last.kind == .card { return 0 }
        return item.kind == .card || last.kind == .card ? gapAtCard : item.gap
    }

    /// The part of a sheet that is drawn, however long it is: some more than one sees, so that no
    /// corner is in sight where it goes on.
    static func shown(_ sheet: Sheet, in visible: ClosedRange<CGFloat>) -> ClosedRange<CGFloat>? {
        let bottom = sheet.top + sheet.height
        guard sheet.height > 0, bottom > visible.lowerBound, sheet.top < visible.upperBound else { return nil }
        return max(sheet.top, visible.lowerBound - 2 * radius)...min(bottom, visible.upperBound + 2 * radius)
    }
}

/// What glass is for in a conversation without a page.
public enum SheetSurface {
    case answer
    /// What was asked. An answer can be below it.
    case bubble
    /// What Computer asks, which the reader is to see first.
    case question

    public var radius: CGFloat { self == .bubble ? SheetStack.promptRadius : SheetStack.radius }
}

/// One sheet of glass. The text on it is no part of it: that is above it, and has the clicks.
final class SheetView: NSHostingView<AnyView> {
    required init(rootView: AnyView) {
        super.init(rootView: AnyView(rootView.transaction { $0.animation = nil }.accessibilityHidden(true)))
        sizingOptions = []
        safeAreaRegions = []
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("never in a nib") }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

/// The shadows of the sheets and cards. They are not in the scroll view, which would cut them off
/// at its sides, and there are none below the glass, which would show them.
public final class SheetShadows: NSView {
    /// How far they reach.
    public static let margin: CGFloat = 40

    private var shadows: [CALayer] = []
    private let holes = CAShapeLayer()
    private(set) var frames: [CGRect] = []
    private var radius = SheetStack.radius
    /// All are whole without them.
    private var strengths: [Float] = []
    /// Where they fall: not from what fades out, or goes below the composer.
    private(set) var area = CGRect.zero

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        holes.fillRule = .evenOdd
        layer?.mask = holes
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("never in a nib") }

    override public var isFlipped: Bool { true }
    override public func hitTest(_ point: NSPoint) -> NSView? { nil }

    override public func setFrameSize(_ size: NSSize) {
        super.setFrameSize(size)
        draw()
    }

    override public func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        draw()
    }

    /// In the coordinates of the visible area.
    func show(_ frames: [CGRect], radius: CGFloat = SheetStack.radius, strengths: [Float] = [], in area: CGRect = .zero) {
        guard frames != self.frames || area != self.area || radius != self.radius || strengths != self.strengths else { return }
        self.strengths = strengths
        self.frames = frames
        self.radius = radius
        self.area = area
        draw()
    }

    private func draw() {
        guard let layer else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        while shadows.count < frames.count {
            let shadow = CALayer()
            shadow.shadowColor = .black
            shadow.shadowRadius = 20
            shadow.shadowOffset = CGSize(width: 0, height: 8)
            layer.addSublayer(shadow)
            shadows.append(shadow)
        }
        while shadows.count > frames.count { shadows.removeLast().removeFromSuperlayer() }
        let isDark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        let all = CGMutablePath(rect: bounds, transform: nil)
        func path(_ frame: CGRect) -> CGPath {
            let radius = min(radius, frame.width / 2, frame.height / 2)
            return CGPath(
                roundedRect: frame.offsetBy(dx: Self.margin, dy: Self.margin), cornerWidth: radius, cornerHeight: radius, transform: nil
            )
        }
        for (index, (shadow, frame)) in zip(shadows, frames).enumerated() {
            let seen = frame.intersection(area)
            shadow.shadowOpacity = (isDark ? 0.34 : 0.1) * (strengths.isEmpty ? 1 : strengths[index])
            shadow.shadowPath = seen.isEmpty ? nil : path(seen)
            shadow.isHidden = seen.isEmpty
            all.addPath(path(frame))
        }
        holes.frame = bounds
        holes.path = all
    }
}

extension ConversationBlock {
    var kind: SheetStack.Item.Kind {
        switch content {
        case .prompt: .prompt
        case .card: .card
        case .question: .question
        case .footer, .steps(_, label: _, isOpen: false): .line
        default: .text
        }
    }
}
