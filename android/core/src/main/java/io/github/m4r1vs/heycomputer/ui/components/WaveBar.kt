package io.github.m4r1vs.heycomputer.ui.components

import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.math.tanh
import kotlin.random.Random

/**
 * The bar of a composer as a vessel: the wave fills its lower quarter, hits its walls and comes back, and the walls give
 * way a little. Behind its upper edge sits the face. While Computer works it is under the surface.
 *
 * The face is always somewhere: on its seat behind the edge, on its way in or out, or under the surface ([Phase]). It
 * finishes the jump it is in before it turns round, so nothing ever snaps. `src/look/bar.rs` is the same for Linux.
 *
 * All places are dp from the upper left corner of the bar. This knows nothing of a screen: [advance] moves it,
 * [WaveDrawing] draws the wave, and whoever draws the face follows [x], [y] and the rest, [mood] and [look].
 */
class WaveBar(private val random: Random = Random.Default) {
    /** What the conversation of this bar is at. */
    enum class State { REST, TYPING, LISTENING, THINKING, QUESTION, ANSWER, STOPPED }

    enum class Phase { SEAT, DIVE, UNDER, RISE }

    /** What the face is cut off by. */
    enum class Until { EDGE, SURFACE }

    private val turn = TurnLook.shared
    private val look = FaceLook.shared
    private val jump = look.jump

    var width = 388.0
        private set
    var height = 80.0
        private set
    var radius = 40.0
        private set

    /** The width of the face, and its middle from the left. */
    var face = 52.0
        private set
    var seat = 68.0
        private set

    var state = State.REST
        private set
    var phase = Phase.SEAT
        private set
    private var isReduced = false
    private var began = 0.0

    private val clock = WaveClock()
    private val ribbon = Moment()
    private val surface = WaveSurface()
    private val giveLeft = Springy(0.02, look.springs.quick)
    private val giveRight = Springy(0.02, look.springs.quick)
    private val caught = Springy(0.02, look.springs.mood)
    private val flood = Glide()
    private val tint = Glide()
    private var loudness = 0.0

    /** The voice as the water has it. */
    var heard = 0.0
        private set

    /** The edge that the face looks over, and where it will be: of the bar, or of a card above it. Up is less. */
    var line = 0.0
        private set
    private var goal = 0.0

    private val hop = Springy(0.02, look.springs.quick)
    private val squash = Springy(0.001, look.springs.quick)
    private var isFlying = false
    private var from = 0.0
    private var speed = 0.0
    private var time = 0.0
    private var aim = 0.0
    private var isClear = false
    private var isOut = false
    private var isWet = false
    private var cheers = false
    private var laterAt = Double.MAX_VALUE
    private var stillAt = Double.MAX_VALUE

    /** The middle of the face. */
    var x = seat
        private set
    var y = 0.0
        private set

    /** In degrees. */
    var angle = 0.0
        private set
    var scaleX = 1.0
        private set
    var scaleY = 1.0
        private set
    var until = Until.EDGE
        private set
    val isFaceSeen get() = phase != Phase.UNDER && !(phase == Phase.RISE && !isFlying)

    /** What the face looks like in this state. */
    var mood = Mood.CALM
        private set

    /** What it looks at. */
    var gaze = Attention.YOU
        private set

    /** Goes up each time it nods. */
    var nods = 0
        private set

    enum class Attention(val x: Float, val y: Float) {
        YOU(0f, 0f),

        /** Where the writing goes on. Who knows better than straight down says so. */
        CARET(0.3f, 0.9f),

        /** The question or the answer above. */
        CONTENT(0.5f, -0.8f),
        WATER(0.6f, 0.5f),
        LANDING(-0.5f, -0.6f),
    }

    init {
        stir()
        settle()
    }

    // ---- What its owner says ---------------------------------------------------------------------------------------

    fun place(width: Double, height: Double, face: Double = 52.0, seat: Double = 68.0) {
        if (this.width == width && this.height == height && this.seat == seat && this.face == face) return
        this.width = width
        this.height = height
        this.radius = min(CORNER, height / 2)
        this.face = face
        this.seat = seat
        settle()
    }

    /** Without motion the face stays on its seat, and there is one picture for rest and one for work. */
    fun reduce(reduced: Boolean) {
        if (isReduced == reduced) return
        isReduced = reduced
        if (reduced) {
            surface.calm()
            drops.forEach { it.isThere = false }
            for (spring in listOf(giveLeft, giveRight, caught, hop, squash)) spring.jump(0.0)
            tint.end()
            flood.end()
            enter(Phase.SEAT)
        }
        settle()
    }

    /** With [isNew] false it has been like that for long: nobody sees how it got there. */
    fun become(next: State, isNew: Boolean = true) {
        if (state == next) return
        val before = state
        state = next
        laterAt = Double.MAX_VALUE
        flood.go(if (next == State.LISTENING) 1.0 else 0.0, if (next == State.LISTENING) turn.voice.floodMs else turn.voice.ebbMs)
        tint.go(if (next == State.THINKING) 1.0 else 0.0, if (next == State.THINKING) turn.tones.workMs else turn.tones.restMs)
        surface.damping = if (next == State.STOPPED) turn.vessel.stopped else turn.vessel.damping
        if (next != State.LISTENING) loudness = 0.0
        stir()
        if (!dives) cheers = next == State.ANSWER && before == State.THINKING
        if (!isNew || isReduced) {
            flood.end()
            tint.end()
        }
        if (!isNew) {
            clock.settle()
            cheers = false
            enter(if (dives) Phase.UNDER else Phase.SEAT)
        } else if (phase == Phase.SEAT) {
            express()
        }
        settle()
    }

    /** A step of the work: the crest jumps and throws a swell to both sides. */
    fun step() {
        if (isReduced) return
        clock.step()
        surface.lift(moment().crest, turn.step.width, turn.step.height)
        if (phase == Phase.SEAT) hop.kick(-jump.hop)
        stir()
    }

    /** The voice, from 0 to 1. */
    fun hear(level: Double) {
        loudness = level.coerceIn(0.0, 1.0)
    }

    /** The edge the face looks over is [above] the bar, and will be at [goal]: that of a card, for example. */
    fun lineAt(above: Double, goal: Double = above) {
        line = -above
        this.goal = -goal
        settle()
    }

    /** Something happens here, so it does not come to rest. */
    fun stir() {
        if (state == State.THINKING) clock.run() else clock.drift()
        stillAt =
            if (state == State.THINKING || state == State.LISTENING || isReduced) {
                Double.MAX_VALUE
            } else {
                clock.now + turn.flow.stillAfterMs / 1000
            }
    }

    // ---- The face ----------------------------------------------------------------------------------------------------

    /** Whether it should be under the surface. */
    private val dives get() = state == State.THINKING && !isReduced

    private fun express() {
        mood = when (state) {
            State.REST, State.ANSWER -> Mood.CALM
            State.TYPING -> Mood.READING
            State.LISTENING -> Mood.LISTENING
            State.THINKING -> if (isReduced) Mood.THINKING else mood
            State.QUESTION -> Mood.ASKING
            State.STOPPED -> Mood.PUZZLED
        }
        gaze = when (state) {
            State.TYPING -> Attention.CARET
            State.QUESTION, State.ANSWER -> Attention.CONTENT
            else -> Attention.YOU
        }
        laterAt = when (state) {
            State.ANSWER -> clock.now + look.life.answerMs / 1000
            State.STOPPED -> clock.now + look.life.puzzledMs / 1000
            else -> Double.MAX_VALUE
        }
    }

    private fun later() {
        laterAt = Double.MAX_VALUE
        if (phase == Phase.DIVE) {
            mood = Mood.BEAMING
        } else {
            mood = Mood.CALM
            gaze = Attention.YOU
        }
    }

    private fun enter(next: Phase) {
        phase = next
        began = clock.now
        isFlying = false
        isWet = false
        isClear = false
        isOut = false
        when (next) {
            Phase.SEAT -> {
                express()
                if (cheers) nods++
                cheers = false
            }
            Phase.DIVE -> {
                mood = Mood.BRACED
                gaze = Attention.WATER
                caught.like(look.springs.mood)
                caught.go(turn.splash.catch.height)
                laterAt = began + 0.3
            }
            Phase.UNDER -> caught.go(0.0)
            Phase.RISE -> {
                mood = Mood.SURPRISED
                gaze = Attention.LANDING
            }
        }
    }

    private val seatY get() = line - SEAT * face

    /** Where it goes into the wave and comes out of it. */
    private val entry get() = seat + jump.beside * face
    private val deep get() = surfaceAt(entry) + jump.deep * face

    /** Puts the face where it belongs at this moment. */
    private fun settle() {
        if (phase == Phase.SEAT && dives) enter(Phase.DIVE)
        if (phase == Phase.UNDER && !dives) enter(Phase.RISE)
        val t = clock.now - began
        when (phase) {
            Phase.SEAT -> sit()
            Phase.DIVE -> dive(t)
            Phase.UNDER -> Unit
            Phase.RISE -> {
                val wait = jump.swellMs / 1000
                if (t >= wait) {
                    rise(t - wait)
                } else if (!isWet) {
                    // First the surface swells where it will come out.
                    isWet = true
                    splash(entry, turn.splash.swell)
                }
            }
        }
    }

    private fun sit() {
        x = seat
        y = seatY + hop.value
        angle = 0.0
        scaleX = 1 - 0.5 * squash.value
        scaleY = 1 + squash.value
        until = Until.EDGE
    }

    /** It crouches, jumps, turns over and goes in head first. */
    private fun dive(t: Double) {
        val crouch = jump.crouchMs / 1000
        if (t < crouch) {
            val part = sin(t / crouch * PI / 2)
            sit()
            y = seatY + CROUCH * part
            scaleX = 1 + 0.06 * part
            scaleY = 1 - 0.1 * part
            return
        }
        if (!isFlying) {
            isFlying = true
            from = seatY + CROUCH
            speed = -sqrt(2 * jump.gravity * jump.clear)
            val fall = deep - from
            time = (-speed + sqrt(max(0.0, speed * speed + 2 * jump.gravity * fall))) / jump.gravity
        }
        val s = min(t - crouch, time)
        val part = s / time
        y = from + speed * s + jump.gravity * s * s / 2
        x = lerp(seat, entry, part)
        angle = jump.turn * smooth(0.05, 1.0, part)
        stretch(200.0, speed + jump.gravity * s)
        // It comes up from behind the edge and goes down in front of it: the change is made while all of it is above.
        if (y + face * ABOVE < line) isClear = true
        until = if (isClear) Until.SURFACE else Until.EDGE
        if (!isWet && y + face * WET >= surfaceAt(x)) {
            isWet = true
            caught.like(look.springs.quick)
            caught.go(0.0)
            splash(x, turn.splash.dive)
        }
        if (s >= time) enter(Phase.UNDER)
    }

    /** It shoots out of the wave and lands on its seat. */
    private fun rise(t: Double) {
        if (!isFlying) {
            isFlying = true
            aim = goal
            val to = aim - SEAT * face
            from = deep
            speed = -sqrt(2 * jump.gravity * (from - (min(to, from) - jump.clear)))
            time = (-speed + sqrt(max(0.0, speed * speed - 2 * jump.gravity * (from - to)))) / jump.gravity
        }
        val s = min(t, time)
        val part = s / time
        // The edge may have moved on since it jumped.
        y = from + speed * s + jump.gravity * s * s / 2 + (goal - aim) * part * part
        x = lerp(entry, seat, part)
        // A whole turn on the way when there is something to cheer about.
        angle = if (cheers) -360 * smooth(0.08, 0.92, part) else -jump.lean * sin(PI * part)
        val now = speed + jump.gravity * s
        stretch(300.0, now)
        if (!isOut && y - face * OUT < surfaceAt(x)) {
            isOut = true
            splash(x, turn.splash.out)
        }
        if (y + face * ABOVE < line) isClear = true
        until = if (isClear) Until.EDGE else Until.SURFACE
        if (s < time) return
        hop.setOff(y - seatY, (now * 0.45).coerceIn(-400.0, 400.0))
        squash.kick(-2.4)
        enter(Phase.SEAT)
        sit()
    }

    /** At a speed above [from] the face gets longer and thinner. */
    private fun stretch(from: Double, speed: Double) {
        val part = smooth(from, from + 700, abs(speed))
        scaleX = 1 - 0.07 * part
        scaleY = 1 + 0.12 * part
    }

    // ---- The wave ------------------------------------------------------------------------------------------------------

    private fun inBox(x: Double) = x * BOX_WIDTH / width

    /** How high the bar is for the wave: a field with many lines is not filled any higher. */
    private val filled get() = min(height, TALLEST)

    /** While it listens, the crest sits at the microphone. */
    private fun moment(): Moment = clock.moment(ribbon, isReduced).apply {
        val wet = flood.value
        if (wet > 0.001) {
            crest = lerp(crest, inBox(width - BUTTON), wet)
            energy = max(energy, wet * (0.3 + 0.7 * heard))
        }
        lift *= BOX_HEIGHT / filled
    }

    private fun surfaceOf(moment: Moment, x: Double): Double {
        val at = inBox(x)
        val unit = filled / BOX_HEIGHT
        val up = surface.at(at)
        val catch = if (abs(caught.value) > 0.05) caught.value * bell(x - entry, turn.splash.catch.width) else 0.0
        val half = moment.half(at) * unit + FAT * up + catch
        val middle = height - filled * (1 - turn.vessel.level) + moment.middle(at) * unit - RISE * up - CATCH_RISE * catch
        return middle - max(0.0, half)
    }

    private fun surfaceAt(x: Double) = surfaceOf(moment(), x.coerceIn(0.0, width))

    internal class Drop {
        var isThere = false
        var x = 0.0
        var y = 0.0
        var aside = 0.0
        var down = 0.0
        var radius = 0.0
    }

    // No more are ever in the air than of a dive and the jump out right after it.
    internal val drops = List(20) { Drop() }

    private fun splash(x: Double, look: TurnLook.Splash) {
        if (isReduced) return
        val at = inBox(x)
        // The surface before it, from where the drops come.
        val top = surfaceAt(x)
        for ((beside, width, by) in look.lifts) surface.lift(at + beside, width, by)
        val (width, by) = look.push
        if (width > 0) surface.push(at, width, by)
        repeat(look.drops) { i ->
            val drop = drops.firstOrNull { !it.isThere } ?: return
            val side = if (i % 2 == 1) 1 else -1
            drop.aside = side * random.nextDouble(67.5, 180.0) * look.power
            drop.x = x + side * random.nextDouble(6.0, 20.0)
            drop.y = top - 2
            drop.down = -random.nextDouble(170.0, 400.0) * look.power
            drop.radius = random.nextDouble(1.8, 4.4)
            drop.isThere = true
        }
    }

    private fun fall(dt: Double) {
        for (drop in drops) {
            if (!drop.isThere) continue
            drop.down += 1500 * dt
            drop.x += drop.aside * dt
            drop.y += drop.down * dt
            if (drop.down > 0 && drop.y > surfaceAt(drop.x)) {
                drop.isThere = false
                surface.lift(inBox(drop.x), 8.0, -0.9 * drop.radius)
            }
        }
    }

    /** A wall gives way under the wave that stands at it. */
    private fun pushWalls() {
        val vessel = turn.vessel
        val soft = if (state == State.LISTENING) vessel.listening else 1.0
        fun want(high: Double) = max(soft * vessel.most * tanh(vessel.give * high / vessel.most), vessel.least)
        giveLeft.go(want(surface.left))
        giveRight.go(want(surface.right))
    }

    // ---- Time ------------------------------------------------------------------------------------------------------------

    private val isMoving
        get() = !isReduced && (
            !clock.isStill || surface.isAwake || phase == Phase.DIVE || phase == Phase.RISE || flood.isMoving || tint.isMoving ||
                state == State.LISTENING || hop.isMoving || squash.isMoving || caught.isMoving || giveLeft.isMoving ||
                giveRight.isMoving || drops.any { it.isThere }
        )

    /** In so many seconds the next picture is worth drawing: 0 for the next frame, null for none before something happens. */
    fun nextIn(): Double? = when {
        isMoving -> 0.0
        else -> min(laterAt, stillAt).takeIf { it < Double.MAX_VALUE }?.let { max(0.0, it - clock.now) }
    }

    /** Lets [seconds] pass. Without frames, time stands still for what moves. */
    fun advance(seconds: Double) {
        var left = if (isMoving) min(seconds, LONGEST) else seconds
        while (left > 1e-9) {
            val dt = if (isMoving) min(PART, left) else min(left, nextIn()?.coerceAtLeast(PART) ?: left)
            pass(dt)
            left -= dt
        }
    }

    private fun pass(dt: Double) {
        fall(dt)
        clock.pass(dt)
        if (clock.now + 0.0005 >= stillAt) {
            stillAt = Double.MAX_VALUE
            clock.rest()
        }
        if (clock.now + 0.0005 >= laterAt) later()
        hop.step(dt)
        squash.step(dt)
        caught.step(dt)
        giveLeft.step(dt)
        giveRight.step(dt)
        flood.step(dt)
        tint.step(dt)
        if (!isReduced) {
            heard += (loudness - heard) * min(1.0, dt * HEARS)
            if (state == State.LISTENING) {
                // Each sound lifts the water at the microphone, and the columns carry it along the bar.
                val ripple = sin(2 * PI * clock.now * 1000 / turn.voice.rippleMs)
                val high = turn.voice.steady + (1 - turn.voice.steady) * ripple
                surface.drive(inBox(width - BUTTON), turn.voice.loud * heard * high)
            }
            surface.step(dt)
            pushWalls()
        }
        settle()
    }

    // ---- For a picture ---------------------------------------------------------------------------------------------------

    /** How far each end reaches out. */
    val left get() = giveLeft.value
    val right get() = giveRight.value

    /** How often the crest has turned round at an end. */
    val beats get() = (moment().time * 1000 / turn.wave.crossingMs).toInt()

    /** How much of its color of work the wave has. */
    val worked get() = if (state == State.THINKING) max(moment().energy, tint.value) else tint.value

    /** In the circle of this radius around the button, the wave has that color as well. */
    val flooded get() = hypot(width - BUTTON, height) * flood.value
    val floodX get() = width - BUTTON
    val flow get() = flood.value

    /** The surface from wall to wall, as places next to each other. */
    internal inline fun traceSurface(point: (x: Float, y: Float) -> Unit) {
        val moment = moment()
        val count = ceil((width + left + right) / 3).toInt()
        for (i in 0..count) {
            val at = lerp(-left, width + right, i.toDouble() / count)
            point(at.toFloat(), surfaceOf(moment, at.coerceIn(0.0, width)).coerceIn(0.0, height).toFloat())
        }
    }

    private companion object {
        const val CORNER = 40.0

        /** The middle of the button with the microphone, from the right. */
        const val BUTTON = 40.0

        // Parts of the face: how far its middle is above the edge that it looks over, where the surface feels it on its
        // way in and on its way out, and where all of it is above the edge.
        const val SEAT = 0.27
        const val WET = 0.42
        const val OUT = 0.3
        const val ABOVE = 0.62

        const val CROUCH = 6.0

        /** A bar that is higher is filled no higher than one of this height. */
        const val TALLEST = 96.0

        /** How the wave follows a column that is up: its middle goes up and it gets thicker. */
        const val RISE = 0.7
        const val FAT = 0.45

        /** The part of what comes to meet the face by which the middle goes up. */
        const val CATCH_RISE = 0.3

        /** How fast the wave follows a voice, in 1/s. */
        const val HEARS = 14.0

        const val PART = 1.0 / 120
        const val LONGEST = 0.1
    }
}
