import AppKit
import SwiftUI
import ViewerShared

/// How large a picture is shown, in pixels, two of them to a point. Nothing larger is
/// kept.
struct PictureSize: Hashable, Sendable {
    let width: Int
    let height: Int
    /// All of the picture is within this. Else it fills this, and what is over is cut.
    var isWhole = false

    static let hero = PictureSize(width: 1_456, height: 560)
    /// The head of a card, whose photo is higher.
    static let head = PictureSize(width: 1_456, height: 784)
    static let cover = PictureSize(width: 360, height: 360)
    static let whole = PictureSize(width: 1_600, height: 1_200, isWhole: true)

    /// What the card needs for which it asks just now. `CardImage` has only the address,
    /// and most of those who give pictures have them in one size.
    @TaskLocal static var wanted = PictureSize.hero

    /// The longer side of a picture of this many pixels, once it is as small as it may be.
    func longerSide(of width: Int, _ height: Int) -> Int {
        guard width > 0, height > 0 else { return 0 }
        let across = Double(self.width) / Double(width), down = Double(self.height) / Double(height)
        let scale = min(1, isWhole ? min(across, down) : max(across, down))
        // A strip that fills its place would be endless on its other side.
        return min(Self.whole.width, Int((Double(max(width, height)) * scale).rounded(.up)))
    }

    func key(_ url: URL) -> NSString { "\(width)x\(height)\(isWhole ? "-" : "+") \(url.absoluteString)" as NSString }
}

/// What earlier cards have shown, for the first frame of a card that is scrolled back.
@MainActor
private enum Known {
    /// Only while somebody else has them.
    static let images = NSMapTable<NSString, NSImage>.strongToWeakObjects()
    static let colors: NSCache<NSString, Color> = {
        let cache = NSCache<NSString, Color>()
        cache.countLimit = 500
        return cache
    }()

    final class Color {
        let value: HueAndSaturation
        init(_ value: HueAndSaturation) { self.value = value }
    }
}

/// The pictures that come with the app have addresses too, so that they are asked for, kept and
/// shown as all others.
extension CardScene {
    private static let scheme = "scene:"

    var address: String { Self.scheme + rawValue }

    init?(address: String) {
        guard address.hasPrefix(Self.scheme) else { return nil }
        self.init(rawValue: String(address.dropFirst(Self.scheme.count)))
    }
}

extension CardNode.Cover {
    /// The best one first. The other is there until that is, and stays if it cannot be had.
    func addresses(in card: Card) -> [String] { [photo(in: card), scene?.address].compactMap(\.self) }
    func photo(in card: Card) -> String? { url ?? (isStored ? card.stored : nil) }
    /// A photo can be anything, so it is left alone and the words stand below it.
    var isOnPicture: Bool { url == nil && !isStored }
    /// As if there had never been one.
    var withoutPhoto: Self {
        var cover = self
        (cover.url, cover.isStored, cover.alt) = (nil, false, "")
        return cover
    }
    /// It has no picture, which is as good: all of the card is in the color of the theme.
    var isDrawn: Bool { hasArea || isOnPicture && scene == nil }
    /// A track and a calendar stand on an area in the color of the theme, which tells them from the
    /// list below. An entry that takes a whole day has hours too, only nothing in them.
    var hasArea: Bool { track != nil || hours != nil }
    /// Nothing at all is drawn behind its words: they stand on the card itself.
    var isBare: Bool { !hasArea && isDrawn }
    /// A time in which nothing is planned needs no axis. The days of a week are also there to be chosen.
    func hasHours(in card: Card?) -> Bool {
        guard let hours, !hours.rows.isEmpty else { return false }
        if hours.rows.count > 1, card?.pages != nil { return true }
        return !hours.panes.isEmpty || hours.rows.contains { $0.aside != nil || $0.spans.contains { $0.look != .free } }
    }
}

extension CardScope {
    private static func url(_ address: String) -> URL? {
        if let link = CardLink(address) { return link.url }
        return CardScene(address: address) != nil || address.hasPrefix("stored:") ? URL(string: address) : nil
    }

    static func known(_ address: String, _ size: PictureSize) -> NSImage? {
        url(address).flatMap { Known.images.object(forKey: size.key($0)) }
    }

    func picture(_ url: String, _ size: PictureSize) async -> NSImage? {
        guard let url = Self.url(url) else { return nil }
        let image = await PictureSize.$wanted.withValue(size) { await self.image?(url) }
        if let image { Known.images.setObject(image, forKey: size.key(url)) }
        return image
    }
}

/// A picture that gives its color to the card. That can be there before it is.
struct CardPicture {
    let url: String
    let image: NSImage?
    /// The mean of all of it.
    let color: HueAndSaturation?
    /// More than that of every one before it, so that it is drawn on top of them.
    let order: Int

    /// The addresses at which there was none the last time. Each new view of a card asks again, but stands
    /// without it until it comes: a conversation that is opened again would jump otherwise.
    @MainActor static var lacking: Set<String> = []

    @MainActor private static var last = 0

    @MainActor static func next() -> Int {
        last += 1
        return last
    }

    @MainActor
    init?(known url: String, _ size: PictureSize) {
        self.url = url
        image = CardScope.known(url, size)
        color = Known.colors.object(forKey: url as NSString)?.value
        order = Self.next()
        if image == nil, color == nil { return nil }
    }

    @MainActor
    init(_ image: NSImage, of url: String) async {
        self.url = url
        self.image = image
        order = Self.next()
        if let known = Known.colors.object(forKey: url as NSString) {
            color = known.value
        } else if let whole = image.cgImage(forProposedRect: nil, context: nil, hints: nil) {
            color = await Self.color(of: whole)
            if let color { Known.colors.setObject(Known.Color(color), forKey: url as NSString) }
        } else {
            color = nil
        }
    }

    /// Goes through all of the picture, so not on the main thread.
    nonisolated private static func color(of whole: CGImage) async -> HueAndSaturation? {
        var bytes = [UInt8](repeating: 0, count: 4)
        let isDrawn = bytes.withUnsafeMutableBytes { bytes in
            guard let space = CGColorSpace(name: CGColorSpace.sRGB), let context = CGContext(
                data: bytes.baseAddress, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4, space: space,
                bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
            ) else { return false }
            context.interpolationQuality = .high
            context.draw(whole, in: CGRect(x: 0, y: 0, width: 1, height: 1))
            return true
        }
        guard isDrawn else { return nil }
        return HueAndSaturation(red: Double(bytes[0]) / 255, green: Double(bytes[1]) / 255, blue: Double(bytes[2]) / 255)
    }
}

/// A card cuts its pictures to their place. A click shows all of one.
struct PictureButton<Content: View>: View {
    let url: String
    let alt: String
    /// Without one there is nothing to click on yet.
    let image: NSImage?
    @ViewBuilder let content: Content
    @Environment(\.card) private var card
    @State private var isOpen = false

    var body: some View {
        if let image {
            Button { isOpen = true } label: { content.contentShape(.rect) }
                .buttonStyle(.plain)
                .pointerStyle(.zoomIn)
                .accessibilityLabel(alt)
                .help(alt)
                .sheet(isPresented: $isOpen) {
                    WholePicture(url: url, alt: alt, small: image, card: card) { isOpen = false }
                }
        } else {
            content.accessibilityElement().accessibilityLabel(alt).help(alt)
        }
    }
}

struct WholePicture: View {
    let url: String
    let alt: String
    /// Until there is one that is sharp at this size.
    let small: NSImage
    let card: CardScope?
    let close: () -> Void
    @State private var image: NSImage?

    static let room = CGSize(width: 800, height: 600)

    static func size(of picture: CGSize) -> CGSize {
        guard picture.width > 0, picture.height > 0 else { return room }
        let scale = min(room.width / picture.width, room.height / picture.height)
        return CGSize(width: (picture.width * scale).rounded(), height: (picture.height * scale).rounded())
    }

    var body: some View {
        let size = Self.size(of: small.size)
        Image(nsImage: image ?? small).resizable()
            .frame(width: size.width, height: size.height)
            .accessibilityLabel(alt)
            .frame(minWidth: 200, minHeight: 120)
            .overlay(alignment: .topTrailing) {
                // Named by the system. Escape is its key.
                Button(role: .close, action: close)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.glass)
                    .buttonBorderShape(.circle)
                    .controlSize(.large)
                    .keyboardShortcut(.cancelAction)
                    .padding(12)
            }
            .task { image = await card?.picture(url, .whole) }
    }
}
