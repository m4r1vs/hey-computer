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
    static let colors: NSCache<NSString, Colors> = {
        let cache = NSCache<NSString, Colors>()
        cache.countLimit = 500
        return cache
    }()

    final class Colors {
        let nine: [HueAndSaturation]
        init(_ nine: [HueAndSaturation]) { self.nine = nine }
    }
}

extension CardScope {
    static func known(_ url: String, _ size: PictureSize) -> NSImage? {
        CardLink(url).flatMap { Known.images.object(forKey: size.key($0.url)) }
    }

    func picture(_ url: String, _ size: PictureSize) async -> NSImage? {
        guard let link = CardLink(url) else { return nil }
        let image = await PictureSize.$wanted.withValue(size) { await self.image(link.url) }
        if let image { Known.images.setObject(image, forKey: size.key(link.url)) }
        return image
    }
}

/// A picture that gives its colors to the card. They can be there before it is.
struct CardPicture {
    let image: NSImage?
    /// Nine, line by line from the top.
    let colors: [HueAndSaturation]?

    @MainActor
    init?(known url: String, _ size: PictureSize) {
        image = CardScope.known(url, size)
        colors = Known.colors.object(forKey: url as NSString)?.nine
        if image == nil, colors == nil { return nil }
    }

    @MainActor
    init(_ image: NSImage, of url: String) async {
        self.image = image
        if let known = Known.colors.object(forKey: url as NSString) {
            colors = known.nine
        } else if let whole = image.cgImage(forProposedRect: nil, context: nil, hints: nil) {
            colors = await Self.colors(of: whole)
            if let colors { Known.colors.setObject(Known.Colors(colors), forKey: url as NSString) }
        } else {
            colors = nil
        }
    }

    /// Goes through all of the picture, so not on the main thread.
    nonisolated private static func colors(of whole: CGImage) async -> [HueAndSaturation]? {
        var bytes = [UInt8](repeating: 0, count: 36)
        let isDrawn = bytes.withUnsafeMutableBytes { bytes in
            guard let space = CGColorSpace(name: CGColorSpace.sRGB), let context = CGContext(
                data: bytes.baseAddress, width: 3, height: 3, bitsPerComponent: 8, bytesPerRow: 12, space: space,
                bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
            ) else { return false }
            context.interpolationQuality = .high
            context.draw(whole, in: CGRect(x: 0, y: 0, width: 3, height: 3))
            return true
        }
        guard isDrawn else { return nil }
        return stride(from: 0, to: bytes.count, by: 4).map {
            HueAndSaturation(red: Double(bytes[$0]) / 255, green: Double(bytes[$0 + 1]) / 255, blue: Double(bytes[$0 + 2]) / 255)
        }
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
