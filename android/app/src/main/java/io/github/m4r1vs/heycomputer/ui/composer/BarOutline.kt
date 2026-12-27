package io.github.m4r1vs.heycomputer.ui.composer

import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

/**
 * The way around the input bar, a rounded rectangle at (0, 0): from the button, which is at the lower
 * end of its right side, over the top to the left and back below. All in pixels.
 */
internal class BarOutline(private val width: Float, private val height: Float, corner: Float) {
    private val radius = corner.coerceIn(0f, minOf(width, height) / 2)
    private val bend = PI.toFloat() / 2 * radius
    private val side = height - 2 * radius
    private val top = width - 2 * radius

    val length: Float = 2 * (side + top) + 4 * bend

    /** How far it is from the button to the place [way], by the shorter of both ways. */
    fun fromButton(way: Float): Float = minOf(way, length - way)

    /** The place at [way], which is [out] outside of the outline, or inside if that is negative. */
    inline fun at(way: Float, out: Float, place: (x: Float, y: Float) -> Unit) {
        var rest = way.coerceIn(0f, length)
        if (rest <= side) return place(width + out, height - radius - rest)
        rest -= side
        if (rest <= bend) return corner(width - radius, radius, 0f, rest, out, place)
        rest -= bend
        if (rest <= top) return place(width - radius - rest, -out)
        rest -= top
        if (rest <= bend) return corner(radius, radius, 0.25f, rest, out, place)
        rest -= bend
        if (rest <= side) return place(-out, radius + rest)
        rest -= side
        if (rest <= bend) return corner(radius, height - radius, 0.5f, rest, out, place)
        rest -= bend
        if (rest <= top) return place(radius + rest, height + out)
        rest -= top
        corner(width - radius, height - radius, 0.75f, rest, out, place)
    }

    /** Counterclockwise on the screen, from [turn] on. */
    private inline fun corner(
        x: Float,
        y: Float,
        turn: Float,
        way: Float,
        out: Float,
        place: (x: Float, y: Float) -> Unit,
    ) {
        val angle = 2 * PI.toFloat() * turn + if (radius > 0f) way / radius else 0f
        place(x + (radius + out) * cos(angle), y - (radius + out) * sin(angle))
    }
}
