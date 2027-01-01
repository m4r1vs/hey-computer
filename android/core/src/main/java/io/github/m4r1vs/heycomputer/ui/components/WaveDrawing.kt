package io.github.m4r1vs.heycomputer.ui.components

import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import androidx.core.graphics.ColorUtils
import androidx.core.graphics.withClip

/** Draws a [WaveBar] for the phone and the watch, in the dp of the bar. Nothing is made anew for a frame. */
class WaveDrawing(private val bar: WaveBar) {
    /** The bar, the wave at rest, and the wave at work. */
    class Tones(val bar: Int, val rest: Int, val work: Int)

    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val walls = Path()
    private val water = Path()
    private val outside = Path()

    /** The bar and its wave. The drops come out of the wave and go above the bar. */
    fun draw(canvas: Canvas, tones: Tones) {
        traceWalls()
        traceWater()
        val tone = ColorUtils.blendARGB(tones.rest, tones.work, bar.worked.toFloat().coerceIn(0f, 1f))
        paint.color = tones.bar
        canvas.drawPath(walls, paint)
        canvas.withClip(walls) {
            paint.color = tone
            drawPath(water, paint)
            if (bar.flow > 0.001) {
                withClip(water) {
                    paint.color = tones.work
                    drawCircle(bar.floodX.toFloat(), (bar.height / 2).toFloat(), bar.flooded.toFloat(), paint)
                }
            }
        }
        paint.color = ColorUtils.blendARGB(tone, tones.work, bar.flow.toFloat().coerceIn(0f, 1f))
        for (drop in bar.drops) {
            if (drop.isThere) canvas.drawCircle(drop.x.toFloat(), drop.y.toFloat(), drop.radius.toFloat(), paint)
        }
    }

    /** Cuts off what the edge or the water hides of the face. */
    fun clipFace(canvas: Canvas) {
        if (bar.until == WaveBar.Until.EDGE) {
            canvas.clipRect(-FAR, -FAR, FAR, bar.line.toFloat())
            return
        }
        // Above the surface, to both sides as far as there is anything.
        outside.rewind()
        outside.moveTo(-FAR, -FAR)
        outside.lineTo(-FAR, bar.height.toFloat())
        bar.traceSurface { x, y -> outside.lineTo(x, y) }
        outside.lineTo(FAR, bar.height.toFloat())
        outside.lineTo(FAR, -FAR)
        outside.close()
        canvas.clipPath(outside)
    }

    private fun traceWater() {
        water.rewind()
        water.moveTo((-bar.left).toFloat(), bar.height.toFloat())
        bar.traceSurface { x, y -> water.lineTo(x, y) }
        water.lineTo((bar.width + bar.right).toFloat(), bar.height.toFloat())
        water.close()
    }

    /** A rounded rectangle whose ends have given way: each corner is half of an ellipse that is a little too wide. */
    private fun traceWalls() {
        val width = bar.width.toFloat()
        val height = bar.height.toFloat()
        val radius = bar.radius.toFloat()
        val left = bar.left.toFloat()
        val right = bar.right.toFloat()
        walls.rewind()
        walls.moveTo(radius, 0f)
        walls.lineTo(width - radius, 0f)
        walls.cubicTo(width - radius * (1 - ROUND) + right * ROUND, 0f, width + right, radius * (1 - ROUND), width + right, radius)
        walls.lineTo(width + right, height - radius)
        walls.cubicTo(width + right, height - radius * (1 - ROUND), width - radius * (1 - ROUND) + right * ROUND, height, width - radius, height)
        walls.lineTo(radius, height)
        walls.cubicTo(radius * (1 - ROUND) - left * ROUND, height, -left, height - radius * (1 - ROUND), -left, height - radius)
        walls.lineTo(-left, radius)
        walls.cubicTo(-left, radius * (1 - ROUND), radius * (1 - ROUND) - left * ROUND, 0f, radius, 0f)
        walls.close()
    }

    private companion object {
        /** More than any screen. */
        const val FAR = 4000f

        /** Of the radius, for the handles of a quarter of a circle. */
        const val ROUND = 0.5523f
    }
}
