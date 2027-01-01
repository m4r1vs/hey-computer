import SwiftUI
import ViewerShared

/// The measures of a card. All on it stands on the one sheet, from one left edge: space and
/// headings make the groups, and lines are only between rows. A box for each group would be a
/// third one, in the card and in the window.
enum CardMetrics {
    static let radius: CGFloat = 30
    static let padding: CGFloat = 22
    /// Of a card about one thing, whose cover is near its corner.
    static let coverPadding: CGFloat = 18
    /// Of a picture or of code: concentric with the card, where a cover is.
    static let innerRadius: CGFloat = radius - coverPadding
    /// Much more than between two rows, or nobody would see where a group ends.
    static let betweenParts: CGFloat = 44
    static let betweenGroups: CGFloat = 26
    static let between: CGFloat = 14
    static let belowHeading: CGFloat = 12
    /// Above and below a row, up to the line.
    static let rowPadding: CGFloat = 11
    /// Of a row with a control, whichever it is.
    static let controlHeight: CGFloat = 24
    static let heroHeight: CGFloat = 280
}

extension EnvironmentValues {
    /// On a fill in the accent, which takes some of the contrast.
    @Entry public var isOnTint = false
    /// The card is a part of an answer on glass, which is around the text too. It has none of its own.
    @Entry var isOnSheet = false
    /// What `.tint` is too, but that cannot be read.
    @Entry var cardAccent = Color.accentColor
}

extension View {
    func cardAccent(_ color: Color) -> some View { tint(color).environment(\.cardAccent, color) }
}

/// One pixel. That of the system is made for a gray window, and too faint on a color.
public struct Hairline: View {
    @Environment(\.displayScale) private var scale
    @Environment(\.colorSchemeContrast) private var contrast

    public init() {}

    public var body: some View {
        Rectangle()
            .fill(.primary.opacity(contrast == .increased ? 0.5 : 0.16))
            .frame(height: 1 / scale)
            .accessibilityHidden(true)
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

/// What the card is made of: one sheet of clear glass, and behind it the light of its
/// picture, or whatever is behind the window. Nothing on the card is glass again.
struct CardBackdrop: View {
    let picture: CardPicture?
    let hasHero: Bool
    /// The picture is not there yet, but the card will have one.
    var isWaiting = false
    /// Its head is drawn in the theme color, so the light behind the card is that too.
    var isDrawn = false
    /// See `Crossfade`.
    var order = 0
    @Environment(\.accessibilityReduceTransparency) private var isOpaque
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.colorScheme) private var scheme
    /// The glass takes its time, and the frame that a card is mounted in has none to
    /// spare. It comes a little later, before the card is in sight.
    @State private var isSettled = false
    @Environment(\.isOnSheet) private var isOnSheet
    /// Held here, as the cache can let go of it.
    @State private var made: (wanted: Wanted, light: CardLight)?

    private struct Wanted: Equatable {
        let url: String?
        let isDark: Bool
        let hasImage: Bool
        let isPlain: Bool
    }

    var body: some View {
        if isOnSheet { tile } else { surface }
    }

    /// Its picture has an edge, as that of a cover.
    @ViewBuilder private var tile: some View {
        if hasHero, let image = picture?.image {
            HeroSpace(behindTitle: 0) {
                Color.clear.overlay { Image(nsImage: image).resizable().scaledToFill() }
                    .clipShape(.rect(cornerRadius: CardMetrics.radius - CoverMetrics.rim))
                    .padding([.horizontal, .top], CoverMetrics.rim)
            }
            .frame(maxHeight: .infinity, alignment: .top)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
    }

    private var surface: some View {
        let shape = RoundedRectangle(cornerRadius: CardMetrics.radius)
        let isPlain = isOpaque || contrast == .increased
        let wanted = Wanted(url: picture?.url, isDark: scheme == .dark, hasImage: picture?.image != nil, isPlain: isPlain)
        let light = isPlain ? nil : light(wanted)
        let isWindow = !isPlain && picture == nil && !isWaiting && !isDrawn
        return ZStack(alignment: .top) {
            if isWindow {
                BehindWindow(.hudWindow)
            } else {
                Wash(picture: picture, isPlain: isPlain)
            }
            // Another day of a card can have a picture, or none.
            Crossfade(id: light.map { $0.url ?? "" } ?? (isDrawn ? "drawn" : nil), order: order) {
                if let light {
                    Color.clear.overlay { Image(decorative: light.light.image, scale: 1).resizable().interpolation(.high).scaledToFill() }
                } else if isDrawn {
                    Wash(picture: nil, isPlain: isPlain, isDrawn: true)
                }
            }
            if !isPlain {
                if isSettled { Color.clear.glassEffect(.clear, in: shape) }
                // Clear glass lays a gray over all behind it, and makes even black a dark
                // gray. So the dark comes on top of it, and leaves the light on the rim.
                if scheme == .dark {
                    shape.inset(by: 1).fill(.black.opacity(isWindow ? 0.48 : 0.5))
                } else if isWindow {
                    // White alone would make a dark wallpaper gray. Light that is added keeps its colors.
                    shape.inset(by: 1).fill(Color(red: 1, green: 0.988, blue: 0.941).opacity(0.5))
                    shape.fill(.white.opacity(0.15)).blendMode(.plusLighter)
                }
            }
            // Behind the glass, its edges would be bent.
            if hasHero, let image = picture?.image { hero(image).clipShape(shape.inset(by: 1)) }
            if isPlain {
                shape.strokeBorder(.primary.opacity(contrast == .increased ? 0.6 : 0.15))
            } else if light != nil || isDrawn {
                CardLight.grain
            }
        }
        .clipShape(shape)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .task {
            try? await Task.sleep(for: .milliseconds(30))
            isSettled = true
        }
        .task(id: wanted) {
            guard !isPlain, let image = picture?.image, let url = picture?.url else { return }
            let light = await CardLight.of(image, at: url, isDark: wanted.isDark)
            if !Task.isCancelled { made = light.map { (wanted, $0) } }
        }
    }

    private func light(_ wanted: Wanted) -> (url: String?, light: CardLight)? {
        if let made, made.wanted == wanted { return (made.wanted.url, made.light) }
        if let known = wanted.url.flatMap({ CardLight.known($0, isDark: wanted.isDark) }) { return (wanted.url, known) }
        // That of the picture before, until there is the new one.
        guard let made, wanted.url != nil, made.wanted.isDark == wanted.isDark else { return nil }
        return (made.wanted.url, made.light)
    }

    /// Its end fades into the light, over more than what the title and the subtitle take: it is
    /// faint where they begin.
    private func hero(_ image: NSImage) -> some View {
        HeroSpace(behindTitle: 0) {
            Color.clear
                .overlay { Image(nsImage: image).resizable().scaledToFill() }
                .clipped()
                .mask {
                    VStack(spacing: 0) {
                        Rectangle()
                        LinearGradient(stops: [
                            .init(color: .black, location: 0), .init(color: .black.opacity(0.88), location: 0.15),
                            .init(color: .black.opacity(0.5), location: 0.34), .init(color: .black.opacity(0.24), location: 0.48),
                            .init(color: .black.opacity(0.1), location: 0.62), .init(color: .clear, location: 0.95),
                        ], startPoint: .top, endPoint: .bottom)
                        .frame(height: HeroSpace.behindTitle * 2.6)
                    }
                }
        }
    }
}

/// The color of the picture of a card until its light is there, or the accent. One and the
/// same everywhere. Only the hue is taken: how bright it is is for the words on it.
private struct Wash: View {
    let picture: CardPicture?
    let isPlain: Bool
    var isDrawn = false
    @Environment(\.colorScheme) private var scheme
    @Environment(\.cardAccent) private var accent
    @Environment(\.self) private var environment

    var body: some View {
        let source = ofPicture ?? HueAndSaturation(accent.resolve(in: environment))
        if isDrawn, !isPlain {
            let saturation = min(source.saturation, 0.8), isDark = scheme == .dark
            LinearGradient(colors: [
                Color(hue: source.hue, saturation: saturation * (isDark ? 1 : 0.24), brightness: isDark ? 0.5 : 0.9),
                Color(hue: source.hue, saturation: saturation * (isDark ? 1 : 0.17), brightness: isDark ? 0.2 : 0.9),
            ], startPoint: .topTrailing, endPoint: .bottomLeading)
        } else {
            Rectangle().fill(color(source))
        }
    }

    /// The mean of many colors is nearly gray, and a card in that is lost on the page.
    private var ofPicture: HueAndSaturation? {
        guard !isPlain, let mean = picture?.color, mean.saturation > 0.05 else { return nil }
        return HueAndSaturation(hue: mean.hue, saturation: max(mean.saturation, 0.5))
    }

    private func color(_ source: HueAndSaturation) -> Color {
        let saturation = min(source.saturation, 0.8)
        // Clear glass makes all behind it lighter.
        return scheme == .dark
            ? Color(hue: source.hue, saturation: saturation * (isPlain ? 0.7 : 1), brightness: isPlain ? 0.15 : 0.24)
            : Color(hue: source.hue, saturation: saturation * (isPlain ? 0.04 : 0.13), brightness: isPlain ? 0.96 : 0.9)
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
        guard environment.colorSchemeContrast != .increased else { return Color.primary.opacity(0.9) }
        return Color.primary.opacity(environment.colorScheme == .dark ? 0.8 : 0.7)
    }
}

/// The accent as words or a symbol on a card: moved toward black or white until it can
/// be read there. The accent can be any color.
public struct AccentText: ShapeStyle {
    /// How much of the accent there is in a fill with words on it.
    static func tint(_ scheme: ColorScheme) -> Double { scheme == .dark ? 0.2 : 0.17 }

    /// How bright the least fitting of the colors is that a card has behind its words.
    static func ground(in environment: EnvironmentValues) -> Double {
        // The dark one was measured on a screen, over a white window.
        let wash = Color(white: environment.colorScheme == .dark ? 0.29 : 0.88)
        return (environment.isOnTint
            ? wash.mix(with: environment.cardAccent, by: tint(environment.colorScheme), in: .device) : wash)
            .resolve(in: environment).luminance
    }

    public func resolve(in environment: EnvironmentValues) -> some ShapeStyle { Self.color(in: environment) }

    static func color(in environment: EnvironmentValues) -> Color {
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

extension View {
    /// For a button that is filled with the accent, and has white words on it.
    public func prominentTint(_ color: Color? = nil) -> some View { modifier(ProminentTint(color: color)) }
}

/// The accent, or another color, as dark as white words on it need. On a dark page it is a light color.
struct ProminentTint: ViewModifier {
    var color: Color?
    @Environment(\.self) private var environment

    static func color(_ color: Color? = nil, in environment: EnvironmentValues) -> Color {
        let color = color ?? environment.cardAccent
        let colors = (0...20).lazy.map { color.mix(with: .black, by: Double($0) / 20, in: .device) }
        // Some more than the 4.5 that they need: the system shades its buttons.
        return colors.first { 1.05 / ($0.resolve(in: environment).luminance + 0.05) >= 5.2 } ?? .black
    }

    func body(content: Content) -> some View { content.tint(Self.color(color, in: environment)) }
}

extension ShapeStyle where Self == SmallPrint {
    static var smallPrint: SmallPrint { SmallPrint() }
}

extension ShapeStyle where Self == AccentText {
    public static var accentText: AccentText { AccentText() }
}

extension Color.Resolved {
    /// As WCAG has it.
    var luminance: Double { 0.2126 * Double(linearRed) + 0.7152 * Double(linearGreen) + 0.0722 * Double(linearBlue) }
}
