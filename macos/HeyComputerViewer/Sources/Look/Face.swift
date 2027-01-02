import SwiftUI

/// Computer's face while it lives: it has a mood, looks somewhere, reacts, blinks and glances around, all
/// on springs. `FacePicture` says how that looks.
///
/// What it looks at comes in this order: a pointer on it, its own reaction, the pointer anywhere, what it was
/// told to look at, and only then its pastime.
struct Face {
    enum Gaze: Equatable {
        /// A place, in the coordinates of its owner.
        case at(CGPoint)
        /// From its own middle, in units of its width.
        case toward(CGPoint)
    }

    enum Idle {
        case alive
        /// The same behind the edge of a bar, where a new outline would hardly be seen.
        case seated
        case nothing
    }

    private enum Pastime: Equatable { case wait, hold, ponder(Int) }
    private enum Blink: Equatable { case open, closing(again: Bool), opening(again: Bool) }

    /// How near its middle it can be touched.
    private static let touch = 0.5
    /// It is pressed slightly below where the pointer is, which pushes it down.
    static let pressBelow = 0.12
    /// Pokes that follow each other within this are one row, and so many of them offend it.
    private static let pokes = (within: 2.2, offend: 3)
    /// How long it looks at where a press or the pointer was.
    private static let pressed = 0.7, pointed = 1.5
    private static let rest = (glances: 4.0, ponders: 2.0)
    private static let drifts = ["cookie9", "cookie12", "cookie7"], poked = ["cookie6", "sunny", "pentagon"]

    private let look = Look.face
    private(set) var now = 0.0
    private var chance: Chance
    var isStill: Bool {
        didSet {
            guard isStill != oldValue else { return }
            live()
            aim()
        }
    }
    /// Its middle and its width, in the coordinates of its owner.
    var middle = CGPoint.zero
    var size = 1.0

    var mood = Mood.calm {
        didSet {
            guard mood != oldValue else { return }
            if pastimes(of: mood) == pastimes(of: oldValue) { wake() } else { live() }
            aim()
        }
    }
    /// How loud the voice is, from 0 to 1. Only some moods show it.
    var level = 0.0 { didSet { if level != oldValue { aim() } } }
    var idle: Idle {
        didSet {
            guard idle != oldValue else { return }
            live()
            aim()
        }
    }
    /// Nil is "at you", from where it glances around.
    var gaze: Gaze? {
        didSet {
            guard gaze != oldValue else { return }
            wake()
            aim()
        }
    }

    private var pointer: CGPoint?
    private var isPressed = false
    private(set) var pressPoint = CGPoint.zero
    private var reaction: ArraySlice<FaceLook.Beat> = []
    private var glance = CGPoint.zero
    private var isResting = false
    private var pokes = 0, lastPoke = -Double.infinity

    private(set) var pupils, brows, lean: SprungPoint
    private(set) var near, leftLift, rightLift, frown, open, tilt, press, loud: Sprung
    private(set) var blink = Eased(1)
    private var blinking = Blink.open
    private var outline = "cookie9"
    private var outlines: (from: [Double], to: [Double])
    private var morph: Sprung
    /// Turns of the body so far, and how fast it turns.
    private(set) var turned = 0.0
    private var turning = 0.0

    private var pastime = Pastime.wait
    private var blinkDue, outlineDue, pastimeDue, beatDue, restDue, forgetDue: Double?

    /// The same `seed` blinks at the same times.
    init(seed: UInt64, idle: Idle, isStill: Bool = false) {
        let springs = look.springs
        (chance, self.idle, self.isStill) = (Chance(state: seed), idle, isStill)
        (pupils, brows, lean) = (.init(springs.pupils, 0.008), .init(springs.brows, 0.008), .init(springs.lean, 0.02))
        (leftLift, rightLift, frown) = (.init(0, springs.mood, 0.1), .init(0, springs.mood, 0.1), .init(0, springs.mood, 0.05))
        (near, open, tilt) = (.init(0, springs.near, 0.002), .init(1, springs.quick, 0.002), .init(0, springs.lean, 0.02))
        (press, loud, morph) = (.init(0, springs.quick, 0.002), .init(0, springs.quick, 0.002), .init(1, springs.mood, 0.002))
        outlines = (look.outlines["cookie9"]!, look.outlines["cookie9"]!)
        live()
    }

    // MARK: What happens to it

    /// The pointer is somewhere, or has gone.
    mutating func point(at place: CGPoint?) {
        pointer = place
        if isPressed {
            guard let place else { return }
            if isAt(place) { pressPoint = inUnits(place) } else { isPressed = false }
        } else {
            forgetDue = place.map { _ in now + Self.pointed }
        }
        wake()
        aim()
    }

    func isAt(_ place: CGPoint) -> Bool { hypot(inUnits(place).x, inUnits(place).y) < Self.touch }

    /// Whether the place is on it, and so pushes it in.
    mutating func press(at place: CGPoint) -> Bool {
        isPressed = isAt(place)
        guard isPressed else { return false }
        (pointer, pressPoint, forgetDue) = (place, inUnits(place), nil)
        wake()
        aim()
        return true
    }

    /// One poke is a surprise, several in a row are an offence.
    mutating func release() {
        guard isPressed else { return }
        isPressed = false
        pokes = now - lastPoke < Self.pokes.within ? pokes + 1 : 1
        lastPoke = now
        if idle == .alive { change(to: Self.poked, look.springs.mood) }
        react(pokes < Self.pokes.offend ? look.reactions.surprise : look.reactions.offence)
        forgetDue = now + Self.pressed
    }

    mutating func nod() { react(look.reactions.nod) }

    private mutating func react(_ beats: [FaceLook.Beat]) {
        reaction = beats[...]
        showBeat()
    }

    private mutating func showBeat() {
        beatDue = reaction.first.map { now + $0.ms / 1000 }
        wake()
        aim()
    }

    // MARK: Life

    private var lives: Bool { !isStill && idle != .nothing }
    /// Only a calm face looks around. All other moods have something to do.
    private func pastimes(of mood: Mood) -> [CGPoint] {
        switch mood {
        case .calm where lives: look.life.glances
        case .thinking where lives: look.life.ponders
        default: []
        }
    }

    /// Starts what goes on without an end.
    private mutating func live() {
        (blinkDue, pastimeDue, glance) = (nil, nil, .zero)
        if lives { planBlink() } else { (blink, blinking) = (Eased(1), .open) }
        outlineDue = lives && idle == .alive ? now + look.life.shapeMs / 1000 : nil
        if mood == .thinking, lives { ponder(Int.random(in: 0..<look.life.ponders.count, using: &chance)) }
        if mood == .calm, lives { planGlance() }
        wake()
        aim()
    }

    private mutating func planBlink() { blinkDue = now + chance.seconds(look.life.blinkEveryMs) }

    private mutating func close(again: Bool) {
        blink.go(to: 0.06, ms: look.life.blinkCloseMs, isStill: isStill)
        blinking = .closing(again: again)
    }

    private mutating func goOnBlinking() {
        guard !blink.isMoving else { return }
        switch blinking {
        case .open: break
        case .closing(let again):
            blink.go(to: 1, ms: look.life.blinkOpenMs, isStill: isStill)
            blinking = .opening(again: again)
        case .opening(again: true): close(again: false)
        case .opening(again: false):
            blinking = .open
            planBlink()
        }
    }

    private mutating func planGlance() {
        pastimeDue = now + chance.seconds(look.life.glanceWaitMs) * (isResting ? Self.rest.glances : 1)
        pastime = .wait
    }

    private mutating func ponder(_ index: Int) {
        glance = look.life.ponders[index % look.life.ponders.count]
        pastime = .ponder(index + Int.random(in: 1...2, using: &chance))
        pastimeDue = now + chance.seconds(look.life.ponderMs) * (isResting ? Self.rest.ponders : 1)
    }

    private mutating func passTime() {
        switch pastime {
        case .wait:
            glance = look.life.glances.randomElement(using: &chance)!
            pastimeDue = now + chance.seconds(look.life.glanceHoldMs)
            pastime = .hold
        case .hold:
            glance = .zero
            planGlance()
        case .ponder(let index): ponder(index)
        }
        aim()
    }

    /// Something happened. After a while without that it rests: it still blinks and has a look now and then, and
    /// in between it is quite still.
    private mutating func wake() {
        isResting = false
        restDue = lives ? now + look.life.restAfterMs / 1000 : nil
    }

    /// Goes to the outline that comes after its own.
    private mutating func change(to names: [String], _ kind: SpringLook) {
        outlines.from = radii
        outline = names[((names.firstIndex(of: outline) ?? -1) + 1) % names.count]
        outlines.to = look.outlines[outline]!
        morph.jump(to: 0)
        morph.kind = kind.spring
        morph.go(to: 1, isStill: isStill)
    }

    /// From one outline to another over a round one: two rhythms of lobes at once look like a dent.
    var radii: [Double] {
        let way = morph.value, round = 0.46
        if way == 1 { return outlines.to }
        let old = max(0, min(1, 1 - way * 1.8)), new = max(0, min(1.4, (way - 0.25) / 0.75))
        return zip(outlines.from, outlines.to).map { max(0.3, min(0.6, round + old * ($0 - round) + new * ($1 - round))) }
    }

    // MARK: Springs

    /// The mood that shows.
    var shownMood: Mood { isPressed ? .braced : reaction.first?.mood ?? mood }

    private func inUnits(_ place: CGPoint) -> CGPoint { CGPoint(x: (place.x - middle.x) / size, y: (place.y - middle.y) / size) }

    /// Where it looks, and from 0 to 1 how near that is.
    private var aimed: (CGPoint, near: Double) {
        if let pointer, isPressed || reaction.isEmpty {
            let point = inUnits(pointer)
            return (point, max(0, min(1, 1.7 - 2 * hypot(point.x, point.y))))
        }
        if let beat = reaction.first { return (beat.look, 0) }
        return switch gaze {
        case .at(let place): (inUnits(place), 0)
        case .toward(let point): (point, 0)
        case nil: (glance, 0)
        }
    }

    /// Sends every spring to where the state says it belongs.
    private mutating func aim() {
        let mood = look.moods[shownMood]!, (point, near) = aimed
        leftLift.go(to: mood.lifts[0], isStill: isStill)
        rightLift.go(to: mood.lifts[1], isStill: isStill)
        frown.go(to: mood.frown, isStill: isStill)
        open.go(to: mood.open, isStill: isStill)
        tilt.go(to: mood.tilt, isStill: isStill)
        press.go(to: isPressed ? 1 : 0, isStill: isStill)
        loud.go(to: mood.voice > 0 ? level : 0, isStill: isStill)
        pupils.go(to: point, isStill: isStill)
        brows.go(to: point, isStill: isStill)
        lean.go(to: point, isStill: isStill)
        self.near.go(to: near, isStill: isStill)
    }

    // MARK: Time

    private var drifts: Bool { morph.isMoving && morph.kind == look.springs.drift.spring }
    private var hurries: Bool {
        pupils.isMoving || brows.isMoving || lean.isMoving || near.isMoving || leftLift.isMoving || rightLift.isMoving
            || frown.isMoving || open.isMoving || tilt.isMoving || press.isMoving || blinking != .open || morph.isMoving && !drifts
    }
    private var turns: Bool { lives && !isResting || turning > 0.02 }

    /// How many seconds from now the next picture is worth it.
    var pace: Double {
        // A blink now and then, of a face that nobody does anything with.
        if hurries { return isResting ? 1 / 30 : 1 / 60 }
        // A voice moves it by a point or two, and it turns by less.
        if drifts || loud.isMoving { return 1 / 30 }
        return turns ? 1 / 15 : untilNext
    }

    /// Of the eyes and brows alone.
    var paceOfEyes: Double { hurries || loud.isMoving ? 1 / 30 : untilNext }

    private var untilNext: Double {
        let due = [blinkDue, outlineDue, pastimeDue, beatDue, restDue, forgetDue].compactMap(\.self).min()
        return due.map { max(1 / 30, $0 - now) } ?? .infinity
    }

    mutating func advance(_ seconds: Double) {
        var left = seconds
        while left > 1e-9 {
            step(min(left, 1 / 120))
            left -= 1 / 120
        }
    }

    mutating func step(_ dt: Double) {
        now += dt
        func isDue(_ due: inout Double?) -> Bool {
            guard let at = due, at <= now + 0.0005 else { return false }
            due = nil
            return true
        }
        if isDue(&restDue) { isResting = true }
        if isDue(&forgetDue) {
            pointer = nil
            aim()
        }
        if isDue(&beatDue) {
            reaction = reaction.dropFirst()
            showBeat()
        }
        if isDue(&blinkDue) { close(again: Int.random(in: 0..<5, using: &chance) == 0) }
        if isDue(&outlineDue) {
            if !isResting, reaction.isEmpty, !isPressed { change(to: Self.drifts, look.springs.drift) }
            outlineDue = now + look.life.shapeMs / 1000
        }
        if isDue(&pastimeDue) { passTime() }
        pupils.step(dt); brows.step(dt); lean.step(dt); near.step(dt)
        leftLift.step(dt); rightLift.step(dt); frown.step(dt); open.step(dt); tilt.step(dt)
        press.step(dt); loud.step(dt); morph.step(dt); blink.step(dt)
        goOnBlinking()
        if turns {
            // It gets going and comes to a stop so slowly that neither catches the eye.
            turning += ((lives && !isResting ? 1 : 0) - turning) * (1 - exp(-dt / 0.35))
            turned = (turned + turning * dt * 1000 / look.life.turnMs).truncatingRemainder(dividingBy: 1)
        }
    }
}
