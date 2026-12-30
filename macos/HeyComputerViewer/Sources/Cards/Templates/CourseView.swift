import SwiftUI
import ViewerShared

/// How something goes along: a column for each point, and through all of them the range or the
/// line, and below it the band. All numbers of a point stand in its column. A click on one puts
/// its cover on the card.
struct CourseView: View {
    let course: CardNode.Course
    @Environment(\.card) private var card
    @State private var width: CGFloat = 676
    @State private var hovered: Int?

    private enum Height {
        static let label: CGFloat = 18
        static let sky: CGFloat = 40
        static let band: CGFloat = 28
        static let number: CGFloat = 16
        /// Of the marked column, above and below what is in it.
        static let rim: CGFloat = 12
    }

    var body: some View {
        let points = course.points
        let columns = Columns(course, width: width, marked: card.map { $0.input.marked(in: course, of: $0.card) } ?? course.current)
        let degrees = Degrees(course)
        let hasSky = points.contains { $0.sky != nil }
        let marked = Height.label + (hasSky ? Height.sky + 8 : 0) + (degrees.map { $0.height + 22 } ?? 0)
        VStack(alignment: .leading, spacing: 0) {
            InColumns(columns: columns, height: Height.label) { index in
                Text(points[index].label)
                    .font(.callout.weight(index == columns.marked ? .semibold : .medium))
                    .foregroundStyle(index == columns.marked ? AnyShapeStyle(.primary) : AnyShapeStyle(.smallPrint))
            }
            if hasSky {
                InColumns(columns: columns, height: Height.sky) { index in
                    if let sky = points[index].sky { SkyIcon(sky: sky, size: min(36, columns.each * CGFloat(columns.step) * 0.8)) }
                }
                .padding(.top, 8)
            }
            if let degrees {
                DegreesView(points: points, degrees: degrees, columns: columns).frame(height: degrees.height).padding(.top, 12).padding(.bottom, 12)
            }
            if points.contains(where: { $0.amount != nil || $0.amountText != nil }) {
                let amounts = points.map(\.amount), areSums = course.per.map { $0 == .day } ?? (degrees?.isRange != false)
                heading(course.amountLabel).padding(.top, 18)
                if !Band.isTooLittle(amounts, areSums: areSums) {
                    Band(amounts: amounts, areSums: areSums, columns: columns).frame(height: Height.band).padding(.top, 7)
                }
                InColumns(columns: columns, height: Height.number) { index in
                    let point = points[index]
                    number(point.amountText, isFaint: (point.amount ?? 0) == 0, isMarked: index == columns.marked)
                }
                .padding(.top, 5)
            }
            if points.contains(where: { $0.extra != nil }) {
                heading(course.extraLabel).padding(.top, 16)
                InColumns(columns: columns, height: Height.number) { index in
                    let point = points[index]
                    number(point.extra, isFaint: point.extra == nil, tone: point.tone, isMarked: index == columns.marked)
                }
                .padding(.top, 5)
            }
        }
        .background(alignment: .top) {
            marks(columns).frame(height: marked + 2 * Height.rim).padding(.top, -Height.rim)
        }
        .overlay(alignment: .leading) { buttons(columns).padding(.vertical, -Height.rim) }
        .onGeometryChange(for: CGFloat.self, of: \.size.width) { width = $0 }
    }

    @ViewBuilder private func heading(_ text: String?) -> some View {
        if let text {
            HStack(spacing: 8) {
                Text(text).font(.caption).foregroundStyle(.smallPrint).fixedSize(horizontal: false, vertical: true).layoutPriority(1)
                Hairline()
            }
        }
    }

    private func number(_ text: String?, isFaint: Bool, tone: Tone = .neutral, isMarked: Bool) -> some View {
        Text(text ?? "–").font(.callout.weight(tone == .neutral && !isMarked ? .regular : .semibold)).monospacedDigit()
            .foregroundStyle(tone.textColor.map(AnyShapeStyle.init) ?? AnyShapeStyle(.primary))
            .opacity(isFaint ? 0.45 : 1)
    }

    private func marks(_ columns: Columns) -> some View {
        let width = columns.markWidth
        return ZStack(alignment: .topLeading) {
            ForEach([columns.marked, hovered == columns.marked ? nil : hovered].compactMap(\.self), id: \.self) { index in
                RoundedRectangle(cornerRadius: 16)
                    .fill(.primary.opacity(index == columns.marked ? 0.075 : 0.035))
                    .frame(width: width)
                    .offset(x: columns.x(index) - width / 2)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    /// Only for the points that have words: an empty place that can be clicked is a riddle. Side by side and
    /// not moved by an offset, which moves only what is drawn: the mouse on the first one was on all of them.
    private func buttons(_ columns: Columns) -> some View {
        let shown = course.points.indices.filter(columns.hasWords)
        return HStack(spacing: 0) {
            ForEach(shown, id: \.self) { index in
                let point = course.points[index], place = columns.place(of: index)
                let canChoose = card?.card.cover != nil && (point.cover != nil || index == course.current)
                Button {
                    if let card { card.input.choose(index, in: course, of: card.card) }
                } label: {
                    Color.clear.contentShape(.rect)
                }
                .buttonStyle(.plain)
                .contentShape(.focusEffect, .rect(cornerRadius: 16))
                .frame(width: place.upperBound - place.lowerBound)
                .disabled(!canChoose)
                .onHover { isOver in hovered = isOver && canChoose ? index : hovered == index ? nil : hovered }
                .accessibilityLabel(words(point))
                .accessibilityAddTraits(index == columns.marked ? .isSelected : [])
            }
        }
        .padding(.leading, shown.first.map { columns.place(of: $0).lowerBound } ?? 0)
    }

    private func words(_ point: CardNode.Point) -> String {
        [
            point.label, point.cover?.title, point.high.map { "\(CardNode.Course.text(ofDegrees: $0))°" },
            point.low.map { "\(CardNode.Course.text(ofDegrees: $0))°" },
            point.amountText.map { [course.amountLabel, $0].compactMap(\.self).joined(separator: " ") },
            point.extra.map { [course.extraLabel, $0].compactMap(\.self).joined(separator: " ") },
        ].compactMap(\.self).joined(separator: ", ")
    }
}

/// Where the points of a course are: equal columns, but never so near to the edge that the words
/// of the first or the last would stand over it.
struct Columns: Equatable {
    let count: Int
    let width: CGFloat
    var marked: Int?
    /// The point that is marked at first.
    var current: Int?
    /// What the words of a point need.
    var least: CGFloat = 39

    private var inset: CGFloat { max(width / CGFloat(max(count, 1)) / 2, 20) }
    var each: CGFloat { count > 1 ? max(1, (width - 2 * inset) / CGFloat(count - 1)) : width }
    /// With many points only each second or third has its words, but all are drawn.
    var step: Int { max(1, Int((least / max(each, 1)).rounded(.up))) }

    func x(_ index: Int) -> CGFloat { count > 1 ? inset + CGFloat(index) * each : width / 2 }

    /// The marked one always has. Only points with words can be chosen, and all of them are as many steps
    /// from each other: so whichever is chosen, the others stay where they are.
    func hasWords(_ index: Int) -> Bool { index % step == (marked ?? current ?? 0) % step }

    /// What belongs to a point with words, up to that of the next one.
    func place(of index: Int) -> Range<CGFloat> {
        let half = each * CGFloat(step) / 2, x = x(index)
        return max(0, x - half)..<min(max(width, 1), x + half)
    }

    /// Where all points have words, two marks side by side do not touch.
    var markWidth: CGFloat { min(82, step == 1 ? each - 2 : 40) }
}

extension Columns {
    /// Two digits need less than the name of a day. As `least` in `assets/widgets.js`.
    init(_ course: CardNode.Course, width: CGFloat, marked: Int?) {
        let longest = course.points.map(\.label.count).max() ?? 0
        self.init(count: course.points.count, width: width, marked: marked, current: course.current, least: min(39, max(34, CGFloat(longest) * 7 + 4)))
    }
}

/// One line of what the points have.
private struct InColumns<Cell: View>: View {
    let columns: Columns
    let height: CGFloat
    @ViewBuilder let cell: (Int) -> Cell

    var body: some View {
        let width = columns.each * CGFloat(columns.step)
        // On top of the room and not in it: the columns are made for a width that was, and the only one
        // of a single point would never let the card be narrower again.
        Color.clear.frame(maxWidth: .infinity).frame(height: height).overlay(alignment: .leading) {
            ZStack(alignment: .leading) {
                ForEach((0..<columns.count).filter(columns.hasWords), id: \.self) { index in
                    cell(index)
                        .lineLimit(1).minimumScaleFactor(0.8)
                        .frame(width: width, height: height)
                        .offset(x: columns.x(index) - width / 2)
                }
            }
        }
        // The button of the point says it.
        .accessibilityHidden(true)
    }
}

extension AccentText {
    /// For what is drawn and not read: nearer to the accent itself, as 3 to 1 is enough there.
    static func mark(of accent: Color, isDark: Bool) -> Color {
        var environment = EnvironmentValues()
        environment.colorScheme = isDark ? .dark : .light
        environment.cardAccent = accent
        let ground = Color(white: isDark ? 0.2 : 0.88).resolve(in: environment).luminance
        let colors = (0...10).lazy.map { accent.mix(with: isDark ? .white : .black, by: Double($0) / 10, in: .device) }
        return colors.first {
            let own = $0.resolve(in: environment).luminance
            return (max(own, ground) + 0.05) / (min(own, ground) + 0.05) >= 3
        } ?? .primary
    }
}

/// From the coldest to the warmest of all points, and how high that is drawn.
struct Degrees: Equatable {
    /// The numbers above and below.
    static let number: CGFloat = 22

    let least: Double
    let most: Double
    let isRange: Bool
    /// One number for each point, and all of them nearly the same: a line through them would be a
    /// ruler, and say nothing.
    let isCalm: Bool

    /// None if no point has any.
    init?(_ course: CardNode.Course) {
        let all = course.points.flatMap { [$0.low, $0.high].compactMap(\.self) }
        guard let coldest = all.min(), let warmest = all.max() else { return nil }
        isRange = course.points.contains { $0.low != nil }
        isCalm = !isRange && warmest - coldest <= 1
        // Where little changes, it is to look like that.
        let missing = max(0, (isRange ? 5 : 4) - Double(warmest - coldest)) / 2
        (least, most) = (Double(coldest) - missing, Double(warmest) + missing)
    }

    var plot: CGFloat { isRange ? 64 : 50 }
    var height: CGFloat { isCalm ? Self.number : Self.number + plot + (isRange ? Self.number : 5) }

    /// How far down: 0 is the warmest.
    func part(_ degrees: Int) -> CGFloat { CGFloat((most - Double(degrees)) / (most - least)) }
    func y(_ degrees: Int) -> CGFloat { Self.number + plot * part(degrees) }
}

/// A groove for each day, from the coldest to the warmest of all, and in it what the day has of that:
/// the numbers stand at its ends and not at those of the bar, or a mild week would be small bars that
/// hang in much empty space. Or a line from hour to hour with a number above each. What is not known
/// is a gap in it. Where the hours are all the same, they are only their numbers.
private struct DegreesView: View {
    let points: [CardNode.Point]
    let degrees: Degrees
    let columns: Columns
    @Environment(\.cardAccent) private var accentColor
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let accent = AccentText.mark(of: accentColor, isDark: scheme == .dark)
        ZStack(alignment: .topLeading) {
            if degrees.isRange {
                ForEach(points.indices.filter(columns.hasWords), id: \.self) { range(points[$0], at: columns.x($0), accent) }
            } else if degrees.isCalm {
                ForEach(points.indices.filter(columns.hasWords), id: \.self) { index in
                    if let high = points[index].high {
                        text(high, .semibold).position(x: columns.x(index), y: degrees.height / 2)
                    } else {
                        nothing(at: columns.x(index))
                    }
                }
            } else {
                line(accent)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .accessibilityHidden(true)
    }

    @ViewBuilder private func range(_ point: CardNode.Point, at x: CGFloat, _ accent: Color) -> some View {
        let width: CGFloat = 8
        if let warmest = point.high ?? point.low, let coldest = point.low ?? point.high {
            // Its round ends are around the degrees, so that no difference is a dot, and still a day.
            let inner = degrees.plot - width, middle = Degrees.number + width / 2
            let top = middle + inner * degrees.part(warmest), bottom = middle + inner * degrees.part(coldest)
            Capsule().fill(.primary.opacity(0.09)).frame(width: width, height: degrees.plot).position(x: x, y: Degrees.number + degrees.plot / 2)
            Capsule().fill(accent).frame(width: width, height: bottom - top + width).position(x: x, y: (top + bottom) / 2)
            if let high = point.high { text(high, .semibold).position(x: x, y: Degrees.number - 12) }
            if let low = point.low { text(low, .regular).opacity(0.8).position(x: x, y: Degrees.number + degrees.plot + 12) }
        } else {
            nothing(at: x)
        }
    }

    private func nothing(at x: CGFloat) -> some View {
        Text("–").font(.body).opacity(0.45).position(x: x, y: degrees.height / 2)
    }

    /// Centered on its digits: the sign of the degree hangs over.
    private func text(_ value: Int, _ weight: Font.Weight) -> some View {
        Text(CardNode.Course.text(ofDegrees: value)).monospacedDigit()
            .overlay(alignment: .trailing) { Text("°").fixedSize().alignmentGuide(.trailing) { _ in 0 } }
            .font(.body.weight(weight))
            .fixedSize()
            .offset(x: -2)
    }

    private func line(_ accent: Color) -> some View {
        let places = points.indices.map { index in points[index].high.map { CGPoint(x: columns.x(index), y: degrees.y($0)) } }
        let runs = runs(places)
        return ZStack(alignment: .topLeading) {
            ForEach(runs, id: \.self) { run in
                Path.smooth(run.compactMap { places[$0] }).stroke(accent, style: StrokeStyle(lineWidth: 2.5, lineCap: .round, lineJoin: .round))
            }
            ForEach(points.indices, id: \.self) { index in
                if let place = places[index], let high = points[index].high {
                    // One without neighbours is in no line.
                    if columns.hasWords(index) || runs.contains(index..<index + 1) {
                        Circle().fill(accent).frame(width: 6, height: 6).position(place)
                    }
                    if columns.hasWords(index) { text(high, .semibold).position(x: place.x, y: place.y - 14) }
                } else if columns.hasWords(index) {
                    nothing(at: columns.x(index))
                }
            }
        }
    }
}

/// The parts of `values` without a gap.
func runs<Value>(_ values: [Value?]) -> [Range<Int>] {
    values.indices.reduce(into: []) { runs, index in
        guard values[index] != nil else { return }
        if let last = runs.last, last.upperBound == index {
            runs[runs.count - 1] = last.lowerBound..<index + 1
        } else {
            runs.append(index..<index + 1)
        }
    }
}

extension Path {
    /// Through all points, and never higher or lower than they are.
    static func smooth(_ points: [CGPoint]) -> Path {
        var path = Path()
        guard let first = points.first else { return path }
        path.move(to: first)
        guard points.count > 1 else { return path }
        let slopes = zip(points, points.dropFirst()).map { ($1.y - $0.y) / max($1.x - $0.x, 0.001) }
        var tangents = points.indices.map { index -> CGFloat in
            if index == 0 { return slopes[0] }
            if index == points.count - 1 { return slopes[slopes.count - 1] }
            let before = slopes[index - 1], after = slopes[index]
            return before * after <= 0 ? 0 : (before + after) / 2
        }
        for (index, slope) in slopes.enumerated() {
            if slope == 0 { tangents[index] = 0; tangents[index + 1] = 0; continue }
            let a = tangents[index] / slope, b = tangents[index + 1] / slope, sum = a * a + b * b
            if sum > 9 {
                let by = 3 / sum.squareRoot()
                tangents[index] = by * a * slope
                tangents[index + 1] = by * b * slope
            }
        }
        for index in 1..<points.count {
            let from = points[index - 1], to = points[index], third = (to.x - from.x) / 3
            path.addCurve(
                to: to, control1: CGPoint(x: from.x + third, y: from.y + tangents[index - 1] * third),
                control2: CGPoint(x: to.x - third, y: to.y - tangents[index] * third)
            )
        }
        return path
    }
}

/// How much of something there is: a column for each day, which has only its sum, and from hour
/// to hour water that rises and falls.
struct Band: View {
    /// In thousandths of its height.
    let amounts: [Int?]
    let areSums: Bool
    let columns: Columns
    @Environment(\.cardAccent) private var accentColor
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let accent = AccentText.mark(of: accentColor, isDark: scheme == .dark)
        GeometryReader { room in
            let height = room.size.height
            if areSums { sums(height, accent) } else { water(height, accent) }
        }
        .accessibilityHidden(true)
    }

    /// 1 mm in a day, whose full height is 10 mm or more (`FULL_DAY_MM` in `src/widget/kinds/weather.rs`).
    static let leastOfADay = 100
    /// 1 mm in an hour, whose full height is 4 mm or more (`FULL_HOUR_MM`). Less is a line that is nearly flat.
    static let leastOfAnHour = 250

    /// If no amount is as much as that, there is nothing to see but a line of dust. Nothing at all is
    /// something else.
    static func isTooLittle(_ amounts: [Int?], areSums: Bool) -> Bool {
        let most = amounts.compactMap(\.self).max() ?? 0
        return most > 0 && most < (areSums ? leastOfADay : leastOfAnHour)
    }

    /// Even a little can be seen.
    private func level(_ amount: Int, _ height: CGFloat) -> CGFloat {
        amount == 0 ? 0 : max(3, height * CGFloat(min(amount, 1000)) / 1000)
    }

    private func sums(_ height: CGFloat, _ accent: Color) -> some View {
        ForEach(amounts.indices, id: \.self) { index in
            if let amount = amounts[index] {
                let isDry = amount == 0, level = isDry ? 1.5 : level(amount, height), radius = isDry ? 1 : min(5, level)
                UnevenRoundedRectangle(topLeadingRadius: radius, bottomLeadingRadius: 1.5, bottomTrailingRadius: 1.5, topTrailingRadius: radius)
                    .fill(LinearGradient(
                        colors: [accent.opacity(isDry ? 0.3 : 0.92), accent.opacity(isDry ? 0.3 : 0.42)], startPoint: .top, endPoint: .bottom
                    ))
                    .frame(width: min(16, columns.each * 0.6), height: level)
                    .position(x: columns.x(index), y: height - level / 2)
            }
        }
    }

    private func water(_ height: CGFloat, _ accent: Color) -> some View {
        ForEach(runs(amounts), id: \.self) { run in
            let crest = crest(run, height)
            let last = crest.currentPoint ?? .zero
            Path { path in
                path.addPath(crest)
                path.addLine(to: CGPoint(x: last.x, y: height))
                path.addLine(to: CGPoint(x: crest.boundingRect.minX, y: height))
                path.closeSubpath()
            }
            .fill(LinearGradient(colors: [accent.opacity(0.5), accent.opacity(0.14)], startPoint: .top, endPoint: .bottom))
            crest.stroke(accent, style: StrokeStyle(lineWidth: 1.5, lineCap: .round, lineJoin: .round))
        }
    }

    /// Each hour is half a column to both sides, so also one alone has a width.
    private func crest(_ run: Range<Int>, _ height: CGFloat) -> Path {
        let tops = run.map { CGPoint(x: columns.x($0), y: height - level(amounts[$0] ?? 0, height)) }
        guard let first = tops.first, let last = tops.last else { return Path() }
        let start = CGPoint(x: max(0, first.x - columns.each / 2), y: first.y)
        let end = CGPoint(x: min(columns.width, last.x + columns.each / 2), y: last.y)
        return .smooth([start] + tops + [end])
    }
}
