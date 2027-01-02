package io.github.m4r1vs.heycomputer.ui.components

import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import androidx.core.graphics.withClip

/** Draws a [WaveBar] for the phone and the watch, in the dp of the bar. Nothing is made anew for a frame. */
class WaveDrawing(private val bar: WaveBar) {
    /** The wave has one color: only how it moves tells work from rest. */
    class Tones(val bar: Int, val wave: Int)

    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val walls = Path()
    private val water = Path()
    private val outside = Path()

    /** The bar and its wave. The drops come out of the wave and go above the bar. */
    fun draw(canvas: Canvas, tones: Tones) {
        traceWalls()
        traceWater()
        paint.color = tones.bar
        canvas.drawPath(walls, paint)
        paint.color = tones.wave
        canvas.withClip(walls) { drawPath(water, paint) }
        for (drop in bar.drops) {
            if (drop.isThere) canvas.drawCircle(drop.x.toFloat(), drop.y.toFloat(), drop.radius.toFloat(), paint)
        }
    }

    /** Cuts off what the edge or the water hides of the face. */
    fun clipFace(canvas: Canvas) {
        if (bar.until == WaveBar.Until.EDGE) {
            canvas.clipRect(-FAR, -FAR, FAR, 0f)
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
        water.moveTo(0f, bar.height.toFloat())
        bar.traceSurface { x, y -> water.lineTo(x, y) }
        water.lineTo(bar.width.toFloat(), bar.height.toFloat())
        water.close()
    }

    private fun traceWalls() {
        val radius = bar.radius.toFloat()
        walls.rewind()
        walls.addRoundRect(0f, 0f, bar.width.toFloat(), bar.height.toFloat(), radius, radius, Path.Direction.CW)
    }

    private companion object {
        /** More than any screen. */
        const val FAR = 4000f
    }
}
