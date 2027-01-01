package io.github.m4r1vs.heycomputer.ui.components

import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.max
import kotlin.math.sin
import kotlin.math.sqrt

// What the bar of a composer moves with. Compose has springs as well, but those belong to its clock and its coroutines:
// the bar steps everything that touches the same water together, and can be stepped in a test.

internal fun lerp(from: Double, to: Double, part: Double) = from + (to - from) * part

/** From 0 to 1 between two places, slow at both. */
internal fun smooth(from: Double, to: Double, x: Double): Double {
    val t = ((x - from) / (to - from)).coerceIn(0.0, 1.0)
    return t * t * (3 - 2 * t)
}

internal fun bell(x: Double, width: Double): Double = exp(-(x / width) * (x / width))

/** A spring that is solved exactly, so its curve is the same at any frame rate. At [precision] from its target it rests. */
internal class Springy(private val precision: Double, spring: FaceLook.Spring) {
    private var damping = spring.damping
    private var stiffness = spring.stiffness
    private var speed = 0.0
    private var target = 0.0
    var value = 0.0
        private set
    var isMoving = false
        private set

    fun like(spring: FaceLook.Spring) {
        damping = spring.damping
        stiffness = spring.stiffness
    }

    fun jump(to: Double) {
        value = to
        target = to
        speed = 0.0
        isMoving = false
    }

    fun go(to: Double) {
        if (to == target) return
        target = to
        isMoving = true
    }

    /** Comes to its target from a place beside it, with a speed. */
    fun setOff(from: Double, withSpeed: Double) {
        value = from
        speed = withSpeed
        isMoving = true
    }

    /** Adds speed. It comes back to its target by itself. */
    fun kick(more: Double) {
        speed += more
        isMoving = true
    }

    fun step(dt: Double) {
        if (!isMoving) return
        val w = sqrt(stiffness)
        val distance = value - target
        val fade = exp(-damping * w * dt)
        val now: Double
        if (damping < 1) {
            val pace = w * sqrt(1 - damping * damping)
            val push = (speed + damping * w * distance) / pace
            now = fade * (distance * cos(pace * dt) + push * sin(pace * dt))
            speed = fade * pace * (push * cos(pace * dt) - distance * sin(pace * dt)) - damping * w * now
        } else {
            val push = speed + w * distance
            now = fade * (distance + push * dt)
            speed = fade * (push - w * (distance + push * dt))
        }
        if (abs(now) < precision && abs(speed) < precision * 10) jump(target) else value = target + now
    }
}

/** Reaches its target after a fixed time, on Material's standard curve. */
internal class Glide {
    private var from = 0.0
    private var target = 0.0
    private var passed = 0.0
    private var time = 0.0
    var value = 0.0
        private set
    val isMoving get() = passed < time

    fun jump(to: Double) {
        from = to
        value = to
        target = to
        passed = time
    }

    fun go(to: Double, millis: Double) {
        if (to == target) return
        from = value
        target = to
        passed = 0.0
        time = millis / 1000
    }

    fun end() = jump(target)

    fun step(dt: Double) {
        if (!isMoving) return
        passed = (passed + dt).coerceAtMost(time)
        value = lerp(from, target, standard(passed / time))
    }

    /** `cubic-bezier(0.4, 0, 0.2, 1)` */
    private fun standard(x: Double): Double {
        if (x >= 1) return 1.0
        var low = 0.0
        var high = 1.0
        repeat(20) {
            val t = (low + high) / 2
            val s = 1 - t
            if (3 * s * s * t * 0.4 + 3 * s * t * t * 0.2 + t * t * t < x) low = t else high = t
        }
        val t = (low + high) / 2
        return t * t * (3 - 2 * t)
    }
}

/** The wave is measured in this box, and every bar is laid onto it. */
internal const val BOX_WIDTH = 755.0
internal const val BOX_HEIGHT = 140.0

/** How close to the ends of the box the crest gets. */
private const val MARGIN = 110.0

/** For so many seconds a step throws a swell out to both sides. */
private const val SWELL_SECONDS = 1.4

/** The ribbon at one moment, in the lengths of its box. */
internal class Moment {
    var time = 0.0

    /** Where the wave is highest and the ribbon widest, and how far a step lifts it there. */
    var crest = 0.0
    var lift = 0.0

    /** Since the last step, in seconds. */
    var since = Double.MAX_VALUE

    /** 0 when it drifts, 1 when it runs. */
    var energy = 0.0

    private fun near(x: Double) = bell(x - crest, 170.0)

    /** How far the middle line is below the middle of the box. */
    fun middle(x: Double): Double {
        val near = near(x)
        val wave = 13 * sin(x / 52 - 3.4 * time) + 4 * sin(x / 83 + 2.1 * time)
        return (0.3 + 0.7 * near) * wave * (1 + 0.6 * energy) - lift * near
    }

    /** Half the thickness. It turns over as it runs along, and is thin where you see its edge. */
    fun half(x: Double): Double {
        val facing = cos(x / 105 - 1.5 * time + 0.5 * sin(x / 170 + 0.8 * time))
        val swell =
            if (since < SWELL_SECONDS) {
                12 * bell(abs(x - crest) - 420 * since, 46.0) * (1 - since / SWELL_SECONDS)
            } else {
                0.0
            }
        val wide = 8 + (20 + 14 * energy) * near(x) + swell
        return 0.8 + (wide + 5) * sqrt(0.1 + 0.9 * facing * facing)
    }
}

/**
 * How far the ribbon has run. Its speed and how much it is stirred up glide to their targets, so it keeps its place when
 * they change.
 */
internal class WaveClock {
    private val look = TurnLook.shared
    private val flow = look.flow
    var now = 0.0
        private set
    private var changedAt = 0.0
    private var phase = 0.0
    private var oldEnergy = 0.0
    private var energy = 0.0
    private var oldSpeed = flow.drifting
    private var speed = flow.drifting
    private val jump = Springy(0.001, FaceLook.Spring(look.wave.jump.damping, look.wave.jump.stiffness))
    private var steppedAt = -1000.0

    fun pass(dt: Double) {
        now += dt
        jump.step(dt)
    }

    private fun gone() = exp(-(now - changedAt) / flow.glide)

    private fun phase() = phase + speed * (now - changedAt) + (oldSpeed - speed) * flow.glide * (1 - gone())

    private fun head(toEnergy: Double, toSpeed: Double) {
        if (energy == toEnergy && speed == toSpeed) return
        phase = phase()
        oldEnergy = lerp(energy, oldEnergy, gone())
        oldSpeed = lerp(speed, oldSpeed, gone())
        energy = toEnergy
        speed = toSpeed
        changedAt = now
    }

    fun run() = head(1.0, flow.running)

    fun drift() = head(0.0, flow.drifting)

    fun rest() = head(0.0, 0.0)

    /** As if it had run all along. */
    fun settle() {
        changedAt = now - flow.glide * 10
    }

    /** The crest jumps from where it is, and a swell runs out to both sides. */
    fun step() {
        jump.setOff(jump.value, look.wave.jump.velocity)
        steppedAt = now
    }

    val isStill get() = speed == 0.0 && now - changedAt > flow.glide * 4 && !jump.isMoving

    /** Without motion there is one picture for rest and one for work. */
    fun moment(into: Moment, isReduced: Boolean): Moment = into.apply {
        time = look.wave.startMs / 1000 + if (isReduced) 0.0 else phase()
        crest = MARGIN + (BOX_WIDTH - 2 * MARGIN) * (1 - cos(PI * time * 1000 / look.wave.crossingMs)) / 2
        lift = if (isReduced) 0.0 else jump.value * look.wave.jump.height
        since = if (isReduced) Double.MAX_VALUE else now - steppedAt
        energy = if (isReduced) this@WaveClock.energy else lerp(this@WaveClock.energy, oldEnergy, gone())
    }
}

/**
 * The surface as a row of columns that are joined by springs, which carries every splash to the walls and back. Heights are
 * dp above rest, places are those of the box. It sleeps when it is calm.
 */
internal class WaveSurface {
    private val look = TurnLook.shared.vessel
    private val height = DoubleArray(COLUMNS)
    private val speed = DoubleArray(COLUMNS)
    private var spare = 0.0
    var isAwake = false
        private set
    var damping = look.damping

    val left get() = height[0]
    val right get() = height[COLUMNS - 1]

    fun step(dt: Double) {
        if (!isAwake) return
        // The steps of a clock do not add up exactly.
        spare += dt + 1e-9
        while (spare >= PART) {
            part()
            spare -= PART
        }
        var most = 0.0
        for (i in 0 until COLUMNS) most = max(most, max(abs(height[i]), abs(speed[i]) / 30))
        if (most < STILL) calm()
    }

    private fun part() {
        val pull = look.pull * look.pull
        val joined = (look.speed / GAP) * (look.speed / GAP)
        val last = COLUMNS - 1
        var before = height[1]
        for (i in 0..last) {
            val here = height[i]
            // The ends are walls, which send every wave back.
            val after = if (i < last) height[i + 1] else height[last - 1]
            speed[i] += (joined * (before + after - 2 * here) - pull * here - 2 * damping * speed[i]) * PART
            before = here
        }
        // A little of each column's speed goes to its neighbours, or a saw of single columns would stay.
        var beside = speed[0]
        for (i in 1 until last) {
            val own = speed[i]
            speed[i] += 0.02 * (beside + speed[i + 1] - 2 * own)
            beside = own
        }
        for (i in 0..last) height[i] += speed[i] * PART
    }

    private inline fun near(x: Double, reach: Double, change: (Int, Double) -> Unit) {
        val from = ((x - reach) / GAP).toInt().coerceIn(0, COLUMNS - 1)
        val to = ((x + reach) / GAP).toInt().plus(1).coerceIn(0, COLUMNS - 1)
        for (i in from..to) change(i, i * GAP - x)
        isAwake = true
    }

    /** A bump, at once. It splits and runs out to both sides. */
    fun lift(x: Double, width: Double, by: Double) = near(x, 3 * width) { i, away -> height[i] += by * bell(away, width) }

    /** The place bobs up and the wave follows. */
    fun push(x: Double, width: Double, by: Double) = near(x, 3 * width) { i, away -> speed[i] += by * bell(away, width) }

    /** Holds a place at a height, for a voice that makes waves. */
    fun drive(x: Double, at: Double) = near(x, 24.0) { i, away ->
        val part = bell(away, 10.0)
        height[i] = lerp(height[i], at, part)
        speed[i] *= 1 - part
    }

    fun calm() {
        height.fill(0.0)
        speed.fill(0.0)
        spare = 0.0
        isAwake = false
    }

    fun at(x: Double): Double {
        if (!isAwake) return 0.0
        val place = (x / GAP).coerceIn(0.0, COLUMNS - 1.0)
        val i = place.toInt().coerceAtMost(COLUMNS - 2)
        return lerp(height[i], height[i + 1], place - i)
    }

    private companion object {
        const val COLUMNS = 152
        const val GAP = BOX_WIDTH / (COLUMNS - 1)
        const val PART = 1.0 / 240

        /** Lower than this they rest. */
        const val STILL = 0.03
    }
}
