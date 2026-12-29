package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.PriorityHigh
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.PathMeasure
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawOutline
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.painter.Painter
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.widget.STOP_RADIUS
import io.github.m4r1vs.heycomputer.widget.Stop
import io.github.m4r1vs.heycomputer.widget.StopState
import io.github.m4r1vs.heycomputer.widget.Track
import io.github.m4r1vs.heycomputer.widget.TrackPlaces
import io.github.m4r1vs.heycomputer.widget.held
import io.github.m4r1vs.heycomputer.widget.isThrough
import io.github.m4r1vs.heycomputer.widget.spoken
import io.github.m4r1vs.heycomputer.widget.trackAcross
import kotlin.math.roundToInt

private val STROKE = 4.dp
private val STOP = STOP_RADIUS.dp

/** Between the two lines. */
private val BESIDE = 46.dp

/** Nothing touches a stop. */
private val HOLE = 3.dp
private val INSET = WORD_INSET

/**
 * A line that leaves another one, passes its stops and comes back to it. It is drawn as far as it has come. From left
 * to right if all words have room below their stops, else from top to bottom. It stands on a `primaryContainer`.
 */
@Composable
internal fun TrackView(track: Track, modifier: Modifier = Modifier) {
    val type = MaterialTheme.typography
    val label = type.bodyMedium
    val value = type.bodyMediumEmphasized
    val room = LocalCardRoom.current
    val words = wordWidths(track, label, value)
    val across = remember(words, room) { room.trackAcross(words.map { maxOf(it.first, it.second) }) }
    // Set when the words have their places, and read when it is drawn, which is after that.
    var line by remember { mutableStateOf<Line?>(null) }
    val spoken = Modifier.clearAndSetSemantics { contentDescription = track.spoken }
    val drawn = modifier.fillMaxWidth().then(spoken).drawingTrack(track) { line }
    if (across != null) {
        Across(track, across, label, value, drawn) { line = it }
    } else {
        Down(track, words, label, value, drawn) { line = it }
    }
}

/** Of the label and of the value of each stop, in dp. */
@Composable
private fun wordWidths(track: Track, label: TextStyle, value: TextStyle): List<Pair<Float, Float>> {
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val density = LocalDensity.current
    return remember(track, label, value, measurer, density) {
        // Rounded up, or the last letter would wrap.
        fun width(text: String?, style: TextStyle) = if (text == null) 0f else with(density) {
            measurer.measure(text, style, softWrap = false).size.width.toDp().value + 1
        }
        track.stops.map { width(it.label, label) to width(it.value, value) }
    }
}

@Composable
private fun Into(track: Track, style: TextStyle, align: TextAlign) {
    track.into?.let { Text(breakable(it), style = style, textAlign = align) }
}

/** The name of a branch has no spaces to break at. */
internal fun breakable(name: String) = name.replace(NAME_BREAK, "$0\u200B")

private val NAME_BREAK = Regex("[-/_.]")

@Composable
private fun Across(
    track: Track, places: TrackPlaces, label: TextStyle, value: TextStyle, modifier: Modifier, onLine: (Line) -> Unit,
) {
    Layout(
        content = {
            for (stop in track.stops) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(stop.label, maxLines = 1, softWrap = false, style = label)
                    stop.value?.let { Text(it, maxLines = 1, softWrap = false, style = value) }
                }
            }
            Into(track, label, TextAlign.End)
        },
        modifier,
    ) { measurables, constraints ->
        val width = constraints.maxWidth
        val inset = INSET.roundToPx()
        val words = measurables.take(track.stops.size).map { it.measure(Constraints()) }
        val into = measurables.getOrNull(track.stops.size)?.measure(Constraints(maxWidth = (width - 2 * inset).coerceAtLeast(0)))
        val base = (into?.let { it.height + 6.dp.roundToPx() } ?: 0) + STOP.toPx()
        val beside = base + BESIDE.toPx()
        val below = (beside + STOP.toPx() + 8.dp.toPx()).toInt()
        val stops = places.stops.map { it.dp.toPx() }
        val joins = places.joins.dp.toPx()
        onLine(Line(places.leaves.dp.toPx(), joins, places.bend.dp.toPx(), base, beside, stops, isDown = false))
        layout(width, below + (words.maxOfOrNull { it.height } ?: 0)) {
            // Above the end of the line, but not nearer to the edge than all other words.
            into?.let { it.place((joins + it.width / 2).toInt().coerceAtMost(width - inset) - it.width, 0) }
            words.forEachIndexed { index, word -> word.place((stops[index] - word.width / 2f).toInt(), below) }
        }
    }
}

@Composable
private fun Down(
    track: Track, words: List<Pair<Float, Float>>, label: TextStyle, value: TextStyle, modifier: Modifier, onLine: (Line) -> Unit,
) {
    val start = INSET + STOP * 2 + BESIDE_DOWN + WORDS_GAP
    val room = LocalCardRoom.current.width - start.value - INSET.value
    val labels = words.maxOf { it.first }
    // The words of all begin in one line, and so do the values. Large ones have no room for that.
    val hasColumns = labels + WORDS_GAP.value + words.maxOf { it.second } <= room
    Layout(
        content = {
            for (stop in track.stops) {
                if (hasColumns) {
                    Row {
                        Text(stop.label, Modifier.width((labels + WORDS_GAP.value).dp).alignByBaseline(), style = label)
                        stop.value?.let { Text(it, Modifier.alignByBaseline(), style = value) }
                    }
                } else {
                    StackedWords(stop, label, value)
                }
            }
            Into(track, label, TextAlign.Start)
        },
        modifier,
    ) { measurables, constraints ->
        val width = constraints.maxWidth
        fun measure(index: Int, from: Int) =
            measurables.getOrNull(index)?.measure(Constraints(maxWidth = (width - from - INSET.roundToPx()).coerceAtLeast(0)))
        val placed = track.stops.indices.mapNotNull { measure(it, start.roundToPx()) }
        val intoStart = (INSET + STOP * 2 + WORDS_GAP).roundToPx()
        val into = measure(track.stops.size, intoStart)
        val from = 8.dp.toPx()
        val turn = 50.dp.toPx()
        val stops = mutableListOf<Float>()
        var top = from + turn - (placed.first().height.coerceAtLeast(EACH.roundToPx())) / 2f
        for (word in placed) {
            val height = word.height.coerceAtLeast(EACH.roundToPx()) + if (hasColumns) 0 else 8.dp.roundToPx()
            stops += top + height / 2f
            top += height
        }
        val lineHeight = label.lineHeight.roundToPx()
        val joins = maxOf(stops.last() + turn, top + lineHeight / 2f)
        val base = (INSET + STOP).toPx()
        onLine(Line(from, joins, 36.dp.toPx(), base, base + BESIDE_DOWN.toPx(), stops, isDown = true))
        // The first line of a long name is beside the end, and the others below it.
        val intoTop = (joins - minOf(into?.height ?: 0, lineHeight) / 2f).toInt()
        layout(width, maxOf((joins + STOP.toPx()).toInt(), intoTop + (into?.height ?: 0))) {
            placed.forEachIndexed { index, word -> word.place(start.roundToPx(), (stops[index] - word.height / 2f).toInt()) }
            into?.place(intoStart, intoTop)
        }
    }
}

private val BESIDE_DOWN = 34.dp
private val WORDS_GAP = 14.dp
private val EACH = 44.dp

@Composable
private fun StackedWords(stop: Stop, label: TextStyle, value: TextStyle) {
    Column {
        Text(stop.label, style = label)
        stop.value?.let { Text(it, style = value) }
    }
}

/** In pixels: along both lines, and across them where each is. */
private data class Line(
    val from: Float,
    val to: Float,
    val bend: Float,
    val base: Float,
    val beside: Float,
    val stops: List<Float>,
    val isDown: Boolean,
) {
    fun at(along: Float, across: Float) = if (isDown) Offset(across, along) else Offset(along, across)

    fun path() = Path().apply {
        fun curve(from: Float, before: Float, to: Float, after: Float) {
            // Along the lines at both ends, or it would have a corner there.
            val first = at(from + (to - from) * 0.55f, before)
            val second = at(from + (to - from) * 0.45f, after)
            val end = at(to, after)
            cubicTo(first.x, first.y, second.x, second.y, end.x, end.y)
        }
        at(from, base).let { moveTo(it.x, it.y) }
        curve(from, base, from + bend, beside)
        at(to - bend, beside).let { lineTo(it.x, it.y) }
        curve(to - bend, beside, to, base)
    }
}

/** The line goes its way once, when it is first seen. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Modifier.drawingTrack(track: Track, line: () -> Line?): Modifier {
    val colors = MaterialTheme.colorScheme
    val check = rememberVectorPainter(Icons.Rounded.Check)
    val cross = rememberVectorPainter(Icons.Rounded.Close)
    val warning = rememberVectorPainter(Icons.Rounded.PriorityHigh)
    val now = MaterialShapes.Cookie9Sided.toShape()
    var wasSeen by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(Unit) { wasSeen = true }
    val way by animateFloatAsState(if (wasSeen) 1f else 0f, MaterialTheme.motionScheme.slowSpatialSpec(), label = "way")
    return drawBehind {
        val shown = line() ?: return@drawBehind
        val marks = Marks(
            strong = colors.primary,
            onStrong = colors.onPrimary,
            faint = colors.onPrimaryContainer.copy(alpha = 0.6f),
            bad = colors.error,
            onBad = colors.onError,
            check = check,
            cross = cross,
            warning = warning,
            now = now,
        )
        lines(track, shown, way.coerceIn(0f, 1f), marks, other = colors.onPrimaryContainer.copy(alpha = 0.24f))
        track.stops.forEachIndexed { index, stop -> mark(stop.state, shown.at(shown.stops[index], shown.beside), marks) }
        mark(track.end, shown.at(shown.to, shown.base), marks)
    }
}

private class Marks(
    val strong: Color,
    val onStrong: Color,
    val faint: Color,
    val bad: Color,
    val onBad: Color,
    val check: Painter,
    val cross: Painter,
    val warning: Painter,
    val now: Shape,
)

private fun DrawScope.lines(track: Track, line: Line, way: Float, marks: Marks, other: Color) {
    val stroke = STROKE.toPx()
    val end = track.end
    // The other line ends at the last mark if it goes down, and else where the head does.
    drawLine(other, line.at(0f, line.base), line.at(line.to - room(end), line.base), stroke, StrokeCap.Round)
    if (!line.isDown) {
        val color = if (end == StopState.DONE) marks.strong else other
        drawLine(color, line.at(line.to + room(end), line.base), line.at(size.width, line.base), stroke, StrokeCap.Round)
    }
    val measure = PathMeasure().apply { setPath(line.path(), false) }
    val whole = measure.length
    val bow = (whole - (line.to - line.from - 2 * line.bend)) / 2
    fun lengthTo(stop: Float) = bow + stop - line.from - line.bend
    val stops = line.stops.map(::lengthTo)
    val last = track.held?.let { stops[it] } ?: stops.lastOrNull() ?: (bow + 36.dp.toPx())
    val reached = way * if (track.isThrough) whole else last
    // Piece by piece from one mark to the next, so that none of them cuts a dot in two.
    var from = 0f
    for (index in 0..stops.size) {
        val state = track.stops.getOrNull(index)?.state
        val to = (stops.getOrNull(index) ?: whole) - room(state ?: end)
        val until = reached.coerceIn(from, maxOf(from, to))
        if (until > from) piece(measure, from, until, marks.strong, if (track.isDraft) 1.6f * stroke else null)
        // Where nothing stops it, the dots begin a little behind it.
        val rest = if (until > from) until + 2.4f * stroke else from
        if (to >= rest) piece(measure, rest, to, marks.faint, 0f)
        if (state != null) from = stops[index] + room(state)
    }
}

/** A part of the line: whole, or in dashes that are [dash] long. At both of its ends is one of them. */
private fun DrawScope.piece(line: PathMeasure, from: Float, to: Float, color: Color, dash: Float?) {
    val stroke = STROKE.toPx()
    val effect = dash?.let {
        // Compose draws no dash without a length.
        val length = it.coerceAtLeast(0.1f)
        val count = ((to - from - length) / (length + 2.4f * stroke)).roundToInt().coerceAtLeast(1)
        PathEffect.dashPathEffect(floatArrayOf(length, ((to - from - length) / count - length).coerceAtLeast(0.1f)))
    }
    // A little further, or the last one could be lost to rounding.
    val path = Path().also { line.getSegment(from, to + 0.1f, it, true) }
    drawPath(path, color, style = Stroke(stroke, cap = StrokeCap.Round, pathEffect = effect))
}

/** Its end is a place, also where nothing is known about it. */
private val Track.end: StopState get() = if (state == StopState.PLAIN) StopState.OPEN else state

private val StopState.radius: Dp
    get() = when (this) {
        StopState.PLAIN -> 6.5.dp
        // As large to the eye as a disc, though its edge goes in and out.
        StopState.NOW -> STOP + 2.dp
        StopState.DONE, StopState.WARN, StopState.OPEN, StopState.BAD -> STOP
    }

/** From its middle to where the line begins again, the round end of which is not part of its length. */
private fun DrawScope.room(state: StopState): Float = (state.radius + HOLE + STROKE / 2).toPx()

private fun DrawScope.mark(state: StopState, center: Offset, marks: Marks) {
    val radius = state.radius.toPx()
    when (state) {
        StopState.PLAIN -> drawCircle(marks.strong, radius, center)
        StopState.DONE -> disc(marks.strong, marks.check, marks.onStrong, center)
        StopState.WARN -> disc(marks.strong, marks.warning, marks.onStrong, center)
        StopState.BAD -> disc(marks.bad, marks.cross, marks.onBad, center)
        StopState.OPEN -> 2.5.dp.toPx().let { drawCircle(marks.faint, radius - it / 2, center, style = Stroke(it)) }
        StopState.NOW -> {
            translate(center.x - radius, center.y - radius) {
                drawOutline(marks.now.createOutline(Size(2 * radius, 2 * radius), layoutDirection, this), marks.strong)
            }
            drawCircle(marks.onStrong, 4.5.dp.toPx(), center)
        }
    }
}

private fun DrawScope.disc(color: Color, sign: Painter, onColor: Color, center: Offset) {
    drawCircle(color, STOP.toPx(), center)
    val side = 17.dp.toPx()
    translate(center.x - side / 2, center.y - side / 2) {
        with(sign) { draw(Size(side, side), colorFilter = ColorFilter.tint(onColor)) }
    }
}
