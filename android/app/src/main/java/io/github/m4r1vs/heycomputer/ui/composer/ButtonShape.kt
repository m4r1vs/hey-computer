package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.ui.graphics.Path
import androidx.graphics.shapes.RoundedPolygon
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * A shape as the distances from its middle to its edge, in dp. Unlike a Morph, which leads from one
 * polygon to another, this can change its goal halfway without a jump.
 */
internal class ButtonShape(private val radii: FloatArray) {
    /** At a part of a whole turn, clockwise from the right. */
    fun at(turn: Float): Float {
        val place = (turn - floor(turn)) * radii.size
        val index = place.toInt()
        val from = radii[index % radii.size]
        return from + (radii[(index + 1) % radii.size] - from) * (place - index)
    }

    companion object {
        const val DIRECTIONS = 360

        inline fun of(radius: (turn: Float) -> Float) =
            ButtonShape(FloatArray(DIRECTIONS) { radius(it / DIRECTIONS.toFloat()) })

        fun rectangle(width: Float, height: Float, corner: Float): ButtonShape = of { turn ->
            val x = abs(cos(2 * PI.toFloat() * turn))
            val y = abs(sin(2 * PI.toFloat() * turn))
            val halfWidth = width / 2
            val halfHeight = height / 2
            when {
                x * (halfHeight - corner) >= y * halfWidth -> halfWidth / x
                y * (halfWidth - corner) >= x * halfHeight -> halfHeight / y
                else -> {
                    val along = x * (halfWidth - corner) + y * (halfHeight - corner)
                    val across = hypot(halfWidth - corner, halfHeight - corner)
                    along + sqrt((along * along - across * across + corner * corner).coerceAtLeast(0f))
                }
            }
        }

        /** Each ray from the middle of the [polygon] has to cross its edge once. */
        fun polygon(polygon: RoundedPolygon, size: Float): ButtonShape {
            val turns = mutableListOf<Pair<Float, Float>>()
            for (cubic in polygon.cubics) {
                for (step in 0 until CURVE_STEPS) {
                    val t = step / CURVE_STEPS.toFloat()
                    val u = 1 - t
                    fun on(a: Float, b: Float, c: Float, d: Float) =
                        u * u * u * a + 3 * u * u * t * b + 3 * u * t * t * c + t * t * t * d
                    val x = on(cubic.anchor0X, cubic.control0X, cubic.control1X, cubic.anchor1X) - polygon.centerX
                    val y = on(cubic.anchor0Y, cubic.control0Y, cubic.control1Y, cubic.anchor1Y) - polygon.centerY
                    val turn = atan2(y, x) / (2 * PI.toFloat())
                    turns += (if (turn < 0) turn + 1 else turn) to hypot(x, y)
                }
            }
            turns.sortBy { it.first }
            val largest = turns.maxOf { it.second }
            var next = 0
            return of { turn ->
                while (next < turns.size && turns[next].first < turn) next++
                val after = turns[next % turns.size]
                val before = turns[(next + turns.size - 1) % turns.size]
                val gap = (after.first - before.first).mod(1f)
                val part = if (gap > 0f) (turn - before.first).mod(1f) / gap else 0f
                (before.second + (after.second - before.second) * part.coerceIn(0f, 1f)) * size / 2 / largest
            }
        }

        private const val CURVE_STEPS = 16
    }
}

/** What the button looks like on the way from one [ButtonShape] to the next. */
internal class ButtonMorph(private var goal: ButtonShape, private var goalTurns: Boolean) {
    private var start = goal

    /** How far the clock of the button has turned, in whole turns. It stays while the button is still. */
    var turned = 0f
    private var turnedAtStart = 0f

    /** From what is seen at [progress] on, to [next]. False if it goes there already. */
    fun lead(next: ButtonShape, turns: Boolean, progress: Float): Boolean {
        if (next === goal) return false
        val seen = ButtonShape.of { at(it, progress) }
        start = seen
        goal = next
        goalTurns = turns
        turnedAtStart = turned
        return true
    }

    /** Only the goal turns: what it comes from stays as it was seen last. */
    fun at(direction: Float, progress: Float): Float {
        val from = start.at(direction)
        val to = goal.at(if (goalTurns) direction - turned + turnedAtStart else direction)
        // A spring goes beyond its end.
        return (from + (to - from) * progress).coerceAtLeast(0f)
    }

    fun trace(path: Path, x: Float, y: Float, scale: Float, progress: Float) {
        path.rewind()
        for (i in 0 until ButtonShape.DIRECTIONS) {
            val direction = i / ButtonShape.DIRECTIONS.toFloat()
            val radius = at(direction, progress) * scale
            val angle = 2 * PI.toFloat() * direction
            if (i == 0) path.moveTo(x + radius, y) else path.lineTo(x + radius * cos(angle), y + radius * sin(angle))
        }
        path.close()
    }
}
