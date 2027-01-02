import SwiftUI

/// The wave in a composer, and the face that sits behind its edge: what both do says what the conversation is
/// at. While Computer thinks the face is under the surface, until the first words of the answer.
///
/// The face never fades, and is never in another place from one picture to the next: it is on its seat, on its
/// way in or out, or under the surface. It ends the jump that it is in before it turns round. All places are
/// points from the upper left corner of the composer.
public struct WaveBar {
    public enum State: Equatable {
        case rest, typing, listening, thinking, question
        /// The first words of the answer are there, and Computer still works.
        case answering
        case answer, stopped
    }

    /// `carried` is a face that `Drop` has.
    private enum Phase { case seat, dive, under, rise, carried }
    private enum Later { case lookUp, calmDown, enjoy, wonder }

    /// The face on its seat and on its way, from its middle.
    struct Place {
        var x, y: Double
        /// Degrees.
        var angle = 0.0
        var wide = 1.0, high = 1.0
        /// It goes away from the reader as it goes down behind the glass: 1 is here, 0 is gone.
        var nearness = 1.0
        /// How much of its body it has. Without one there are only eyes and brows.
        var trunk = 1.0
    }

    /// The width of the face, and where its middle is from the left edge of the composer.
    static let face = (size: 52.0, seat: 68.0)
    /// So far above the composer the face reaches on its seat.
    public static let room = 42.0
    /// From the right edge to the middle of the button with the microphone.
    private static let button = 30.0
    /// Parts of the face: how far its middle is above the edge, where the surface feels it on its way in and out,
    /// and how deep below the surface and the edge it is when nothing of it is left.
    static let seat = 0.27
    private static let wet = (in: 0.42, out: 0.3), above = 0.62
    private static let depth = (surface: (-0.15, 0.5), edge: (0.25, 0.7))
    private static let crouch = 6.0
    /// The power of the light that runs out from a splash.
    private static let rings = (in: 26.0, out: 18.2)
    /// Somebody holds the key for so many seconds and says nothing.
    private static let silence = 2.6
    /// How fast the wave follows a voice, in 1/s.
    private static let hears = 14.0

    private let look = Look.face.jump, turn = Look.turn

    var size = CGSize(width: Columns.width, height: 88) { didSet { if size != oldValue { settle() } } }
    private(set) var state = State.rest
    private(set) var face: Face
    private var flow = Flow()
    private var columns = Columns()

    /// The edge that the face looks over, above the composer: of a sheet that stands on it.
    private var line = Sprung(0, SpringLook(damping: 0.86, stiffness: 240), 0.05)
    /// Where the edge is now. In a jump the face keeps to the one that it knew when it left.
    private(set) var wantedLine = 0.0
    private var phase = Phase.under, began = 0.0
    private var flight: (from: Double, to: Double, speed: Double, seconds: Double)?
    /// All of it has been above the edge, it has been in the surface, and there is something to nod about.
    private var isClear = false, isWet = false, cheers = false
    private var hop = Sprung(0, Look.face.springs.quick, 0.02), squash = Sprung(0, Look.face.springs.quick, 0.001)
    private(set) var place = Place(x: 0, y: 0, nearness: 0)
    private var later: (at: Double, Later)?

    private var caught = Sprung(0, Look.face.springs.mood, 0.02)
    private var ring: (x: Double, at: Double, power: Double)?
    private var flood = Eased(0)
    private(set) var heard = 0.0
    /// The voice, from 0 to 1.
    var loudness = 0.0
    private var give = (left: Sprung(0, Look.face.springs.quick, 0.02), right: Sprung(0, Look.face.springs.quick, 0.02))

    /// What the face looks at while somebody types: the caret.
    var caret: CGPoint? { didSet { if caret != oldValue, state == .typing, phase == .seat { face.gaze = caret.map { .at($0) } } } }

    /// Its window has it. Without the keyboard the wave and the face move while Computer works or listens, and hold
    /// still at rest.
    var hasKeyboard = true { didSet { live() } }

    var isStill: Bool {
        get { flow.isStill }
        set {
            guard flow.isStill != newValue else { return }
            flow.isStill = newValue
            face.isStill = newValue
            if newValue {
                columns.calm()
                (ring, heard) = (nil, 0)
                for spring in [\WaveBar.caught, \.give.left, \.give.right, \.hop, \.squash] { self[keyPath: spring].jump(to: 0) }
                line.jump(to: line.target)
                flood.jump(to: state == .listening ? 1 : 0)
            }
            if phase == .seat { express() }
            settle()
        }
    }

    init(seed: UInt64) {
        face = Face(seed: seed, isAlive: false)
        face.size = Self.face.size
    }

    // MARK: What happens

    mutating func show(_ state: State) {
        guard state != self.state else { return }
        let before = self.state
        (self.state, later) = (state, nil)
        flow.run(state == .thinking || state == .answering)
        flood.go(to: state == .listening ? 1 : 0, ms: state == .listening ? turn.voice.floodMs : turn.voice.ebbMs, isStill: isStill)
        columns.damping = state == .stopped ? turn.vessel.stopped : turn.vessel.damping
        if state != .listening { loudness = 0 }
        live()
        // A short answer is over before the face is on its seat.
        if before == .thinking { cheers = state == .answering || state == .answer }
        if phase == .seat || phase == .carried { express() }
        settle()
    }

    /// A step of the work: the crest jumps and throws a swell to both sides.
    mutating func step() {
        guard !isStill else { return }
        flow.jump()
        columns.lift(flow.ribbon(size).crest * Columns.width / size.width, width: turn.step.width, height: turn.step.height)
        if phase == .seat { hop.kick(-look.hop) }
    }

    /// The edge that the face looks over is so far above the composer. `glides` if it gets there by itself and not
    /// under the hand of the reader.
    mutating func setLine(_ above: Double, glides: Bool) {
        wantedLine = above
        if phase == .seat, glides { line.go(to: above, isStill: isStill) } else if phase != .dive, phase != .rise { line.jump(to: above) }
        if [.question, .answering, .answer].contains(state), phase == .seat, later != nil || state == .question { face.gaze = .at(read) }
        settle()
    }

    mutating func point(at place: CGPoint?) { if phase == .seat { face.point(at: place) } }
    func isOnFace(_ place: CGPoint) -> Bool { phase == .seat && face.isAt(place) }
    mutating func press(at place: CGPoint) -> Bool { phase == .seat && face.press(at: place) }
    mutating func release() { face.release() }

    /// Somebody else moves the face from now on, until it lands.
    mutating func carry(_ place: Place) {
        if phase != .carried {
            enter(.carried)
            express()
        }
        self.place = place
        settle()
    }

    /// It comes down on its seat with some speed.
    mutating func land() {
        if !isStill {
            hop.setOff(from: -2, speed: 117)
            squash.kick(-2.4)
        }
        enter(.seat)
        settle()
    }

    /// Nil while it is under the wave.
    var placeInSight: CGPoint? { place.nearness > 0.5 ? CGPoint(x: place.x, y: place.y) : nil }

    /// There are words beside it, in the drop.
    mutating func hear() {
        guard phase == .carried, state == .listening else { return }
        (face.mood, face.gaze, later) = (.listening, .toward(CGPoint(x: 0.9, y: 0.1)), nil)
    }

    /// What was said is thrown away.
    mutating func sulk() { face.mood = .sulking }

    /// How far the walls have given way.
    var given: (left: Double, right: Double) { (give.left.value, give.right.value) }

    // MARK: The face

    private var dives: Bool { state == .thinking && !isStill }

    /// About where an answer or a question is: on the sheet below the face, or on the page above it.
    private var read: CGPoint { CGPoint(x: 300, y: wantedLine > 0 ? 70 - wantedLine : -104) }

    private mutating func express() {
        let life = Look.face.life
        face.level = 0
        switch state {
        case .rest: (face.mood, face.gaze) = (.calm, nil)
        case .typing: (face.mood, face.gaze) = (.reading, caret.map { .at($0) })
        case .listening:
            (face.mood, face.gaze) = (.listening, nil)
            if phase == .carried { later = (flow.now + Self.silence, .wonder) }
        // Only without motion it is seen while it works.
        case .thinking: if isStill { (face.mood, face.gaze) = (.thinking, nil) }
        case .question: (face.mood, face.gaze) = (.asking, .at(read))
        case .answering, .answer:
            (face.mood, face.gaze) = (.calm, .at(read))
            later = (flow.now + life.answerMs / 1000, .lookUp)
        case .stopped:
            (face.mood, face.gaze) = (.puzzled, nil)
            later = (flow.now + life.puzzledMs / 1000, .calmDown)
        }
    }

    /// Whether it blinks and looks around. Nobody sees that under the surface.
    private mutating func live() {
        face.isAlive = phase != .under && (hasKeyboard || [.thinking, .answering, .listening].contains(state))
    }

    private mutating func enter(_ phase: Phase) {
        self.phase = phase
        (began, flight, isClear, isWet) = (flow.now, nil, false, false)
        live()
        switch phase {
        case .seat:
            line.go(to: wantedLine, isStill: isStill)
            express()
            if cheers { face.nod() }
            cheers = false
        case .dive:
            line.jump(to: line.value)
            (face.level, face.mood, face.gaze) = (0, .braced, .toward(CGPoint(x: 0.6, y: 0.5)))
            caught.kind = Look.face.springs.mood.spring
            caught.go(to: turn.splash.catch.height, isStill: isStill)
            later = (flow.now + 0.3, .enjoy)
        case .under:
            line.jump(to: wantedLine)
            caught.go(to: 0, isStill: isStill)
        case .rise:
            (face.mood, face.gaze) = (.surprised, .toward(CGPoint(x: -0.5, y: -0.6)))
        case .carried:
            hop.jump(to: 0)
            squash.jump(to: 0)
        }
    }

    private var edge: Double { -line.value }
    private var seatY: Double { edge - Self.seat * Self.face.size }
    /// Where it goes into the wave and comes out of it.
    private var entry: Double { Self.face.seat + look.beside * Self.face.size }
    private var deep: Double { max(0, ribbon.surface(entry)) + look.deep * Self.face.size }

    /// Puts the face where it belongs at this moment.
    private mutating func settle() {
        defer { face.middle = CGPoint(x: place.x, y: place.y) }
        if isStill, phase != .seat, phase != .carried {
            hop.jump(to: 0)
            enter(.seat)
        }
        let seat = Place(x: Self.face.seat, y: seatY + hop.value, wide: 1 - 0.5 * squash.value, high: 1 + squash.value)
        let t = flow.now - began
        switch phase {
        case .seat:
            place = seat
            if dives { enter(.dive) }
        case .dive: dive(t, seat)
        case .under:
            place = Place(x: entry, y: deep, nearness: 0)
            if !dives { enter(.rise) }
        case .rise: rise(t - look.swellMs / 1000, seat)
        case .carried: return
        }
        // What goes down behind the glass gets smaller until nothing is left: nothing is ever cut off.
        if phase == .under { place.nearness = 0 } else if place.nearness > 0 {
            let size = Self.face.size
            var (from, to) = Self.depth.edge, top = edge
            // The surface is where it was when the face left: it must be gone when it gets to the end of its way.
            if let flight, isClear == (phase == .dive) {
                (from, to) = Self.depth.surface
                top = max(flight.from, flight.to) - look.deep * size
            }
            place.nearness = 1 - smoothstep(from * size, to * size, place.y - top)
        }
    }

    /// It crouches, jumps, turns over and goes in head first.
    private mutating func dive(_ t: Double, _ seat: Place) {
        let size = Self.face.size, crouch = look.crouchMs / 1000
        place = seat
        guard t >= crouch else {
            let part = sin(t / crouch * .pi / 2)
            place.y += Self.crouch * part
            (place.wide, place.high) = (1 + 0.06 * part, 1 - 0.1 * part)
            return
        }
        if flight == nil {
            let from = seatY + Self.crouch, to = deep, speed = -(2 * look.gravity * look.clear).squareRoot()
            flight = (from, to, speed, (-speed + (speed * speed + 2 * look.gravity * max(0, to - from)).squareRoot()) / look.gravity)
        }
        let (part, speed) = fly(t - crouch, from: Self.face.seat, to: entry)
        place.angle = look.turn * smoothstep(0.05, 1, part)
        stretch(by: speed, from: 200)
        // It comes up from behind the edge and goes down into the wave. The change is made while all of it is above.
        isClear = isClear || place.y + size * Self.above < edge
        if !isWet, place.y + size * Self.wet.in >= ribbon.surface(place.x) {
            isWet = true
            caught.kind = Look.face.springs.quick.spring
            caught.go(to: 0, isStill: isStill)
            splash(place.x, turn.splash.in, Self.rings.in)
        }
        if part >= 1 { enter(.under) }
    }

    /// The surface swells where it will come out. Then it shoots up and lands on its seat.
    private mutating func rise(_ t: Double, _ seat: Place) {
        let size = Self.face.size
        guard t >= 0 else {
            place = Place(x: entry, y: deep, nearness: 0)
            if !isWet { splash(entry, turn.splash.swell, nil) }
            isWet = true
            return
        }
        if flight == nil {
            let from = deep, to = seatY, top = min(to, from) - look.clear
            let speed = -(2 * look.gravity * (from - top)).squareRoot()
            flight = (from, to, speed, (-speed + max(0, speed * speed - 2 * look.gravity * (from - to)).squareRoot()) / look.gravity)
            isWet = false
        }
        let (part, speed) = fly(t, from: entry, to: Self.face.seat)
        // A whole turn on the way if there is something to cheer about. Else it only leans into the jump.
        place.angle = cheers ? -360 * smoothstep(0.08, 0.92, part) : -look.lean * sin(.pi * part)
        stretch(by: speed, from: 300)
        if !isWet, place.y - size * Self.wet.out < ribbon.surface(place.x) {
            isWet = true
            splash(place.x, turn.splash.out, Self.rings.out)
        }
        isClear = isClear || place.y + size * Self.above < edge
        guard part >= 1 else { return }
        hop.setOff(from: place.y - seatY, speed: max(-400, min(400, speed * 0.45)))
        squash.kick(-2.4)
        enter(.seat)
    }

    /// On the way that something thrown takes. Gives the part of the way, and the speed down.
    private mutating func fly(_ t: Double, from: Double, to: Double) -> (Double, Double) {
        guard let flight else { return (1, 0) }
        let t = min(t, flight.seconds), part = flight.seconds > 0 ? t / flight.seconds : 1
        place = Place(x: mix(from, to, part), y: flight.from + flight.speed * t + look.gravity * t * t / 2)
        return (part, flight.speed + look.gravity * t)
    }

    /// The faster it is, the longer and thinner it gets.
    private mutating func stretch(by speed: Double, from slow: Double) {
        let part = smoothstep(slow, slow + 700, abs(speed))
        (place.wide, place.high) = (1 - 0.07 * part, 1 + 0.12 * part)
    }

    // MARK: The wave

    private func onColumns(_ x: Double) -> Double { x * Columns.width / size.width }

    private mutating func splash(_ x: Double, _ look: TurnLook.Splash, _ light: Double?) {
        guard !isStill else { return }
        for lift in look.lifts { columns.lift(onColumns(x) + lift[0], width: lift[1], height: lift[2]) }
        if look.push[0] > 0 { columns.push(onColumns(x), width: look.push[0], speed: look.push[1]) }
        if let light { ring = (x, flow.now, light) }
    }

    /// At this moment. While it listens the crest is at the microphone, and the louder the voice, the more there is.
    var ribbon: GlassRibbon {
        var ribbon = flow.ribbon(size)
        if flood.value > 0.001 {
            ribbon.crest = mix(ribbon.crest, size.width - Self.button, flood.value)
            ribbon.energy = max(ribbon.energy, flood.value * (0.3 + 0.7 * heard))
        }
        if columns.isAwake { ribbon.columns = columns }
        if caught.value != 0 { ribbon.caught = (entry, caught.value) }
        ribbon.ring = ring.map { .init(x: $0.x, power: $0.power, since: flow.now - $0.at) }
        return ribbon
    }

    // MARK: Time

    private var isJumping: Bool {
        phase == .dive || phase == .rise || hop.isMoving || squash.isMoving || line.isMoving
    }

    /// Whether the wave needs more than the few pictures of its drifting.
    var isLively: Bool {
        flow.isLively || columns.isAwake || state == .listening || flood.isMoving || caught.isMoving || ring != nil
    }

    /// How many seconds from now the next picture is worth it.
    var pace: Double {
        let wait = later.map { max(1 / 30, $0.at - flow.now) } ?? .infinity
        if isStill { return wait }
        if isJumping { return 0 }
        // Nobody sees what the face does under the surface.
        let next = min(wait, phase == .under ? .infinity : face.pace)
        // What has begun goes on to its end.
        if !hasKeyboard, !isLively, next == .infinity { return .infinity }
        return min(next, isLively ? 1 / 60 : 1 / 10)
    }

    mutating func advance(_ seconds: Double) {
        var left = seconds
        while left > 1e-9 {
            // The springs are exact for every step. Only what follows the surface needs small ones.
            let step = isJumping || isLively ? 1.0 / 120 : 1.0 / 30
            self.step(min(left, step))
            left -= step
        }
    }

    private mutating func step(_ dt: Double) {
        flow.step(dt)
        let now = flow.now
        if let (at, what) = later, at <= now {
            later = nil
            switch what {
            case .lookUp: face.gaze = nil
            case .calmDown: face.mood = .calm
            case .enjoy: face.mood = .beaming
            case .wonder: face.mood = .puzzled
            }
        }
        line.step(dt); hop.step(dt); squash.step(dt); caught.step(dt); flood.step(dt); face.step(dt)
        if let at = ring?.at, now - at > 1.4 { ring = nil }
        if !isStill {
            heard += (loudness - heard) * min(1, dt * Self.hears)
            if state == .listening, phase != .carried {
                // Each sound lifts the matter at the microphone, and the columns carry it along.
                let ripple = sin(2 * .pi * now * 1000 / turn.voice.rippleMs)
                columns.drive(
                    onColumns(size.width - Self.button),
                    height: turn.voice.loud * heard * (turn.voice.steady + (1 - turn.voice.steady) * ripple)
                )
            }
            if state == .listening, phase == .seat || phase == .carried { face.level = (heard * 50).rounded() / 50 }
            columns.step(dt)
            pushWalls(dt)
        }
        settle()
    }

    /// A wall gives way under the wave that stands at it, and gets harder the further it is pushed.
    private mutating func pushWalls(_ dt: Double) {
        let vessel = turn.vessel, soft = state == .listening ? vessel.listening : 1
        func want(_ high: Double) -> Double { max(vessel.least, soft * vessel.most * tanh(vessel.give * high / vessel.most)) }
        give.left.go(to: want(columns.ends.left), isStill: false)
        give.right.go(to: want(columns.ends.right), isStill: false)
        give.left.step(dt)
        give.right.step(dt)
    }
}
