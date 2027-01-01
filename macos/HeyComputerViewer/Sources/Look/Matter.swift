import SwiftUI

/// How far the wave has come. Its speed glides between drifting and running, so it keeps its place when
/// that changes.
struct Flow {
    private let look = Look.turn
    private(set) var now = 0.0
    private var since = 0.0, phase = 0.0
    private var from = 0.0, target = 0.0
    private var crest = Sprung(0, SpringLook(damping: Look.turn.wave.jump.damping, stiffness: Look.turn.wave.jump.stiffness), 0.002)
    private var stepped: Double?
    var isStill = false

    mutating func step(_ dt: Double) {
        now += dt
        crest.step(dt)
    }

    /// 0 when it drifts, 1 when it runs.
    var energy: Double { isStill ? target : target + (from - target) * exp(-(now - since) / look.flow.glide) }
    /// Whether somebody sees how it gets faster or slower, or jumps.
    var isLively: Bool { target > 0 || from > 0 && now - since < look.flow.glide * 4 || crest.isMoving }

    mutating func run(_ isRunning: Bool) {
        guard (isRunning ? 1 : 0) != target else { return }
        (phase, from) = (way, energy)
        (since, target) = (now, isRunning ? 1 : 0)
    }

    /// The crest jumps from where it is, and a swell runs out to both sides.
    mutating func jump() {
        guard !isStill else { return }
        crest.setOff(from: crest.value, speed: look.wave.jump.velocity)
        stepped = now
    }

    /// The integral of the speed.
    private var way: Double {
        let passed = now - since, glide = look.flow.glide
        let energy = target * passed + (from - target) * glide * (1 - exp(-passed / glide))
        return phase + look.flow.drifting * passed + (look.flow.running - look.flow.drifting) * energy
    }

    /// The ribbon at this moment. Without motion there is one picture for rest and one for work.
    func ribbon(_ size: CGSize) -> GlassRibbon {
        let time = look.wave.startMs / 1000 + (isStill ? 0 : way), margin = min(size.width / 2, 110)
        // Slower at the ends, where it turns.
        let crossing = (1 - cos(.pi * time * 1000 / look.wave.crossingMs)) / 2
        return GlassRibbon(
            size: size, time: time, crest: margin + (size.width - 2 * margin) * crossing,
            lift: isStill ? 0 : crest.value * look.wave.jump.height, since: isStill ? nil : stepped.map { now - $0 }, energy: energy
        )
    }
}

/// The surface of the matter: a row of columns joined by springs, which carries every splash to the walls and
/// back. Heights are points above rest. It sleeps when it is calm.
struct Columns {
    /// The places on it are those of a composer of this width. Every other one is laid onto it.
    static let width = 755.0
    private static let count = 152, gap = width / Double(count - 1), dt = 1.0 / 240

    private let look = Look.turn.vessel
    private var height = [Double](repeating: 0, count: count)
    private var speed = [Double](repeating: 0, count: count)
    private var spare = 0.0
    private(set) var isAwake = false
    /// More of it stills it sooner.
    var damping = Look.turn.vessel.damping

    mutating func step(_ dt: Double) {
        guard isAwake else { return }
        spare += dt + 1e-9
        while spare >= Self.dt {
            part()
            spare -= Self.dt
        }
        if !zip(height, speed).contains(where: { abs($0) > 0.03 || abs($1) > 0.9 }) { calm() }
    }

    private mutating func part() {
        let pull = look.pull * look.pull, joined = (look.speed / Self.gap) * (look.speed / Self.gap), last = Self.count - 1
        var before = height[1]
        for i in 0...last {
            // The ends are walls, which send every wave back.
            let here = height[i], after = i < last ? height[i + 1] : height[last - 1]
            speed[i] += (joined * (before + after - 2 * here) - pull * here - 2 * damping * speed[i]) * Self.dt
            before = here
        }
        // A little of each speed goes to the neighbors, or a saw of single columns would stay.
        var left = speed[0]
        for i in 1..<last {
            let own = speed[i]
            speed[i] += 0.02 * (left + speed[i + 1] - 2 * own)
            left = own
        }
        for i in 0...last { height[i] += speed[i] * Self.dt }
    }

    private func near(_ x: Double, _ reach: Double) -> ClosedRange<Int> {
        let last = Double(Self.count - 1)
        return Int(max(0, min(last, ((x - reach) / Self.gap).rounded(.down))))...Int(max(0, min(last, ((x + reach) / Self.gap).rounded(.up))))
    }

    /// A bump at once. It splits and runs out to both sides.
    mutating func lift(_ x: Double, width: Double, height: Double) {
        for i in near(x, 3 * width) { self.height[i] += height * bell(Double(i) * Self.gap - x, width) }
        isAwake = true
    }

    /// The place bobs up, and the wave follows.
    mutating func push(_ x: Double, width: Double, speed: Double) {
        for i in near(x, 3 * width) { self.speed[i] += speed * bell(Double(i) * Self.gap - x, width) }
        isAwake = true
    }

    /// Holds a place at a height, for a voice that makes waves.
    mutating func drive(_ x: Double, height: Double) {
        for i in near(x, 24) {
            let part = bell(Double(i) * Self.gap - x, 10)
            self.height[i] = mix(self.height[i], height, part)
            speed[i] *= 1 - part
        }
        isAwake = true
    }

    mutating func calm() {
        height = .init(repeating: 0, count: Self.count)
        speed = height
        (spare, isAwake) = (0, false)
    }

    func at(_ x: Double) -> Double {
        guard isAwake else { return 0 }
        let place = max(0, min(Double(Self.count - 1), x / Self.gap)), i = min(Self.count - 2, Int(place))
        return mix(height[i], height[i + 1], place - Double(i))
    }

    var ends: (left: Double, right: Double) { (height[0], height[Self.count - 1]) }
}

/// A ribbon of glass that turns over as it runs along the wave, at one moment.
struct GlassRibbon {
    /// A ring of light that runs out from a splash. The ribbon is thicker there.
    struct Ring {
        let x, power, since: Double
    }

    let size: CGSize
    let time: Double
    /// Where the wave is highest and the ribbon widest.
    var crest: Double
    let lift: Double
    /// Seconds since the last step, which sends a swell out to both sides.
    let since: Double?
    /// 0 when it drifts, 1 when it runs.
    var energy: Double
    /// What a splash, a step or a voice has done to the matter that it lies in.
    var columns: Columns?
    var ring: Ring?
    /// The matter comes to meet the face: where, and how far.
    var caught: (x: Double, height: Double)?

    private static let reach = 170.0, shore = 48.0, swell = (speed: 420.0, width: 46.0, seconds: 1.4)

    /// 1 at the crest, 0 far from it.
    func near(_ x: Double) -> Double { bell(x - crest, Self.reach) }
    /// 0 at both ends, where the ribbon runs out.
    func shore(_ x: Double) -> Double { smoothstep(0, Self.shore, min(x, size.width - x)) }

    private func swell(_ x: Double, from middle: Double, since: Double?) -> Double {
        guard let since, since < Self.swell.seconds else { return 0 }
        return bell(abs(x - middle) - Self.swell.speed * since, Self.swell.width) * (1 - since / Self.swell.seconds)
    }

    private func up(_ x: Double) -> Double { columns?.at(x * Columns.width / size.width) ?? 0 }

    func middle(_ x: Double) -> Double {
        let near = near(x)
        let wave = 13 * sin(x / 52 - time * 3.4) + 4 * sin(x / 83 + time * 2.1)
        return size.height / 2 + shore(x) * ((0.3 + 0.7 * near) * wave * (1 + 0.6 * energy) - lift * near) - up(x)
    }

    func slope(_ x: Double) -> Double { (middle(x + 2) - middle(x - 2)) / 4 }
    /// The angle by which the ribbon has turned over.
    func turn(_ x: Double) -> Double { x / 105 - time * 1.5 + 0.5 * sin(x / 170 + time * 0.8) }

    /// Half its height: small where one sees the ribbon from its edge.
    func half(_ x: Double) -> Double {
        let facing = cos(turn(x)), up = up(x)
        var width = 8 + (20 + 14 * energy) * near(x) + 12 * swell(x, from: crest, since: since) + (up > 0 ? 2.4 : 0.8) * up
        if let caught { width += 1.6 * caught.height * bell(x - caught.x, 34) }
        if let ring { width += ring.power * swell(x, from: ring.x, since: ring.since) }
        return 0.8 * smoothstep(0, 24, min(x, size.width - x)) + shore(x) * max(0, width) * (0.1 + 0.9 * facing * facing).squareRoot()
    }

    /// Where its upper edge is.
    func surface(_ x: Double) -> Double { middle(x) - half(x) }
}
