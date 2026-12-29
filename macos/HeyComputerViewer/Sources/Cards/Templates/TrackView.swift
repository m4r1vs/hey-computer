import SwiftUI
import ViewerShared

/// How far something has come: a line leaves another one, passes its stops and comes back to it. It
/// is drawn as far as it has come, and only hinted at from the first stop on that holds it up.
///
/// From left to right if all words have room below their stops, else from top to bottom, with the
/// words beside them.
struct TrackView: View {
    let track: CardNode.Track
    /// Of the tile it is drawn on, where the other line ends.
    var rim: CGFloat = 0

    var body: some View {
        ViewThatFits(in: .horizontal) {
            Across(track: track, rim: rim)
            Down(track: track)
        }
        .accessibilityElement(children: .combine)
    }
}

private enum Size {
    static let line: CGFloat = 3.5
    static let stop: CGFloat = 11
    static let gap: CGFloat = 4
}

// MARK: - From left to right

private struct Across: View {
    let track: CardNode.Track
    let rim: CGFloat
    @State private var width: CGFloat = 720

    var body: some View {
        let places = Places(width: width, count: track.stops.count)
        VStack(alignment: .leading, spacing: 0) {
            if let into = track.into {
                Above(center: places.joins) { Text(into).font(.callout).lineLimit(1).opacity(0.9) }.padding(.bottom, 4)
            }
            LineView(
                track: track, line: Line(from: places.leaves, to: places.joins, bend: places.bend, base: Size.stop, beside: Size.stop + 46, rim: rim),
                stops: places.stops
            )
            .frame(height: 46 + 2 * Size.stop)
            if !track.stops.isEmpty {
                Below(stops: track.stops.count) {
                    ForEach(track.stops.indices, id: \.self) { index in
                        VStack(spacing: 1) {
                            Text(track.stops[index].label).font(.callout).opacity(0.85)
                            Text(track.stops[index].value ?? " ").font(.callout.weight(.semibold))
                        }
                    }
                }
                .padding(.top, 9)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onGeometryChange(for: CGFloat.self, of: \.size.width) { width = $0 }
    }

    /// The narrower, the less room is left at both ends.
    struct Places {
        let leaves: CGFloat
        let joins: CGFloat
        let bend: CGFloat
        let each: CGFloat
        let stops: [CGFloat]

        init(width: CGFloat, count: Int) {
            let wide = min(max((width - 340) / 300, 0), 1), turn = 44 + 40 * wide
            leaves = CardMetrics.padding + 2 + 44 * wide
            joins = width - CardMetrics.padding - Size.stop - 24 * wide
            bend = turn - 15 - 13 * wide
            let first = leaves + turn, last = joins - turn
            let each = count > 1 ? (last - first) / CGFloat(count - 1) : last - first
            self.each = each
            stops = count == 1 ? [(first + last) / 2] : (0..<count).map { first + each * CGFloat($0) }
        }
    }

    /// Above the end of the line, but not nearer to the edge than all other words.
    private struct Above: Layout {
        let center: CGFloat

        func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
            let own = subviews[0].sizeThatFits(.unspecified)
            return CGSize(width: proposal.width.map { $0.isFinite ? $0 : own.width } ?? own.width, height: own.height)
        }

        func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
            let room = bounds.width - 2 * CardMetrics.padding, own = min(subviews[0].sizeThatFits(.unspecified).width, room)
            let end = min(center + own / 2, bounds.width - CardMetrics.padding)
            subviews[0].place(
                at: CGPoint(x: bounds.minX + end, y: bounds.minY), anchor: .topTrailing, proposal: ProposedViewSize(width: own, height: nil)
            )
        }
    }

    private struct Below: Layout {
        let stops: Int

        func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
            let sizes = subviews.map { $0.sizeThatFits(.unspecified) }, height = sizes.map(\.height).max() ?? 0
            if let width = proposal.width, width.isFinite { return CGSize(width: width, height: height) }
            // Asked what it needs, it says where the words begin to have room.
            let widest = (sizes.map(\.width).max() ?? 0) + 7
            let width = stride(from: CGFloat(300), to: 1_200, by: 4).first { Places(width: $0, count: stops).each >= widest }
            return CGSize(width: width ?? 1_200, height: height)
        }

        func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
            for (view, x) in zip(subviews, Places(width: bounds.width, count: stops).stops) {
                view.place(at: CGPoint(x: bounds.minX + x, y: bounds.minY), anchor: .top, proposal: .unspecified)
            }
        }
    }
}

// MARK: - From top to bottom

private struct Down: View {
    let track: CardNode.Track
    private let each: CGFloat = 38, bend: CGFloat = 40, turn: CGFloat = 54, beside: CGFloat = 40, lead: CGFloat = 16

    var body: some View {
        let stops = track.stops.indices.map { lead + turn + each * CGFloat($0) }
        let end = (stops.last ?? lead + turn) + turn
        ZStack(alignment: .topLeading) {
            LineView(track: track, line: Line(from: lead, to: end, bend: bend, base: Size.stop, beside: Size.stop + beside, isDown: true), stops: stops)
            // The words of all begin in one line, and so do the values.
            Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 14, verticalSpacing: 0) {
                ForEach(track.stops.indices, id: \.self) { index in
                    GridRow {
                        Text(track.stops[index].label).opacity(0.85)
                        Text(track.stops[index].value ?? "").fontWeight(.semibold)
                    }
                    .lineLimit(1)
                    .frame(height: each)
                }
            }
            .padding(.leading, 2 * Size.stop + beside + 12)
            .padding(.top, lead + turn - each / 2)
            if let into = track.into {
                Text(into).opacity(0.85).lineLimit(1)
                    .frame(height: 2 * Size.stop)
                    .padding(.leading, 2 * Size.stop + 12).padding(.top, end - Size.stop)
            }
        }
        .font(.body)
        .frame(height: end + Size.stop, alignment: .top)
        .padding(.horizontal, CardMetrics.padding)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

// MARK: - The line

private struct LineView: View {
    let track: CardNode.Track
    let line: Line
    /// Along the line.
    let stops: [CGFloat]
    @Environment(\.self) private var environment

    var body: some View {
        // Up to the first one that holds it up, that one included.
        let held = track.stops.firstIndex { ![.plain, .done, .warn].contains($0.state) }
        let isThrough = held == nil && (track.state == .done || track.state == .now)
        let reached = isThrough ? 1 : line.part(until: held.map { stops[$0] } ?? stops.last ?? line.from + line.bend + 40)
        ZStack(alignment: .topLeading) {
            ZStack(alignment: .topLeading) {
                Straight(line: line).stroke(.white.opacity(0.34), lineWidth: Size.line)
                if track.state == .done { Straight(line: line, from: line.to).stroke(.white, lineWidth: Size.line) }
                line.trim(from: reached, to: 1).stroke(.white.opacity(0.55), style: .init(lineWidth: Size.line, lineCap: .round, dash: [0.1, 9]))
                line.trim(from: 0, to: reached)
                    .stroke(.white, style: .init(lineWidth: Size.line, lineCap: .round, dash: track.isDraft ? [7, 8] : []))
                // Nothing runs through a stop, whatever is behind the line.
                ForEach(track.stops.indices, id: \.self) { index in
                    hole(track.stops[index].state == .plain ? 6 : Size.stop, at: line.beside(stops[index]))
                }
                hole(Size.stop, at: line.base(line.to))
            }
            .compositingGroup()
            ForEach(track.stops.indices, id: \.self) { index in
                mark(track.stops[index].state).at(line.beside(stops[index]))
            }
            end.at(line.base(line.to))
        }
    }

    private func hole(_ size: CGFloat, at point: CGPoint) -> some View {
        Circle().frame(width: 2 * (size + Size.gap), height: 2 * (size + Size.gap)).at(point).blendMode(.destinationOut)
    }

    @ViewBuilder private func mark(_ state: CardNode.StopState) -> some View {
        switch state {
        case .plain: Circle().fill(.white).frame(width: 12, height: 12)
        case .done: disc(.white, "checkmark", ProminentTint.color(in: environment))
        case .warn: disc(.white, "exclamationmark", ProminentTint.color(in: environment))
        case .bad: disc(.failure, "xmark", .white)
        case .now: ring(.white).overlay { Circle().fill(.white).frame(width: 9, height: 9) }
        case .open: ring(.white)
        }
    }

    @ViewBuilder private var end: some View {
        switch track.state {
        case .done: disc(.success, "checkmark", .white)
        case .now: ring(.success).overlay { Circle().fill(Color.success).frame(width: 10, height: 10) }
        case .bad: disc(.failure, "xmark", .white)
        case .open: ring(.white.opacity(0.6))
        }
    }

    private func ring(_ color: Color) -> some View {
        Circle().strokeBorder(color, lineWidth: 2.5).frame(width: 2 * Size.stop, height: 2 * Size.stop)
    }

    private func disc(_ color: Color, _ symbol: String, _ ink: Color) -> some View {
        // The theme can be as red or as green as what is on it, so those have a white edge.
        Circle().fill(color).strokeBorder(.white, lineWidth: 1.75).frame(width: 2 * Size.stop, height: 2 * Size.stop)
            .overlay { Image(systemName: symbol).font(.system(size: color == .white ? 11 : 9.5, weight: .bold)).foregroundStyle(ink) }
    }
}

private extension View {
    /// With its center there.
    func at(_ point: CGPoint) -> some View {
        // Without a size, it does not move or widen what is around.
        frame(width: 0, height: 0).offset(x: point.x, y: point.y)
    }
}

/// Away from the other line, along beside it, and back to it again.
private struct Line: Shape {
    let from: CGFloat
    let to: CGFloat
    let bend: CGFloat
    /// Where the other line is, and where this one, across.
    let base: CGFloat
    let beside: CGFloat
    var rim: CGFloat = 0
    var isDown = false

    func point(_ along: CGFloat, _ across: CGFloat) -> CGPoint { isDown ? CGPoint(x: across, y: along) : CGPoint(x: along, y: across) }
    func base(_ along: CGFloat) -> CGPoint { point(along, base) }
    func beside(_ along: CGFloat) -> CGPoint { point(along, beside) }

    func path(in rect: CGRect) -> Path {
        Path { path in
            path.move(to: base(from))
            path.addCurve(to: beside(from + bend), control1: base(from + bend * 0.55), control2: beside(from + bend * 0.45))
            path.addLine(to: beside(to - bend))
            path.addCurve(to: base(to), control1: beside(to - bend * 0.45), control2: base(to - bend * 0.55))
        }
    }

    /// The part of its length up to there, which is beside the other line.
    func part(until along: CGFloat) -> CGFloat {
        let bow = hypot(bend, beside - base) * 1.06, whole = 2 * bow + to - from - 2 * bend
        return min(1, max(0, (bow + along - from - bend) / whole))
    }
}

/// The other line, from rim to rim.
private struct Straight: Shape {
    let line: Line
    var from: CGFloat?

    func path(in rect: CGRect) -> Path {
        Path { path in
            path.move(to: line.base(from ?? line.rim))
            path.addLine(to: line.base(line.isDown ? line.to : rect.width - line.rim))
        }
    }
}
