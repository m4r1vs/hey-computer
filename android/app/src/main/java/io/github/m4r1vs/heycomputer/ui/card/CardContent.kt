package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.History
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.widget.Before
import io.github.m4r1vs.heycomputer.widget.CELL_GAP
import io.github.m4r1vs.heycomputer.widget.Card
import io.github.m4r1vs.heycomputer.widget.CardAbilities
import io.github.m4r1vs.heycomputer.widget.CardAction
import io.github.m4r1vs.heycomputer.widget.CardBlock
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardKey
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.CardNotice
import io.github.m4r1vs.heycomputer.widget.CardRoom
import io.github.m4r1vs.heycomputer.widget.CardRow
import io.github.m4r1vs.heycomputer.widget.CardState
import io.github.m4r1vs.heycomputer.widget.Pick
import io.github.m4r1vs.heycomputer.widget.ROW_PADDING
import io.github.m4r1vs.heycomputer.widget.StoredPhoto
import io.github.m4r1vs.heycomputer.widget.TextRole
import io.github.m4r1vs.heycomputer.widget.columnsFor
import io.github.m4r1vs.heycomputer.widget.coursesOf
import io.github.m4r1vs.heycomputer.widget.coverOf
import io.github.m4r1vs.heycomputer.widget.dayNames
import io.github.m4r1vs.heycomputer.widget.hasButton
import io.github.m4r1vs.heycomputer.widget.hasLaterActions
import io.github.m4r1vs.heycomputer.widget.hasPlaceFor
import io.github.m4r1vs.heycomputer.widget.hasStepperAtEnd
import io.github.m4r1vs.heycomputer.widget.isPlaceFor
import io.github.m4r1vs.heycomputer.widget.pagesOf
import io.github.m4r1vs.heycomputer.widget.picked
import io.github.m4r1vs.heycomputer.widget.planOf
import io.github.m4r1vs.heycomputer.widget.pointIn
import io.github.m4r1vs.heycomputer.widget.shown
import io.github.m4r1vs.heycomputer.widget.shownStateOf
import io.github.m4r1vs.heycomputer.widget.stacked
import io.github.m4r1vs.heycomputer.widget.stateOf

/**
 * A card of Computer. It has no container of its own: it is a part of the answer, and its rows are the containers.
 * [inputs] is where its inputs keep what they hold, so everything here can go away and come back.
 */
@Composable
internal fun CardContent(
    key: CardKey,
    card: Card,
    inputs: CardInputs,
    onAction: (CardNode.Control, CardAction, before: Before?) -> Unit,
    modifier: Modifier = Modifier,
    /** Whether a newer card of its group has taken its place. */
    isReplaced: Boolean = false,
    abilities: CardAbilities = CardAbilities(),
    container: Color = MaterialTheme.colorScheme.surfaceContainer,
    /** Whether the daemon is at what a control asked for. */
    isPending: (CardNode.Control) -> Boolean = { false },
    /** What came of the last thing that was done here. */
    notice: CardNotice? = null,
    /** Where a picture is that the daemon has. */
    photo: StoredPhoto? = null,
) {
    val state = stateOf(card.isActive, isReplaced)
    val shown = shownStateOf(card.isActive, isReplaced)
    val isDone = shown == CardState.DONE
    val act by rememberUpdatedState(onAction)
    val pending by rememberUpdatedState(isPending)
    val lastNotice by rememberUpdatedState(notice)
    val plan = remember(card) { planOf(card) }
    val session = remember(key, card, inputs, state, abilities, container) {
        CardSession(
            key, card, inputs, state, abilities, container, plan.filled,
            isPending = { pending(it) },
            lastNotice = { lastNotice },
            onAction = { control, action, before -> act(control, action, before) },
        )
    }
    LaunchedEffect(key, card, inputs) { inputs.onCard(key, card) }
    val choice = remember(key, card, inputs) {
        val courses = coursesOf(card)
        CourseChoice(courses, { inputs.pick(key, POINT)?.pointIn(courses) }) { inputs.setPick(key, POINT, it?.picked(courses)) }
    }
    val rows = remember(key, card, inputs) {
        val days = plan.cover?.hours?.dayNames.orEmpty()
        RowChoice(pagesOf(card), { inputs.pick(key, DAY)?.placeIn(days) }) { row ->
            inputs.setPick(key, DAY, row?.let(days::getOrNull)?.let { Pick(0, row, it) })
        }
    }
    val fontScale = LocalDensity.current.fontScale
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val room = CardRoom(maxWidth.value, fontScale)
        CompositionLocalProvider(LocalCard provides session, LocalCardRoom provides room) {
            // To measure the amounts, the room has to be known.
            CompositionLocalProvider(
                LocalCourseChoice provides choice,
                LocalRowChoice provides rows,
                LocalStoredPhoto provides photo,
                LocalAmountWidth provides amountWidthOf(card),
                LocalWordInset provides if (plan.cover == null) 0.dp else WORD_INSET,
            ) {
                val inset = Modifier.padding(start = LocalWordInset.current)
                Column(verticalArrangement = Arrangement.spacedBy(BLOCK_GAP)) {
                    if (plan.cover != null) {
                        val covers = remember(plan, choice) {
                            listOf(plan.cover) + choice.courses.flatMap { it.points }.mapNotNull { it.cover }
                        }
                        CoverView(coverOf(plan, choice.courses, choice.chosen) ?: plan.cover, covers)
                        if (isDone) StateLine(Icons.Rounded.Check, SharedCopy.shared.card.done, inset)
                    } else if (plan.isFeature) {
                        Feature(card.title, plan.blocks, isDone = isDone)
                    } else {
                        val style = MaterialTheme.typography.titleLarge
                        CardHeading(card.title, card.subtitle, plan.count, style, isDone = isDone)
                    }
                    if (shown == CardState.REPLACED) {
                        StateLine(Icons.Rounded.History, SharedCopy.shared.card.superseded, inset)
                    }
                    if (!plan.isFeature) CardBlocks(plan.blocks)
                    // Of something that the card does not have any more.
                    if (notice != null && !plan.blocks.hasPlaceFor(notice.control)) NoticeText(notice)
                    if (remember(card, state, abilities) { hasLaterActions(card, state, abilities) }) {
                        Text(
                            NOT_YET,
                            inset,
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
    }
}

private const val POINT = "point"
private const val DAY = "day"

/** Where words without a container begin. */
internal val LocalWordInset = compositionLocalOf { 0.dp }

/** Comes into view once, as it can appear below the edge or behind the input bar. */
@Composable
internal fun NoticeText(notice: CardNotice) {
    val colors = MaterialTheme.colorScheme
    val place = remember { BringIntoViewRequester() }
    // Saved, or scrolling back to the card would do it again.
    var wasShown by rememberSaveable(notice) { mutableStateOf(false) }
    LaunchedEffect(notice) {
        if (wasShown) return@LaunchedEffect
        // It has no place before the first layout.
        withFrameNanos {}
        wasShown = true
        place.bringIntoView()
    }
    Text(
        notice.text,
        Modifier.bringIntoViewRequester(place).semantics { liveRegion = LiveRegionMode.Polite },
        color = if (notice.isError) colors.error else colors.onSurfaceVariant,
        style = MaterialTheme.typography.bodyMedium,
    )
}

/** A server that sends no version with its cards does nothing for them either. */
private const val NOT_YET = "Some of this needs a newer server."

internal val BLOCK_GAP = 12.dp

/** Between a part and what stands above it, on top of [BLOCK_GAP]. */
internal val PART_GAP = 20.dp

/** The picture, what kind of card it is in a small line, and then what it is about. */
@Composable
private fun Feature(title: String, blocks: List<CardBlock>, isDone: Boolean) {
    val type = MaterialTheme.typography
    val part = blocks.filterIsInstance<CardBlock.Part>().first()
    CardBlocks(blocks - part)
    CardHeading(title, null, null, type.labelLarge, isDone = isDone, color = MaterialTheme.colorScheme.onSurfaceVariant)
    // As close as a subtitle.
    Layout(content = { CardHeading(part.title.orEmpty(), null, part.count, type.titleLarge) }) { measurables, room ->
        val heading = measurables.single().measure(room)
        val gap = (BLOCK_GAP - 2.dp).roundToPx()
        layout(heading.width, (heading.height - gap).coerceAtLeast(0)) { heading.place(0, -gap) }
    }
    CardBlocks(part.blocks)
}

@Composable
private fun CardHeading(
    title: String,
    subtitle: String?,
    count: CardNode.Count?,
    style: TextStyle,
    isDone: Boolean = false,
    color: Color = MaterialTheme.colorScheme.onSurface,
) {
    Column {
        Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            Text(
                title,
                Modifier.weight(1f).alignByBaseline().semantics { heading() },
                color = color,
                style = style,
            )
            if (count != null) CountText(count, Modifier.alignByBaseline())
            if (isDone) StateLine(Icons.Rounded.Check, SharedCopy.shared.card.done, Modifier.alignByBaseline())
        }
        if (!subtitle.isNullOrEmpty()) {
            Text(
                subtitle,
                Modifier.padding(top = 2.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.bodyMedium,
            )
        }
    }
}

/** What has become of the card. */
@Composable
private fun StateLine(icon: ImageVector, text: String, modifier: Modifier = Modifier) {
    val color = MaterialTheme.colorScheme.onSurfaceVariant
    Row(modifier, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        Icon(icon, null, Modifier.size(18.dp).align(Alignment.CenterVertically), tint = color)
        Text(text, Modifier.alignByBaseline(), color = color, style = MaterialTheme.typography.labelLarge)
    }
}

/** The one thing to see first. */
@Composable
private fun CardHighlight(row: CardRow.Entry) {
    val colors = MaterialTheme.colorScheme
    val type = MaterialTheme.typography
    val item = row.item
    Surface(Modifier.fillMaxWidth(), RoundedCornerShape(20.dp), colors.primaryContainer) {
        CompositionLocalProvider(LocalCardRoom provides LocalCardRoom.current.inside(ROW_PADDING)) {
            Column(Modifier.padding(16.dp), Arrangement.spacedBy(6.dp)) {
                Text(item.title, Modifier.semantics { heading() }, style = type.labelLarge)
                val more = listOfNotNull(item.subtitle, item.meta).filter(String::isNotEmpty)
                if (more.isNotEmpty()) Text(more.joinToString(" · "), style = type.bodyMedium)
                val (texts, rest) = row.body.partition { (it as? CardBlock.Single)?.node is CardNode.Text }
                for (block in texts) {
                    val text = (block as CardBlock.Single).node as CardNode.Text
                    // Larger than anything below it, but no larger than the title of the card.
                    Text(text.text, style = if (text.role == TextRole.LEAD) type.titleLargeEmphasized else type.bodyLarge)
                }
                if (row.facts.isNotEmpty()) CardFacts(row.facts)
                CardBlocks(rest, isInRow = true)
                CardButtons(row.buttons, isSmall = true)
                LocalCard.current.notice?.takeIf { row.hasButton(it.control) }?.let { NoticeText(it) }
            }
        }
    }
}

@Composable
internal fun CountText(count: CardNode.Count, modifier: Modifier = Modifier) {
    Text(
        LocalCard.current.countText(count),
        modifier,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        style = MaterialTheme.typography.labelLarge,
    )
}

/** Below each other, in a column that keeps [BLOCK_GAP] between them. */
@Composable
internal fun CardBlocks(blocks: List<CardBlock>, isInRow: Boolean = false, isInPart: Boolean = false) {
    val notice = LocalCard.current.notice
    val inset = if (isInRow) 0.dp else LocalWordInset.current
    for (block in blocks) {
        when (block) {
            is CardBlock.Part -> Column(
                Modifier.padding(
                    top = when {
                        isInRow || block === blocks.first() -> 0.dp
                        isInPart -> 8.dp
                        else -> PART_GAP
                    },
                ),
                Arrangement.spacedBy(if (isInPart) 8.dp else BLOCK_GAP),
            ) {
                PartHeading(block, isInRow, isInPart)
                CardBlocks(block.blocks, isInRow, isInPart = true)
            }
            is CardBlock.Steps -> StepsView(block.steps, isInRow)
            is CardBlock.Split -> Box(Modifier.padding(vertical = if (isInRow) 0.dp else 12.dp)) {
                SplitView(block.parts, isInRow)
            }
            is CardBlock.Cells -> CardCells(block.cells, isInRow)
            is CardBlock.Highlight -> if (block.isStatement) CardHighlight(block.row) else HighlightRow(block.row)
            is CardBlock.Rows -> CardRows(block.rows, isInRow)
            is CardBlock.Facts -> Box(Modifier.padding(horizontal = inset)) { CardFacts(block.badges) }
            is CardBlock.Buttons -> CardButtons(block.buttons, isSmall = isInRow)
            is CardBlock.Pages -> PageView(block, isInRow)
            is CardBlock.Single -> Box(Modifier.padding(horizontal = if (block.node.isWords) inset else 0.dp)) {
                CardPiece(block.node, isInRow)
            }
        }
        // Near what was pressed. The end of a long card is out of sight.
        if (notice != null && block.isPlaceFor(notice.control)) NoticeText(notice)
    }
}

/** It stands on the card itself, and not in a container of its own. */
private val CardNode.isWords: Boolean
    get() = this is CardNode.Text || this is CardNode.Count || this is CardNode.Progress || this is CardNode.Stepper ||
        this is CardNode.People

/** The page of the row that is chosen in the head. */
@Composable
private fun PageView(block: CardBlock.Pages, isInRow: Boolean) {
    val choice = LocalRowChoice.current
    val motion = MaterialTheme.motionScheme
    AnimatedContent(
        block.node.shown(choice.chosen.takeIf { choice.pages === block.node }),
        Modifier.fillMaxWidth().padding(top = if (isInRow) 0.dp else 8.dp),
        transitionSpec = {
            fadeIn(motion.defaultEffectsSpec()) togetherWith fadeOut(motion.fastEffectsSpec()) using
                SizeTransform(clip = false) { _, _ -> motion.defaultSpatialSpec() }
        },
        label = "page",
    ) { page ->
        Column(verticalArrangement = Arrangement.spacedBy(BLOCK_GAP)) {
            CardBlocks(block.pages.getOrNull(page).orEmpty(), isInRow)
        }
    }
}

@Composable
private fun PartHeading(part: CardBlock.Part, isInRow: Boolean, isInPart: Boolean) {
    if (part.title == null && part.count == null) return
    val type = MaterialTheme.typography
    val style = if (isInRow || isInPart) type.titleSmall else type.titleMediumEmphasized
    val title = part.title.orEmpty()
    val color = if (isInPart && !isInRow) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface
    val inset = Modifier.padding(start = if (isInRow) 0.dp else LocalWordInset.current)
    val heading = @Composable { modifier: Modifier ->
        Box(modifier.heightIn(min = if (isInPart) 0.dp else LocalHeadingHeight.current), Alignment.CenterStart) {
            CardHeading(title, null, part.count, style, color = color)
        }
    }
    val stepper = part.stepper
    if (stepper == null) {
        heading(inset)
    } else if (LocalCardRoom.current.hasStepperAtEnd(title, stepper)) {
        Row(inset, verticalAlignment = Alignment.CenterVertically) {
            heading(Modifier.weight(1f))
            StepperView(stepper)
        }
    } else {
        Column(inset, Arrangement.spacedBy(8.dp)) {
            heading(Modifier)
            StepperView(stepper)
        }
    }
}

@Composable
private fun CardCells(cells: List<List<CardBlock>>, isInRow: Boolean) {
    val room = LocalCardRoom.current
    val columns = room.columnsFor(cells.size)
    if (columns == 1) {
        CardBlocks(remember(cells) { stacked(cells) }, isInRow)
        return
    }
    val inCell = room.copy(width = (room.width + CELL_GAP) / columns - CELL_GAP)
    CompositionLocalProvider(LocalCardRoom provides inCell) {
        Column(verticalArrangement = Arrangement.spacedBy(CELL_GAP.dp)) {
            for (line in cells.chunked(columns)) {
                Row(horizontalArrangement = Arrangement.spacedBy(CELL_GAP.dp)) {
                    for (cell in line) {
                        Column(Modifier.weight(1f), Arrangement.spacedBy(BLOCK_GAP)) { CardBlocks(cell, isInRow) }
                    }
                    repeat(columns - line.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}
