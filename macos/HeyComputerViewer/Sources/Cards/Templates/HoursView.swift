import AppKit
import SwiftUI
import ViewerShared

/// Time from left to right, and what is planned as long as it takes: work is solid, what is private
/// is an outline, and what is free is left free. One row is a day, seven are a week.
struct HoursView: View {
    let hours: CardNode.Hours

    var body: some View {
        GeometryReader { room in
            let place = HoursPlace(hours: hours, width: room.size.width)
            VStack(alignment: .leading, spacing: 0) {
                if place.isWeek { Days(place: place) } else { Entries(place: place).accessibilityHidden(true) }
                Ticks(place: place).padding(.top, 7)
            }
        }
        .frame(height: HoursPlace.height(of: hours))
    }
}

private extension CardNode.Hours {
    /// What lies wholly before the first hour or after the last has no place on the axis.
    var withoutWhatIsOutside: Self {
        var hours = self
        // One without a length is there too.
        for row in rows.indices { hours.rows[row].spans = rows[row].spans.filter { $0.from < to && max($0.to, $0.from + 1) > from } }
        if let now, now < from || now > to { hours.now = nil }
        return hours
    }
}

/// Where everything is on a head of this width.
struct HoursPlace: Equatable {
    let hours: CardNode.Hours
    let width: CGFloat
    let rowHeight: CGFloat
    let dayWidth: CGFloat
    /// Of the names of the days, before the first hour.
    let labelWidth: CGFloat

    init(hours: CardNode.Hours, width: CGFloat) {
        self.hours = hours.withoutWhatIsOutside
        self.width = width
        rowHeight = Self.rowHeight(of: hours)
        dayWidth = hours.rows.map { Self.width($0.label ?? "", 13, .bold) }.max() ?? 0
        labelWidth = hours.rows.count > 1 ? dayWidth + 36 : 0
    }

    static let day = 1_440
    /// Of white words, which can still be read on the row that is chosen.
    static let quiet = 0.94
    static let chosen = 0.1

    var isWeek: Bool { hours.rows.count > 1 }
    var height: CGFloat { rowHeight * CGFloat(hours.rows.count) }
    private static func rowHeight(of hours: CardNode.Hours) -> CGFloat { hours.rows.count > 1 ? 30 : 58 }
    static func height(of hours: CardNode.Hours) -> CGFloat { rowHeight(of: hours) * CGFloat(hours.rows.count) + 27 }

    static func width(_ text: String, _ size: CGFloat, _ weight: NSFont.Weight) -> CGFloat {
        (text as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: size, weight: weight)]).width.rounded(.up)
    }

    func x(_ minute: Int) -> CGFloat {
        labelWidth + (width - labelWidth) * CGFloat(minute - hours.from) / CGFloat(max(hours.to - hours.from, 1))
    }
}

/// The days of a week, to choose one, whose entries the card then shows. It has the focus as a whole, as
/// a list has: without that, the Tab key reaches it only with the keyboard navigation of the system.
private struct Days: View {
    let place: HoursPlace
    @Environment(\.card) private var card
    @State private var hovered: Int?
    @FocusState private var isFocused: Bool

    var body: some View {
        // The card's own page can be about all of the days.
        let rows = place.hours.rows, shown = card.flatMap { $0.input.page(of: $0.card) }.flatMap { rows.indices.contains($0) ? $0 : nil }
        ZStack(alignment: .topLeading) {
            ForEach(rows.indices, id: \.self) { index in
                let light = index == shown ? HoursPlace.chosen : hovered == index ? 0.06 : 0
                RoundedRectangle(cornerRadius: 10).fill(.primary.opacity(light))
                    .frame(width: place.width + 16, height: place.rowHeight).offset(x: -8, y: CGFloat(index) * place.rowHeight)
                if index > 0 {
                    Hairline().opacity(0.7).frame(width: place.width).offset(y: CGFloat(index) * place.rowHeight)
                }
            }
            // It is the same for all of them, and its words take a while to measure.
            Entries(place: place).equatable().accessibilityHidden(true)
            // One below the other and not moved by an offset, which moves only what is drawn: the mouse on the
            // first one was on all of them.
            VStack(spacing: 0) { ForEach(rows.indices, id: \.self) { button($0, isShown: $0 == shown) } }
                .padding(.horizontal, -8)
            // For itself, as a click on a day must not take the keyboard from the composer.
            Color.clear.frame(width: place.width, height: place.height)
                .focusable(card?.card.pages != nil).focused($isFocused).focusEffectDisabled()
                .modifier(DayKeys(count: rows.count, shown: shown))
                .allowsHitTesting(false).accessibilityHidden(true)
            if isFocused {
                // Around the day from which the arrow keys go on, or all of them. The ring of the system has
                // a color of its own, which can be lost on this one, and stays behind when the day changes.
                RoundedRectangle(cornerRadius: 10).strokeBorder(.primary, lineWidth: 2)
                    .frame(width: place.width + 16, height: shown == nil ? place.height : place.rowHeight)
                    .offset(x: -8, y: CGFloat(shown ?? 0) * place.rowHeight)
                    .allowsHitTesting(false).accessibilityHidden(true)
            }
        }
    }

    private func button(_ index: Int, isShown: Bool) -> some View {
        let pages = card?.card.pages?.pages, canChoose = pages?.indices.contains(index) == true
        return Button {
            if let card { card.input.choose(row: index, of: card.card) }
        } label: {
            Color.clear.contentShape(.rect)
        }
        .buttonStyle(.plain)
        .focusable(false)
        .frame(width: place.width + 16, height: place.rowHeight)
        .disabled(!canChoose)
        .onHover { isOver in hovered = isOver && canChoose ? index : hovered == index ? nil : hovered }
        .accessibilityLabel(words(index, canChoose ? pages?[index] : nil))
        .accessibilityAddTraits(isShown ? .isSelected : [])
    }

    /// The whole name of the day is the heading of its page. Then what stands in its row, and what is on
    /// the page: an entry can have no block, and a day without any says that.
    private func words(_ index: Int, _ page: [CardNode]?) -> String {
        let row = place.hours.rows[index]
        var heading: String?, entries: [String] = [], texts: [String] = []
        func read(_ nodes: [CardNode]) {
            for node in nodes {
                switch node {
                case .section(let title, _): heading = heading ?? title
                case .agenda(let all): entries += all.filter { $0.look != .free }.map(\.title)
                case .text(let text, _, _): texts.append(text)
                default: break
                }
                read(node.children)
            }
        }
        read(page ?? [])
        if entries.isEmpty { entries = page == nil ? row.spans.compactMap(\.title) : texts }
        let panes = place.hours.panes.filter { $0.first <= index && index <= $0.last }.map(\.title)
        let name = heading ?? [row.label, row.note].compactMap(\.self).joined(separator: " ")
        // Entries can have the same name, and each is one.
        let beside = (panes + [row.aside].compactMap(\.self)).filter { !entries.contains($0) }
        return ([name] + beside + entries).joined(separator: ", ")
    }
}

private struct DayKeys: ViewModifier {
    let count: Int
    let shown: Int?
    @Environment(\.card) private var card

    func body(content: Content) -> some View {
        content
            .onKeyPress(keys: [.upArrow, .downArrow], phases: [.down, .repeat]) { press in
                guard press.modifiers.isDisjoint(with: [.command, .control, .option, .shift]), let card else { return .ignored }
                // A row that is shown already would give the card's own one back.
                let isUp = press.key == .upArrow, next = shown.map { $0 + (isUp ? -1 : 1) } ?? (isUp ? count - 1 : 0)
                if 0..<count ~= next { card.input.choose(row: next, of: card.card) }
                return .handled
            }
            .onKeyPress(keys: [.return, .space, KeyEquivalent("\u{3}")]) { _ in
                guard let card else { return .ignored }
                card.input.showOwnPage(of: card.card)
                return .handled
            }
    }
}

private struct Entries: View, Equatable {
    let place: HoursPlace

    private var hours: CardNode.Hours { place.hours }
    private var width: CGFloat { place.width }
    private var isWeek: Bool { place.isWeek }
    private var rowHeight: CGFloat { place.rowHeight }
    private var labelWidth: CGFloat { place.labelWidth }
    private func x(_ minute: Int) -> CGFloat { place.x(minute) }

    nonisolated static func == (a: Entries, b: Entries) -> Bool { a.place == b.place }

    var body: some View {
        ZStack(alignment: .topLeading) {
            ForEach(hours.panes.indices, id: \.self) { pane(hours.panes[$0], level($0)) }
            ForEach(hours.rows.indices, id: \.self) { row(hours.rows[$0], at: $0) }
            if let now = hours.now {
                // On an entry it would be white on white.
                mark(now, halo: 2).blendMode(.destinationOut)
                mark(now)
            }
        }
        .compositingGroup()
        .frame(width: width, height: place.height, alignment: .topLeading)
    }

    @ViewBuilder private func row(_ row: CardNode.Hours.Row, at index: Int) -> some View {
        let top = CGFloat(index) * rowHeight
        if let label = row.label {
            HStack(alignment: .firstTextBaseline, spacing: 5) {
                Text(label).font(.callout.weight(row.isToday ? .bold : .medium)).fixedSize().frame(width: place.dayWidth, alignment: .leading)
                if let note = row.note { Text(note).font(.callout).monospacedDigit().opacity(row.isToday ? 1 : HoursPlace.quiet) }
            }
            .frame(height: rowHeight).offset(y: top)
        }
        ForEach(row.spans.indices, id: \.self) { span(row.spans[$0], top) }
        let titles = titles(row, at: index)
        ForEach(titles.indices, id: \.self) { index in
            let title = titles[index]
            Text(title.text).font(.system(size: title.size, weight: .medium)).fixedSize()
                .opacity(title.isStrong ? 1 : HoursPlace.quiet)
                .position(x: title.x, y: top + title.y)
        }
    }

    // MARK: Entries

    @ViewBuilder private func span(_ span: CardNode.Hours.Span, _ top: CGFloat) -> some View {
        let place = place(span), y = top + place.minY
        let from = max(x(span.from), labelWidth), to = min(x(span.to), width)
        // Two after each other are two, also where there is no time between them.
        let own = max(to - from - 1.5, 3)
        if span.look == .way {
            // It leads into the entry that it is the way to.
            HStack(spacing: 0) {
                Circle().frame(width: 6, height: 6)
                Rectangle().frame(height: 2)
            }
            .opacity(span.isFaint ? 0.4 : 1)
            .frame(width: max(own + 1.5, 6), height: place.height).offset(x: from, y: y)
        } else {
            EntryShape(
                radius: isWeek ? 5 : 9, isCutAtStart: span.from < hours.from, isCutAtEnd: span.to > hours.to || span.isOpen
            )
            .drawn(span.look)
            .mask {
                if span.isOpen { LinearGradient(colors: [.black, .black, .clear], startPoint: .leading, endPoint: .trailing) } else { Rectangle().padding(-4) }
            }
            .frame(width: own, height: place.height)
            .opacity(span.isFaint ? 0.4 : 1)
            .offset(x: from, y: y)
        }
    }

    /// Where it is in its row.
    private func place(_ span: CardNode.Hours.Span) -> (minY: CGFloat, height: CGFloat) {
        // One in a longer one, such as a dentist in a trip, stands in it as in a frame.
        let isInside = !isWeek && span.lanes == 1 && hours.rows[0].spans.contains {
            $0 != span && $0.look != .free && $0.lanes == 1 && $0.from <= span.from && span.to <= $0.to
        }
        let inset: CGFloat = isWeek ? 5 : isInside ? 8 : 0, room = rowHeight - 2 * inset, lane = min(span.lane, span.lanes - 1)
        // A thin line is left also of one of many.
        let gap = min(isWeek ? 2 : 3, room / CGFloat(span.lanes) / 3), each = (room - CGFloat(span.lanes - 1) * gap) / CGFloat(span.lanes)
        return (inset + CGFloat(lane) * (each + gap), each)
    }

    /// How many panes before it have a day with it: it is that much smaller, and lies in them.
    private func level(_ order: Int) -> Int {
        let own = hours.panes[order]
        return hours.panes[..<order].count { $0.first <= own.last && own.first <= $0.last }
    }

    private func pane(_ pane: CardNode.Hours.Pane, _ level: Int) -> some View {
        let step = CGFloat(level) * 6, inset: CGFloat = (isWeek ? 2 : -7) + min(step / 2, 3)
        let height = CGFloat(pane.last - pane.first + 1) * rowHeight - 2 * inset
        return EntryShape(radius: isWeek ? 9 : 13, isCutAtTop: !pane.begins, isCutAtBottom: !pane.ends)
            .pane(pane.look)
            .frame(width: width - labelWidth + 4 - 2 * step, height: height)
            .offset(x: labelWidth - 4 + step, y: CGFloat(pane.first) * rowHeight + inset)
    }

    // MARK: Words where it is free

    private struct Title {
        let text: String
        let x: CGFloat
        let y: CGFloat
        let size: CGFloat
        let isStrong: Bool
    }

    /// How long something free is, and what an entry is called: as on a map, only where there is room.
    private func titles(_ row: CardNode.Hours.Row, at index: Int) -> [Title] {
        var titles: [Title] = []
        let middle = rowHeight / 2
        // In a lane that is less high than its words, those would stand on the ones of the next.
        func lane(_ span: CardNode.Hours.Span) -> Int? { span.lanes > 1 && place(span).height >= 15 ? span.lane : nil }
        var taken = row.spans.filter { $0.look != .free }.map { (x($0.from), x($0.to), lane($0)) }
        func isFree(_ from: CGFloat, _ to: CGFloat, _ lane: Int? = nil) -> Bool {
            from >= labelWidth && to <= width && !taken.contains { $0.0 < to && $0.1 > from && (lane == nil || $0.2 == nil || $0.2 == lane) }
        }
        if let now = hours.now, !isWeek || row.isToday { taken.append((x(now) - 4, x(now) + 4, nil)) }
        // What takes whole days says its name in the first of its rows that has room.
        var used: Set<Int> = []
        for (order, pane) in hours.panes.enumerated() {
            let own = HoursPlace.width(pane.title, 13, .semibold), from = labelWidth + (isWeek ? 9 : 10) + CGFloat(level(order)) * 6
            let first = hours.rows.indices.first { row in
                pane.first <= row && row <= pane.last && !used.contains(row) && !hours.rows[row].spans.contains { x($0.from) < from + own + 8 }
            }
            if let first { used.insert(first) }
            if first == index, isFree(from, from + own) {
                titles.append(Title(text: pane.title, x: from + own / 2, y: middle, size: 13, isStrong: true)); taken.append((from, from + own + 6, nil))
            }
        }
        for span in row.spans {
            guard let title = span.title else { continue }
            let place = place(span), y = place.minY + place.height / 2, lane = lane(span)
            if span.look == .free {
                let own = HoursPlace.width(title, 12, .medium)
                if own + 12 <= x(span.to) - x(span.from) { titles.append(Title(text: title, x: (x(span.from) + x(span.to)) / 2, y: middle, size: 12, isStrong: false)) }
            } else {
                let own = HoursPlace.width(title, 12, .semibold), end = x(span.to) + 6, start = x(span.from) - 7
                if isFree(end, end + own + 4, lane) {
                    titles.append(Title(text: title, x: end + own / 2, y: y, size: 12, isStrong: true)); taken.append((end, end + own + 6, lane))
                } else if isFree(start - own - 4, start, lane) {
                    titles.append(Title(text: title, x: start - own / 2, y: y, size: 12, isStrong: true)); taken.append((start - own - 6, start, lane))
                }
            }
        }
        if let aside = row.aside {
            let own = HoursPlace.width(aside, 12, .medium), end = width - 2
            if isFree(end - own - 6, end) {
                titles.append(Title(text: aside, x: end - own / 2, y: middle, size: 12, isStrong: false))
            } else if isFree(labelWidth, labelWidth + own + 8) {
                titles.append(Title(text: aside, x: labelWidth + 2 + own / 2, y: middle, size: 12, isStrong: false))
            }
        }
        return titles
    }

    // MARK: Hours

    private func mark(_ now: Int, halo: CGFloat = 0) -> some View {
        let row = isWeek ? hours.rows.firstIndex(where: \.isToday) ?? 0 : 0
        let height = isWeek ? rowHeight : rowHeight + 14
        return Capsule().fill(.primary).frame(width: 1.5 + 2 * halo, height: height)
            .overlay(alignment: .top) { Circle().fill(.primary).frame(width: 6 + 2 * halo, height: 6 + 2 * halo).offset(y: -3 - halo) }
            .offset(x: x(now) - 1 - halo, y: CGFloat(row) * rowHeight - (isWeek ? 0 : 10))
    }
}

private struct Ticks: View {
    let place: HoursPlace

    private var hours: CardNode.Hours { place.hours }
    private var width: CGFloat { place.width }
    private var isWeek: Bool { place.isWeek }
    private func x(_ minute: Int) -> CGFloat { place.x(minute) }

    var body: some View {
        let each = hours.ticks.count > 1 ? x(hours.ticks[1].at) - x(hours.ticks[0].at) : 60
        let room: CGFloat = (hours.ticks.map(\.text.count).max() ?? 0) > 3 ? 48 : 30
        let step = [1, 2, 3, 4, 6].first { each * CGFloat($0) >= room } ?? 8
        let now = hours.nowText != nil && !isWeek ? hours.now.map(x) : nil
        return ZStack(alignment: .topLeading) {
            if !isWeek { Hairline().frame(width: width) }
            if hours.to - hours.from > 2 * HoursPlace.day {
                ForEach(Array(stride(from: hours.from + HoursPlace.day, to: hours.to, by: HoursPlace.day)), id: \.self) { midnight in
                    Rectangle().fill(.primary.opacity(0.3)).frame(width: 0.5, height: 7).offset(x: x(midnight))
                }
            }
            ForEach(hours.ticks.indices.filter { $0 % step == 0 }, id: \.self) { index in
                let at = x(hours.ticks[index].at)
                if now.map({ abs($0 - at) > 30 }) != false {
                    Text(hours.ticks[index].text).font(.caption).opacity(HoursPlace.quiet).monospacedDigit().fixedSize()
                        .position(x: min(max(at, 8), width - 6), y: 13)
                }
            }
            if let now, let text = hours.nowText {
                Text(text).font(.caption.weight(.bold)).monospacedDigit().fixedSize().position(x: min(max(now, 14), width - 14), y: 13)
            }
        }
        .frame(height: 20, alignment: .topLeading)
        .accessibilityHidden(true)
    }
}

/// Round where it begins and ends, and straight where it goes on outside.
struct EntryShape: InsettableShape {
    var radius: CGFloat
    var isCutAtStart = false
    var isCutAtEnd = false
    var isCutAtTop = false
    var isCutAtBottom = false
    var inset: CGFloat = 0

    func inset(by amount: CGFloat) -> EntryShape {
        var shape = self
        shape.inset += amount
        return shape
    }

    func path(in rect: CGRect) -> Path {
        let rect = rect.insetBy(dx: inset, dy: inset), round = max(0, min(radius - inset, rect.width / 2, rect.height / 2))
        func corner(_ isCut: Bool) -> CGFloat { isCut ? 0 : round }
        return UnevenRoundedRectangle(
            topLeadingRadius: corner(isCutAtStart || isCutAtTop), bottomLeadingRadius: corner(isCutAtStart || isCutAtBottom),
            bottomTrailingRadius: corner(isCutAtEnd || isCutAtBottom), topTrailingRadius: corner(isCutAtEnd || isCutAtTop)
        ).path(in: rect)
    }
}

private extension EntryShape {
    @ViewBuilder func drawn(_ look: CardNode.Look) -> some View {
        switch look {
        case .solid: fill(.primary)
        case .free: Color.clear
        // Those that lie on a pane are seen before it.
        case .clear, .way: fill(.primary.opacity(0.1)).overlay { strokeBorder(.primary, lineWidth: 1.5) }
        }
    }

    /// What takes whole days is behind all others, which stand in it.
    func pane(_ look: CardNode.Look) -> some View {
        fill(.primary.opacity(look == .solid ? 0.2 : 0.08)).overlay { strokeBorder(.primary.opacity(0.55), lineWidth: 1) }
    }
}
