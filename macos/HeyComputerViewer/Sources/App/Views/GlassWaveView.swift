import AppKit
import QuartzCore
import SwiftUI
import ViewerShared

/// The assistant's presence: a wave that lies behind the composer all the time. While an answer is being
/// made it runs fast and splits the light into colors; otherwise it drifts, almost clear.
///
/// The glass is the composer's own, which is the system's: it blurs and bends what this draws. Glass also
/// splits the light, red the least and blue the most, and the system's does not. That is what `BentLight`
/// adds, and where the colors fall together again there is nothing to see but glass.
struct GlassWave: NSViewRepresentable {
    let motion: WaveMotion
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

    init(motion: WaveMotion) {
        self.motion = motion
        super.init(frame: .zero)
        wantsLayer = true
        // The outline of the composer, a little inside its border. Nothing of the wave shows beside it.
        layer?.cornerRadius = 23
        layer?.cornerCurve = .continuous
        layer?.masksToBounds = true
        layer?.contentsGravity = .resize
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
        let image = BentLight(ribbon: shape(at: .now), isDark: isDark).image()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer?.contents = image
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

// MARK: - Light

/// What one sees of the lamps around the ribbon, through it and at its edges.
private struct BentLight {
    let ribbon: GlassRibbon
    let isDark: Bool

    /// Points for each pixel. The composer blurs it all, but on a dark page not enough to hide larger ones.
    private static let grain = (x: 2.5, y: 1.5)

    func image() -> CGImage? {
        let columns = Int(ribbon.size.width / Self.grain.x)
        let rows = Int(ribbon.size.height / Self.grain.y)
        guard columns > 0, rows > 0 else { return nil }
        var pixels = [UInt32](repeating: 0, count: columns * rows)
        for column in 0..<columns {
            let place = Place(ribbon, x: (Double(column) + 0.5) * Self.grain.x)
            let first = max(0, Int((place.middle - place.half) / Self.grain.y) - 1)
            let last = min(rows - 1, Int((place.middle + place.half) / Self.grain.y) + 1)
            guard first <= last else { continue }
            for row in first...last {
                let distance = (Double(row) + 0.5) * Self.grain.y - place.middle
                // Without it, the edge would climb in steps.
                let coverage = max(0, min(1, (place.half - abs(distance)) / Self.grain.y + 0.5))
                let across = max(-1, min(1, distance / max(place.half, 0.5)))
                pixels[row * columns + column] = color(at: place, across: across, coverage: coverage)
            }
        }
        return pixels.withUnsafeBytes { bytes in
            CGDataProvider(data: Data(bytes) as CFData)
        }.flatMap {
            CGImage(
                width: columns, height: rows, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: columns * 4,
                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                provider: $0, decode: nil, shouldInterpolate: true, intent: .defaultIntent
            )
        }
    }

    /// What all points across the ribbon have in common.
    private struct Place {
        let x, middle, half, slope, side, strength: Double

        init(_ ribbon: GlassRibbon, x: Double) {
            self.x = x
            middle = ribbon.middle(x)
            half = ribbon.half(x)
            slope = (ribbon.middle(x + 2) - ribbon.middle(x - 2)) / 4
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
        // At rest there is less of it, and the colors almost fall together. Light stands out more in the dark.
        let rest = isDark ? 0.2 : 0.45
        let gray = SIMD3(repeating: light.sum() / 3)
        light = (gray + (light - gray) * (0.55 + 0.75 * ribbon.energy)) * (rest + (1 - rest) * ribbon.energy)
        light.clamp(lowerBound: .zero, upperBound: .one)
        // Along its skin one does not see through glass.
        let skin = pow(abs(across), 11) * (across > 0 ? 0.72 : 0.5) * place.strength * (0.5 + 0.5 * ribbon.energy)
        return isDark ? added(light, coverage: coverage) : taken(light, skin: skin, coverage: coverage)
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
    private func added(_ light: SIMD3<Double>, coverage: Double) -> UInt32 {
        pixel(light * coverage, opacity: light.max() * coverage)
    }

    /// Light missing from a white page.
    private func taken(_ light: SIMD3<Double>, skin: Double, coverage: Double) -> UInt32 {
        let left = (SIMD3(repeating: 1) - light * 0.86) * (1 - skin)
        let least = left.min()
        return pixel((left - least) * coverage, opacity: (1 - least) * coverage)
    }

    /// `color` is multiplied by the opacity already.
    private func pixel(_ color: SIMD3<Double>, opacity: Double) -> UInt32 {
        let parts = SIMD4(color, opacity).clamped(lowerBound: .zero, upperBound: .one) * 255
        return UInt32(parts.x) | UInt32(parts.y) << 8 | UInt32(parts.z) << 16 | UInt32(parts.w) << 24
    }
}

private func smoothstep(_ from: Double, _ to: Double, _ x: Double) -> Double {
    let t = max(0, min(1, (x - from) / (to - from)))
    return t * t * (3 - 2 * t)
}
