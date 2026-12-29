package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.ChosenPoint
import io.github.m4r1vs.heycomputer.widget.CourseColumns
import io.github.m4r1vs.heycomputer.widget.CourseHeights
import io.github.m4r1vs.heycomputer.widget.CoursePoint
import io.github.m4r1vs.heycomputer.widget.Tone
import io.github.m4r1vs.heycomputer.widget.canPress
import io.github.m4r1vs.heycomputer.widget.degrees
import io.github.m4r1vs.heycomputer.widget.hasBand
import io.github.m4r1vs.heycomputer.widget.marked
import io.github.m4r1vs.heycomputer.widget.pressed
import io.github.m4r1vs.heycomputer.widget.runsOf
import io.github.m4r1vs.heycomputer.widget.words
import kotlin.math.sqrt

/** The courses of a card, and the one point of them that its cover is about instead of what it is about at first. */
internal class CourseChoice(
    val courses: List<CardNode.Course>,
    private val read: () -> ChosenPoint? = { null },
    private val write: (ChosenPoint?) -> Unit = {},
) {
    var chosen: ChosenPoint?
        get() = read()
        set(value) = write(value)
}

internal val LocalCourseChoice = compositionLocalOf { CourseChoice(emptyList()) }

/**
 * How something goes along: a column for each point, through all of them the ranges or a line, and below it the band.
 * All numbers of a point stand in its column. Pressing it puts its cover on the card.
 */
@Composable
internal fun CourseView(course: CardNode.Course, isInRow: Boolean) {
    // Time goes from left to right in what is drawn, so it has to in the words as well.
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) { Columns(course, isInRow) }
}

@Composable
private fun Columns(course: CardNode.Course, isInRow: Boolean) {
    val inset = if (isInRow) 0.dp else LocalWordInset.current
    val choice = LocalCourseChoice.current
    val index = choice.courses.indexOfFirst { it === course }
    val room = LocalCardRoom.current
    val columns = remember(course, room) { CourseColumns(course, room) }
    val marked = course.marked(index, choice.chosen)
    val scroll = rememberScrollState()
    Box(
        Modifier.padding(top = if (inset > 0.dp) 4.dp else 0.dp).fillMaxWidth()
            .then(if (columns.isScrolling) Modifier.fadingWhereMoreIs(scroll).horizontalScroll(scroll) else Modifier),
    ) {
        // The words of a point are said by what can be pressed.
        Column(Modifier.width(columns.width.dp).clearAndSetSemantics {}) {
            Column(Modifier.marking(marked, columns).padding(vertical = 12.dp)) {
                Skies(course, columns, marked)
                Temperatures(course, columns)
            }
            // They stay where they are read while the numbers scroll.
            val heading = Modifier.width(room.width.dp).graphicsLayer { translationX = scroll.value.toFloat() }
            if (course.points.any { it.amount != null || it.amountText != null }) {
                RowHeading(course.amountLabel, inset, heading.padding(top = 8.dp, bottom = if (course.hasBand) 8.dp else 4.dp))
                if (course.hasBand) Band(course, columns)
                Numbers(course, columns, marked, { it.amountText }, Modifier.padding(top = if (course.hasBand) 4.dp else 0.dp))
            }
            if (course.points.any { it.extra != null }) {
                RowHeading(course.extraLabel, inset, heading.padding(top = 14.dp, bottom = 4.dp))
                Numbers(course, columns, marked, { it.extra }, isToned = true)
            }
        }
        Row(Modifier.matchParentSize().selectableGroup()) {
            for (point in course.points.indices) {
                val words = course.words(point, SharedCopy.shared.card.bad)
                val press = if (index < 0 || !course.canPress(point)) {
                    Modifier
                } else {
                    Modifier.selectable(point == marked, role = Role.Tab) {
                        choice.chosen = course.pressed(index, point, choice.chosen)
                    }
                }
                Box(
                    Modifier.width(columns.each.dp).fillMaxHeight().clip(MARK_SHAPE).then(press)
                        .semantics { contentDescription = words },
                )
            }
        }
    }
}

private val MARK_SHAPE = RoundedCornerShape(20.dp)
private val MARK_CORNER = 20.dp

/** The mark slides from one point to the next. */
@Composable
private fun Modifier.marking(point: Int?, columns: CourseColumns): Modifier {
    val motion = MaterialTheme.motionScheme
    val color = MaterialTheme.colorScheme.secondaryContainer
    // Where it was last, so that it goes out there and does not slide away.
    var last by remember { mutableStateOf(point ?: 0) }
    if (point != null) last = point
    val center by animateFloatAsState(columns.center(last), motion.defaultSpatialSpec(), label = "mark")
    val alpha by animateFloatAsState(if (point == null) 0f else 1f, motion.defaultEffectsSpec(), label = "mark alpha")
    return drawBehind {
        val width = columns.mark.dp.toPx()
        drawRoundRect(
            color,
            Offset(center.dp.toPx() - width / 2, 0f),
            Size(width, size.height),
            CornerRadius(MARK_CORNER.toPx()),
            alpha = alpha,
        )
    }
}

/** At an edge behind which the course goes on. */
private fun Modifier.fadingWhereMoreIs(scroll: ScrollState): Modifier =
    graphicsLayer(compositingStrategy = CompositingStrategy.Offscreen).drawWithContent {
        drawContent()
        val fade = 28.dp.toPx()
        val before = scroll.value.toFloat().coerceAtMost(fade)
        val after = (scroll.maxValue - scroll.value).toFloat().coerceIn(0f, fade)
        if (before > 0) {
            drawRect(Brush.horizontalGradient(listOf(Color.Transparent, Color.Black), 0f, before), blendMode = BlendMode.DstIn)
        }
        if (after > 0) {
            val brush = Brush.horizontalGradient(listOf(Color.Black, Color.Transparent), size.width - after, size.width)
            drawRect(brush, blendMode = BlendMode.DstIn)
        }
    }

/** When it is, and what the sky is like then. */
@Composable
private fun Skies(course: CardNode.Course, columns: CourseColumns, marked: Int?) {
    val type = MaterialTheme.typography
    val colors = MaterialTheme.colorScheme
    val hasSkies = course.points.any { it.sky != null }
    Row {
        course.points.forEachIndexed { index, point ->
            Column(
                Modifier.width(columns.each.dp),
                Arrangement.spacedBy(8.dp),
                Alignment.CenterHorizontally,
            ) {
                Text(
                    point.label,
                    Modifier.widthIn(max = columns.mark.dp),
                    color = if (index == marked) colors.onSurface else colors.onSurfaceVariant,
                    style = if (index == marked) type.labelLargeEmphasized else type.labelLarge,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (hasSkies) {
                    Box(Modifier.height(ICON)) { point.sky?.let { WeatherIcon(it, ICON) } }
                }
            }
        }
    }
}

private val ICON = 34.dp

/**
 * A groove for each day, from the coldest to the warmest of all of them, and in it what the day has of that. Its numbers
 * stand at the ends of the groove: at those of the bar, a week in which little changes would be full of holes. Or a
 * line from hour to hour with a number above each, if there is a change to draw.
 */
@Composable
private fun Temperatures(course: CardNode.Course, columns: CourseColumns) {
    if (course.points.all { it.low == null && it.high == null }) return
    val heights = remember(course) { CourseHeights(course) }
    val colors = MaterialTheme.colorScheme
    val highStyle = MaterialTheme.typography.bodyLargeEmphasized.copy(color = colors.onSurface)
    val lowStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onSurfaceVariant)
    val accent = colors.primary
    val measurer = rememberTextMeasurer(cacheSize = course.points.size * 2)
    val groove = colors.onSurface.copy(alpha = 0.1f)
    val scale = LocalCardRoom.current.fontScale.coerceAtLeast(1f)
    val words = (if (course.isOfDays) HIGH_ROOM else LABEL_ROOM) * scale
    val below = when {
        course.isOfDays -> LOW_ROOM * scale
        heights.hasLine -> 8.dp
        else -> 0.dp
    }
    Canvas(Modifier.padding(top = 4.dp).width(columns.width.dp).height(words + heights.height.dp + below)) {
        fun x(point: Int) = columns.center(point).dp.toPx()
        fun y(dp: Float) = (words + dp.dp).toPx()
        fun nothing(point: Int) {
            val gap = measurer.measure(NOTHING, lowStyle)
            // Without a line it stands among the numbers.
            val middle = if (heights.height > 0) y(heights.height / 2) else y(0f) - 7.dp.toPx() - capHeight(highStyle) / 2
            val at = Offset(x(point) - gap.size.width / 2, middle - gap.size.height / 2)
            drawText(gap, alpha = 0.6f, topLeft = at)
        }
        if (course.isOfDays) {
            course.points.forEachIndexed { index, point ->
                val warmest = point.high ?: point.low
                val coldest = point.low ?: point.high
                if (warmest == null || coldest == null) {
                    nothing(index)
                } else {
                    val (from, to) = heights.bar(coldest, warmest)
                    capsule(x(index), y(0f), y(heights.height), groove)
                    capsule(x(index), y(from), y(to), accent)
                    point.high?.let { degrees(measurer, it, highStyle, x(index), above = y(0f) - 5.dp.toPx()) }
                    point.low?.let { degrees(measurer, it, lowStyle, x(index), below = y(heights.height) + 5.dp.toPx()) }
                }
            }
        } else {
            course.points.forEachIndexed { index, point -> if (point.high == null) nothing(index) }
            for (run in runsOf(course.points.map { it.high })) {
                val places = run.map { Offset(x(it), y(heights.y(course.points[it].high!!))) }
                if (heights.hasLine) {
                    drawPath(smooth(places), accent, style = Stroke(3.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
                }
                run.zip(places) { index, at ->
                    if (heights.hasLine) drawCircle(accent, 4.dp.toPx(), at)
                    degrees(measurer, course.points[index].high!!, highStyle, at.x, above = at.y - 7.dp.toPx())
                }
            }
        }
    }
}

private val LABEL_ROOM = 30.dp
private val HIGH_ROOM = 24.dp
private val LOW_ROOM = 20.dp

private const val NOTHING = "–"

private fun DrawScope.capsule(x: Float, top: Float, bottom: Float, color: Color) {
    val width = CourseHeights.GROOVE_WIDTH.dp.toPx()
    drawRoundRect(color, Offset(x - width / 2, top), Size(width, bottom - top), CornerRadius(width / 2))
}

/** Centered on its digits: the sign of the degree hangs over. */
private fun DrawScope.degrees(
    measurer: TextMeasurer,
    value: Int,
    style: TextStyle,
    x: Float,
    above: Float? = null,
    below: Float = 0f,
) {
    val text = degrees(value)
    val layout = measurer.measure(text, style, softWrap = false, maxLines = 1)
    val digits = layout.getHorizontalPosition(text.length - 1, usePrimaryDirection = true)
    // From the line of the digits, or the room of a font below it would push them away.
    val y = if (above != null) above - layout.firstBaseline else below - (layout.firstBaseline - capHeight(style))
    drawText(layout, topLeft = Offset(x - digits / 2, y))
}

private fun DrawScope.capHeight(style: TextStyle) = style.fontSize.toPx() * 0.72f

/** Through all [points], and never higher or lower than they are. */
private fun smooth(points: List<Offset>): Path = Path().apply {
    val first = points.firstOrNull() ?: return@apply
    moveTo(first.x, first.y)
    if (points.size < 2) return@apply
    val slopes = points.zipWithNext { a, b -> (b.y - a.y) / (b.x - a.x).coerceAtLeast(0.001f) }
    val tangents = FloatArray(points.size) { index ->
        when (index) {
            0 -> slopes.first()
            points.lastIndex -> slopes.last()
            else -> if (slopes[index - 1] * slopes[index] <= 0) 0f else (slopes[index - 1] + slopes[index]) / 2
        }
    }
    slopes.forEachIndexed { index, slope ->
        if (slope == 0f) {
            tangents[index] = 0f
            tangents[index + 1] = 0f
        } else {
            val a = tangents[index] / slope
            val b = tangents[index + 1] / slope
            val sum = a * a + b * b
            if (sum > 9) {
                val by = 3 / sqrt(sum)
                tangents[index] = by * a * slope
                tangents[index + 1] = by * b * slope
            }
        }
    }
    for (index in 1..points.lastIndex) {
        val from = points[index - 1]
        val to = points[index]
        val third = (to.x - from.x) / 3
        cubicTo(from.x + third, from.y + tangents[index - 1] * third, to.x - third, to.y - tangents[index] * third, to.x, to.y)
    }
}

@Composable
private fun RowHeading(text: String?, inset: Dp, modifier: Modifier) {
    Row(modifier, Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        if (text != null) {
            Text(
                text,
                Modifier.padding(start = inset),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.labelMedium,
            )
        }
        HorizontalDivider(Modifier.weight(1f))
    }
}

/** How much of something there is: a column for each day, which has only its sum, and from hour to hour water that rises. */
@Composable
private fun Band(course: CardNode.Course, columns: CourseColumns) {
    val accent = MaterialTheme.colorScheme.primary
    Canvas(Modifier.width(columns.width.dp).height(BAND)) {
        // Even a little can be seen.
        val least = 3.dp.toPx()
        fun top(amount: Int) =
            if (amount == 0) size.height else size.height - (size.height * amount / 1000).coerceAtLeast(least)
        if (course.isOfDays) {
            course.points.forEachIndexed { index, point ->
                val amount = point.amount ?: return@forEachIndexed
                val x = columns.center(index).dp.toPx()
                if (amount == 0) dry(x, accent) else sum(x, top(amount), accent)
            }
            return@Canvas
        }
        for (run in runsOf(course.points.map { it.amount })) {
            val half = columns.each.dp.toPx() / 2
            val tops = run.map { Offset(columns.center(it).dp.toPx(), top(course.points[it].amount!!)) }
            val crest = smooth(
                listOf(tops.first() - Offset(half, 0f)) + tops + (tops.last() + Offset(half, 0f)),
            )
            val area = Path().apply {
                addPath(crest)
                lineTo(tops.last().x + half, size.height)
                lineTo(tops.first().x - half, size.height)
                close()
            }
            val fill = listOf(accent.copy(alpha = 0.5f), accent.copy(alpha = 0.12f))
            drawPath(area, Brush.verticalGradient(fill))
            // It ends where the card does.
            drawPath(crest, accent, style = Stroke(2.dp.toPx(), join = StrokeJoin.Round))
        }
    }
}

private val BAND = 32.dp

private fun DrawScope.sum(x: Float, top: Float, color: Color) {
    val width = 18.dp.toPx()
    val round = CornerRadius(minOf(6.dp.toPx(), size.height - top))
    val foot = CornerRadius(2.dp.toPx())
    val path = Path().apply {
        addRoundRect(RoundRect(Rect(x - width / 2, top, x + width / 2, size.height), round, round, foot, foot))
    }
    drawPath(path, Brush.verticalGradient(listOf(color, color.copy(alpha = 0.5f)), top, size.height))
}

/** That it was nothing is known, and is not a gap. */
private fun DrawScope.dry(x: Float, color: Color) {
    val half = 9.dp.toPx()
    val y = size.height - 1.dp.toPx()
    drawLine(color.copy(alpha = 0.4f), Offset(x - half, y), Offset(x + half, y), 2.dp.toPx(), StrokeCap.Round)
}

@Composable
private fun Numbers(
    course: CardNode.Course,
    columns: CourseColumns,
    marked: Int?,
    textOf: (CoursePoint) -> String?,
    modifier: Modifier = Modifier,
    isToned: Boolean = false,
) {
    val type = MaterialTheme.typography
    val colors = MaterialTheme.colorScheme
    val plain = type.labelLarge.copy(fontWeight = type.bodyMedium.fontWeight)
    Row(modifier) {
        course.points.forEachIndexed { index, point ->
            val text = textOf(point)
            val tone = if (isToned) point.tone else Tone.NEUTRAL
            val isStrong = index == marked || tone != Tone.NEUTRAL
            Box(Modifier.width(columns.each.dp), Alignment.Center) {
                Text(
                    text ?: NOTHING,
                    color = tone.color() ?: if (text == null) colors.outline else colors.onSurface,
                    style = if (isStrong) type.labelLargeEmphasized else plain,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}
