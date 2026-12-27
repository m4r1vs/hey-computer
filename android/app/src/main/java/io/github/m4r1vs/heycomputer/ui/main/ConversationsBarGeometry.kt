package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

/** How far [value] is on the way from [from] to [to], eased at both ends and never beyond them. */
internal fun part(value: Float, from: Float, to: Float): Float {
    val way = ((value - from) / (to - from)).coerceIn(0f, 1f)
    return way * way * (3f - 2f * way)
}

/** Where the search is: a circle around its icon at 0, a pill across the screen at 1. */
internal fun Density.searchBounds(progress: Float, width: Float): Rect {
    val middle = BAR_ROW.toPx() / 2
    val icon = width - SEARCH_ICON_FROM_END.toPx()
    val radius = SEARCH_CIRCLE.toPx() / 2
    if (progress <= 0f) {
        // The spring swings past the icon. The circle gives a little, instead of becoming an ellipse.
        return Rect(Offset(icon, middle), radius * (1f + progress * SQUEEZE).coerceIn(0.8f, 1f))
    }
    val left = lerp(icon - radius, SEARCH_MARGIN.toPx(), progress)
    val right = lerp(icon + radius, width - SEARCH_MARGIN.toPx(), progress)
    // It is a full-height drop early on, and stretches from then on.
    val height = lerp(SEARCH_CIRCLE.toPx(), SEARCH_HEIGHT.toPx(), part(progress, 0f, 0.4f))
    return Rect(left, middle - height / 2, maxOf(right, left + height), middle + height / 2)
}

/**
 * The room below the row of icons: that of the title, which becomes that of the filters while the search opens.
 * Both are equally high, so that the list below stands still, unless a large font makes the title much higher.
 * [filters] says how much of the filters there is: 0 without any, and then the list moves up.
 */
internal fun Density.headerRoom(progress: Float, title: Float, filters: Float): Float =
    lerp(title, minOf(title, FILTERS_MAX_ROOM.toPx()) * filters.coerceIn(0f, 1f), progress.coerceIn(0f, 1f))

/** The title on its way from below the icons, where it is large, into their row. */
internal class TitlePlace(val titleTop: Float, val titleScale: Float, val summaryTop: Float, val summaryScale: Float)

/** [collapsed] is 0 for the large title and 1 for the one in the row. */
internal fun Density.titlePlace(
    collapsed: Float,
    titleHeight: Float,
    summaryHeight: Float,
    smallTitle: Float,
    largeSummary: Float,
    smallSummary: Float,
): TitlePlace {
    val titleScale = lerp(1f, smallTitle, collapsed)
    val summaryScale = lerp(largeSummary, smallSummary, collapsed)
    val inRow = (BAR_ROW.toPx() - titleHeight * smallTitle - summaryHeight * smallSummary) / 2
    val top = lerp(BAR_ROW.toPx(), inRow, collapsed)
    return TitlePlace(top, titleScale, top + titleHeight * titleScale, summaryScale)
}

/** [scale], or less if a line of [length] does not fit [room] with it. Below a limit nobody could read it. */
internal fun fittingScale(scale: Float, length: Float, room: Float): Float =
    if (length * scale <= room) scale else (room / length).coerceAtLeast(scale * SMALLEST)

/**
 * A point of the lower half of the pill [bar], [way] (0 to 1) along from the middle of its left end to that of its
 * right one. The edge swells out there by [height] times the wave, which is calm at both ends: there it joins the
 * upper half. [inset] is how far inside the edge the point lies.
 */
internal fun edgePoint(
    bar: Rect,
    way: Float,
    inset: Float,
    height: Float,
    wavelength: Float,
    phase: Float,
): Offset {
    val radius = bar.height / 2
    val bend = PI.toFloat() / 2 * radius
    val straight = bar.width - 2 * radius
    val length = 2 * bend + straight
    val at = length * way
    val shore = part(minOf(at, length - at), bend * 0.6f, bend * 2f)
    val out = radius - inset + height * shore * sin(2 * PI.toFloat() * (at / wavelength - phase))
    return when {
        at < bend -> Offset(
            bar.left + radius - out * cos(at / radius),
            bar.center.y + out * sin(at / radius),
        )
        at <= bend + straight -> Offset(bar.left + radius + (at - bend), bar.center.y + out)
        else -> {
            val angle = (length - at) / radius
            Offset(bar.right - radius + out * cos(angle), bar.center.y + out * sin(angle))
        }
    }
}

internal val BAR_ROW = 64.dp
internal val BAR_BUTTON = 48.dp
internal val BAR_END = 4.dp
internal val SEARCH_HEIGHT = 56.dp
internal val SEARCH_MARGIN = 12.dp
internal val SEARCH_CIRCLE = 40.dp

/** From the end of the screen to the middle of the search icon, with the settings between them. */
internal val SEARCH_ICON_FROM_END = BAR_END + BAR_BUTTON + BAR_BUTTON / 2
private val FILTERS_MAX_ROOM = 88.dp
private const val SQUEEZE = 6f
private const val SMALLEST = 0.65f
