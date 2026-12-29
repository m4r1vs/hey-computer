package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.widget.Access
import io.github.m4r1vs.heycomputer.widget.Answer
import io.github.m4r1vs.heycomputer.widget.CardAction
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.CardRoom
import io.github.m4r1vs.heycomputer.widget.Entry
import io.github.m4r1vs.heycomputer.widget.EntryNote
import io.github.m4r1vs.heycomputer.widget.Look
import io.github.m4r1vs.heycomputer.widget.PeopleGroup
import io.github.m4r1vs.heycomputer.widget.Person
import io.github.m4r1vs.heycomputer.widget.Tone
import io.github.m4r1vs.heycomputer.widget.agendaTimes

/** What is planned, one below the other: when, whose time it is, and what. */
@Composable
internal fun AgendaView(agenda: CardNode.Agenda, isInRow: Boolean) {
    val room = LocalCardRoom.current.inside(if (isInRow) 0f else 2 * LocalWordInset.current.value)
    val lanes = agenda.entries.maxOfOrNull { it.lane.coerceAtMost(MOST_LANES) } ?: 0
    val widest = timeWidth(agenda.entries)
    // Null if they have to stand above what they are about.
    val times = room.agendaTimes(widest)?.dp
    // What can be pressed is a little larger than its words.
    val inset = if (isInRow) 0.dp else (LocalWordInset.current - PRESS).coerceAtLeast(0.dp)
    Column(Modifier.padding(horizontal = inset)) {
        agenda.entries.forEachIndexed { index, entry ->
            val next = agenda.entries.getOrNull(index + 1)
            EntryRow(entry, room, times, marks = MARK + LANE * lanes, isBeforeEntry = next != null && next.look != Look.FREE)
        }
    }
}

private val PRESS = 8.dp
private val MARK = 6.dp
private val LANE = 9.dp
private const val MOST_LANES = 3
private val GAP = 14.dp

/** Of the widest time, in dp. */
@Composable
private fun timeWidth(entries: List<Entry>): Float {
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val density = LocalDensity.current
    val at = atStyle()
    val note = atNoteStyle()
    return remember(entries, measurer, density, at, note) {
        fun width(text: String?, style: TextStyle) =
            if (text == null) 0 else measurer.measure(text, style, softWrap = false).size.width
        val widest = entries.maxOfOrNull { maxOf(width(it.at, at), width(it.atNote, note)) } ?: 0
        // Rounded up, or the last letter would wrap.
        with(density) { widest.toDp().value + 1 }
    }
}

@Composable
private fun atStyle() = MaterialTheme.typography.bodyLargeEmphasized.copy(fontFeatureSettings = "'tnum'")

@Composable
private fun atNoteStyle() = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "'tnum'")

/** [times] is the width of the first column. */
@Composable
private fun EntryRow(entry: Entry, room: CardRoom, times: Dp?, marks: Dp, isBeforeEntry: Boolean) {
    val card = LocalCard.current
    val colors = MaterialTheme.colorScheme
    val type = MaterialTheme.typography
    // What is over is quiet, but for what it warns of.
    val ink = if (entry.isFaint) colors.onSurfaceVariant else colors.onSurface
    val isQuiet = entry.look == Look.FREE || entry.look == Look.WAY
    val link = remember(entry) { entry.url?.let { CardNode.Item(entry.title, url = it) } }
    val canOpen = link != null && card.accessTo(CardAction.Url(link.url!!)) == Access.READY
    val open = if (!canOpen) Modifier else Modifier.clickable(role = Role.Button) { card.open(link) }
    val at = atStyle().let { if (isQuiet) it.copy(fontWeight = type.bodyLarge.fontWeight) else it }
    val line = with(LocalDensity.current) { at.lineHeight.toDp() }
    val vertical = when {
        entry.look == Look.FREE -> 4.dp
        // To be pressed it is as high as a finger, with a single line in its middle.
        canOpen && entry.isOneLine(hasTimeAbove = times == null) -> maxOf(6.dp, (48.dp - line) / 2)
        else -> 6.dp
    }
    val words = room.width - (marks + GAP).value - (if (times == null) 0f else (times + GAP).value) - if (entry.button == null) 0f else 48f
    val markAt = PRESS + if (times == null) 0.dp else times + GAP
    Row(
        Modifier.fillMaxWidth()
            .drawBehind { mark(entry, markAt.toPx(), vertical.toPx(), line.toPx(), colors.primary, isBeforeEntry) },
        verticalAlignment = Alignment.Top,
    ) {
        Row(
            Modifier.weight(1f).clip(PRESS_SHAPE).then(open).semantics(mergeDescendants = true) {}
                .padding(horizontal = PRESS, vertical = vertical),
        ) {
            if (times != null) {
                Column(Modifier.width(times).alignByBaseline(), horizontalAlignment = Alignment.End) {
                    entry.at?.let { Text(it, textAlign = TextAlign.End, color = ink, style = at) }
                    entry.atNote?.let { Text(it, textAlign = TextAlign.End, color = colors.onSurfaceVariant, style = atNoteStyle()) }
                }
                Spacer(Modifier.width(GAP))
            }
            Spacer(Modifier.width(marks + GAP))
            Column(Modifier.weight(1f).alignByBaseline()) {
                if (times == null) {
                    entry.at?.let { Text(it, color = ink, style = at) }
                    entry.atNote?.let { Text(it, color = colors.onSurfaceVariant, style = atNoteStyle()) }
                }
                val style = when {
                    entry.look == Look.FREE -> type.bodyMedium
                    isQuiet -> type.bodyLarge
                    else -> type.bodyLargeEmphasized
                }
                Text(breakingAtHyphens(entry.title), color = if (isQuiet) colors.onSurfaceVariant else ink, style = style.balanced(entry.title, room.copy(width = words)))
                entry.subtitle?.let { Text(it, color = colors.onSurfaceVariant, style = type.bodyMedium) }
                for (note in entry.notes) NoteLine(note, type.bodyMedium)
            }
        }
        entry.button?.takeIf { card.accessTo(it.action) != Access.GONE }?.let {
            EntryButton(it)
        }
    }
}

private fun Entry.isOneLine(hasTimeAbove: Boolean) =
    subtitle == null && notes.isEmpty() && atNote == null && !(hasTimeAbove && at != null)

private val PRESS_SHAPE = RoundedCornerShape(16.dp)

/** Of a mark. Words are never faded, only quiet: they have to be read. */
private const val FAINT = 0.4f

/** Its label is for whoever does not see the icon. */
@Composable
private fun EntryButton(button: CardNode.Button) {
    val card = LocalCard.current
    val icon = button.icon?.image
    if (icon == null) {
        CardButtons(listOf(button), isSmall = true)
    } else {
        FilledTonalIconButton({ card.run(button) }, enabled = card.isReady(button)) {
            Icon(icon, button.label, Modifier.size(20.dp))
        }
    }
}

@Composable
private fun NoteLine(note: EntryNote, style: TextStyle) {
    val colors = MaterialTheme.colorScheme
    val color = if (note.tone == Tone.NEUTRAL) colors.onSurfaceVariant else colors.onSurface
    val icon = note.icon?.image ?: note.tone.icon
    Row(Modifier.padding(top = 2.dp), Arrangement.spacedBy(6.dp)) {
        if (icon != null) {
            // In the middle of the first line.
            val above = (with(LocalDensity.current) { style.lineHeight.toDp() } - 16.dp).coerceAtLeast(0.dp) / 2
            Icon(icon, null, Modifier.padding(top = above).size(16.dp), tint = note.tone.color() ?: color)
        }
        Text(note.text, color = color, style = style)
    }
}

/** As high as its row, in the look that it has in the hours above. */
private fun DrawScope.mark(entry: Entry, at: Float, inset: Float, line: Float, accent: Color, isBeforeEntry: Boolean) {
    val width = MARK.toPx()
    val left = at + entry.lane.coerceAtMost(MOST_LANES) * LANE.toPx()
    val color = if (entry.isFaint) accent.copy(alpha = FAINT) else accent
    val top = inset + 2.dp.toPx()
    val bottom = size.height - inset - 2.dp.toPx()
    val middle = left + width / 2
    val dot = 4.dp.toPx()
    when {
        entry.look == Look.FREE -> Unit
        entry.isJourney -> {
            drawLine(color, Offset(middle, top + dot), Offset(middle, bottom - dot), 2.dp.toPx())
            drawCircle(color, dot, Offset(middle, top + dot))
            drawCircle(color, dot, Offset(middle, bottom - dot))
        }
        entry.look == Look.WAY -> {
            val from = Offset(middle, inset + line / 2)
            // Into the mark of what it is the way to.
            val to = if (isBeforeEntry) size.height + inset + 4.dp.toPx() else bottom
            drawLine(color, from, Offset(middle, to), 2.dp.toPx())
            drawCircle(color, dot, from)
        }
        entry.look == Look.SOLID -> drawRoundRect(color, Offset(left, top), Size(width, bottom - top), CornerRadius(width / 2))
        else -> {
            val stroke = 1.5.dp.toPx()
            val size = Size(width - stroke, bottom - top - stroke)
            drawRoundRect(color, Offset(left + stroke / 2, top + stroke / 2), size, CornerRadius(width / 2), Stroke(stroke))
        }
    }
}

/** Who is there, by what they answered. Nobody has a picture. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun PeopleView(people: CardNode.People) {
    FlowRow(
        Modifier.padding(vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(32.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        for (group in people.groups) GroupView(group)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun GroupView(group: PeopleGroup) {
    val colors = MaterialTheme.colorScheme
    val type = MaterialTheme.typography
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(group.label, color = colors.onSurfaceVariant, style = type.bodyMedium)
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(18.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            for (person in group.people) PersonView(person, group.answer)
            group.more?.let { Text(it, color = colors.onSurfaceVariant, style = type.bodyMedium) }
        }
    }
}

@Composable
private fun PersonView(person: Person, answer: Answer) {
    val colors = MaterialTheme.colorScheme
    val type = MaterialTheme.typography
    val ink = if (answer == Answer.NO) colors.onSurfaceVariant else colors.onSurface
    val disc = when (answer) {
        Answer.YES -> Modifier.background(colors.primary, CircleShape)
        Answer.NO -> Modifier.border(1.5.dp, colors.primary.copy(alpha = FAINT), CircleShape)
        Answer.MAYBE, Answer.OPEN -> Modifier.drawBehind {
            val stroke = 1.5.dp.toPx()
            // Whole dashes, or two would meet where it closes.
            val dash = (Math.PI * (size.width - stroke) / DASHES / 2).toFloat()
            val effect = PathEffect.dashPathEffect(floatArrayOf(dash, dash))
            drawCircle(colors.primary, (size.width - stroke) / 2, style = Stroke(stroke, pathEffect = effect))
        }
    }
    Row(
        Modifier.semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(10.dp),
        Alignment.CenterVertically,
    ) {
        Box(Modifier.size(36.dp * LocalCardRoom.current.fontScale.coerceIn(1f, 1.5f)).then(disc), Alignment.Center) {
            Text(
                person.initials,
                color = if (answer == Answer.YES) colors.onPrimary else ink,
                maxLines = 1,
                softWrap = false,
                style = type.labelMediumEmphasized,
            )
        }
        Column {
            Text(person.name, color = ink, style = type.bodyLarge)
            person.note?.let { Text(it, color = colors.onSurfaceVariant, style = type.bodySmall) }
        }
    }
}

private const val DASHES = 16
