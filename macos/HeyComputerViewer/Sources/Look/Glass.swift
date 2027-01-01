import QuartzCore
import SwiftUI

// What the ribbon and the face are made of: a lens that bends what is behind it, and for the ribbon the lamps
// of the room in it.

extension GlassRibbon {
    /// Points for each pixel. The composer blurs it all, but on a dark page not enough to hide larger ones.
    private static let grain = (x: 2.5, y: 1.5)

    /// Asks for a color at each `x`, and there for each place across the ribbon, from -1 to 1.
    func image(
        colorSpace: CGColorSpace, _ column: (Double) -> (_ across: Double, _ coverage: Double) -> UInt32
    ) -> CGImage? {
        let columns = Int(size.width / Self.grain.x)
        let rows = Int(size.height / Self.grain.y)
        guard columns > 0, rows > 0 else { return nil }
        var pixels = [UInt32](repeating: 0, count: columns * rows)
        for index in 0..<columns {
            let x = (Double(index) + 0.5) * Self.grain.x
            let (middle, half) = (middle(x), half(x))
            let color = column(x)
            let first = max(0, Int((middle - half) / Self.grain.y) - 1)
            let last = min(rows - 1, Int((middle + half) / Self.grain.y) + 1)
            guard first <= last else { continue }
            for row in first...last {
                let distance = (Double(row) + 0.5) * Self.grain.y - middle
                // Without it, the edge would climb in steps.
                let coverage = max(0, min(1, (half - abs(distance)) / Self.grain.y + 0.5))
                pixels[row * columns + index] = color(max(-1, min(1, distance / max(half, 0.5))), coverage)
            }
        }
        return .of(pixels, columns: columns, colorSpace: colorSpace)
    }
}

// MARK: - Lens

/// Bends what is behind the window, and splits its colors.
///
/// Public API cannot do that: only the window server has the pixels of other apps. The layer and the
/// filters are the ones that the system's own glass is made of. They are looked up at runtime, and without
/// them there is only what is drawn on top.
@MainActor
final class Lens {
    struct Effect {
        let filter: String
        /// The farthest that a point can come from, in points, times two.
        let amount: Double

        static let bend = Effect(filter: "displacementMap", amount: 64)
        /// How much farther blue comes than red.
        static let split = Effect(filter: "chromaticAberrationMap", amount: 26)
    }

    /// Each one sees what the one before it made. Both filters on one layer get in each other's way.
    let layers: [CALayer]
    private let maps: [CALayer]
    private static let mapName = "map"

    init?(_ name: String, _ effects: [Effect]) {
        guard let backdrop = NSClassFromString("CABackdropLayer") as? CALayer.Type else { return nil }
        let filters = effects.compactMap(Self.filter)
        guard filters.count == effects.count else { return nil }
        layers = zip(effects, filters).map { effect, filter in
            let layer = backdrop.init()
            // Also what other windows show.
            layer.setValue(true, forKey: "windowServerAware")
            layer.setValue(1.0, forKey: "scale")
            // Those of one group share one picture of what is behind them.
            layer.setValue("hey-computer-\(name)-\(effect.filter)", forKey: "groupName")
            layer.filters = [filter]
            return layer
        }
        maps = layers.map { layer in
            let map = CALayer()
            map.name = Self.mapName
            map.contentsGravity = .resize
            layer.addSublayer(map)
            return map
        }
    }

    private static func filter(_ effect: Effect) -> NSObject? {
        let make = NSSelectorFromString("filterWithType:")
        guard let filters = NSClassFromString("CAFilter") as? NSObject.Type, filters.responds(to: make),
              let filter = filters.perform(make, with: effect.filter)?.takeUnretainedValue() as? NSObject,
              filter.responds(to: NSSelectorFromString("inputKeys")),
              let keys = filter.value(forKey: "inputKeys") as? [String],
              keys.contains("inputSourceSublayerName"), keys.contains("inputAmount") else { return nil }
        filter.setValue(mapName, forKey: "inputSourceSublayerName")
        filter.setValue(effect.amount, forKey: "inputAmount")
        return filter
    }

    /// A pixel of the map: from how many points beside it what is seen there comes, and how much of the glass there is.
    nonisolated static func pixel(x: Double, y: Double, coverage: Double) -> UInt32 {
        let most = Effect.bend.amount / 2
        func part(_ way: Double) -> UInt32 { UInt32(127.5 + 127.5 * max(-1, min(1, way / most))) }
        return part(x) | part(y) << 8 | UInt32(255 * coverage) << 16 | 255 << 24
    }

    /// The numbers of the map have to arrive as they are, so it is in the color space of the screen.
    func show(_ map: CGImage?, in bounds: CGRect) {
        for (layer, own) in zip(layers, maps) {
            layer.frame = bounds
            own.frame = CGRect(origin: .zero, size: bounds.size)
            own.contents = map
        }
    }
}

extension GlassRibbon {
    /// How it bends what is behind it.
    func lens(_ colorSpace: CGColorSpace) -> CGImage? {
        image(colorSpace: colorSpace) { x in
            let slope = slope(x), length = (1 + slope * slope).squareRoot()
            let thickness = half(x) * (1 + 0.3 * energy), side = sin(turn(x))
            return { across, coverage in
                // Like through a rod: larger in the middle, and turned back at the edges.
                let square = across * across
                let from = -thickness * across * (0.45 + 0.75 * square * square) + 9 * side * (1 - square)
                return Lens.pixel(x: -from * slope / length, y: from / length, coverage: coverage)
            }
        }
    }
}

extension CGImage {
    /// Of pixels whose colors are multiplied by their opacity.
    static func of(_ pixels: [UInt32], columns: Int, colorSpace: CGColorSpace) -> CGImage? {
        pixels.withUnsafeBytes { CGDataProvider(data: Data($0) as CFData) }.flatMap {
            CGImage(
                width: columns, height: pixels.count / columns, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: columns * 4,
                space: colorSpace, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                provider: $0, decode: nil, shouldInterpolate: true, intent: .defaultIntent
            )
        }
    }
}

// MARK: - Light

/// What one sees of the lamps around the ribbon, through it and at its edges.
struct BentLight {
    let ribbon: GlassRibbon
    let isDark: Bool

    func image() -> CGImage? {
        ribbon.image(colorSpace: CGColorSpace(name: CGColorSpace.sRGB)!) { x in
            let place = Place(ribbon, x: x)
            return { across, coverage in color(at: place, across: across, coverage: coverage) }
        }
    }

    /// What all points across the ribbon have in common.
    private struct Place {
        let x, slope, side, strength: Double

        init(_ ribbon: GlassRibbon, x: Double) {
            self.x = x
            slope = ribbon.slope(x)
            side = sin(ribbon.turn(x))
            let far = 0.26 + 0.3 * ribbon.energy
            strength = ribbon.shore(x) * (far + (1 - far) * ribbon.near(x))
        }
    }

    private func color(at place: Place, across: Double, coverage: Double) -> UInt32 {
        let cube = across * across * across
        let fold = 0.42 * sin(place.x / 46 + across * 1.1 + ribbon.time * 1.2)
            + 0.16 * sin(place.x / 23 - across * 1.9 - ribbon.time * 1.8)
        let angle = 0.75 * across + 1.15 * cube * across * across + 0.9 * place.side + 0.8 * place.slope + fold
        let split = (isDark ? 0.10 : 0.17) + 0.07 * ribbon.energy + 0.13 * abs(across) + 0.05 * abs(place.slope)
        var light = SIMD3(lamps(angle - split), lamps(angle), lamps(angle + split)) * place.strength
        // Clear at rest, and there is less of it. Light stands out more in the dark.
        let rest = isDark ? 0.3 : 0.5
        let gray = SIMD3(repeating: light.sum() / 3)
        light = (gray + (light - gray) * 1.3 * ribbon.energy) * (rest + (1 - rest) * ribbon.energy)
        light.clamp(lowerBound: .zero, upperBound: .one)
        // Along its skin one does not see through glass.
        let skin = pow(abs(across), 11) * (across > 0 ? 0.72 : 0.5) * place.strength * (0.5 + 0.5 * ribbon.energy)
        return pixel((isDark ? added(light) : taken(light, skin: skin)) * coverage)
    }

    /// How bright the room is in one direction. On paper, which is white, only what is darker shows, and
    /// that has to be slim.
    private func lamps(_ angle: Double) -> Double {
        let turn = 3.4
        let a = angle - turn * (angle / turn).rounded()
        return isDark
            ? lamp(a, 0.35, 0.80, soft: 0.10) + 0.8 * lamp(a, 1.12, 1.24, soft: 0.07) + 0.6 * lamp(a, -1.15, -0.80, soft: 0.14)
            : 0.8 * lamp(a, 0.42, 0.72, soft: 0.16) + 0.95 * lamp(a, 1.13, 1.19, soft: 0.07) + 0.6 * lamp(a, -1.20, -0.85, soft: 0.18)
    }

    private func lamp(_ a: Double, _ from: Double, _ to: Double, soft: Double) -> Double {
        smoothstep(from - soft, from + soft, a) * (1 - smoothstep(to - soft, to + soft, a))
    }

    /// Light on a dark page.
    private func added(_ light: SIMD3<Double>) -> SIMD4<Double> {
        SIMD4(light, light.max())
    }

    /// Light missing from a white page.
    private func taken(_ light: SIMD3<Double>, skin: Double) -> SIMD4<Double> {
        let left = (SIMD3(repeating: 1) - light * 0.86) * (1 - skin)
        let least = left.min()
        return SIMD4(left - least, 1 - least)
    }

    /// The color is multiplied by the opacity already.
    private func pixel(_ color: SIMD4<Double>) -> UInt32 {
        let parts = color.clamped(lowerBound: .zero, upperBound: .one) * 255
        return UInt32(parts.x) | UInt32(parts.y) << 8 | UInt32(parts.z) << 16 | UInt32(parts.w) << 24
    }
}
