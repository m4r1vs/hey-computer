import SwiftUI
import ViewerShared

/// The measures of a head that is a picture from rim to rim.
enum CoverMetrics {
    /// Around a picture that is a tile.
    static let rim: CGFloat = 8

    /// Of all that is picture, also of where it ends in the light of the card.
    static func height(_ width: CGFloat, holdsWords: Bool) -> CGFloat {
        holdsWords ? min(max(width * 0.45, 262), 316) : min(max(width * 0.56, 260), 392)
    }

    /// Over how much of its lower end the picture goes over into the light.
    static func fade(holdsWords: Bool) -> CGFloat { holdsWords ? 56 : 128 }
}

/// The head of a card: a picture from rim to rim, and what the card says first.
struct CoverView<Standing: View>: View {
    let cover: CardNode.Cover
    /// Those that can take its place. It is as high as the highest of all, so that nothing below it
    /// moves when another one does.
    let others: [CardNode.Cover]
    /// The address of the photo, if it has one.
    let photo: String?
    let picture: CardPicture?
    /// See `Crossfade`.
    let order: Int
    /// What has become of the card, beside its first words.
    @ViewBuilder let standing: Standing
    @Environment(\.card) private var card
    @Environment(\.colorScheme) private var scheme
    @Environment(\.isOnSheet) private var isOnSheet
    @Environment(\.accessibilityReduceMotion) private var isStill

    var body: some View {
        let fades = scheme == .dark && !isOnSheet, isTile = !fades || cover.hasArea
        VStack(alignment: .leading, spacing: 0) {
            if cover.isOnPicture {
                CoverSpace(holdsWords: true, isAsHighAsWords: isAsHighAsWords) {
                    VStack(alignment: .leading, spacing: 0) {
                        AsHighAsAll {
                            faded(Words(cover: cover, hasRoom: !isAsHighAsWords, standing: standing))
                            ForEach(Self.different(others, by: \.wordsShape), id: \.self) { Words(cover: $0, hasRoom: !isAsHighAsWords, standing: standing).hidden() }
                        }
                        .padding(.horizontal, CardMetrics.padding)
                        // They have a height, and the words the rest of it.
                        Group {
                            if let track = cover.track {
                                TrackView(track: track, rim: isTile ? CoverMetrics.rim : 1)
                            } else if let hours = cover.hours, cover.hasHours(in: card?.card) {
                                HoursView(hours: hours).padding(.horizontal, CardMetrics.padding)
                            }
                        }
                        .padding(.top, 24)
                        .layoutPriority(1)
                    }
                    .fixedSize(horizontal: false, vertical: isAsHighAsWords)
                    .padding(.top, 20)
                    .padding(.bottom, isOnCard ? 0 : isTile ? 24 : CoverMetrics.fade(holdsWords: true) - 14)
                    .foregroundStyle(cover.isBare ? AnyShapeStyle(.primary) : AnyShapeStyle(.white))
                    .environment(\.colorScheme, cover.isBare ? scheme : .dark)
                }
                .background { if !cover.isBare { head } }
            } else {
                let under: CGFloat = fades ? 52 : -20
                CoverSpace(holdsWords: false, under: under) {
                    // The scene that stands in for a photo is not what it was about.
                    PictureButton(url: photo ?? "", alt: cover.alt, image: picture?.url == photo ? picture?.image : nil) { Color.clear }
                }
                .background { head.padding(.bottom, -under) }
                Words(cover: cover, hasRoom: !isAsHighAsWords, standing: standing)
                    .padding(.horizontal, CardMetrics.padding)
            }
            let figures = Self.different(others.map(\.figures), by: { $0.map(\.shape) }).filter { !$0.isEmpty }
            if !cover.figures.isEmpty || !figures.isEmpty {
                AsHighAsAll {
                    // Where another day needs a line more, this one stands in the middle of the room.
                    faded(FiguresView(figures: cover.figures).frame(maxHeight: .infinity, alignment: .leading))
                    ForEach(figures, id: \.self) { FiguresView(figures: $0).hidden() }
                }
                .padding(.horizontal, CardMetrics.padding)
                .padding(.top, !cover.isOnPicture ? 24 : isTile || isOnCard ? 22 : 10)
            }
        }
    }

    /// Room for a picture is left only if there is one, or can be one.
    private var isAsHighAsWords: Bool { ([cover] + others).allSatisfy(\.isDrawn) }
    private var isOnCard: Bool { cover.isBare && isAsHighAsWords }

    private var head: some View {
        Crossfade(id: picture?.url, order: order) {
            CoverPicture(image: picture?.image, isScene: cover.isOnPicture, isDrawn: cover.isDrawn)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private func faded(_ content: some View) -> some View {
        ZStack(alignment: .topLeading) { content.id(cover).transition(.opacity) }
            .animation(isStill ? nil : .easeInOut(duration: 0.22), value: cover)
    }

    /// Of those that are as large, one is enough.
    private static func different<Part, Shape: Hashable>(_ parts: [Part], by shape: (Part) -> Shape) -> [Part] {
        var known: Set<Shape> = []
        return parts.filter { known.insert(shape($0)).inserted }
    }
}

private extension String {
    /// Digits are all as wide, in a list of figures.
    var shape: String { String(map { $0.isNumber ? "0" : $0 }) }
}

private extension CardNode.Figure {
    var shape: [String?] { [label, value.shape, unit] }
}

private extension CardNode.Cover {
    var wordsShape: [String?] { [over.map { _ in "" }, overNote.map { _ in "" }, figure?.shape, title, note?.shape, isDrawn ? "" : nil] }
}

/// The first is shown. The others only say how much room there has to be.
private struct AsHighAsAll: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width.map { $0.isFinite ? $0 : 720 } ?? 720
        let most = subviews.map { $0.sizeThatFits(ProposedViewSize(width: width, height: nil)).height }.max() ?? 0
        return CGSize(width: width, height: max(most, proposal.height.map { $0.isFinite ? $0 : 0 } ?? 0))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for view in subviews { view.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size)) }
    }
}

private struct Words<Standing: View>: View {
    let cover: CardNode.Cover
    /// For a picture, which this one may not have.
    let hasRoom: Bool
    let standing: Standing

    var body: some View {
        if cover.isOnPicture {
            onPicture
        } else {
            VStack(alignment: .leading, spacing: 6) {
                over
                title
                if let note = cover.note { Text(note).font(.title3).foregroundStyle(.smallPrint).padding(.top, 3) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var scales: [CGFloat] {
        if cover.hours != nil { return [1, 0.8, 0.62, 0.5] }
        return cover.isBare && hasRoom ? [1.5, 1.25, 1] : [1]
    }

    private var onPicture: some View {
        VStack(alignment: .leading, spacing: 0) {
            over
            Spacer(minLength: cover.hours != nil ? 20 : cover.figure != nil ? 8 : cover.isDrawn ? 14 : 8)
            if let figure = cover.figure {
                NumberAndWords(least: cover.hours == nil ? nil : 160) {
                    ViewThatFits(in: .horizontal) {
                        ForEach(scales, id: \.self) { Number(text: figure, scale: $0) }
                            .foregroundStyle(cover.isBare ? AnyShapeStyle(.accentText) : AnyShapeStyle(.white))
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        if let title = cover.title { Text(title).font(.title2.weight(.semibold)).accessibilityAddTraits(.isHeader) }
                        if let note = cover.note { Text(note).font(.body).opacity(0.88) }
                    }
                }
            } else {
                title
                if let note = cover.note { Text(note).font(.title3).opacity(0.88).padding(.top, 9) }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .shadow(color: .black.opacity(cover.isBare ? 0 : 0.28), radius: 9, y: 1)
    }

    private var over: some View {
        // On a narrow card the two are below each other.
        TitleAndMeta {
            if cover.over != nil || cover.overNote != nil {
                VStack(alignment: .leading, spacing: 1) {
                    if let over = cover.over {
                        // A line of somebody else's, which can be a long one. What stands large is ours.
                        Text(over).font(cover.figure == nil && cover.track == nil ? .subheadline.weight(.medium) : .title3.weight(.semibold))
                            .lineLimit(cover.track == nil ? nil : 3).help(cover.track == nil ? "" : over)
                    }
                    if let note = cover.overNote { Text(note).font(.callout).opacity(0.85) }
                }
                .foregroundStyle(cover.isBare ? AnyShapeStyle(.primary) : cover.isOnPicture ? AnyShapeStyle(.white) : AnyShapeStyle(.smallPrint))
            }
            if cover.isOnPicture, !cover.isBare { standing.opacity(0.88) } else { standing.foregroundStyle(.smallPrint) }
        }
    }

    /// As large as it can be without breaking a word.
    @ViewBuilder private var title: some View {
        if let title = cover.title { TitleView(title: title, most: cover.isDrawn ? 64 : cover.isOnPicture ? 54 : 42, isShort: cover.isDrawn).foregroundStyle(cover.isBare ? AnyShapeStyle(.accentText) : cover.isOnPicture ? AnyShapeStyle(.white) : AnyShapeStyle(.primary)) }
    }

    /// The sign of a degree is made for text, and too large beside a large number.
    private struct Number: View {
        let text: String
        let scale: CGFloat
        private let digitFont: NSFont
        private let minusFont: NSFont
        private let degreeFont: NSFont

        init(text: String, scale: CGFloat = 1) {
            self.text = text
            self.scale = scale
            digitFont = DisplayFont.font(116 * scale, .regular, isNumber: true)
            minusFont = DisplayFont.font(74 * scale, .regular)
            degreeFont = DisplayFont.font(66 * scale, .regular)
        }

        var body: some View {
            let isDegree = text.hasSuffix("°")
            let digits = isDegree ? String(text.dropLast()) : text
            let isBelowZero = digits.hasPrefix("-") || digits.hasPrefix("−")
            let height = digitFont.capHeight
            OnItsLine(above: height + 5 * scale, below: scale) {
                HStack(alignment: .firstTextBaseline, spacing: 0) {
                    // As large as the digits it would be a dash. It is at half their height.
                    if isBelowZero {
                        Text("−").font(Font(minusFont)).offset(y: 0.29 * minusFont.pointSize - height / 2).padding(.trailing, 5 * scale)
                    }
                    let parts = Self.parts(isBelowZero ? String(digits.dropFirst()) : digits)
                    ForEach(parts.indices, id: \.self) { index in
                        Text(parts[index]).font(Font(digitFont)).kerning(-3.5 * scale)
                            .offset(y: Self.isBetween(parts[index]) ? DisplayFont.middle(of: parts[index], digitFont) - height / 2 : 0)
                            .padding(.horizontal, parts[index] == "–" ? 3 * scale : 0)
                    }
                    // Its top is that of the digits.
                    if isDegree { Text("°").font(Font(degreeFont)).offset(y: degreeFont.capHeight - height) }
                }
                .lineLimit(1)
                .fixedSize()
            }
            // It is drawn in parts, and is one number.
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(text)
            // The room that most digits have at their side.
            .padding(.leading, -2 * scale)
        }

        /// The colon of a time and the dash from one day to another are made for small letters, and too low
        /// between digits of this size.
        private static func isBetween(_ part: String) -> Bool { part == ":" || part == "–" }

        private static func parts(_ digits: String) -> [String] {
            digits.reduce(into: []) { parts, sign in
                if let last = parts.last, !isBetween(last), !isBetween(String(sign)) {
                    parts[parts.count - 1] = last + String(sign)
                } else {
                    parts.append(String(sign))
                }
            }
        }
    }
}

struct TitleView: View {
    let title: String
    let most: CGFloat
    /// Smaller sooner than in two lines.
    var isShort = false

    var body: some View {
        ViewThatFits(in: .horizontal) {
            if isShort {
                // No size is in both lists: they are the names of the views too.
                ForEach([1, 0.92, 0.84, 0.76, 0.68, 0.62], id: \.self) { text((most * $0).rounded()).fixedSize() }
            }
            ForEach(isShort ? [0.6, 0.5, 0.42] : [1, 0.84, 0.72, 0.6, 0.5], id: \.self) { part in
                let size = (most * part).rounded()
                text(size).modifier(AsWideAsItsLongestWord(title: title, size: size, lines: part > 0.6 ? 2 : 3))
            }
            // If none fits, this one is taken, so it asks for no more than there is: it has as many
            // lines as it needs, and a word that is too wide is broken.
            text((most * (isShort ? 0.42 : 0.5)).rounded())
        }
        .accessibilityAddTraits(.isHeader)
    }

    private func text(_ size: CGFloat) -> some View {
        Text(title)
            .font(Font(DisplayFont.font(for: title, size, .bold))).kerning(-size * 0.01)
            // From the dots of an Ü to the tail of a g it is 1.14.
            .lineHeight(.multiple(factor: 1.15))
            .fixedSize(horizontal: false, vertical: true)
    }

    /// So that `ViewThatFits` takes a smaller size only where a word would be broken, or
    /// where the title would have more than two lines, or three small ones.
    private struct AsWideAsItsLongestWord: ViewModifier {
        let title: String
        let size: CGFloat
        let lines: CGFloat

        func body(content: Content) -> some View {
            LongestWord(least: CGFloat(title.count) * size * 0.5 / lines) {
                content
                VStack {
                    let font = Font(DisplayFont.font(for: title, size, .bold))
                    ForEach(Array(title.replacing("-", with: "- ").split(separator: " ").enumerated()), id: \.offset) { _, word in
                        Text(word).font(font).fixedSize()
                    }
                }
                .hidden().accessibilityHidden(true)
            }
        }
    }

    private struct LongestWord: Layout {
        let least: CGFloat

        func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
            let longest = max(least, subviews[1].sizeThatFits(.unspecified).width)
            guard let width = proposal.width, width.isFinite else {
                return CGSize(width: longest, height: subviews[0].sizeThatFits(ProposedViewSize(width: longest, height: nil)).height)
            }
            return CGSize(width: max(width, longest), height: subviews[0].sizeThatFits(ProposedViewSize(width: width, height: nil)).height)
        }

        func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
            subviews[0].place(at: bounds.origin, proposal: ProposedViewSize(width: bounds.width, height: nil))
            subviews[1].place(at: bounds.origin, proposal: .unspecified)
        }
    }
}

/// The large number, and what it means: beside it on its line where there is room, else below it.
private struct NumberAndWords: Layout {
    /// How much the words need to stand beside the number. Without it, the width of the card decides.
    var least: CGFloat?

    private func isBeside(_ width: CGFloat, _ subviews: Subviews) -> Bool {
        least.map { width - subviews[0].sizeThatFits(.unspecified).width - 18 >= $0 } ?? (width >= 470)
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width.map { $0.isFinite ? $0 : 720 } ?? 720
        let number = subviews[0].sizeThatFits(ProposedViewSize(width: width, height: nil))
        if isBeside(width, subviews) {
            let words = subviews[1].sizeThatFits(ProposedViewSize(width: width - number.width - 18, height: nil))
            return CGSize(width: width, height: max(number.height, words.height))
        }
        return CGSize(width: width, height: number.height + 12 + subviews[1].sizeThatFits(ProposedViewSize(width: width, height: nil)).height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let whole = ProposedViewSize(width: bounds.width, height: nil)
        let number = subviews[0].sizeThatFits(whole)
        if isBeside(bounds.width, subviews) {
            let room = ProposedViewSize(width: bounds.width - number.width - 18, height: nil)
            subviews[0].place(at: CGPoint(x: bounds.minX, y: bounds.maxY), anchor: .bottomLeading, proposal: whole)
            subviews[1].place(at: CGPoint(x: bounds.minX + number.width + 18, y: bounds.maxY + 3), anchor: .bottomLeading, proposal: room)
        } else {
            subviews[0].place(at: bounds.origin, proposal: whole)
            subviews[1].place(
                at: CGPoint(x: bounds.minX, y: bounds.minY + number.height + 12), proposal: ProposedViewSize(width: bounds.width, height: nil)
            )
        }
    }
}

/// As high as the picture of a cover, or as what stands on it, if that is more.
struct CoverSpace: Layout {
    let holdsWords: Bool
    /// How much of its end what follows lies on.
    var under: CGFloat = 0
    var isAsHighAsWords = false

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width.map { $0.isFinite ? $0 : 720 } ?? 720
        let least = CoverMetrics.height(width, holdsWords: holdsWords) - under
        guard holdsWords else { return CGSize(width: width, height: least) }
        let words = subviews.map { $0.sizeThatFits(ProposedViewSize(width: width, height: nil)).height }.max() ?? 0
        return CGSize(width: width, height: isAsHighAsWords ? words : max(least, words))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for view in subviews { view.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size)) }
    }
}

/// A new picture comes up on the one before, which stays until it is hidden: with both half
/// there, the ground would show through them.
struct Crossfade<Content: View>: View {
    static var duration: Double { 0.32 }

    let id: String?
    /// More than that of the one before.
    let order: Int
    @ViewBuilder let content: Content
    @Environment(\.accessibilityReduceMotion) private var isStill

    var body: some View {
        ZStack(alignment: .top) {
            content.id(id).zIndex(Double(order)).transition(.asymmetric(
                insertion: .opacity, removal: .opacity.animation(.linear(duration: 0.01).delay(Self.duration))
            ))
        }
        // Here and not around the change: a card never changes its height slowly.
        .animation(isStill ? nil : .easeInOut(duration: Self.duration), value: id)
    }
}

/// The picture of a cover. It ends in the light that is made of it, or stands in that as a tile.
struct CoverPicture: View {
    /// Without one, the head is a quiet one in the color of the theme.
    let image: NSImage?
    let isScene: Bool
    var isDrawn = false
    @Environment(\.colorScheme) private var scheme
    @Environment(\.isOnSheet) private var isOnSheet
    @Environment(\.self) private var environment

    /// Dark goes over into dark as if it were one. Into light it would be smoke, so there the
    /// picture has an edge, and the light of the card shows all around it. So has an area in one
    /// color, which is there to tell what is on it from what is below.
    var body: some View {
        GeometryReader { room in
            if scheme == .dark, !isDrawn, !isOnSheet {
                Color.clear.overlay { content(in: room.size) }.clipped()
                    .mask { fading(over: CoverMetrics.fade(holdsWords: isScene) / max(room.size.height, 1)) }
                    .clipShape(.rect(topLeadingRadius: CardMetrics.radius - 1, topTrailingRadius: CardMetrics.radius - 1))
                    .padding([.horizontal, .top], 1)
            } else {
                content(in: CGSize(width: room.size.width - 2 * CoverMetrics.rim, height: room.size.height - CoverMetrics.rim))
                    .clipShape(.rect(cornerRadius: CardMetrics.radius - CoverMetrics.rim))
                    .padding([.horizontal, .top], CoverMetrics.rim)
            }
        }
    }

    static func area(isDrawn: Bool, in environment: EnvironmentValues) -> [Color] {
        let color = ProminentTint.color(in: environment)
        guard isDrawn else { return [color.mix(with: .black, by: 0.12), color.mix(with: .black, by: 0.5)] }
        // On a dark card it has to be told from that at its dark end too.
        return [color.mix(with: .black, by: 0.05), color.mix(with: .black, by: environment.colorScheme == .dark ? 0.26 : 0.44)]
    }

    private func fading(over part: CGFloat) -> some View {
        // Eased at both ends, or the eye would see a line where it begins.
        LinearGradient(stops: (0...12).map { step in
            let along = Double(step) / 12
            return .init(color: .black.opacity(1 - along * along * (3 - 2 * along)), location: 1 - part * (1 - along))
        }, startPoint: .top, endPoint: .bottom)
    }

    @ViewBuilder private func content(in room: CGSize) -> some View {
        if let image {
            Color.clear.overlay(alignment: .topLeading) { picture(image, in: room) }.overlay { if isScene { scrim } }.clipped()
        } else if isScene || isDrawn {
            // For a photo there is only its room until it is there.
            // White words can be read on it, whatever the color.
            LinearGradient(colors: Self.area(isDrawn: isDrawn, in: environment), startPoint: .topTrailing, endPoint: .bottomLeading)
        }
    }

    /// What there is to see is at the right of a scene, and stays there on a narrow card. Of an
    /// upright photo it is seldom in the lower half.
    private func picture(_ image: NSImage, in room: CGSize) -> some View {
        let own = image.size, scale = max(room.width / max(own.width, 1), room.height / max(own.height, 1))
        let size = CGSize(width: own.width * scale, height: own.height * scale)
        let focus = isScene ? CGPoint(x: 0.72, y: 0.5) : CGPoint(x: 0.5, y: own.height > own.width ? 0.35 : 0.46)
        func offset(_ whole: CGFloat, _ room: CGFloat, _ focus: CGFloat) -> CGFloat {
            -min(max(whole * focus - room * (isScene ? focus : 0.5), 0), whole - room)
        }
        return Image(nsImage: image).resizable().interpolation(.high)
            .frame(width: size.width, height: size.height)
            .offset(x: offset(size.width, room.width, focus.x), y: offset(size.height, room.height, focus.y))
    }

    private var scrim: some View {
        ZStack {
            LinearGradient(colors: [.black.opacity(0.36), .black.opacity(0)], startPoint: .bottomLeading, endPoint: UnitPoint(x: 0.66, y: 0.2))
            LinearGradient(colors: [.black.opacity(0.3), .black.opacity(0)], startPoint: .bottom, endPoint: UnitPoint(x: 0.5, y: 0.5))
            LinearGradient(colors: [.black.opacity(0.26), .black.opacity(0)], startPoint: .topLeading, endPoint: UnitPoint(x: 0.34, y: 0.42))
        }
    }
}

/// A few numbers beside each other, each below the word for it.
struct FiguresView: View {
    let figures: [CardNode.Figure]

    var body: some View {
        FiguresLayout {
            ForEach(figures.indices, id: \.self) { index in
                let figure = figures[index]
                Text(figure.label).font(.callout).foregroundStyle(.smallPrint).accessibilityHidden(true)
                Text("\(Text(figure.value).font(.title3.weight(.semibold)))\(Text(figure.unit.map { "\u{A0}\($0)" } ?? "").font(.callout).foregroundStyle(.smallPrint))")
                    .monospacedDigit()
                    .accessibilityLabel([figure.label, [figure.value, figure.unit].compactMap(\.self).joined(separator: " ")].joined(separator: ", "))
            }
        }
    }
}

/// Of each two views, the first is the word for the second. In lines where none is alone in the last
/// one, or else each is a line of its own, with its number at the end.
struct FiguresLayout: Layout {
    private let spacing: CGFloat = 20
    private let lineSpacing: CGFloat = 14

    /// Of `count` figures, if `fits` have room beside each other.
    static func perLine(_ count: Int, fits: Int) -> Int {
        Tiles.perLine(count, most: count == 5 || (count == 6 && fits < 6) ? min(fits, 3) : fits)
    }

    private struct Places {
        var each: CGFloat
        var count: Int
        var heights: [CGFloat]
        var areRows: Bool
    }

    private func places(_ width: CGFloat, _ subviews: Subviews) -> Places {
        let figures = subviews.count / 2
        let widest = subviews.map { $0.sizeThatFits(.unspecified).width }.max() ?? 0
        let count = Self.perLine(figures, fits: max(1, Int((width + spacing) / (widest + spacing))))
        if count == 1, figures > 1 {
            return Places(each: width, count: 1, heights: (0..<figures).map { row($0, width, subviews).height }, areRows: true)
        }
        // Not over all of a wide card: what belongs together would be far apart.
        let each = min((width - CGFloat(count - 1) * spacing) / CGFloat(max(1, count)), max(176, widest))
        let whole = ProposedViewSize(width: each, height: nil)
        let heights = stride(from: 0, to: figures, by: max(1, count)).map { start in
            (start..<min(start + count, figures))
                .map { subviews[$0 * 2].sizeThatFits(whole).height + 2 + subviews[$0 * 2 + 1].sizeThatFits(whole).height }.max() ?? 0
        }
        return Places(each: each, count: count, heights: heights, areRows: false)
    }

    /// The number has what it needs, and the word what is left.
    private func row(_ index: Int, _ width: CGFloat, _ subviews: Subviews) -> (word: ProposedViewSize, number: ProposedViewSize, height: CGFloat) {
        let word = subviews[index * 2], number = subviews[index * 2 + 1]
        let own = min(number.sizeThatFits(.unspecified).width, width * 0.6)
        let sizes = (ProposedViewSize(width: width - own - spacing, height: nil), ProposedViewSize(width: own, height: nil))
        return (sizes.0, sizes.1, max(word.sizeThatFits(sizes.0).height, number.sizeThatFits(sizes.1).height))
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width.map { $0.isFinite ? $0 : 720 } ?? 720
        let places = places(width, subviews)
        let between = places.areRows ? lineSpacing / 2 : lineSpacing
        return CGSize(width: width, height: places.heights.reduce(0, +) + CGFloat(max(0, places.heights.count - 1)) * between)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let places = places(bounds.width, subviews)
        var y = bounds.minY
        for (line, height) in places.heights.enumerated() {
            for index in line * places.count..<min((line + 1) * places.count, subviews.count / 2) {
                let word = subviews[index * 2], number = subviews[index * 2 + 1]
                if places.areRows {
                    let row = row(index, bounds.width, subviews)
                    let drop = number.dimensions(in: row.number)[.firstTextBaseline] - word.dimensions(in: row.word)[.firstTextBaseline]
                    word.place(at: CGPoint(x: bounds.minX, y: y + max(0, drop)), proposal: row.word)
                    number.place(at: CGPoint(x: bounds.maxX, y: y + max(0, -drop)), anchor: .topTrailing, proposal: row.number)
                } else {
                    let x = bounds.minX + CGFloat(index % places.count) * (places.each + spacing)
                    let whole = ProposedViewSize(width: places.each, height: nil)
                    word.place(at: CGPoint(x: x, y: y), proposal: whole)
                    number.place(at: CGPoint(x: x, y: y + word.sizeThatFits(whole).height + 2), proposal: whole)
                }
            }
            y += height + (places.areRows ? lineSpacing / 2 : lineSpacing)
        }
    }
}
