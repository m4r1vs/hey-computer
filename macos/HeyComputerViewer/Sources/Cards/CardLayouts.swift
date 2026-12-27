import SwiftUI

/// Of a line in `Tiles`. There is one for each tile but the first.
struct IsTileLine: LayoutValueKey {
    static let defaultValue = false
}

/// Tiles of one width, as many in a line as there is room for without cutting their
/// words. One is not left alone in the last line if another number avoids that.
struct Tiles: Layout {
    let spacing: CGFloat
    let lineSpacing: CGFloat
    private static let widths: ClosedRange<CGFloat> = 128...280
    private static let most = 4

    /// Of `count` tiles, if there is room for `most` in a line.
    static func perLine(_ count: Int, most: Int) -> Int {
        let most = max(1, min(count, most))
        return (1...most).last { $0 == 1 || count % $0 != 1 } ?? 1
    }

    /// Each question about a view lays it out, and a card is asked often.
    struct Cache {
        var widest: CGFloat?
        var last: (room: CGFloat, places: Places)?
    }

    struct Places {
        var width: CGFloat
        var count: Int
        var heights: [CGFloat]
    }

    func makeCache(subviews: Subviews) -> Cache { Cache() }

    func updateCache(_ cache: inout Cache, subviews: Subviews) { cache = Cache() }

    private func arrange(_ width: CGFloat, _ subviews: Subviews, _ cache: inout Cache) -> Places {
        if let last = cache.last, last.room == width { return last.places }
        let subviews = subviews.filter { !$0[IsTileLine.self] }
        let widest = cache.widest ?? subviews.map { $0.sizeThatFits(.unspecified).width }.max() ?? 0
        cache.widest = widest
        let needed = min(max(widest.rounded(.up), Self.widths.lowerBound), Self.widths.upperBound)
        let room = width.isFinite ? Int((width + spacing) / (needed + spacing)) : Self.most
        let count = Self.perLine(subviews.count, most: min(room, Self.most))
        let each = width.isFinite ? max(0, (width - CGFloat(count - 1) * spacing) / CGFloat(count)) : needed
        let heights = stride(from: 0, to: subviews.count, by: count).map { start in
            subviews[start..<min(start + count, subviews.count)]
                .map { $0.sizeThatFits(ProposedViewSize(width: each, height: nil)).height }.max() ?? 0
        }
        let places = Places(width: each, count: count, heights: heights)
        cache.last = (width, places)
        return places
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) -> CGSize {
        let places = arrange(proposal.width ?? .infinity, subviews, &cache)
        return CGSize(
            width: proposal.width ?? CGFloat(places.count) * places.width + CGFloat(places.count - 1) * spacing,
            height: places.heights.reduce(0, +) + CGFloat(max(0, places.heights.count - 1)) * lineSpacing
        )
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) {
        let places = arrange(bounds.width, subviews, &cache)
        let width = places.width, count = places.count, heights = places.heights
        func top(_ line: Int) -> CGFloat { bounds.minY + heights[..<line].reduce(0, +) + CGFloat(line) * lineSpacing }
        for (index, view) in subviews.filter({ !$0[IsTileLine.self] }).enumerated() {
            view.place(
                at: CGPoint(x: bounds.minX + CGFloat(index % count) * (width + spacing), y: top(index / count)),
                proposal: ProposedViewSize(width: width, height: heights[index / count])
            )
        }
        // Above the first of each line of tiles. The others are not needed.
        for (index, view) in zip(1..., subviews.filter { $0[IsTileLine.self] }) {
            view.place(
                at: CGPoint(x: bounds.minX, y: top(index / count) - lineSpacing / 2),
                proposal: ProposedViewSize(width: index % count == 0 ? bounds.width : 0, height: nil)
            )
        }
    }
}

/// A label, and at the end of its line what it is about. The controls of all rows
/// begin in one line. Where the line is short, a control can go below its label, and
/// it does so if the label would take many lines beside it.
struct LabeledRow: Layout {
    /// The least width of a line that holds both.
    var minWidth: CGFloat = 0
    private let spacing: CGFloat = 16
    private let below: CGFloat = 6

    private func arrange(_ width: CGFloat, _ subviews: Subviews) -> (label: CGRect, control: CGRect, height: CGFloat) {
        func size(_ view: LayoutSubview, _ width: CGFloat) -> CGSize {
            view.sizeThatFits(ProposedViewSize(width: width, height: nil))
        }
        let controlWidth = min(340, (width * 0.6).rounded())
        let beside = size(subviews[0], width - controlWidth - spacing)
        if width < minWidth || beside.height > subviews[0].sizeThatFits(.unspecified).height * 2.5 {
            let label = size(subviews[0], width), control = size(subviews[1], width)
            return (
                CGRect(origin: .zero, size: label),
                CGRect(x: 0, y: label.height + below, width: width, height: control.height),
                label.height + below + control.height
            )
        }
        let label = beside, control = size(subviews[1], controlWidth)
        let height = max(label.height, control.height)
        return (
            CGRect(x: 0, y: (height - label.height) / 2, width: label.width, height: label.height),
            CGRect(x: width - controlWidth, y: (height - control.height) / 2, width: controlWidth, height: control.height),
            height
        )
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard subviews.count == 2 else { return .zero }
        let width = proposal.width.map { $0.isFinite ? $0 : 480 } ?? 480
        return CGSize(width: width, height: arrange(width, subviews).height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard subviews.count == 2 else { return }
        let places = arrange(bounds.width, subviews)
        for (view, place) in [(subviews[0], places.label), (subviews[1], places.control)] {
            view.place(
                at: CGPoint(x: bounds.minX + place.minX, y: bounds.minY + place.minY), proposal: ProposedViewSize(place.size)
            )
        }
    }
}

/// One view, as wide as it likes, or as there is room for. Asked what it likes, it says
/// `ideal` at most.
struct UpTo: Layout {
    var ideal = CGFloat.infinity

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let view = subviews.first else { return .zero }
        let width = min(view.sizeThatFits(.unspecified).width, proposal.width ?? ideal)
        return CGSize(width: width, height: view.sizeThatFits(ProposedViewSize(width: width, height: nil)).height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
    }
}

/// Side by side, going on in the next line where there is no room.
public struct Flow: Layout {
    let spacing: CGFloat
    let lineSpacing: CGFloat

    public init(spacing: CGFloat, lineSpacing: CGFloat? = nil) {
        self.spacing = spacing
        self.lineSpacing = lineSpacing ?? spacing
    }

    /// As wide as it likes, or as the line is, if that is less.
    private func size(_ view: LayoutSubview, _ width: CGFloat) -> CGSize {
        let own = view.sizeThatFits(.unspecified)
        return own.width <= width ? own : view.sizeThatFits(ProposedViewSize(width: width, height: nil))
    }

    private func lines(_ width: CGFloat, _ subviews: Subviews) -> [(range: Range<Int>, size: CGSize)] {
        var lines: [(range: Range<Int>, size: CGSize)] = []
        for (index, view) in subviews.enumerated() {
            let size = size(view, width)
            if let last = lines.last, last.size.width + spacing + size.width <= width {
                lines[lines.count - 1] = (
                    last.range.lowerBound..<(index + 1),
                    CGSize(width: last.size.width + spacing + size.width, height: max(last.size.height, size.height))
                )
            } else {
                lines.append((index..<(index + 1), size))
            }
        }
        return lines
    }

    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let lines = lines(proposal.width ?? .infinity, subviews)
        let width = lines.map(\.size.width).max() ?? 0
        return CGSize(
            width: width,
            height: lines.map(\.size.height).reduce(0, +) + CGFloat(max(0, lines.count - 1)) * lineSpacing
        )
    }

    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for (range, size) in lines(bounds.width, subviews) {
            var x = bounds.minX
            for index in range {
                let own = self.size(subviews[index], bounds.width)
                subviews[index].place(
                    at: CGPoint(x: x, y: y + (size.height - own.height) / 2), proposal: ProposedViewSize(own)
                )
                x += own.width + spacing
            }
            y += size.height + lineSpacing
        }
    }
}

/// A title, and at the end of its line something short. If that is not short, it
/// goes below, or the title would get no room.
struct TitleAndMeta: Layout {
    private let spacing: CGFloat = 12

    private func isBeside(_ meta: LayoutSubview, _ width: CGFloat) -> Bool {
        meta.sizeThatFits(.unspecified).width <= width * 0.42
    }

    private func titleWidth(_ width: CGFloat, _ meta: LayoutSubview) -> CGFloat {
        max(0, width - meta.sizeThatFits(.unspecified).width - spacing)
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let title = subviews.first else { return .zero }
        guard let width = proposal.width, width.isFinite else {
            let sizes = subviews.map { $0.sizeThatFits(.unspecified) }
            return CGSize(
                width: sizes.map(\.width).reduce(0, +) + CGFloat(sizes.count - 1) * spacing,
                height: sizes.map(\.height).max() ?? 0
            )
        }
        guard subviews.count > 1 else {
            return CGSize(width: width, height: title.sizeThatFits(ProposedViewSize(width: width, height: nil)).height)
        }
        let meta = subviews[1]
        if isBeside(meta, width) {
            let height = title.sizeThatFits(ProposedViewSize(width: titleWidth(width, meta), height: nil)).height
            return CGSize(width: width, height: max(height, meta.sizeThatFits(.unspecified).height))
        }
        let below = ProposedViewSize(width: width, height: nil)
        return CGSize(width: width, height: title.sizeThatFits(below).height + 2 + meta.sizeThatFits(below).height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard let title = subviews.first else { return }
        let whole = ProposedViewSize(width: bounds.width, height: nil)
        guard subviews.count > 1 else { return title.place(at: bounds.origin, proposal: whole) }
        let meta = subviews[1]
        if isBeside(meta, bounds.width) {
            let narrow = ProposedViewSize(width: titleWidth(bounds.width, meta), height: nil)
            title.place(at: bounds.origin, proposal: narrow)
            let drop = title.dimensions(in: narrow)[.firstTextBaseline] - meta.dimensions(in: .unspecified)[.firstTextBaseline]
            meta.place(at: CGPoint(x: bounds.maxX, y: bounds.minY + drop), anchor: .topTrailing, proposal: .unspecified)
        } else {
            title.place(at: bounds.origin, proposal: whole)
            meta.place(at: CGPoint(x: bounds.minX, y: bounds.minY + title.sizeThatFits(whole).height + 2), proposal: whole)
        }
    }

    func explicitAlignment(
        of guide: VerticalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) -> CGFloat? {
        guard guide == .firstTextBaseline, let title = subviews.first else { return nil }
        let width = subviews.count > 1 && isBeside(subviews[1], bounds.width) ? titleWidth(bounds.width, subviews[1]) : bounds.width
        return title.dimensions(in: ProposedViewSize(width: width, height: nil))[.firstTextBaseline]
    }
}

/// Of a picture in a `HeadlineLayout`.
struct IsCover: LayoutValueKey {
    static let defaultValue = false
}

/// The picture of what a card is about, its name, and the rest: all beside the
/// picture where there is room, else only the name.
struct HeadlineLayout: Layout {
    private func arrange(_ width: CGFloat, _ subviews: Subviews) -> (cover: CGFloat, places: [CGRect], height: CGFloat) {
        let hasCover = subviews.first?[IsCover.self] == true
        let isWide = width >= 480
        let cover: CGFloat = !hasCover ? 0 : isWide ? 180 : min(104, width * 0.34)
        let gap: CGFloat = hasCover ? (isWide ? 20 : 14) : 0
        let words = subviews.dropFirst(hasCover ? 1 : 0)
        guard let name = words.first, let rest = words.last else { return (0, [], 0) }
        func height(_ view: LayoutSubview, _ width: CGFloat) -> CGFloat {
            view.sizeThatFits(ProposedViewSize(width: width, height: nil)).height
        }
        let beside = max(0, width - cover - gap)
        let nameHeight = height(name, beside)
        let restWidth = isWide ? beside : width
        let restHeight = height(rest, restWidth)
        let between: CGFloat = restHeight > 0 ? 12 : 0
        // Beside a picture that is higher, the words are in its middle.
        let wordsHeight = isWide ? nameHeight + between + restHeight : nameHeight
        let top = max(0, (cover - wordsHeight) / 2)
        let restTop = isWide ? top + nameHeight + between : max(cover, nameHeight) + between
        var places = [
            CGRect(x: cover + gap, y: top, width: beside, height: nameHeight),
            CGRect(x: isWide ? cover + gap : 0, y: restTop, width: restWidth, height: restHeight),
        ]
        if hasCover { places.insert(CGRect(x: 0, y: 0, width: cover, height: cover), at: 0) }
        return (cover, places, max(cover, places.map(\.maxY).max() ?? 0))
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width.map { $0.isFinite ? $0 : 720 } ?? 720
        return CGSize(width: width, height: arrange(width, subviews).height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (view, place) in zip(subviews, arrange(bounds.width, subviews).places) {
            view.place(
                at: CGPoint(x: bounds.minX + place.minX, y: bounds.minY + place.minY), proposal: ProposedViewSize(place.size)
            )
        }
    }
}
