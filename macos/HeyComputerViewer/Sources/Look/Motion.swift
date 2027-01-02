import SwiftUI

// What everything of the face and the wave moves with. Nothing here reads a clock: the owner says how much
// time has passed, so that a picture can be repeated.

public enum Motion {
    /// All motion but that of the wave is so much faster than it was drawn: its reader has the animations of his
    /// phone at half their length, and it is to feel the same here.
    public static let speed = 2.0
}

/// A value on a spring. It can get a new target while it moves, and keeps its speed.
struct Sprung {
    private(set) var value: Double
    private(set) var target: Double
    private var speed = 0.0
    private(set) var isMoving = false
    var kind: Spring
    /// Closer than this, and slower than ten times this, it rests.
    private let precision: Double

    init(_ value: Double, _ kind: SpringLook, _ precision: Double) {
        (self.value, target, self.kind, self.precision) = (value, value, kind.spring, precision)
    }

    mutating func jump(to target: Double) { (value, self.target, speed, isMoving) = (target, target, 0, false) }

    mutating func go(to target: Double, isStill: Bool) {
        if isStill { jump(to: target) } else if target != self.target { (self.target, isMoving) = (target, true) }
    }

    /// Comes back to its target from a place beside it.
    mutating func setOff(from value: Double, speed: Double) { (self.value, self.speed, isMoving) = (value, speed, true) }
    mutating func kick(_ speed: Double) { (self.speed, isMoving) = (self.speed + speed, true) }

    mutating func step(_ dt: Double) {
        guard isMoving else { return }
        kind.update(value: &value, velocity: &speed, target: target, deltaTime: dt)
        if abs(value - target) < precision, abs(speed) < precision * 10 { jump(to: target) }
    }
}

/// A point on two springs.
struct SprungPoint {
    private var x, y: Sprung

    init(_ kind: SpringLook, _ precision: Double) { (x, y) = (Sprung(0, kind, precision), Sprung(0, kind, precision)) }

    var value: CGPoint { CGPoint(x: x.value, y: y.value) }
    var isMoving: Bool { x.isMoving || y.isMoving }
    mutating func go(to point: CGPoint, isStill: Bool) {
        x.go(to: point.x, isStill: isStill)
        y.go(to: point.y, isStill: isStill)
    }
    mutating func step(_ dt: Double) { x.step(dt); y.step(dt) }
}

/// A value that is there after a fixed time and never goes too far.
struct Eased {
    private static let curve = UnitCurve.bezier(startControlPoint: UnitPoint(x: 0.4, y: 0), endControlPoint: UnitPoint(x: 0.2, y: 1))

    private(set) var value: Double
    private var from: Double, target: Double
    private var passed = 0.0, time = 0.0

    init(_ value: Double) { (self.value, from, target) = (value, value, value) }

    var isMoving: Bool { passed < time }
    mutating func jump(to target: Double) { self = Eased(target) }

    mutating func go(to target: Double, ms: Double, isStill: Bool) {
        if isStill { return jump(to: target) }
        (from, self.target, passed, time) = (value, target, 0, ms / 1000)
    }

    mutating func step(_ dt: Double) {
        guard isMoving else { return }
        // The steps of a clock do not add up exactly.
        passed = min(time, passed + dt + 1e-9)
        value = mix(from, target, Self.curve.value(at: passed / time))
    }
}

/// The same on every run, so that a face blinks at the same times in two pictures (SplitMix64).
struct Chance: RandomNumberGenerator {
    var state: UInt64

    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }

    mutating func seconds(_ ms: [Double]) -> Double { .random(in: ms[0]...ms[1], using: &self) / 1000 }
}

func mix(_ from: Double, _ to: Double, _ part: Double) -> Double { from + (to - from) * part }

/// From 0 to 1 between two places, slow at both.
func smoothstep(_ from: Double, _ to: Double, _ x: Double) -> Double {
    let t = max(0, min(1, (x - from) / (to - from)))
    return t * t * (3 - 2 * t)
}

func bell(_ x: Double, _ width: Double) -> Double { exp(-(x / width) * (x / width)) }
