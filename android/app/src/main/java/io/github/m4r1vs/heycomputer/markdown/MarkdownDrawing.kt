package io.github.m4r1vs.heycomputer.markdown

import android.content.Context
import android.graphics.BlurMaskFilter
import android.graphics.Paint
import android.graphics.fonts.Font
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathOperation
import androidx.compose.ui.graphics.asAndroidPath
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

@Immutable
internal data class BoxShadow(val y: Dp, val blur: Dp, val color: Color)

/**
 * A CSS box: shadow outside, background, content, then the border over it. Drawn by hand because the
 * surfaces are translucent, and a Compose shadow or border would show through them.
 */
internal fun Modifier.cssBox(
    background: Color,
    border: Color,
    highlight: Color,
    borderWidth: Dp = 1.dp,
    leftBorderWidth: Dp = borderWidth,
    leftRadius: Dp = 12.dp,
    rightRadius: Dp = 12.dp,
    shadows: List<BoxShadow> = emptyList(),
    clipContent: Boolean = false,
): Modifier = drawWithCache {
    val edge = borderWidth.toPx()
    val left = leftBorderWidth.toPx()
    val outer = Path().apply {
        addRoundRect(roundRect(0f, 0f, size.width, size.height, leftRadius.toPx(), rightRadius.toPx()))
    }
    val inner = Path().apply {
        addRoundRect(
            RoundRect(
                left, edge, size.width - edge, size.height - edge,
                topLeftCornerRadius = innerCorner(leftRadius.toPx(), left, edge),
                topRightCornerRadius = innerCorner(rightRadius.toPx(), edge, edge),
                bottomRightCornerRadius = innerCorner(rightRadius.toPx(), edge, edge),
                bottomLeftCornerRadius = innerCorner(leftRadius.toPx(), left, edge),
            ),
        )
    }
    val frame = Path().apply { op(outer, inner, PathOperation.Difference) }
    // `inset 0 1px 0`: what the inner edge leaves free when it moves down by a pixel.
    val lowered = Path().apply {
        addPath(inner, Offset(0f, 1.dp.toPx()))
    }
    val shine = Path().apply { op(inner, lowered, PathOperation.Difference) }
    val shadowPaints = shadows.map { shadow ->
        shadow to Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = shadow.color.toArgb()
            // CSS blurs with a deviation of half the radius, which Android computes from its own.
            val deviation = shadow.blur.toPx() / 2
            maskFilter = BlurMaskFilter(
                ((deviation - 0.5f) / 0.57735f).coerceAtLeast(0.1f),
                BlurMaskFilter.Blur.NORMAL,
            )
        }
    }
    onDrawWithContent {
        if (shadowPaints.isNotEmpty()) {
            clipPath(outer, ClipOp.Difference) {
                drawIntoCanvas { canvas ->
                    for ((shadow, paint) in shadowPaints) {
                        val native = canvas.nativeCanvas
                        native.save()
                        native.translate(0f, shadow.y.toPx())
                        native.drawPath(outer.asAndroidPath(), paint)
                        native.restore()
                    }
                }
            }
        }
        drawPath(outer, background)
        drawPath(shine, highlight)
        if (clipContent) clipPath(inner) { this@onDrawWithContent.drawContent() } else drawContent()
        drawPath(frame, border)
    }
}

private fun roundRect(l: Float, t: Float, r: Float, b: Float, left: Float, right: Float) = RoundRect(
    l, t, r, b,
    topLeftCornerRadius = CornerRadius(left),
    topRightCornerRadius = CornerRadius(right),
    bottomRightCornerRadius = CornerRadius(right),
    bottomLeftCornerRadius = CornerRadius(left),
)

private fun innerCorner(radius: Float, borderX: Float, borderY: Float) =
    CornerRadius((radius - borderX).coerceAtLeast(0f), (radius - borderY).coerceAtLeast(0f))

/**
 * Lets [content] be as wide as it wants and scrolls it sideways if it is wider than the space. Only
 * then there is a scroll bar, for which [barColor] adds the 7 pixels WebKit gives it.
 */
@Composable
internal fun SidewaysScroll(
    modifier: Modifier = Modifier,
    barColor: Color? = null,
    centred: Boolean = false,
    content: @Composable () -> Unit,
) {
    val state = rememberScrollState()
    Layout(
        content = { Box(Modifier.horizontalScroll(state)) { content() } },
        modifier = if (barColor == null) modifier else modifier.scrollBar(state, barColor),
    ) { measurables, constraints ->
        val natural = measurables.single().maxIntrinsicWidth(Constraints.Infinity)
        val placeable = measurables.single().measure(constraints.copy(minWidth = 0, minHeight = 0))
        val overflows = constraints.hasBoundedWidth && natural > constraints.maxWidth
        val width = if (constraints.hasBoundedWidth) constraints.maxWidth else placeable.width
        val bar = if (barColor != null && overflows) BAR_HEIGHT.roundToPx() else 0
        layout(width, placeable.height + bar) {
            placeable.place(if (centred) (width - placeable.width) / 2 else 0, 0)
        }
    }
}

private val BAR_HEIGHT = 7.dp

private fun Modifier.scrollBar(state: ScrollState, color: Color) = drawWithContent {
    drawContent()
    if (state.maxValue in 1 until Int.MAX_VALUE) {
        val whole = size.width + state.maxValue
        val height = BAR_HEIGHT.toPx()
        drawRoundRect(
            color = color,
            topLeft = Offset(state.value / whole * size.width, size.height - height),
            size = Size(size.width / whole * size.width, height),
            cornerRadius = CornerRadius(height / 2),
        )
    }
}

/** The font whose glyph ids [MathLayout] holds. */
internal object EulerMath {
    @Volatile
    private var loaded: Font? = null

    /** Null if the APK was built without it. */
    fun font(context: Context): Font? = loaded ?: runCatching {
        Font.Builder(context.assets, "fonts/Euler-Math.otf").build()
    }.getOrNull()?.also { loaded = it }
}

/** Draws [layout] with its origin at [origin]. [fontSize] is in pixels. */
internal fun DrawScope.drawFormula(
    layout: MathLayout,
    font: Font,
    origin: Offset,
    fontSize: Float,
    color: Color,
) = drawIntoCanvas { canvas ->
    val native = canvas.nativeCanvas
    val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.SUBPIXEL_TEXT_FLAG or Paint.LINEAR_TEXT_FLAG)
    paint.color = color.toArgb()
    for (item in layout.items) {
        val x = origin.x + item.x * fontSize
        val y = origin.y + item.y * fontSize
        when (item) {
            is MathItem.Rule ->
                native.drawRect(x, y, x + item.width * fontSize, y + item.height * fontSize, paint)

            is MathItem.Glyph -> {
                paint.textSize = item.size * fontSize
                native.save()
                if (item.mirrored) {
                    native.scale(-1f, 1f, x + font.getGlyphBounds(item.id, paint, null) / 2, y)
                }
                native.drawGlyphs(intArrayOf(item.id), 0, floatArrayOf(x, y), 0, 1, font, paint)
                native.restore()
            }
        }
    }
}
