import AppKit
import QuartzCore
import SwiftUI
import ViewerShared

/// The assistant's presence: a wave that lies behind the composer all the time. While an answer is being
/// made it runs fast and splits the light into all colors; otherwise it drifts in the two of the wallpaper.
///
/// There are two pieces of glass. The wave is a lens of its own (`WaveLens`) and bends whatever is behind
/// the window; the composer's glass, which is the system's, blurs and bends that once more. Glass also
/// splits the light, red the least and blue the most, and the system's does not. The lens does it to what
/// is behind it, and `BentLight` to the lamps of the room, which can be seen on an empty page too.
struct GlassWave: NSViewRepresentable {
    let motion: WaveMotion
    let palette: WallpaperPalette
    let isWorking: Bool
    /// The crest jumps whenever this changes.
    let stepCount: Int

    func makeNSView(context: Context) -> GlassWaveView {
        let view = GlassWaveView(motion: motion)
        updateNSView(view, context: context)
        return view
    }

    func updateNSView(_ view: GlassWaveView, context: Context) {
        view.isDark = context.environment.colorScheme == .dark
        view.palette = palette
        view.isStill = context.environment.accessibilityReduceMotion
        view.isWorking = isWorking
        view.stepCount = stepCount
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView _: GlassWaveView, context _: Context) -> CGSize? {
        proposal.replacingUnspecifiedDimensions()
    }
}

/// Moves by its layer alone. A frame drawn by SwiftUI makes the window measure all of its content
/// again, which for something that never stops costs more than the wave itself.
final class GlassWaveView: NSView {
    var isDark = false { didSet { if isDark != oldValue { draw() } } }
    var palette: WallpaperPalette? { didSet { if palette != oldValue { draw() } } }
    var isStill = false { didSet { if isStill != oldValue { schedule() } } }
    var isWorking = false {
        didSet {
            guard isWorking != oldValue else { return }
            flow.head(for: isWorking ? 1 : 0, at: .now)
            schedule()
        }
    }

    var stepCount = 0 {
        didSet {
            guard stepCount != oldValue else { return }
            let now = Date.now
            step = (now, lift(at: now))
        }
    }

    private let motion: WaveMotion
    private var flow = Flow()
    private var step: (at: Date, from: Double)?
    private var frames: CADisplayLink?
    private var occlusion: (any NSObjectProtocol)?
    private let lens = WaveLens()
    private let light = CALayer()

    init(motion: WaveMotion) {
        self.motion = motion
        super.init(frame: .zero)
        wantsLayer = true
        // The outline of the composer, a little inside its border. Nothing of the wave shows beside it.
        layer?.cornerRadius = 23
        layer?.cornerCurve = .continuous
        layer?.masksToBounds = true
        light.contentsGravity = .resize
        lens?.layers.forEach { layer?.addSublayer($0) }
        layer?.addSublayer(light)
        // The page says in words what the turn does.
        setAccessibilityElement(false)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("init(coder:) is not supported") }

    /// Clicks and scrolling belong to what is behind it.
    override func hitTest(_: NSPoint) -> NSView? { nil }

    override func layout() {
        super.layout()
        draw()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        occlusion.map(NotificationCenter.default.removeObserver)
        occlusion = nil
        if let window {
            occlusion = NotificationCenter.default.addObserver(
                forName: NSWindow.didChangeOcclusionStateNotification, object: window, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated { self?.schedule() }
            }
        }
        schedule()
    }

    // MARK: Time

    /// It drifts so slowly that few frames are enough, and most of the time it only drifts. Nobody needs
    /// any in a window that is hidden.
    private func schedule() {
        let isVisible = window?.occlusionState.contains(.visible) == true
        guard isVisible, !isStill else {
            frames?.invalidate()
            frames = nil
            draw()
            return
        }
        if frames == nil {
            frames = displayLink(target: self, selector: #selector(tick))
            frames?.add(to: .main, forMode: .common)
        }
        let rate: Float = isWorking || !flow.isSettled(at: .now) ? 60 : 10
        if frames?.preferredFrameRateRange.preferred != rate {
            frames?.preferredFrameRateRange = CAFrameRateRange(minimum: rate, maximum: rate, preferred: rate)
        }
    }

    @objc private func tick() {
        draw()
        if !isWorking { schedule() }
    }

    private func lift(at date: Date) -> Double {
        step.map { motion.jump.lift(after: date.timeIntervalSince($0.at), from: $0.from) } ?? 0
    }

    // MARK: Drawing

    private func draw() {
        guard bounds.width > 1, bounds.height > 1 else { return }
        let ribbon = shape(at: .now)
        let image = BentLight(ribbon: ribbon, palette: palette, isDark: isDark).image()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        light.frame = bounds
        light.contents = image
        lens?.show(ribbon, in: bounds, colorSpace: window?.screen?.colorSpace?.cgColorSpace)
        CATransaction.commit()
    }

    private func shape(at date: Date) -> GlassRibbon {
        let time = motion.startMs / 1000 + (isStill ? 0 : flow.phase(at: date))
        let margin = min(bounds.width / 2, 110)
        return GlassRibbon(
            size: bounds.size,
            time: time,
            crest: margin + (bounds.width - 2 * margin) * motion.crossing(at: time),
            lift: isStill ? 0 : lift(at: date) * motion.jump.height,
            since: isStill ? nil : step.map { date.timeIntervalSince($0.at) },
            energy: isStill ? (isWorking ? 1 : 0) : flow.energy(at: date)
        )
    }
}

// MARK: - Flow

/// How far the wave has come, when its speed glides between drifting and running.
private struct Flow {
    /// Glass is heavier than the shapes on Android, which take the time from the same file.
    private static let running = 0.95
    private static let drifting = 0.05
    private static let glide = 0.9

    private var since = Date.now
    private var phase = 0.0
    private var from = 0.0
    private var target = 0.0

    /// 0 when it drifts, 1 when it runs.
    func energy(at date: Date) -> Double {
        target + (from - target) * exp(-max(0, date.timeIntervalSince(since)) / Self.glide)
    }

    /// Whether nobody sees the glide any more.
    func isSettled(at date: Date) -> Bool {
        date.timeIntervalSince(since) > Self.glide * 4
    }

    /// The integral of the speed.
    func phase(at date: Date) -> Double {
        let elapsed = max(0, date.timeIntervalSince(since))
        let energy = target * elapsed + (from - target) * Self.glide * (1 - exp(-elapsed / Self.glide))
        return phase + Self.drifting * elapsed + (Self.running - Self.drifting) * energy
    }

    mutating func head(for target: Double, at date: Date) {
        (phase, from) = (phase(at: date), energy(at: date))
        since = date
        self.target = target
    }
}

// MARK: - Shape

/// A ribbon that turns over as it runs along the wave, at one moment.
private struct GlassRibbon {
    let size: CGSize
    let time: Double
    /// Where the wave is highest and the ribbon widest.
    let crest: Double
    let lift: Double
    /// Seconds since the last step, which sends a swell out to both sides.
    let since: Double?
    /// 0 when it drifts, 1 when it runs.
    let energy: Double

    private static let reach = 170.0
    private static let shore = 48.0

    /// 1 at the crest, 0 far from it.
    func near(_ x: Double) -> Double {
        exp(-pow((x - crest) / Self.reach, 2))
    }

    /// 0 at both ends, where the ribbon runs out.
    func shore(_ x: Double) -> Double {
        smoothstep(0, Self.shore, min(x, size.width - x))
    }

    private func swell(_ x: Double) -> Double {
        guard let since, since < 1.4 else { return 0 }
        let front = abs(x - crest) - 420 * since
        return exp(-pow(front / 46, 2)) * (1 - since / 1.4)
    }

    func middle(_ x: Double) -> Double {
        let near = near(x)
        let wave = 13 * sin(x / 52 - time * 3.4) + 4 * sin(x / 83 + time * 2.1)
        return size.height / 2 + shore(x) * ((0.3 + 0.7 * near) * wave * (1 + 0.6 * energy) - lift * near)
    }

    func slope(_ x: Double) -> Double {
        (middle(x + 2) - middle(x - 2)) / 4
    }

    /// The angle by which the ribbon has turned over.
    func turn(_ x: Double) -> Double {
        x / 105 - time * 1.5 + 0.5 * sin(x / 170 + time * 0.8)
    }

    /// Half its height: small where one sees the ribbon from its edge.
    func half(_ x: Double) -> Double {
        let facing = cos(turn(x))
        let width = 8 + (20 + 14 * energy) * near(x) + 12 * swell(x)
        return 0.8 * smoothstep(0, 24, min(x, size.width - x)) + shore(x) * width * (0.1 + 0.9 * facing * facing).squareRoot()
    }
}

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
        return pixels.withUnsafeBytes { bytes in
            CGDataProvider(data: Data(bytes) as CFData)
        }.flatMap {
            CGImage(
                width: columns, height: rows, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: columns * 4,
                space: colorSpace,
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                provider: $0, decode: nil, shouldInterpolate: true, intent: .defaultIntent
            )
        }
    }
}

// MARK: - Lens

/// Bends what is behind the window along the ribbon, and splits its colors.
///
/// Public API cannot do that: only the window server has the pixels of other apps. The layer and the
/// filters are the ones that the system's own glass is made of. They are looked up at runtime, and without
/// them the wave is only what `BentLight` draws.
@MainActor
private final class WaveLens {
    /// The second one sees what the first one made. Both filters on one layer get in each other's way.
    let layers: [CALayer]
    private let maps = [CALayer(), CALayer()]

    /// The farthest that a point can come from, in points, times two.
    private static let bend = 64.0
    /// How much farther blue comes than red.
    private static let split = 26.0

    init?() {
        guard let backdrop = NSClassFromString("CABackdropLayer") as? CALayer.Type,
              let bend = Self.filter("displacementMap", amount: Self.bend),
              let split = Self.filter("chromaticAberrationMap", amount: Self.split) else { return nil }
        layers = [bend, split].map { filter in
            let layer = backdrop.init()
            // Also what other windows show.
            layer.setValue(true, forKey: "windowServerAware")
            layer.setValue(1.0, forKey: "scale")
            // Those of one group share one picture of what is behind them.
            layer.setValue("hey-computer-wave-\(filter)", forKey: "groupName")
            layer.filters = [filter]
            return layer
        }
        for (layer, map) in zip(layers, maps) {
            map.name = Self.mapName
            map.contentsGravity = .resize
            layer.addSublayer(map)
        }
    }

    private static let mapName = "map"

    private static func filter(_ type: String, amount: Double) -> NSObject? {
        let make = NSSelectorFromString("filterWithType:")
        guard let filters = NSClassFromString("CAFilter") as? NSObject.Type, filters.responds(to: make),
              let filter = filters.perform(make, with: type)?.takeUnretainedValue() as? NSObject,
              filter.responds(to: NSSelectorFromString("inputKeys")),
              let keys = filter.value(forKey: "inputKeys") as? [String],
              keys.contains("inputSourceSublayerName"), keys.contains("inputAmount") else { return nil }
        filter.setValue(mapName, forKey: "inputSourceSublayerName")
        filter.setValue(amount, forKey: "inputAmount")
        return filter
    }

    /// In the map, red and green say from where a point comes, with nothing in the middle of their range,
    /// and blue how much of it there is. The numbers have to arrive as they are, so it is in the color
    /// space of the screen.
    func show(_ ribbon: GlassRibbon, in bounds: CGRect, colorSpace: CGColorSpace?) {
        let image = ribbon.image(colorSpace: colorSpace ?? CGColorSpaceCreateDeviceRGB()) { x in
            let slope = ribbon.slope(x)
            let length = (1 + slope * slope).squareRoot()
            let thickness = ribbon.half(x) * (1 + 0.3 * ribbon.energy)
            let side = sin(ribbon.turn(x))
            return { across, coverage in
                // Like through a rod: larger in the middle, and turned back at the edges.
                let square = across * across
                let from = -thickness * across * (0.45 + 0.75 * square * square) + 9 * side * (1 - square)
                let x = max(-1, min(1, -from * slope / length / (Self.bend / 2)))
                let y = max(-1, min(1, from / length / (Self.bend / 2)))
                return UInt32(127.5 + 127.5 * x) | UInt32(127.5 + 127.5 * y) << 8
                    | UInt32(255 * coverage) << 16 | 255 << 24
            }
        }
        for (layer, map) in zip(layers, maps) {
            layer.frame = bounds
            map.frame = CGRect(origin: .zero, size: bounds.size)
            map.contents = image
        }
        // At rest the two colors of the wallpaper are enough.
        layers[1].opacity = Float(0.3 + 0.7 * ribbon.energy)
    }
}

// MARK: - Light

/// What one sees of the lamps around the ribbon, through it and at its edges.
private struct BentLight {
    let ribbon: GlassRibbon
    let isDark: Bool
    private let upper, lower: SIMD3<Double>

    init(ribbon: GlassRibbon, palette: WallpaperPalette?, isDark: Bool) {
        self.ribbon = ribbon
        self.isDark = isDark
        upper = Self.tint(palette?.primaryRgb, isDark: isDark)
        lower = Self.tint(palette?.secondaryRgb, isDark: isDark)
    }

    /// Colors of a wallpaper are made for text and can be nearly black. Light has the same hue, but shines.
    private static func tint(_ triplet: String?, isDark: Bool) -> SIMD3<Double> {
        guard let (red, green, blue) = triplet.flatMap(WallpaperPalette.parseRgbTriplet) else { return .one }
        let color = SIMD3(Double(red), Double(green), Double(blue)) / 255
        return color * max(1, (isDark ? 0.95 : 0.85) / max(color.max(), 0.05))
    }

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
        let gray = SIMD3(repeating: light.sum() / 3)
        light = (gray + (light - gray) * (0.55 + 0.75 * ribbon.energy))
        light.clamp(lowerBound: .zero, upperBound: .one)
        // Along its skin one does not see through glass.
        let skin = pow(abs(across), 11) * (across > 0 ? 0.72 : 0.5) * place.strength * (0.5 + 0.5 * ribbon.energy)
        let rainbow = isDark ? added(light) : taken(light, skin: skin)
        let duotone = duotone(at: place, across: across, fold: fold)
        return pixel((duotone + (rainbow - duotone) * ribbon.energy) * coverage)
    }

    /// The colors of the wallpaper, one along each edge. Between them it stays clear, because there one sees
    /// what the lens bends.
    private func duotone(at place: Place, across: Double, fold: Double) -> SIMD4<Double> {
        let mix = smoothstep(-0.75, 0.75, across + 0.5 * fold + 0.25 * place.side)
        let color = upper + (lower - upper) * mix
        let edge = pow(abs(across), 1.5)
        let opacity = ribbon.shore(place.x) * (0.55 + 0.45 * ribbon.near(place.x)) * (0.3 + 0.55 * edge)
        return SIMD4(color * opacity, opacity)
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

private func smoothstep(_ from: Double, _ to: Double, _ x: Double) -> Double {
    let t = max(0, min(1, (x - from) / (to - from)))
    return t * t * (3 - 2 * t)
}
