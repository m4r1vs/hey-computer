package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.CardRoom
import io.github.m4r1vs.heycomputer.widget.Hours
import io.github.m4r1vs.heycomputer.widget.HoursPlace
import io.github.m4r1vs.heycomputer.widget.HoursPlaces
import io.github.m4r1vs.heycomputer.widget.HoursText
import io.github.m4r1vs.heycomputer.widget.Look
import io.github.m4r1vs.heycomputer.widget.pressed
import io.github.m4r1vs.heycomputer.widget.shown
import io.github.m4r1vs.heycomputer.widget.words

/** The pages of a card, and the row of its hours that decides which of them is shown. */
internal class RowChoice(
    val pages: CardNode.Pages?,
    private val read: () -> Int? = { null },
    private val write: (Int?) -> Unit = {},
) {
    var chosen: Int?
        get() = read()
        set(value) = write(value)
    val shown: Int? get() = pages?.shown(chosen)
}

internal val LocalRowChoice = compositionLocalOf { RowChoice(null) }

/**
 * Time from left to right, and what is planned as long as it takes: work is solid, what is private is an outline, and
 * what is free is left free. One row is a day. Of seven, each can be pressed, and what is below the head shows that
 * day. It stands on a `primaryContainer`, as a track does.
 */
@Composable
internal fun HoursView(hours: Hours, modifier: Modifier = Modifier) {
    val room = LocalCardRoom.current
    val density = LocalDensity.current
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val styles = stylesOf()
    val sheet = remember(hours, room, density, measurer, styles) { HoursSheet(hours, room, styles, measurer, density) }
    // Time goes from left to right in every language of the app.
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
        val height = Modifier.fillMaxWidth().height(sheet.places.height.dp)
        if (!sheet.places.isWeek) {
            HoursCanvas(sheet, modifier.then(height))
        } else {
            val choice = LocalRowChoice.current
            Box(modifier.then(height)) {
                Mark(choice.shown?.takeIf { it in hours.rows.indices }, sheet.places)
                // On a layer of its own, or it would be drawn again for each step of the mark and of a press.
                HoursCanvas(sheet, Modifier.fillMaxSize().graphicsLayer())
                Days(hours, sheet.places, choice)
            }
        }
    }
}

@Composable
private fun Days(hours: Hours, places: HoursPlaces, choice: RowChoice) {
    val pages = choice.pages
    // As the mark: one in the color of the words would take from their contrast.
    val ground = MaterialTheme.colorScheme.surface
    val pressed = remember(ground) { ripple(color = ground) }
    Column(Modifier.padding(horizontal = MARK_INSET).selectableGroup()) {
        for (row in hours.rows.indices) {
            val words = remember(hours, pages, row) { hours.words(row, pages) }
            val press = if (pages == null || row !in pages.pages.indices) Modifier else {
                // No tab: TalkBack could not press a chosen one, and the way back is a second press.
                Modifier.selectable(row == choice.shown, null, pressed, role = Role.Button) {
                    choice.chosen = pages.pressed(row, choice.chosen)
                }
            }
            Box(
                Modifier.fillMaxWidth().height(places.rowHeight.dp).clip(MARK_SHAPE).then(press)
                    .semantics { contentDescription = words },
            )
        }
    }
}

private val MARK_INSET = 6.dp
private const val MARK_ALPHA = 0.36f
private val MARK_SHAPE = RoundedCornerShape(14.dp)

/**
 * The mark slides from one day to the next. It lets the ground of the card through, as a mark in the color of the words
 * would take from their contrast.
 */
@Composable
private fun Mark(row: Int?, places: HoursPlaces) {
    val motion = MaterialTheme.motionScheme
    val color = MaterialTheme.colorScheme.surface
    // Where it was last, so that it goes out there and does not slide away.
    var last by remember { mutableStateOf(row ?: 0) }
    if (row != null) last = row
    val at = animateFloatAsState(last.toFloat(), motion.defaultSpatialSpec(), label = "day")
    val alpha = animateFloatAsState(if (row == null) 0f else MARK_ALPHA, motion.defaultEffectsSpec(), label = "day alpha")
    Box(
        Modifier.padding(horizontal = MARK_INSET).fillMaxWidth().height(places.rowHeight.dp)
            .graphicsLayer {
                translationY = (places.top + at.value * places.rowHeight).dp.toPx()
                this.alpha = alpha.value
            }
            .background(color, MARK_SHAPE),
    )
}

private data class HoursStyles(
    val pane: TextStyle,
    val entry: TextStyle,
    val aside: TextStyle,
    val day: TextStyle,
    val today: TextStyle,
    val date: TextStyle,
    val dateOfToday: TextStyle,
    val tick: TextStyle,
    val now: TextStyle,
)

@Composable
private fun stylesOf(): HoursStyles {
    val type = MaterialTheme.typography
    return remember(type) {
        fun TextStyle.tabular() = copy(fontFeatureSettings = "'tnum'")
        HoursStyles(
            pane = type.labelLargeEmphasized,
            entry = type.labelMediumEmphasized,
            aside = type.labelMedium,
            day = type.bodyMedium,
            today = type.labelLargeEmphasized,
            date = type.bodyMedium.tabular(),
            dateOfToday = type.labelLargeEmphasized.tabular(),
            tick = type.labelSmall.tabular(),
            now = type.labelSmallEmphasized.tabular(),
        )
    }
}

/** Words at the place where they begin, in dp. */
private class Placed(
    val words: TextLayoutResult,
    val left: Float,
    val middle: Float,
    /** Has a disc behind it, as in any calendar. */
    val isOnToday: Boolean = false,
)

/** All that is drawn, measured. */
private class HoursSheet(val hours: Hours, room: CardRoom, styles: HoursStyles, measurer: TextMeasurer, density: Density) {
    val places: HoursPlaces
    val words: List<Placed>

    init {
        fun measure(text: String, style: TextStyle) = measurer.measure(text, style, softWrap = false, maxLines = 1)
        fun TextLayoutResult.width() = with(density) { size.width.toDp().value }
        fun style(kind: HoursText) = when (kind) {
            HoursText.PANE -> styles.pane
            HoursText.ENTRY -> styles.entry
            HoursText.ASIDE -> styles.aside
        }
        val inset = WORD_INSET.value
        val days = hours.rows.map { row -> row.label?.let { measure(it, if (row.isToday) styles.today else styles.day) } }
        val dates = hours.rows.map { row -> row.note?.let { measure(it, if (row.isToday) styles.dateOfToday else styles.date) } }
        val ofDays = days.maxOfOrNull { it?.width() ?: 0f } ?: 0f
        val ofDates = dates.maxOfOrNull { it?.width() ?: 0f } ?: 0f
        val labels = ofDays + DATE_GAP + ofDates + LABEL_GAP
        places = HoursPlaces(hours, inset, room.width - inset, labels, room.fontScale) { text, kind ->
            measure(text, style(kind)).width()
        }
        words = buildList {
            for (index in hours.rows.indices) {
                val middle = places.row(index).middle
                if (places.isWeek) {
                    days[index]?.let { add(Placed(it, places.left, middle)) }
                    dates[index]?.let {
                        val left = places.left + ofDays + DATE_GAP + ofDates - it.width()
                        add(Placed(it, left, middle, isOnToday = hours.rows[index].isToday))
                    }
                }
                places.titles(index).mapTo(this) {
                    Placed(measure(it.text, style(it.kind)), it.left, it.middle)
                }
            }
            val now = hours.nowText?.takeIf { !places.isWeek && places.rowOfNow != null }?.let { measure(it, styles.now) }
            val ticks = places.ticks({ measure(it, styles.tick).width() }, now?.width())
            val line = places.height - with(density) { measure("0", styles.tick).size.height.toDp().value } / 2
            for (tick in ticks) {
                val text = measure(tick.text, styles.tick)
                add(Placed(text, places.tick(tick.at, text.width()), line))
            }
            if (now != null) add(Placed(now, places.tick(hours.now!!, now.width()), line))
        }
    }
}

private const val DATE_GAP = 10f
private const val LABEL_GAP = 16f

@Composable
private fun HoursCanvas(sheet: HoursSheet, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    val accent = colors.primary
    val ink = colors.onPrimaryContainer
    Canvas(modifier) {
        val hours = sheet.hours
        val places = sheet.places
        for (index in hours.panes.indices) {
            val pane = hours.panes[index]
            val place = places.pane(index) ?: continue
            val path = entry(place, if (places.isWeek) 12.dp else 16.dp, isCutAtTop = !pane.begins, isCutAtBottom = !pane.ends)
            drawPath(path, accent.copy(alpha = if (pane.look == Look.SOLID) 0.16f else 0.08f))
            drawPath(path, accent.copy(alpha = 0.6f), style = Stroke(1.dp.toPx()))
        }
        hours.rows.forEachIndexed { index, row ->
            for (span in row.spans) {
                val place = places.span(span, index) ?: continue
                val alpha = if (span.isFaint) 0.4f else 1f
                when (span.look) {
                    Look.FREE -> Unit
                    Look.WAY -> way(place, accent, alpha)
                    Look.SOLID, Look.CLEAR -> {
                        val brush = if (span.isOpen) {
                            val from = place.left.dp.toPx()
                            Brush.horizontalGradient(0.5f to accent, 1f to Color.Transparent, startX = from, endX = place.right.dp.toPx())
                        } else {
                            SolidColor(accent)
                        }
                        val isCutAtEnd = span.to > hours.to || span.isOpen
                        val isClear = span.look == Look.CLEAR
                        val stroke = 1.5f
                        val radius = if (places.isWeek) 6.dp else 9.dp
                        // The outline is inside, or it would be larger than one that is filled.
                        val path = entry(place, radius, span.from < hours.from, isCutAtEnd, inset = if (isClear) stroke / 2 else 0f)
                        if (isClear) {
                            drawPath(path, brush, alpha * 0.12f)
                            drawPath(path, brush, alpha, Stroke(stroke.dp.toPx()))
                        } else {
                            drawPath(path, brush, alpha)
                        }
                    }
                }
            }
        }
        if (!places.isWeek) {
            val line = (places.bottom + 6).dp.toPx()
            val quiet = ink.copy(alpha = 0.24f)
            drawLine(quiet, Offset(places.left.dp.toPx(), line), Offset(places.right.dp.toPx(), line), 1.dp.toPx())
            for (midnight in places.midnights) {
                val x = midnight.dp.toPx()
                drawLine(quiet, Offset(x, line), Offset(x, line + 8.dp.toPx()), 1.dp.toPx())
            }
        }
        places.rowOfNow?.let { row ->
            val x = places.x(hours.now!!).dp.toPx()
            val place = places.row(row)
            val top = if (places.isWeek) place.top + 5 else 3.5f
            val bottom = if (places.isWeek) place.bottom - 3 else places.bottom + 6
            // With a gap around it, or it would be lost on an entry.
            for ((color, gap) in listOf(colors.primaryContainer to 2.dp, ink to 0.dp)) {
                val stroke = (2.dp + gap * 2).toPx()
                drawLine(color, Offset(x, top.dp.toPx()), Offset(x, bottom.dp.toPx()), stroke, StrokeCap.Round)
                drawCircle(color, (3.5.dp + gap).toPx(), Offset(x, top.dp.toPx()))
            }
        }
        for (placed in sheet.words) {
            val at = Offset(placed.left.dp.toPx(), placed.middle.dp.toPx() - placed.words.size.height / 2f)
            if (placed.isOnToday) {
                val words = placed.words.size
                val high = words.height + 6.dp.toPx()
                val size = Size(maxOf(words.width + 12.dp.toPx(), high), high)
                val from = Offset(at.x + (words.width - size.width) / 2, at.y + (words.height - size.height) / 2)
                drawRoundRect(accent, from, size, CornerRadius(high / 2))
            }
            val color = if (placed.isOnToday) colors.onPrimary else ink
            drawText(placed.words, color, at)
        }
    }
}

/** It leads into what it is the way to. A short one has no dot, which would hide the line. */
private fun DrawScope.way(place: HoursPlace, color: Color, alpha: Float) {
    val y = place.middle.dp.toPx()
    val dot = if (place.width >= LEAST_WITH_DOT) WAY_DOT.dp.toPx() else 0f
    val from = Offset(place.left.dp.toPx() + dot, y)
    val to = Offset(maxOf((place.right + 2).dp.toPx(), from.x), y)
    drawLine(color, from, to, (if (dot > 0) 2.dp else 3.dp).toPx(), alpha = alpha)
    if (dot > 0) drawCircle(color, dot, from, alpha)
}

private const val WAY_DOT = 4f
private const val LEAST_WITH_DOT = 2 * WAY_DOT + 8

/** Round where it begins and ends, and straight where it goes on outside. */
private fun DrawScope.entry(
    place: HoursPlace,
    radius: Dp,
    isCutAtStart: Boolean = false,
    isCutAtEnd: Boolean = false,
    isCutAtTop: Boolean = false,
    isCutAtBottom: Boolean = false,
    inset: Float = 0f,
): Path {
    val rect = with(place) { Rect((left + inset).dp.toPx(), (top + inset).dp.toPx(), (right - inset).dp.toPx(), (bottom - inset).dp.toPx()) }
    val round = minOf(radius.toPx(), rect.width / 2, rect.height / 2).coerceAtLeast(0f)
    fun corner(isCut: Boolean) = CornerRadius(if (isCut) 0f else round)
    val shape = RoundRect(
        rect,
        topLeft = corner(isCutAtStart || isCutAtTop),
        topRight = corner(isCutAtEnd || isCutAtTop),
        bottomRight = corner(isCutAtEnd || isCutAtBottom),
        bottomLeft = corner(isCutAtStart || isCutAtBottom),
    )
    return Path().apply { addRoundRect(shape) }
}
