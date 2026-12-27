import SwiftUI
import ViewerShared

/// The measures of a card. Its corners are concentric: those of a group are those of
/// the card, less the distance between the two.
enum CardMetrics {
    static let radius: CGFloat = 26
    static let padding: CGFloat = 16
    static let groupRadius: CGFloat = radius - padding
    /// Between the parts of a card. More than what is between their own lines, so that
    /// no line is needed to tell them apart.
    static let betweenParts: CGFloat = 22
    static let between: CGFloat = 12
    static let belowHeading: CGFloat = 8
    static let rowInset = EdgeInsets(top: 9, leading: 12, bottom: 9, trailing: 12)
    static let heroHeight: CGFloat = 280
}

extension EnvironmentValues {
    /// Inside a group: what would be one of its own is only rows there.
    @Entry var isInGroup = false
    /// On a fill in the accent, which takes some of the contrast.
    @Entry var isOnTint = false
    /// What `.tint` is too, but that cannot be read.
    @Entry var cardAccent = Color.accentColor
}

extension View {
    func cardAccent(_ color: Color) -> some View { tint(color).environment(\.cardAccent, color) }
    func groupFill(_ kind: GroupFill.Kind = .plain) -> some View { modifier(GroupFill(kind: kind)) }
}

/// Rows that belong together lie on one quiet fill, as in System Settings. Its edge
/// keeps it apart from every color that the card may have there.
struct GroupFill: ViewModifier {
    enum Kind {
        case plain, tinted
        /// Under words in many colors, so with next to nothing of the card's own.
        case code
    }

    nonisolated static func tint(_ scheme: ColorScheme) -> Double { scheme == .dark ? 0.2 : 0.17 }

    let kind: Kind
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: CardMetrics.groupRadius)
        content
            .environment(\.isOnTint, kind == .tinted)
            .background {
                switch kind {
                case .plain: shape.fill(.white.opacity(scheme == .dark ? 0.08 : 0.62))
                case .tinted: shape.fill(.tint.opacity(Self.tint(scheme)))
                case .code: shape.fill(scheme == .dark ? Color(white: 0.07).opacity(0.82) : .white.opacity(0.85))
                }
            }
            .overlay {
                shape.strokeBorder(.primary.opacity(contrast == .increased ? 0.5 : scheme == .dark ? 0.07 : 0.08), lineWidth: 0.5)
                    .allowsHitTesting(false)
            }
    }
}

/// The room of the picture that the card begins with. `CardBackdrop` draws it, from
/// rim to rim, and lets it end behind the title.
struct HeroSpace: Layout {
    static func height(_ width: CGFloat) -> CGFloat { min(CardMetrics.heroHeight, (width * 9 / 16).rounded()) }
    /// How much of it the title lies on.
    static let behindTitle: CGFloat = 44
    var behindTitle = Self.behindTitle

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width.map { $0.isFinite ? $0 : 720 } ?? 720
        return CGSize(width: width, height: Self.height(width) - behindTitle)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for view in subviews { view.place(at: CGPoint(x: bounds.midX, y: bounds.midY), anchor: .center, proposal: ProposedViewSize(bounds.size)) }
    }
}

/// What the card is made of: one sheet of clear glass, and behind it what it bends at
/// its rim. That is a picture of the card, or folds in the accent. Nothing on the
/// card is glass again.
struct CardBackdrop: View {
    let picture: CardPicture?
    let hasHero: Bool
    /// The title. Cards below each other differ a little, and each stays as it is.
    let seed: String
    @Environment(\.accessibilityReduceTransparency) private var isOpaque
    @Environment(\.colorSchemeContrast) private var contrast
    /// The glass and the folds take two milliseconds, and the frame that a card is
    /// mounted in has none to spare. They come a little later, before it is in sight.
    @State private var isSettled = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: CardMetrics.radius)
        let isPlain = isOpaque || contrast == .increased
        ZStack(alignment: .top) {
            Wash(picture: picture, seed: seed, isPlain: isPlain)
            if isSettled, picture?.image == nil || !hasHero, !isPlain { Folds() }
            if hasHero, let image = picture?.image { hero(image) }
            if isPlain {
                shape.strokeBorder(.primary.opacity(contrast == .increased ? 0.6 : 0.15))
            } else if isSettled {
                Color.clear.glassEffect(.clear, in: shape)
            }
        }
        .clipShape(shape)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .task {
            try? await Task.sleep(for: .milliseconds(30))
            isSettled = true
        }
    }

    /// Its end fades, over twice what the title and the subtitle take: it is faint
    /// where they begin, and untouched above.
    private func hero(_ image: NSImage) -> some View {
        HeroSpace(behindTitle: 0) {
            Color.clear
                .overlay { Image(nsImage: image).resizable().scaledToFill() }
                .clipped()
                .mask {
                    VStack(spacing: 0) {
                        Rectangle()
                        LinearGradient(stops: [
                            .init(color: .black, location: 0), .init(color: .black.opacity(0.7), location: 0.25),
                            .init(color: .black.opacity(0.24), location: 0.5), .init(color: .clear, location: 1),
                        ], startPoint: .top, endPoint: .bottom)
                        .frame(height: HeroSpace.behindTitle * 2)
                    }
                }
        }
    }
}

/// The colors of the picture of a card, or the accent and its neighbors. Only their
/// hue is taken: how bright they are is for the words on them to be read.
private struct Wash: View {
    let picture: CardPicture?
    let seed: String
    let isPlain: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.cardAccent) private var accent
    @Environment(\.self) private var environment

    /// Stronger in the corners than behind the words.
    private static let weights: [Double] = [0.9, 0.7, 1, 0.65, 0.45, 0.65, 0.9, 0.6, 0.85]

    var body: some View {
        if isPlain {
            Rectangle().fill(color(HueAndSaturation(accent.resolve(in: environment)), 0.2))
        } else if let image = Self.blend(zip(picture?.colors ?? neighbors, Self.weights).map {
            color($0, $1).resolve(in: environment)
        }) {
            Image(decorative: image, scale: 1).resizable().interpolation(.high)
        }
    }

    /// Nine colors that run into each other. This small it costs nothing, and nobody
    /// sees that it is enlarged. A gradient of SwiftUI is a bitmap as large as the card.
    private static func blend(_ colors: [Color.Resolved]) -> CGImage? {
        let side = 48
        guard colors.count == 9, let space = CGColorSpace(name: CGColorSpace.sRGB), let context = CGContext(
            data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: side * 4, space: space,
            bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
        ), let bytes = context.data?.assumingMemoryBound(to: UInt8.self) else { return nil }
        let parts = colors.map { SIMD3(Double($0.red), Double($0.green), Double($0.blue)) }
        /// Which two of three are nearest, and how far it is from the first to the second.
        func place(_ index: Int) -> (Int, Double) {
            let position = Double(index) / Double(side - 1) * 2, first = min(Int(position), 1), rest = position - Double(first)
            return (first, rest * rest * (3 - 2 * rest))
        }
        for y in 0..<side {
            let (row, down) = place(y)
            for x in 0..<side {
                let (column, right) = place(x), at = row * 3 + column
                let above = parts[at] + (parts[at + 1] - parts[at]) * right
                let below = parts[at + 3] + (parts[at + 4] - parts[at + 3]) * right
                let value = (above + (below - above) * down) * 255
                for part in 0..<3 { bytes[(y * side + x) * 4 + part] = UInt8(min(max(value[part], 0), 255).rounded()) }
            }
        }
        return context.makeImage()
    }

    private func color(_ source: HueAndSaturation, _ weight: Double) -> Color {
        let saturation = min(source.saturation, 0.8)
        // Clear glass makes all behind it lighter.
        return scheme == .dark
            ? Color(hue: source.hue, saturation: saturation * 0.7, brightness: isPlain ? 0.15 : 0.05 + 0.13 * weight)
            : Color(hue: source.hue, saturation: saturation * 0.2 * weight, brightness: isPlain ? 0.96 : 0.935 - 0.06 * weight)
    }

    private var neighbors: [HueAndSaturation] {
        let own = HueAndSaturation(accent.resolve(in: environment))
        // Not `Hasher`, which begins anew with each start of the app.
        let sum = seed.utf8.reduce(UInt32(7)) { $0 &* 31 &+ UInt32($1) }
        let shift = [-0.022, 0, 0.022, 0.045][Int(sum >> 4) % 4]
        return [0, 0.01, 0.02, -0.01, 0, 0.01, -0.015, 0, 0.01].map {
            HueAndSaturation(hue: (own.hue + shift + $0 + 1).truncatingRemainder(dividingBy: 1), saturation: own.saturation)
        }
    }
}

/// The picture of a card that has none: soft folds that run off its rim in two of its
/// corners. The lens of the glass shows only where it has a contour to bend. They are
/// drawn once, for all cards.
private struct Folds: View {
    @Environment(\.colorScheme) private var scheme

    private static let size = CGSize(width: 440, height: 250)
    private static let light = draw(isDark: false), dark = draw(isDark: true)

    private static func draw(isDark: Bool) -> CGImage? {
        let renderer = ImageRenderer(content: ZStack {
            ForEach(0..<4) { index in
                let color: Color = index.isMultiple(of: 2)
                    ? .white.opacity(isDark ? 0.07 : 0.45) : .black.opacity(isDark ? 0.2 : 0.045)
                Fold(index: index).fill(LinearGradient(
                    colors: [color, color.opacity(0.3)], startPoint: .bottomLeading, endPoint: .topTrailing
                ))
            }
        }.frame(width: size.width, height: size.height))
        renderer.scale = 2
        return renderer.cgImage
    }

    var body: some View {
        if let image = scheme == .dark ? Self.dark : Self.light {
            let folds = Image(decorative: image, scale: 2).resizable()
            Corners(high: Self.size.height, low: 170) {
                folds
                folds.rotationEffect(.degrees(180))
            }
        }
    }
}

/// One view in the corner at the top, one in that at the bottom.
private struct Corners: Layout {
    let high: CGFloat
    let low: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        proposal.replacingUnspecifiedDimensions()
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard subviews.count == 2 else { return }
        let width = bounds.width * 0.61
        subviews[0].place(
            at: CGPoint(x: bounds.maxX, y: bounds.minY), anchor: .topTrailing,
            proposal: ProposedViewSize(width: width, height: min(high, bounds.height * 0.7))
        )
        subviews[1].place(
            at: CGPoint(x: bounds.minX, y: bounds.maxY), anchor: .bottomLeading,
            proposal: ProposedViewSize(width: width, height: min(low, bounds.height * 0.4))
        )
    }
}

private struct Fold: Shape {
    let index: Int

    func path(in rect: CGRect) -> Path {
        let step = CGFloat(index), width = rect.width, height = rect.height
        return Path { path in
            path.move(to: CGPoint(x: width * 0.24 * step, y: 0))
            path.addCurve(
                to: CGPoint(x: width, y: height * (1 - 0.23 * step)),
                control1: CGPoint(x: width * (0.2 + 0.21 * step), y: height * (0.52 - 0.08 * step)),
                control2: CGPoint(x: width * (0.7 + 0.066 * step), y: height * (0.42 - 0.1 * step))
            )
            path.addLine(to: CGPoint(x: width, y: 0))
            path.closeSubpath()
        }
    }
}

struct HueAndSaturation: Equatable {
    var hue: Double
    var saturation: Double

    init(hue: Double, saturation: Double) {
        self.hue = hue
        self.saturation = saturation
    }

    init(_ color: Color.Resolved) {
        self.init(red: Double(color.red), green: Double(color.green), blue: Double(color.blue))
    }

    init(red: Double, green: Double, blue: Double) {
        let most = max(red, green, blue), range = most - min(red, green, blue)
        guard range > 0.001 else { self.init(hue: 0, saturation: 0); return }
        let sixth = most == red ? (green - blue) / range : most == green ? 2 + (blue - red) / range : 4 + (red - green) / range
        // What is nearly black has no color, whatever the numbers say.
        self.init(hue: (sixth / 6 + 1).truncatingRemainder(dividingBy: 1), saturation: range / max(most, 0.25))
    }
}

/// For all that is beside the point. The gray of the system is made for a white page,
/// and small words on a color need more.
struct SmallPrint: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> some ShapeStyle {
        let isDark = environment.colorScheme == .dark, isPale = environment.colorSchemeContrast != .increased
        return Color.primary.opacity(environment.isOnTint ? (isDark ? 0.95 : 0.8) : isPale ? (isDark ? 0.8 : 0.67) : 0.9)
    }
}

/// The accent as words or a symbol on a card: moved toward black or white until it can
/// be read there. The accent can be any color.
struct AccentText: ShapeStyle {
    /// How bright the least fitting of the colors is that a card has behind its words.
    static func ground(in environment: EnvironmentValues) -> Double {
        let wash = Color(white: environment.colorScheme == .dark ? 0.367 : 0.88)
        return (environment.isOnTint
            ? wash.mix(with: environment.cardAccent, by: GroupFill.tint(environment.colorScheme), in: .device) : wash)
            .resolve(in: environment).luminance
    }

    func resolve(in environment: EnvironmentValues) -> some ShapeStyle {
        let isDark = environment.colorScheme == .dark
        let ground = Self.ground(in: environment)
        let colors = (0...10).lazy.map { step in
            environment.cardAccent.mix(with: isDark ? .white : .black, by: Double(step) / 10, in: .device)
        }
        return colors.first { color in
            let own = color.resolve(in: environment).luminance
            return (max(own, ground) + 0.05) / (min(own, ground) + 0.05) >= 4.5
        } ?? .primary
    }
}

extension ShapeStyle where Self == SmallPrint {
    static var smallPrint: SmallPrint { SmallPrint() }
}

extension ShapeStyle where Self == AccentText {
    static var accentText: AccentText { AccentText() }
}

extension Color.Resolved {
    /// As WCAG has it.
    var luminance: Double { 0.2126 * Double(linearRed) + 0.7152 * Double(linearGreen) + 0.0722 * Double(linearBlue) }
}
