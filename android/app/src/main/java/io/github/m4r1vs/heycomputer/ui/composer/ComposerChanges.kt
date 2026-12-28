package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.InputChip
import androidx.compose.material3.InputChipDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.expands
import io.github.m4r1vs.heycomputer.widget.CardChanges

/** What was changed on a card, as the [lines] that will stand below the text. */
class ComposerChanges(val lines: List<String>, val onRemove: () -> Unit)

/** For a bar with [text] in it. Null if nothing goes along. */
@Composable
internal fun composerChanges(changes: CardChanges?, text: String): ComposerChanges? {
    val lines = changes?.waiting(text).orEmpty().map { it.line }
    return if (lines.isEmpty()) null else ComposerChanges(lines) { changes?.leave(text) }
}

internal fun changesLabel(count: Int): String = with(SharedCopy.shared.card) {
    if (count == 1) changesChipOne else changesChipMany.replace("{n}", "$count")
}

/** A chip in the bar that says how many changes go along, and shows them below itself when it is pressed. */
@Stable
internal class ChangesRow {
    /** The last ones, which are still seen while they go away. */
    var changes by mutableStateOf<ComposerChanges?>(null)
        private set
    var isShown by mutableStateOf(false)
        private set
    var isOpen by mutableStateOf(false)
        private set

    fun show(now: ComposerChanges?) {
        if (now != null) changes = now
        isShown = now != null
        // The next ones are others.
        if (now == null) isOpen = false
    }

    fun toggle() {
        // It can still be pressed while it goes away.
        if (isShown) isOpen = !isOpen
    }
}

@Composable
internal fun rememberChangesRow(changes: ComposerChanges?): ChangesRow =
    remember { ChangesRow() }.also { it.show(changes) }

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun fade(isShown: Boolean): State<Float> =
    animateFloatAsState(if (isShown) 1f else 0f, MaterialTheme.motionScheme.fastEffectsSpec(), label = "changes")

/** What is beside something to press: a tap there would get to the bar, and stop the dictation. */
private fun Modifier.keepsTaps() = pointerInput(Unit) { detectTapGestures { } }

@Composable
internal fun ChangesChip(row: ChangesRow, start: Dp, end: Dp) {
    val alpha by fade(row.isShown)
    Box(Modifier.graphicsLayer { this.alpha = alpha }) {
        val changes = row.changes.takeIf { row.isShown || alpha > 0f } ?: return@Box
        Box(Modifier.fillMaxWidth().keepsTaps().padding(start = start, top = CHIP_TOP, end = end)) {
            Chip(row, changes)
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Chip(row: ChangesRow, changes: ComposerChanges) {
    Box(contentAlignment = Alignment.CenterEnd) {
        val colors = MaterialTheme.colorScheme
        InputChip(
            selected = row.isOpen,
            onClick = row::toggle,
            label = { Text(changesLabel(changes.lines.size), maxLines = 1, overflow = TextOverflow.Ellipsis) },
            modifier = Modifier.expands(row.isOpen),
            // Only its place: it is a target of its own.
            trailingIcon = { Spacer(Modifier.size(InputChipDefaults.IconSize)) },
            // The corner of the bar, less the distance to it.
            shape = CircleShape,
            // A tone of its own is enough inside of the bar, and calmer than an outline.
            colors = InputChipDefaults.inputChipColors(containerColor = colors.surfaceContainerLow),
            border = null,
        )
        val touches = remember { MutableInteractionSource() }
        Box(
            modifier = Modifier
                .size(48.dp)
                .clickable(touches, indication = null, role = Role.Button, onClick = changes.onRemove)
                .semantics { contentDescription = SharedCopy.shared.card.changesRemove },
            contentAlignment = Alignment.CenterEnd,
        ) {
            Icon(
                imageVector = Icons.Rounded.Close,
                contentDescription = null,
                modifier = Modifier
                    .padding(end = 8.dp)
                    .indication(touches, ripple(bounded = false, radius = 16.dp))
                    .size(InputChipDefaults.IconSize),
                tint = if (row.isOpen) colors.onSecondaryContainer else colors.onSurfaceVariant,
            )
        }
    }
}

/** Seen as far down as [room] says, while the bar grows for them. */
@Composable
internal fun ChangesLines(row: ChangesRow, inset: Dp, room: () -> Int) {
    val alpha by fade(row.isOpen)
    Box(
        Modifier
            .graphicsLayer { this.alpha = alpha }
            .drawWithContent {
                val bottom = room().toFloat().coerceIn(0f, size.height)
                clipRect(bottom = bottom) { this@drawWithContent.drawContent() }
            },
    ) {
        val lines = row.changes?.lines.takeIf { row.isOpen || alpha > 0f } ?: return@Box
        val style = MaterialTheme.typography.bodyMedium
        val density = LocalDensity.current
        val most = seenHeight(with(density) { style.lineHeight.toDp() })
        // The marks are not of the same width.
        val markWidth = with(density) { 18.sp.toDp() }
        val color = MaterialTheme.colorScheme.onSurfaceVariant
        val scroll = rememberScrollState()
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .keepsTaps()
                // Below the words of the chip.
                .padding(start = inset + 12.dp, end = inset, bottom = 8.dp)
                .heightIn(max = most)
                .fadesWhereItGoesOn(scroll)
                .verticalScroll(scroll),
            verticalArrangement = Arrangement.spacedBy(LINE_GAP),
        ) {
            for (line in lines) {
                val (mark, words) = markAndWords(line)
                Row(Modifier.semantics(mergeDescendants = true) {}) {
                    if (mark != null) Text(mark, Modifier.width(markWidth), color, style = style)
                    Text(words, color = color, style = style)
                }
            }
        }
    }
}

/** Of lines that are each as high as [line]. */
internal fun seenHeight(line: Dp): Dp = line * SEEN_LINES + LINE_GAP * SEEN_LINES.toInt()

/** Of a tick, the mark that its line begins with, and what comes after that. */
internal fun markAndWords(line: String): Pair<String?, String> =
    if (line.startsWith("✓ ") || line.startsWith("✗ ")) line.take(1) to line.drop(2) else null to line

private fun Modifier.fadesWhereItGoesOn(scroll: ScrollState) =
    graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }.drawWithContent {
        drawContent()
        val high = FADE.toPx()
        val above = (scroll.value / high).coerceAtMost(1f)
        val below = ((scroll.maxValue - scroll.value) / high).coerceIn(0f, 1f)
        val top = Brush.verticalGradient(listOf(Color.Black.copy(alpha = 1f - above), Color.Black), 0f, high)
        val end = listOf(Color.Black, Color.Black.copy(alpha = 1f - below))
        val bottom = Brush.verticalGradient(end, size.height - high, size.height)
        if (above > 0f) drawRect(top, blendMode = BlendMode.DstIn)
        if (below > 0f) drawRect(bottom, blendMode = BlendMode.DstIn)
    }

private val FADE = 40.dp

/** To what can be touched of the chip. It is seen 8 dp below that. */
internal val CHIP_TOP = 8.dp

/** Where one is cut off, there is more to scroll to. */
private const val SEEN_LINES = 6.5f
private val LINE_GAP = 4.dp
