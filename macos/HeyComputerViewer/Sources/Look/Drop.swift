import SwiftUI

/// The way of the glass from the face in the menu bar to the composer, and back: a drop swells out of the menu
/// bar and hangs below it while somebody speaks. Then the same glass becomes the composer, and the face is thrown
/// from it to its seat. It is all one piece, so nothing is swapped and nothing fades.
///
/// Places are points in the window, with y going down. At first it is a composer that has always been there.
struct Drop {
    /// What there is of the glass.
    struct Body: Equatable, Sendable {
        var rect: CGRect
        var radius: Double
    }

    /// The face is thrown from the drop to its seat, or back.
    private struct Flight {
        let isOut: Bool
        let time, high: Double
        let from: CGPoint
        let sizes: (from: Double, to: Double)
        /// Degrees.
        let lean: Double
        var passed = 0.0
    }

    /// Half the drop, how far its middle is below the menu bar, and the corners of the composer.
    static let ball = 30.0
    private static let rest = 42.0
    static let corner = 24.0
    /// The size of the face in the menu bar, and in the drop, which is its body.
    static let inBar = 27.0
    private static let inDrop = 50.0
    /// Beside the words, and from the left edge of the drop to them.
    static let words = (room: 24.0, left: 62.0, size: 13.0)
    /// The glass widens late, so it is a drop for most of its way.
    private static let widens = 1.7
    /// It hangs on to the menu bar until it is so far out.
    private static let tearsAt = 0.94
    /// From the release of the key until the face is on its seat, and until nothing is left. An answer goes first.
    static let lands = 0.46
    private static let packs = 0.29, folds = 0.21
    static let leaves = 0.6, closes = folds + packs + leaves

    private static let emerge = SpringLook(damping: 0.62, stiffness: 120), withdraw = SpringLook(damping: 1, stiffness: 260)
    private static let grow = SpringLook(damping: 0.82, stiffness: 300)
    private static let flows = SpringLook(damping: 0.86, stiffness: 240), quick = SpringLook(damping: 0.9, stiffness: 420)
    private static let back = SpringLook(damping: 1, stiffness: 300)

    /// The middle of the face in the menu bar, the lower edge of that, and the composer as it will be.
    var icon = CGPoint.zero
    var roof = 0.0
    var field = CGRect.zero

    private var out = Sprung(1, emerge, 0.001), flow = Sprung(1, flows, 0.0006)
    private var wide = Sprung(0, grow, 0.05), tall = Sprung(2 * ball, grow, 0.05)
    private var torn = Eased(1)
    private var flight: Flight?
    /// It closes, and is over in so many seconds.
    private var next: (seconds: Double, step: Step)?
    private enum Step { case pack, leave }
    private(set) var isHeld = false
    /// The face is in the drop or on its way, and not in the hands of the wave.
    private(set) var hasFace = false
    /// It comes up in the drop from under the wave, and lies behind everything on its way over the edge.
    private var isUnder = false
    private(set) var isBehind = false
    /// The voice, from 0 to 1.
    var level = 0.0
    var isStill = false

    /// From 0, the drop, to 1, the composer.
    var part: Double { min(1, max(0, flow.value)) }
    var isField: Bool { part == 1 && !flow.isMoving }
    var isMoving: Bool {
        out.isMoving || flow.isMoving || wide.isMoving || tall.isMoving || torn.isMoving || flight != nil || next != nil
    }

    // MARK: What happens

    /// The key is down.
    mutating func comeOut() {
        if out.value == 0 || isField {
            (out, flow) = (Sprung(0, Self.emerge, 0.001), Sprung(0, Self.flows, 0.0006))
            (wide, tall, torn) = (Sprung(0, Self.grow, 0.05), Sprung(2 * Self.ball, Self.grow, 0.05), Eased(0))
        }
        (isHeld, hasFace, isBehind, isUnder, flight, next) = (true, true, false, false, nil, nil)
        out.kind = Self.emerge.spring
        out.go(to: 1, isStill: isStill)
        flow.go(to: 0, isStill: isStill)
    }

    /// How large the words in it are. Nothing if there are none.
    mutating func hold(_ words: CGSize) {
        wide.go(to: words.width > 0 ? words.width + Self.words.room : 0, isStill: isStill)
        tall.go(to: max(2 * Self.ball, words.height + Self.words.room), isStill: isStill)
    }

    /// The drop becomes the composer. `isQuick` if nothing was said.
    mutating func becomeField(isQuick: Bool) {
        let drop = drop, y = drop.rect.midY
        (isHeld, isUnder, next, level) = (false, false, nil, 0)
        out.go(to: 1, isStill: isStill)
        torn.go(to: 1, ms: 280, isStill: isStill)
        flow.kind = (isQuick ? Self.quick : Self.flows).spring
        flow.go(to: 1, isStill: isStill)
        // Not beyond the edge of the screen: after a tap the drop is hardly out of the menu bar.
        let high = max(10, min(84, (y + 0.17 * (field.minY - 16 - y) - 34 - roof) / 0.91))
        flight = isStill ? nil : Flight(
            isOut: true, time: Self.lands, high: high, from: CGPoint(x: drop.rect.minX + drop.radius, y: y),
            sizes: (faceInDrop, WaveBar.face.size), lean: -10
        )
        if isStill { hasFace = false }
    }

    /// Everything goes back the way it came. First an answer that is there folds.
    mutating func close(hasAnswer: Bool) { next = (hasAnswer && !isStill ? Self.folds : 0, .pack) }

    /// The composer closes around the face and is a drop again.
    private mutating func pack() {
        (hasFace, next) = (true, (Self.packs, .leave))
        hold(.zero)
        flow.kind = Self.back.spring
        flow.go(to: 0, isStill: isStill)
    }

    /// The face as it was when the composer closed: on its seat, or somewhere under the wave.
    mutating func take(from seat: CGPoint?) {
        isUnder = seat == nil
        guard let seat, !isStill else { return }
        isBehind = true
        flight = Flight(
            isOut: false, time: 0.31, high: 56, from: seat, sizes: (WaveBar.face.size, Self.inDrop), lean: 8
        )
    }

    /// The drop goes back into the menu bar.
    mutating func leave() {
        (isHeld, next, level) = (false, nil, 0)
        hold(.zero)
        torn.go(to: 1, ms: 280, isStill: isStill)
        out.kind = Self.withdraw.spring
        out.go(to: 0, isStill: isStill)
    }

    // MARK: Time

    enum Moment { case lands, packs }

    /// What has just come to pass.
    mutating func step(_ dt: Double) -> Moment? {
        out.step(dt); flow.step(dt); wide.step(dt); tall.step(dt); torn.step(dt)
        if isHeld, out.value >= Self.tearsAt, !torn.isMoving, torn.value == 0 { torn.go(to: 1, ms: 280, isStill: isStill) }
        if let (seconds, step) = next {
            next = (seconds - dt, step)
            if seconds <= dt {
                next = nil
                if step == .leave { leave() } else {
                    pack()
                    return .packs
                }
            }
        }
        guard var flight else { return nil }
        flight.passed += dt
        self.flight = flight.passed < flight.time ? flight : nil
        guard self.flight == nil else { return nil }
        isBehind = false
        guard flight.isOut else { return nil }
        hasFace = false
        return .lands
    }

    // MARK: Where everything is

    /// A ball, with the words in it to the left of its place.
    private var drop: Body {
        let size = min(1, max(0, out.value * 1.25)), high = size * (1 + 0.07 * level * size), half = Self.ball
        let wide = (2 * half + max(0, wide.value)) * size, y = mix(icon.y, roof + Self.rest, out.value)
        return Body(
            rect: CGRect(x: icon.x + half * size - wide, y: y - half * high, width: wide, height: max(2 * half, tall.value) * high),
            radius: half * high
        )
    }

    /// Nil is all of the composer, whatever its size is.
    var body: Body? {
        if isField { return nil }
        let drop = drop, part = part
        let wide = mix(drop.rect.width, field.width, pow(part, Self.widens)), high = mix(drop.rect.height, field.height, part)
        return Body(
            rect: CGRect(
                x: mix(drop.rect.midX, field.midX, flow.value) - wide / 2, y: mix(drop.rect.midY, field.midY, flow.value) - high / 2,
                width: wide, height: high
            ),
            radius: mix(drop.radius, Self.corner, part)
        )
    }

    /// What stays in the menu bar while the drop hangs on to it, from 0 to 1. The system melts both into one.
    var root: Double { min(1, out.value * 5) * (1 - torn.value) * (1 - part) }

    private var faceInDrop: Double { mix(Self.inBar, Self.inDrop, min(1, max(0, out.value))) * (1 + 0.12 * level) }

    /// The face outside of the wave. The jumps are thrown, not drawn.
    mutating func face() -> WaveBar.Place {
        guard let body else { return WaveBar.Place(x: field.minX, y: field.minY, nearness: 0) }
        let part = part, size = min(1, body.radius / Self.ball)
        var home = CGPoint(x: body.rect.minX + Self.ball * size, y: body.rect.midY), large = faceInDrop
        if let flight {
            // From where it was to where its goal is now: the glass moves below it in the meantime.
            let t = flight.passed / flight.time, full = WaveBar.face.size
            let goal = flight.isOut ? CGPoint(x: body.rect.minX + WaveBar.face.seat, y: body.rect.minY - WaveBar.seat * full) : home
            let y = mix(flight.from.y, goal.y, t * t * (1.6 - 0.6 * t)) - 4 * flight.high * t * (1 - t)
            large = mix(flight.sizes.from, flight.sizes.to, smoothstep(0, 0.8, t))
            // It changes sides while all of it is above.
            if t > 0.3 && y + large / 2 < body.rect.minY + 2 || t > 0.62 { isBehind = flight.isOut }
            let squash = 0.1 * smoothstep(200, 900, abs((1 - 2 * t) * 4 * flight.high / flight.time))
            return WaveBar.Place(
                x: mix(flight.from.x, goal.x, t), y: y, angle: flight.lean * sin(.pi * t), wide: 1 - squash / 2, high: 1 + squash,
                nearness: large / full, trunk: flight.isOut ? smoothstep(0, 0.3, t) : 1 - smoothstep(0.55, 0.85, t)
            )
        }
        if part == 0 {
            // It leaves the menu bar ahead of the glass.
            let way = min(1, max(0, out.value * 1.6))
            home = CGPoint(x: mix(icon.x, home.x, way), y: min(home.y, mix(icon.y, home.y, way)))
        } else if isUnder {
            large *= 1 - smoothstep(0.05, 0.6, part)
        }
        return WaveBar.Place(x: home.x, y: home.y, nearness: large / WaveBar.face.size, trunk: 0)
    }
}
