import AppKit
import SwiftUI

/// Where the blocks are in the floating prompt, which has no page around them: each run
/// of blocks between two cards lies on a sheet of its own, and a card is one itself.
public struct SheetStack: Equatable {
    /// The room of the text on a sheet, above and below.
    struct Padding: Equatable {
        var top: CGFloat
        var bottom: CGFloat
    }

    struct Item: Equatable {
        enum Kind { case card, text, line }

        var kind: Kind
        var gap: CGFloat
        var height: CGFloat
    }

    struct Sheet: Equatable {
        var blocks: Range<Int>
        var isCard: Bool
        var top: CGFloat
        var height: CGFloat
    }

    /// As between the answer and the composer.
    static let gap: CGFloat = 10
    /// That of a card.
    public static let radius: CGFloat = 30
    /// Of a sheet with nothing but a line of small print, as below a last card.
    static let slim = Padding(top: 10, bottom: 10)

    private(set) var tops: [CGFloat] = []
    private(set) var sheets: [Sheet] = []
    private(set) var height: CGFloat = 0

    /// From one card to the next.
    static func runs(of kinds: [Item.Kind]) -> [Range<Int>] {
        var runs: [Range<Int>] = []
        for index in kinds.indices {
            if let last = runs.last, kinds[index] != .card, kinds[index - 1] != .card {
                runs[runs.count - 1] = last.lowerBound..<index + 1
            } else {
                runs.append(index..<index + 1)
            }
        }
        return runs
    }

    init(_ items: [Item], padding: Padding) {
        tops.reserveCapacity(items.count)
        for run in Self.runs(of: items.map(\.kind)) {
            guard items[run].contains(where: { $0.height > 0 }) else {
                tops += run.map { _ in height }
                continue
            }
            let isCard = items[run.lowerBound].kind == .card
            let padding = isCard ? Padding(top: 0, bottom: 0) : items[run].allSatisfy { $0.kind == .line } ? Self.slim : padding
            let top = sheets.isEmpty ? 0 : height + Self.gap
            var y = top + padding.top
            for index in run {
                if index > run.lowerBound { y += items[index].gap }
                tops.append(y)
                y += items[index].height
            }
            height = y + padding.bottom
            sheets.append(Sheet(blocks: run, isCard: isCard, top: top, height: height - top))
        }
    }

    /// The part of a sheet that is drawn, however long it is: some more than one sees, so that no
    /// corner is in sight where it goes on.
    static func shown(_ sheet: Sheet, in visible: ClosedRange<CGFloat>) -> ClosedRange<CGFloat>? {
        let bottom = sheet.top + sheet.height
        guard sheet.height > 0, bottom > visible.lowerBound, sheet.top < visible.upperBound else { return nil }
        return max(sheet.top, visible.lowerBound - 2 * radius)...min(bottom, visible.upperBound + 2 * radius)
    }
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
    func show(_ frames: [CGRect], in area: CGRect = .zero) {
        guard frames != self.frames || area != self.area else { return }
        self.frames = frames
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
            let radius = min(SheetStack.radius, frame.width / 2, frame.height / 2)
            return CGPath(
                roundedRect: frame.offsetBy(dx: Self.margin, dy: Self.margin), cornerWidth: radius, cornerHeight: radius, transform: nil
            )
        }
        for (shadow, frame) in zip(shadows, frames) {
            let seen = frame.intersection(area)
            shadow.shadowOpacity = isDark ? 0.34 : 0.1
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
        case .card: .card
        case .footer, .steps(_, label: _, isOpen: false): .line
        default: .text
        }
    }
}
