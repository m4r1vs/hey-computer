import CoreImage
import SwiftUI

/// A picture as the light behind a card: only its colors, soft, and as dark or as light as
/// the words on the card need them. A white cover is made dark for a dark card.
struct CardLight: @unchecked Sendable {
    /// Of the longer side. All in it is far larger than a pixel.
    static let side = 128

    /// Never changed once it is made, so it can go from thread to thread.
    let image: CGImage

    /// For the first frame of a card that is scrolled back. 64 KB each.
    @MainActor private static let known: NSCache<NSString, CGImage> = {
        let cache = NSCache<NSString, CGImage>()
        cache.countLimit = 60
        return cache
    }()

    private static func key(_ url: String, _ isDark: Bool) -> NSString { "\(isDark ? "dark" : "light") \(url)" as NSString }

    @MainActor
    static func known(_ url: String, isDark: Bool) -> CardLight? {
        known.object(forKey: key(url, isDark)).map(CardLight.init)
    }

    @MainActor
    static func of(_ image: NSImage, at url: String, isDark: Bool) async -> CardLight? {
        if let light = known(url, isDark: isDark) { return light }
        guard let whole = image.cgImage(forProposedRect: nil, context: nil, hints: nil), let light = await make(whole, isDark: isDark)
        else { return nil }
        known.setObject(light.image, forKey: key(url, isDark))
        return light
    }

    private init(image: CGImage) { self.image = image }

    /// Not on the main thread: it goes through all of the picture.
    nonisolated private static func make(_ whole: CGImage, isDark: Bool) async -> CardLight? {
        let scale = Double(side) / Double(max(whole.width, whole.height))
        let width = max(1, Int(Double(whole.width) * scale)), height = max(1, Int(Double(whole.height) * scale))
        guard let space = CGColorSpace(name: CGColorSpace.sRGB), let context = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0, space: space,
            bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
        ) else { return nil }
        context.interpolationQuality = .high
        context.draw(whole, in: CGRect(x: 0, y: 0, width: width, height: height))
        guard let small = context.makeImage() else { return nil }

        let soft = CIImage(cgImage: small).clampedToExtent().applyingGaussianBlur(sigma: Double(side) * 0.16)
        var pixels = [SIMD4<Float>](repeating: .zero, count: width * height)
        CIContext(options: [.workingColorSpace: NSNull(), .cacheIntermediates: false]).render(
            soft, toBitmap: &pixels, rowBytes: width * 16, bounds: CGRect(x: 0, y: 0, width: width, height: height),
            format: .RGBAf, colorSpace: nil
        )
        let bytes = dithered(toned(pixels, isDark: isDark))
        guard let data = CGDataProvider(data: Data(bytes) as CFData) else { return nil }
        return CGImage(
            width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4, space: space,
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue), provider: data, decode: nil,
            shouldInterpolate: true, intent: .defaultIntent
        ).map(CardLight.init)
    }

    /// As bright as the words need it, on the whole and at its worst place.
    static func toned(_ pixels: [SIMD4<Float>], isDark: Bool) -> [SIMD4<Float>] {
        func saturated(_ pixel: SIMD4<Float>, _ by: Float) -> SIMD4<Float> {
            let gray = 0.2126 * pixel.x + 0.7152 * pixel.y + 0.0722 * pixel.z
            return (gray + (pixel - gray) * by).clamped(lowerBound: .zero, upperBound: .one)
        }
        var pixels = pixels.map { saturated($0, 1.5) }
        // Yellow that is only made darker is olive. This makes it amber.
        if isDark { pixels = pixels.map { SIMD4(pow($0.x, 2.1), pow($0.y, 2.1), pow($0.z, 2.1), 1) } }
        // How far it is from black on a dark card, and from white on a light one.
        let far = pixels.map { isDark ? $0 : 1 - $0 }
        let mean = far.reduce(0) { $0 + ($1.x + $1.y + $1.z) / 3 } / Float(max(far.count, 1))
        let most = far.reduce(0) { max($0, $1.x, $1.y, $1.z) }
        let by = min(1, (isDark ? 0.19 : 0.15) / max(mean, 0.01), (isDark ? 0.5 : 0.3) / max(most, 0.01))
        // On white itself, the card could not be seen.
        let least = isDark ? 0 : max(0, 0.12 - mean * by)
        // What is made light has lost its colors with that.
        return far.map { isDark ? $0 * by : saturated(1 - $0 * by - least, 1 + 0.6 * (1 - by)) }
    }

    /// Eight bits have too few steps for a color that changes this slowly, and show them as
    /// stripes. Chance decides which of the nearest it is.
    private static func dithered(_ pixels: [SIMD4<Float>]) -> [UInt8] {
        var bytes = [UInt8](repeating: 255, count: pixels.count * 4)
        for (index, pixel) in pixels.enumerated() {
            let chance = (Float.random(in: -0.5..<0.5) + Float.random(in: -0.5..<0.5)) * 1.6
            for part in 0..<3 { bytes[index * 4 + part] = UInt8((pixel[part] * 255 + chance).rounded().clamped(to: 0...255)) }
        }
        return bytes
    }

    /// The same once more for the screen, which has eight bits too, over the whole card:
    /// black and white pixels that hide up to 3 of 255.
    static let grain: Image? = {
        let side = 128
        let bytes = (0..<side * side).flatMap { _ in
            let alpha = UInt8.random(in: 0...3), color = Bool.random() ? alpha : 0
            return [color, color, color, alpha]
        }
        return CGDataProvider(data: Data(bytes) as CFData).flatMap { data in
            CGImage(
                width: side, height: side, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: side * 4,
                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                provider: data, decode: nil, shouldInterpolate: false, intent: .defaultIntent
            )
        }.map { Image(decorative: $0, scale: 2).resizable(resizingMode: .tile) }
    }()
}

private extension Float {
    func clamped(to range: ClosedRange<Float>) -> Float { Swift.min(Swift.max(self, range.lowerBound), range.upperBound) }
}
