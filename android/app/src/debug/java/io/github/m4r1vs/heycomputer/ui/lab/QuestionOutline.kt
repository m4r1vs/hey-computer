package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialShapes
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import androidx.graphics.shapes.RoundedPolygon
import kotlin.math.PI
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.pow
import kotlin.math.sin

/** Its own buttons are round (28dp) and stand 12dp from the edge. */
internal val CARD_CORNER = 40.dp

/**
 * The outline of the body in these bounds: a rounded rectangle with the bumps of the shape along its edge.
 * As small as the shape, this is the shape; the bumps then get flatter until there is the plain card.
 *
 * Not a `Morph` from the shape to the card: that starts from one finished shape, and this one can be asked to
 * grow while it is still between two others.
 */
internal fun Rect.traceBody(
    path: Path,
    corner: Float,
    grown: Float,
    lobes: (turn: Float) -> Float,
    turn: Float,
) {
    path.rewind()
    val half = minOf(width, height) / 2
    // Round for most of the way, so that it is a drop that grows and not a small box.
    val round = lerp(half, corner, grown * grown).coerceIn(0f, half)
    // Gone after a third of the way: stretched along the longer sides, they would look like dents.
    val bump = half * (1f - grown).pow(8)
    if (bump < 0.5f) {
        path.addRoundRect(RoundRect(this, CornerRadius(round)))
        return
    }
    val flatX = width - 2 * round
    val flatY = height - 2 * round
    val arc = PI.toFloat() / 2 * round
    val around = 2 * (flatX + flatY) + 4 * arc
    for (i in 0 until POINTS) {
        val part = i.toFloat() / POINTS
        // Clockwise from the middle of the right side, where the angle of the shape is 0 as well.
        var way = part * around
        val out = bump * lobes(part - turn / TURN)
        var isPlaced = false
        fun place(x: Float, y: Float, angle: Float) {
            val px = x + cos(angle) * out
            val py = y + sin(angle) * out
            if (i == 0) path.moveTo(px, py) else path.lineTo(px, py)
            isPlaced = true
        }
        fun side(length: Float, x: Float, y: Float, dx: Float, dy: Float, angle: Float) {
            if (isPlaced) return
            if (way <= length) place(x + dx * way, y + dy * way, angle) else way -= length
        }
        fun bend(x: Float, y: Float, from: Float) {
            if (isPlaced) return
            if (way <= arc) {
                val angle = from + way / round
                place(x + cos(angle) * round, y + sin(angle) * round, angle)
            } else {
                way -= arc
            }
        }
        val quarter = TURN / 4
        side(flatY / 2, right, center.y, 0f, 1f, 0f)
        bend(right - round, bottom - round, 0f)
        side(flatX, right - round, bottom, -1f, 0f, quarter)
        bend(left + round, bottom - round, quarter)
        side(flatY, left, bottom - round, 0f, -1f, 2 * quarter)
        bend(left + round, top + round, 2 * quarter)
        side(flatX, left + round, top, 1f, 0f, 3 * quarter)
        bend(right - round, top + round, 3 * quarter)
        if (!isPlaced) place(right, minOf(top + round + way, center.y), 0f)
    }
    path.close()
}

/** How far the shapes of the thinking wave are from a circle, at each angle and as a part of its radius. */
internal class Lobes {
    private val all = SHAPES.map(::reachOf)

    /** For [part] of a full turn: between the shape [index] and the one after it. */
    fun at(index: Int, change: Float): (part: Float) -> Float {
        val from = all[index % all.size]
        val to = all[(index + 1) % all.size]
        return { part ->
            val place = (part - kotlin.math.floor(part)) * POINTS
            val i = place.toInt() % POINTS
            val j = (i + 1) % POINTS
            val between = place - place.toInt()
            lerp(lerp(from[i], from[j], between), lerp(to[i], to[j], between), change)
        }
    }

    /** All of them can be seen whole from their middle, so one distance for each angle says it all. */
    private fun reachOf(shape: RoundedPolygon): FloatArray {
        val points = shape.cubics.flatMap { c ->
            List(CUTS) { cut ->
                val t = cut.toFloat() / CUTS
                val u = 1 - t
                fun at(a: Float, b: Float, c: Float, d: Float) =
                    u * u * u * a + 3 * u * u * t * b + 3 * u * t * t * c + t * t * t * d - 0.5f
                val x = at(c.anchor0X, c.control0X, c.control1X, c.anchor1X)
                val y = at(c.anchor0Y, c.control0Y, c.control1Y, c.anchor1Y)
                ((atan2(y, x) / TURN + 1f) % 1f) to hypot(x, y) / 0.5f - 1f
            }
        }.sortedBy { it.first }
        return FloatArray(POINTS) { i ->
            val angle = i.toFloat() / POINTS
            val after = points.indexOfFirst { it.first >= angle }
            val b = if (after >= 0) points[after] else points.first().let { it.first + 1f to it.second }
            val a = if (after > 0) {
                points[after - 1]
            } else {
                points.last().let { (if (after == 0) it.first - 1f else it.first) to it.second }
            }
            val span = b.first - a.first
            if (span <= 0f) b.second else lerp(a.second, b.second, (angle - a.first) / span)
        }
    }
}

private const val POINTS = 360
private const val CUTS = 24
private const val TURN = 2 * PI.toFloat()

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val SHAPES = listOf(
    MaterialShapes.Cookie9Sided,
    MaterialShapes.Clover4Leaf,
    MaterialShapes.Sunny,
    MaterialShapes.Pentagon,
    MaterialShapes.SoftBurst,
    MaterialShapes.Flower,
    MaterialShapes.Cookie4Sided,
)
