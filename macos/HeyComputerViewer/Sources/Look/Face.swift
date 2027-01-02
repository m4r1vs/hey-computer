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

    /// For each beat of listening another outline, and all of them with room for the eyes. Otherwise it is the first.
    private static let shapes = ["cookie9", "pentagon", "sunny", "cookie6", "cookie12", "cookie7"]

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
            if pastimes(of: mood) == pastimes(of: oldValue), mood != .listening, oldValue != .listening { wake() } else { live() }
            aim()
        }
    }
    /// It blinks, looks around and turns, all by itself.
    var isAlive: Bool {
        didSet {
            guard isAlive != oldValue else { return }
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
    private(set) var near, leftLift, rightLift, frown, open, tilt, press: Sprung
    private(set) var blink = Eased(1)
    private var blinking = Blink.open
    /// Turns of the body so far, and how fast it turns.
    private(set) var turned = 0.0
    private var turning = 0.0

    /// How far the body is on its way from one outline to the next.
    private var way: Sprung
    private var shape = 0
    private var outlines = (from: [Double](), to: [Double]())

    private var pastime = Pastime.wait
    private var blinkDue, shapeDue, pastimeDue, beatDue, restDue, forgetDue: Double?

    /// The same `seed` blinks at the same times.
    init(seed: UInt64, isAlive: Bool = true, isStill: Bool = false) {
        let springs = look.springs
        (chance, self.isAlive, self.isStill) = (Chance(state: seed), isAlive, isStill)
        (pupils, brows, lean) = (.init(springs.pupils, 0.008), .init(springs.brows, 0.008), .init(springs.lean, 0.02))
        (leftLift, rightLift, frown) = (.init(0, springs.mood, 0.1), .init(0, springs.mood, 0.1), .init(0, springs.mood, 0.05))
        (near, open, tilt) = (.init(0, springs.near, 0.002), .init(1, springs.quick, 0.002), .init(0, springs.lean, 0.02))
        press = .init(0, springs.quick, 0.002)
        way = .init(1, springs.mood, 0.002)
        outlines.to = look.outlines[Self.shapes[0]]!
        outlines.from = outlines.to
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

    private var lives: Bool { !isStill && isAlive }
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
        if mood == .thinking, lives { ponder(Int.random(in: 0..<look.life.ponders.count, using: &chance)) }
        if mood == .calm, lives { planGlance() }
        shapeDue = mood == .listening && lives ? now + look.life.beatMs / 1000 : nil
        if shapeDue == nil { change(shape: 0) }
        wake()
        aim()
    }

    private mutating func change(shape: Int) {
        guard shape != self.shape else { return }
        outlines = (radii, look.outlines[Self.shapes[shape]]!)
        self.shape = shape
        way.jump(to: 0)
        way.go(to: 1, isStill: isStill)
    }

    /// The outline of the body, as distances from its middle. It changes over a round one: two rhythms of lobes at
    /// once would cancel each other out here and there, and look like a dent.
    var radii: [Double] {
        guard way.isMoving else { return outlines.to }
        let round = 0.46, old = max(0, min(1, 1 - way.value * 1.8)), new = max(0, min(1.4, (way.value - 0.25) / 0.75))
        return zip(outlines.from, outlines.to).map { max(0.3, min(0.6, round + old * ($0 - round) + new * ($1 - round))) }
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
        pupils.go(to: point, isStill: isStill)
        brows.go(to: point, isStill: isStill)
        lean.go(to: point, isStill: isStill)
        self.near.go(to: near, isStill: isStill)
    }

    // MARK: Time

    private var hurries: Bool {
        pupils.isMoving || brows.isMoving || lean.isMoving || near.isMoving || leftLift.isMoving || rightLift.isMoving
            || frown.isMoving || open.isMoving || tilt.isMoving || press.isMoving || way.isMoving || blinking != .open
    }
    private var turns: Bool { lives && !isResting || turning > 0.02 }

    /// How many seconds from now the next picture is worth it.
    var pace: Double {
        // A blink now and then, of a face that nobody does anything with.
        if hurries { return isResting ? 1 / 30 : 1 / 60 }
        return turns ? 1 / 15 : untilNext
    }

    /// Of the eyes and brows alone.
    var paceOfEyes: Double { hurries ? 1 / 30 : untilNext }

    private var untilNext: Double {
        let due = [blinkDue, shapeDue, pastimeDue, beatDue, restDue, forgetDue].compactMap(\.self).min()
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
        if isDue(&pastimeDue) { passTime() }
        if isDue(&shapeDue) {
            change(shape: (shape + 1) % Self.shapes.count)
            shapeDue = now + look.life.beatMs / 1000
        }
        // A blink, and the time between two of them, is that of a person.
        blink.step(dt)
        let fast = dt * Motion.speed
        pupils.step(fast); brows.step(fast); lean.step(fast); near.step(fast)
        leftLift.step(fast); rightLift.step(fast); frown.step(fast); open.step(fast); tilt.step(fast)
        press.step(fast); way.step(fast)
        goOnBlinking()
        if turns {
            // It gets going and comes to a stop so slowly that neither catches the eye.
            turning += ((lives && !isResting ? 1 : 0) - turning) * (1 - exp(-dt / 0.35))
            turned = (turned + turning * dt * 1000 / look.life.turnMs).truncatingRemainder(dividingBy: 1)
        }
    }
}
