package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.foundation.Canvas
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathOperation
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.unit.Dp
import io.github.m4r1vs.heycomputer.widget.Sky
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

/**
 * The small drawings of a course: a few round shapes in their own colors, each lit from above. They are the ones of
 * the other hosts, on the same grid of 32.
 */
@Composable
internal fun WeatherIcon(sky: Sky, size: Dp, modifier: Modifier = Modifier) {
    val isDark = MaterialTheme.colorScheme.surface.luminance() < 0.5f
    Canvas(modifier.size(size)) {
        scale(this.size.width / GRID, pivot = Offset.Zero) { sky(sky, isDark) }
    }
}

private const val GRID = 32f

private class Paint(top: Long, bottom: Long) {
    val top = Color(top)
    val bottom = Color(bottom)

    fun from(y: Float, to: Float) = Brush.verticalGradient(listOf(top, bottom), y, to)
}

private val SUN = Paint(0xFFFFDF5C, 0xFFFFA319)
private val RAY = Paint(0xFFFFC93C, 0xFFFF9A1F)
private val MOON = Paint(0xFFFFF0B8, 0xFFF3BE4B)
private val WHITE_CLOUD = Paint(0xFFF7FAFE, 0xFFA9BFDA)
private val GRAY_CLOUD = Paint(0xFFD3DEEB, 0xFF7E94B2)
private val DARK_CLOUD = Paint(0xFFA3B2C9, 0xFF566A8A)
private val WATER = Paint(0xFF6CC0FF, 0xFF1F7DF1)
private val ICE = Paint(0xFFD8F0FF, 0xFF74BFF5)

/** On a light ground the other one could not be seen. */
private val SHADED_ICE = Paint(0xFF6DB6F0, 0xFF2F86D6)
private val BOLT = Paint(0xFFFFE45C, 0xFFFFB000)
private val AIR = Paint(0xFF9ED8F2, 0xFF4F9FD6)
private val MIST = Paint(0xFFC3D1E1, 0xFF91A6BF)

private class Drop(val x: Float, val y: Float, val length: Float)

private class Glow(val color: Color, val center: Offset)

private fun DrawScope.sky(sky: Sky, isDark: Boolean) {
    val ice = if (isDark) ICE else SHADED_ICE
    when (sky) {
        Sky.SUN -> sun(Offset(16f, 16f), 7f)
        Sky.NIGHT -> {
            moon(Offset(15f, 16.5f), 10f)
            star(Offset(25f, 8.2f), 2.9f)
            star(Offset(27.6f, 16f), 1.8f)
        }
        Sky.PARTLY -> {
            sun(Offset(20.2f, 11.4f), 5.6f)
            cloud(WHITE_CLOUD, Offset(2.5f, 11.5f), glow = Glow(SUN.bottom, Offset(20.2f, 12f)))
        }
        Sky.PARTLY_NIGHT -> {
            moon(Offset(20.4f, 11.4f), 7.6f)
            cloud(GRAY_CLOUD, Offset(2.5f, 11.5f), glow = Glow(MOON.bottom, Offset(20f, 13f)))
        }
        Sky.CLOUD -> {
            cloud(GRAY_CLOUD, Offset(12.4f, 5.6f), 0.72f)
            cloud(WHITE_CLOUD, Offset(2f, 9.4f), 1.02f, Glow(GRAY_CLOUD.bottom, Offset(22f, 12f)))
        }
        Sky.DRIZZLE -> {
            cloud(WHITE_CLOUD, Offset(3.4f, 3.6f))
            drops(
                Drop(11f, 23.4f, 2.6f), Drop(17f, 23.4f, 2.6f), Drop(22.6f, 23.4f, 2.6f), Drop(13.4f, 28f, 1.6f),
                Drop(19.4f, 28f, 1.6f),
            )
        }
        Sky.RAIN -> {
            cloud(GRAY_CLOUD, Offset(3.4f, 3.2f))
            drops(Drop(10.4f, 23.2f, 5f), Drop(16.4f, 23.2f, 7.2f), Drop(22.4f, 23.2f, 5f))
        }
        Sky.DOWNPOUR -> {
            cloud(DARK_CLOUD, Offset(3.4f, 2.4f))
            drops(Drop(8.6f, 22.4f, 5.4f), Drop(13.6f, 22.4f, 8.6f), Drop(18.6f, 22.4f, 8.6f), Drop(23.6f, 22.4f, 5.4f))
        }
        Sky.SLEET -> {
            cloud(GRAY_CLOUD, Offset(3.4f, 3f))
            drops(Drop(11f, 23.2f, 5.4f), Drop(22.4f, 23.2f, 5.4f))
            flake(Offset(16f, 27f), 2.8f, ice)
        }
        Sky.SNOW -> {
            cloud(WHITE_CLOUD, Offset(3.4f, 2.4f))
            flake(Offset(9.6f, 24.6f), 2.7f, ice)
            flake(Offset(16.4f, 27.4f), 3.1f, ice)
            flake(Offset(23f, 24.2f), 2.4f, ice)
        }
        Sky.THUNDER -> {
            cloud(DARK_CLOUD, Offset(3.4f, 2.4f))
            drops(Drop(9.4f, 22.8f, 4.6f), Drop(23.4f, 22.8f, 4.6f))
            bolt()
        }
        Sky.FOG -> {
            cloud(WHITE_CLOUD, Offset(3.4f, 2.6f), 0.98f)
            veil(6f, 23.4f, 14.5f)
            veil(22.8f, 23.4f, 3.6f)
            veil(9f, 27.6f, 3f)
            veil(14.4f, 27.6f, 11.6f)
        }
        Sky.WIND -> drawPath(WIND, AIR.from(3.8f, 29.9f), style = Stroke(2.5f, cap = StrokeCap.Round))
    }
}

private fun DrawScope.sun(center: Offset, radius: Float) {
    val brush = RAY.from(center.y - radius * 1.9f, center.y + radius * 1.9f)
    for (step in 0 until 8) {
        val angle = (step + 0.5) * PI / 4
        val way = Offset(cos(angle).toFloat(), sin(angle).toFloat())
        drawLine(brush, center + way * (radius * 1.42f), center + way * (radius * 1.86f), radius * 0.36f, StrokeCap.Round)
    }
    drawCircle(SUN.from(center.y - radius, center.y + radius), radius, center)
}

private fun DrawScope.moon(center: Offset, radius: Float) {
    val path = Path().apply { addOval(Rect(center, radius)) }
    val bite = Path().apply {
        addOval(Rect(center + Offset(-radius * 0.32f, -radius * 1.32f), Size(radius * 1.76f, radius * 1.76f)))
    }
    path.op(path, bite, PathOperation.Difference)
    drawPath(path, MOON.from(center.y - radius, center.y + radius))
}

private fun DrawScope.star(center: Offset, size: Float) {
    val path = Path().apply {
        moveTo(center.x, center.y - size)
        quadraticTo(center.x, center.y, center.x + size, center.y)
        quadraticTo(center.x, center.y, center.x, center.y + size)
        quadraticTo(center.x, center.y, center.x - size, center.y)
        quadraticTo(center.x, center.y, center.x, center.y - size)
    }
    drawPath(path, MOON.from(center.y - size, center.y + size))
}

private const val CLOUD_TOP = 0.4f
private const val CLOUD_BOTTOM = 17.4f

private val CLOUD by lazy(LazyThreadSafetyMode.NONE) {
    val base = Path().apply { addRoundRect(RoundRect(Rect(0f, 7.6f, 25f, CLOUD_BOTTOM), CornerRadius(4.9f))) }
    val left = Path().apply { addOval(Rect(Offset(4.2f, CLOUD_TOP), Size(12.6f, 12.6f))) }
    val right = Path().apply { addOval(Rect(Offset(13.2f, 4f), Size(9.2f, 9.2f))) }
    Path.combine(PathOperation.Union, Path.combine(PathOperation.Union, base, left), right)
}

/** Frosted, so what is behind it shines through as a [glow]. */
private fun DrawScope.cloud(paint: Paint, at: Offset, size: Float = 1f, glow: Glow? = null) = withTransform({
    translate(at.x, at.y)
    scale(size, size, Offset.Zero)
}) {
    drawPath(CLOUD, paint.from(CLOUD_TOP, CLOUD_BOTTOM))
    clipPath(CLOUD) {
        if (glow != null) {
            val center = (glow.center - at) / size
            val light = Brush.radialGradient(
                0f to glow.color.copy(alpha = 0.6f),
                0.4f to glow.color.copy(alpha = 0.5f),
                1f to glow.color.copy(alpha = 0f),
                center = center,
                radius = 9f,
            )
            drawCircle(light, 9f, center)
        }
        // The rim that catches the light.
        val light = listOf(Color.White.copy(alpha = 0.95f), Color.White.copy(alpha = 0f))
        drawPath(CLOUD, Brush.verticalGradient(light, CLOUD_TOP, (CLOUD_TOP + CLOUD_BOTTOM) / 2), style = Stroke(1.5f))
    }
}

/** Slanted, as the wind has them. */
private fun DrawScope.drops(vararg drops: Drop) {
    for (drop in drops) {
        val end = Offset(drop.x - drop.length * 0.32f, drop.y + drop.length * 0.94f)
        drawLine(WATER.from(drop.y - 1.15f, end.y + 1.15f), Offset(drop.x, drop.y), end, 2.3f, StrokeCap.Round)
    }
}

private fun DrawScope.flake(center: Offset, size: Float, paint: Paint) {
    val brush = paint.from(center.y - size, center.y + size)
    for (step in 0 until 3) {
        val angle = step * PI / 3 + PI / 6
        val way = Offset(cos(angle).toFloat(), sin(angle).toFloat()) * size
        drawLine(brush, center - way, center + way, 1.6f, StrokeCap.Round)
    }
}

private fun DrawScope.veil(x: Float, y: Float, length: Float) = drawRoundRect(
    MIST.from(y - 1.15f, y + 1.15f), Offset(x, y - 1.15f), Size(length, 2.3f), CornerRadius(1.15f),
)

private val BOLT_SHAPE by lazy(LazyThreadSafetyMode.NONE) {
    Path().apply {
        moveTo(18.6f, 15.4f)
        lineTo(11.6f, 23.8f)
        lineTo(15.6f, 23.8f)
        lineTo(13.6f, 30.4f)
        lineTo(21.2f, 21.4f)
        lineTo(17f, 21.4f)
        close()
    }
}

private fun DrawScope.bolt() {
    val brush = BOLT.from(14.8f, 31f)
    drawPath(BOLT_SHAPE, brush)
    drawPath(BOLT_SHAPE, brush, style = Stroke(1.3f, join = StrokeJoin.Round))
}

private val WIND by lazy(LazyThreadSafetyMode.NONE) {
    Path().apply {
        moveTo(3.4f, 12.6f)
        lineTo(17.4f, 12.6f)
        arcTo(Rect(Offset(17.4f, 8.8f), 3.8f), 90f, -255f, forceMoveTo = false)
        moveTo(6.4f, 17.4f)
        lineTo(24.2f, 17.4f)
        arcTo(Rect(Offset(24.2f, 13.4f), 4f), 90f, -240f, forceMoveTo = false)
        moveTo(3.4f, 22.2f)
        lineTo(15.8f, 22.2f)
        arcTo(Rect(Offset(15.8f, 25.4f), 3.2f), -90f, 240f, forceMoveTo = false)
    }
}
