package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CornerSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.OpenInNew
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.RadioButtonUnchecked
import androidx.compose.material.icons.rounded.UnfoldMore
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItemColors
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.ListItemShapes
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderState
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.components.ChoiceButton
import io.github.m4r1vs.heycomputer.ui.components.ExpandChevron
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.expands
import io.github.m4r1vs.heycomputer.widget.Access
import io.github.m4r1vs.heycomputer.widget.CardAction
import io.github.m4r1vs.heycomputer.widget.CardBlock
import io.github.m4r1vs.heycomputer.widget.CardIcon
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.CardRow
import io.github.m4r1vs.heycomputer.widget.CardState
import io.github.m4r1vs.heycomputer.widget.InputValue
import io.github.m4r1vs.heycomputer.widget.ROW_PADDING
import io.github.m4r1vs.heycomputer.widget.Tone
import io.github.m4r1vs.heycomputer.widget.hasButton
import io.github.m4r1vs.heycomputer.widget.hasMetaAtEnd
import io.github.m4r1vs.heycomputer.widget.hasStateAtEnd
import io.github.m4r1vs.heycomputer.widget.linesOf
import io.github.m4r1vs.heycomputer.widget.marks
import io.github.m4r1vs.heycomputer.widget.nearest
import io.github.m4r1vs.heycomputer.widget.sharesOf
import io.github.m4r1vs.heycomputer.widget.textOf

/** Where a row stands among those it shares an outline with. A row in a row has no outline. */
private data class Place(
    val isFirst: Boolean,
    val isLast: Boolean,
    val isInRow: Boolean,
    val isLit: Boolean = false,
    /** Whether rows here say how much of something there is. Then all of them keep a place for it. */
    val hasPortions: Boolean = false,
)

/** One container on the screen. A row of the plan can be several. */
private sealed interface Segment {
    data class Entry(val row: CardRow.Entry) : Segment
    data class Input(val control: CardNode.Control) : Segment
    data class FoldTitle(val row: CardRow.Fold, val isOpen: Boolean) : Segment
    data class FoldBody(val blocks: List<CardBlock>) : Segment
}

@Composable
internal fun CardRows(rows: List<CardRow>, isInRow: Boolean) {
    val card = LocalCard.current
    val segments = rows.flatMap { row ->
        when (row) {
            is CardRow.Entry -> listOf(Segment.Entry(row))
            is CardRow.Fold -> {
                val isOpen = card.isOpen(row.key, row.opensAtFirst)
                listOf(Segment.FoldTitle(row, isOpen)) + listOfNotNull(Segment.FoldBody(row.body).takeIf { isOpen })
            }
            is CardRow.Input -> listOf(Segment.Input(row.control))
        }
    }
    val hasPortions = rows.any { it is CardRow.Entry && it.item.portion != null }
    Column(verticalArrangement = Arrangement.spacedBy(ListItemDefaults.SegmentedGap)) {
        segments.forEachIndexed { index, segment ->
            val place = Place(index == 0, index == segments.lastIndex, isInRow, hasPortions = hasPortions)
            when (segment) {
                is Segment.Entry -> EntryRow(segment.row, place)
                is Segment.Input -> when (val control = segment.control) {
                    is CardNode.Toggle -> ToggleRow(control, place)
                    is CardNode.Slider -> SliderRow(control, place)
                    is CardNode.Choice -> ChoiceRow(control, place)
                    else -> Unit
                }
                is Segment.FoldTitle -> FoldRow(segment.row, segment.isOpen, place)
                is Segment.FoldBody -> FoldBodyRow(segment.blocks, place)
            }
        }
    }
}

/** The one row that stands out. It keeps its icon and its meta where all rows have them. */
@Composable
internal fun HighlightRow(row: CardRow.Entry) {
    val colors = MaterialTheme.colorScheme
    val lit = remember(colors) {
        val on = colors.onPrimaryContainer
        colors.copy(primary = on, onSurface = on, onSurfaceVariant = on)
    }
    MaterialTheme(lit) { EntryRow(row, Place(isFirst = true, isLast = true, isInRow = false, isLit = true)) }
}

private val OUTER = CornerSize(20.dp)
private val INNER = CornerSize(4.dp)

/** Of a checkbox or an icon before the text, with the gap after it. */
private const val LEADING_WIDTH = 40f

@Composable
private fun shapesOf(place: Place): ListItemShapes {
    val top = if (place.isFirst || place.isInRow) OUTER else INNER
    val bottom = if (place.isLast || place.isInRow) OUTER else INNER
    val shape = RoundedCornerShape(topStart = top, topEnd = top, bottomEnd = bottom, bottomStart = bottom)
    val whole = RoundedCornerShape(OUTER)
    return ListItemDefaults.shapes(
        shape = shape,
        // The color says it. Loose shapes in a list of ticks would only be restless.
        selectedShape = shape,
        pressedShape = whole,
        focusedShape = shape,
        hoveredShape = shape,
        draggedShape = whole,
    )
}

/** [isMarked] if a ticked row gets the color of what is chosen. A switch shows by itself that it is on. */
@Composable
private fun colorsOf(place: Place, isMarked: Boolean, wasMarked: Boolean = false): ListItemColors {
    val colors = MaterialTheme.colorScheme
    val container = when {
        place.isInRow -> Color.Transparent
        place.isLit -> colors.primaryContainer
        wasMarked -> colors.surfaceContainerHighest
        else -> LocalCard.current.container
    }
    val aside = if (isMarked) colors.onSecondaryContainer else colors.onSurfaceVariant
    return ListItemDefaults.segmentedColors(
        containerColor = container,
        disabledContainerColor = container,
        selectedContainerColor = if (isMarked && !place.isInRow) colors.secondaryContainer else container,
        // As dark as the others: what is chosen must not look paler than what is not.
        selectedContentColor = colors.onSurface,
        selectedLeadingContentColor = aside,
        selectedTrailingContentColor = aside,
        selectedSupportingContentColor = aside,
    )
}

private fun paddingOf(place: Place) =
    if (place.isInRow) PaddingValues(vertical = 4.dp) else ListItemDefaults.ContentPadding

/** One that is only shown, or whose parts are used by themselves. */
@Composable
private fun PlainRow(
    place: Place,
    leading: (@Composable () -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
    supporting: (@Composable () -> Unit)? = null,
    /** Whether it was ticked when its card was done with. */
    wasMarked: Boolean = false,
    title: @Composable () -> Unit,
) = SegmentedListItem(
    shapes = shapesOf(place),
    colors = colorsOf(place, isMarked = false, wasMarked),
    contentPadding = paddingOf(place),
    leadingContent = leading,
    trailingContent = trailing,
    supportingContent = supporting,
    content = title,
)

@Composable
private fun EntryRow(row: CardRow.Entry, place: Place) {
    val card = LocalCard.current
    val room = LocalCardRoom.current
    val item = row.item
    val isTickable = item.name != null && item.checked != null
    val isOn = isTickable && (card.value(item) as? InputValue.Tick)?.isOn == true
    val canTick = isTickable && card.canChange(item)
    val canOpen = item.url != null && card.accessTo(CardAction.Url(item.url!!)) == Access.READY
    val meta = if (item.portion == null) item.meta.orEmpty() else ""
    val shownTitle = if (item.icon == CardIcon.BRANCH) breakable(row.title) else breakingAtHyphens(row.title)
    val isMetaAtEnd = meta.isNotEmpty() && room.hasMetaAtEnd(meta) && hasRoomBeside(meta, shownTitle, room)
    val isMarked = isOn && card.state == CardState.LIVE && !place.isInRow

    val icon = item.icon?.image
    val leading: (@Composable () -> Unit)? = when {
        isTickable && card.state == CardState.LIVE -> {
            { Checkbox(isOn, onCheckedChange = null, enabled = canTick) }
        }
        isTickable -> {
            { DoneMark(isOn) }
        }
        icon != null -> {
            { RowIcon(icon, item.tone) }
        }
        item.tone.icon != null -> {
            { ToneIcon(item.tone, size = 24.dp) }
        }
        else -> null
    }
    if (place.isInRow && !isTickable && !canOpen && row.body.isEmpty() && row.buttons.isEmpty()) {
        Point(item, row.title, row.facts)
        return
    }
    val state = row.facts.singleOrNull()?.takeIf { room.hasStateAtEnd(it.text) }
    val facts = if (state == null) row.facts else emptyList()
    // In a high row they stand beside the title, and what is below it has the whole width.
    val isBesideTitle = row.facts.isNotEmpty() || row.body.isNotEmpty() || row.buttons.isNotEmpty()
    // Where the checkbox took the place of what shows the tone, or the icon of the row that of a warning, which has the
    // color of an accent. And no badge says it.
    val isToneHidden = isTickable || (item.tone == Tone.WARN && icon != null && icon != item.tone.icon)
    val isToneAtEnd = isToneHidden && item.tone.icon != null && row.facts.none { it.tone == item.tone }
    val metaInTrailing = isMetaAtEnd && !isBesideTitle
    val trailing: (@Composable () -> Unit)? = if (!isToneAtEnd && !metaInTrailing && !canOpen) {
        null
    } else {
        {
            Row(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (isToneAtEnd) ToneIcon(item.tone)
                if (metaInTrailing) MetaText(meta)
                if (canOpen && isTickable) {
                    IconButton(onClick = { card.open(item) }) { OpenMark("Open") }
                } else if (canOpen) {
                    OpenMark(null)
                }
            }
        }
    }
    val notice = card.notice?.takeIf { row.hasButton(it.control) }
    // Beside an amount it stands below the title, and not below both.
    val subtitle = item.subtitle.orEmpty().takeUnless { place.hasPortions }.orEmpty()
    val hasSupporting = notice != null || subtitle.isNotEmpty() || (meta.isNotEmpty() && !isMetaAtEnd) ||
        facts.isNotEmpty() || row.body.isNotEmpty() || row.buttons.any { card.accessTo(it.action) != Access.GONE }
    val supporting: (@Composable () -> Unit)? = if (!hasSupporting) {
        null
    } else {
        {
            val before = if (leading == null) 0f else LEADING_WIDTH
            val inside = room.inside(before + if (place.isInRow) 0f else ROW_PADDING)
            CompositionLocalProvider(LocalCardRoom provides inside) {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (subtitle.isNotEmpty()) Text(subtitle)
                    if (meta.isNotEmpty() && !isMetaAtEnd) Text(meta)
                    if (facts.isNotEmpty()) CardFacts(facts)
                    CardBlocks(row.body, isInRow = true)
                    CardButtons(row.buttons, isSmall = true, isOnSelected = isMarked)
                    if (notice != null) NoticeText(notice)
                }
            }
        }
    }
    val title = @Composable {
        val around = ROW_PADDING + if (leading == null) 0f else LEADING_WIDTH
        val style = LocalTextStyle.current.hyphenatedIn(shownTitle, room.inside(around))
        if (place.hasPortions) {
            PortionTitle(item, card.amountOf(item), LocalAmountWidth.current)
        } else if (isBesideTitle && (isMetaAtEnd || state != null)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(shownTitle, Modifier.weight(1f).alignByBaseline(), style = style)
                Column(Modifier.alignByBaseline(), horizontalAlignment = Alignment.End) {
                    if (isMetaAtEnd) MetaText(meta)
                    if (state != null) StateText(state)
                }
            }
        } else {
            Text(shownTitle, style = style)
        }
    }

    when {
        canTick -> SegmentedListItem(
            checked = isOn,
            onCheckedChange = { card.change(item, InputValue.Tick(it)) },
            shapes = shapesOf(place),
            colors = colorsOf(place, isMarked = true),
            contentPadding = paddingOf(place),
            leadingContent = leading,
            trailingContent = trailing,
            supportingContent = supporting,
            content = title,
        )
        canOpen && !isTickable -> SegmentedListItem(
            onClick = { card.open(item) },
            shapes = shapesOf(place),
            colors = colorsOf(place, isMarked = false),
            contentPadding = paddingOf(place),
            leadingContent = leading,
            trailingContent = trailing,
            supportingContent = supporting,
            content = title,
        )
        // Not a disabled one: only the tick cannot be used, the words are still to be read.
        else -> PlainRow(place, leading, trailing, supporting, wasMarked = isOn, title = title)
    }
}

@Composable
private fun MetaText(meta: String) {
    val color = MaterialTheme.colorScheme.onSurfaceVariant
    Text(meta, color = color, maxLines = 1, style = MaterialTheme.typography.labelLarge)
}

/** The words say it as well as the color. */
@Composable
private fun StateText(state: CardNode.Badge) {
    val color = state.tone.color() ?: MaterialTheme.colorScheme.onSurfaceVariant
    Text(state.text, color = color, textAlign = TextAlign.End, style = MaterialTheme.typography.labelLarge)
}

/** One of several short points in a row. A list item of its own would be as tall as the row it is in. */
@Composable
private fun Point(item: CardNode.Item, title: String, facts: List<CardNode.Badge>) {
    val style = MaterialTheme.typography.bodyMedium
    Row(Modifier.padding(vertical = 3.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        val icon = item.icon?.image ?: item.tone.icon
        if (icon != null) {
            val tint = item.tone.color() ?: MaterialTheme.colorScheme.onSurfaceVariant
            Icon(icon, null, Modifier.padding(top = 1.dp).size(18.dp), tint = tint)
        } else {
            Text("•", style = style)
        }
        Column(Modifier.weight(1f, fill = false)) {
            Text(title, color = MaterialTheme.colorScheme.onSurface, style = style)
            val more = listOfNotNull(item.subtitle, item.meta).filter(String::isNotEmpty)
            if (more.isNotEmpty()) Text(more.joinToString(" · "), style = style)
            if (facts.isNotEmpty()) CardFacts(facts)
        }
        // As in a row of its own: the icon of a warning is not there to say it.
        if (item.tone == Tone.WARN && icon != item.tone.icon && facts.none { it.tone == Tone.WARN }) ToneIcon(item.tone)
    }
}

@Composable
private fun RowIcon(icon: ImageVector, tone: Tone) {
    Icon(icon, null, Modifier.size(24.dp), tint = tone.color() ?: MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun OpenMark(description: String?) {
    Icon(Icons.AutoMirrored.Rounded.OpenInNew, description, Modifier.size(18.dp))
}

/** What a tick has become when it cannot be changed any more. */
@Composable
private fun DoneMark(isOn: Boolean) {
    val copy = SharedCopy.shared.turn
    Icon(
        if (isOn) Icons.Rounded.CheckCircle else Icons.Rounded.RadioButtonUnchecked,
        if (isOn) copy.yes else copy.no,
        Modifier.size(24.dp),
        tint = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

@Composable
private fun ToggleRow(toggle: CardNode.Toggle, place: Place) {
    val card = LocalCard.current
    val isOn = (card.value(toggle) as? InputValue.Tick)?.isOn == true
    val canChange = card.canChange(toggle)
    val copy = SharedCopy.shared.turn
    if (card.state != CardState.LIVE) {
        ValueRow(toggle.label, if (isOn) copy.yes else copy.no, place)
        return
    }
    if (!canChange) {
        PlainRow(place, trailing = { Switch(isOn, onCheckedChange = null, enabled = false) }) { Text(toggle.label) }
        return
    }
    SegmentedListItem(
        checked = isOn,
        onCheckedChange = { card.change(toggle, InputValue.Tick(it)) },
        modifier = Modifier.semantics { role = Role.Switch },
        shapes = shapesOf(place),
        colors = colorsOf(place, isMarked = false),
        contentPadding = paddingOf(place),
        trailingContent = { Switch(isOn, onCheckedChange = null) },
        content = { Text(toggle.label) },
    )
}

/** What an input held when its card was done with. */
@Composable
private fun ValueRow(label: String, value: String, place: Place) {
    val isAtEnd = LocalCardRoom.current.hasMetaAtEnd(value)
    PlainRow(
        place,
        trailing = if (isAtEnd) ({ MetaText(value) }) else null,
        supporting = if (!isAtEnd && value.isNotEmpty()) ({ Text(value) }) else null,
    ) { Text(label) }
}

@Composable
private fun SliderRow(slider: CardNode.Slider, place: Place) {
    val card = LocalCard.current
    val held = (card.value(slider) as? InputValue.Level)?.level ?: slider.value
    if (card.state != CardState.LIVE || slider.max <= slider.min) {
        ValueRow(slider.label, slider.textOf(held), place)
        return
    }
    // Only where the finger lets go is an answer. Until then the value is here.
    val drag = remember(slider.min, slider.max, slider.step) {
        SliderState(held.toFloat(), slider.marks, slider.min.toFloat()..slider.max.toFloat())
    }
    var isDragged by remember { mutableStateOf(false) }
    // Also after a change that was refused at once, when `held` never was another one.
    if (!isDragged) SideEffect { drag.value = held.toFloat() }
    val shown = slider.nearest(drag.value)
    PlainRow(
        place,
        supporting = {
            Slider(
                state = drag,
                onValueChange = {
                    isDragged = true
                    drag.value = it
                },
                modifier = Modifier.semantics {
                    contentDescription = slider.label
                    stateDescription = slider.textOf(shown)
                },
                enabled = card.canChange(slider),
                onValueChangeFinished = {
                    val level = slider.nearest(drag.value)
                    if (InputValue.Level(level) != card.held(slider)) card.change(slider, InputValue.Level(level))
                    isDragged = false
                },
            )
        },
    ) {
        // Not at the end of the row, which would be taken from the slider's width.
        Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            Text(slider.label, Modifier.weight(1f).alignByBaseline())
            Text(
                slider.textOf(shown),
                Modifier.alignByBaseline(),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.labelLarge,
            )
        }
    }
}

/** As connected buttons, or as a menu if they have no room. */
@Composable
private fun ChoiceRow(choice: CardNode.Choice, place: Place) {
    val card = LocalCard.current
    val chosen = (card.value(choice) as? InputValue.Text)?.text
    if (card.state != CardState.LIVE) {
        ValueRow(choice.label, choice.options.firstOrNull { it.value == chosen }?.label ?: "–", place)
        return
    }
    val room = LocalCardRoom.current
    val lines = room.linesOf(choice.options)
    if (lines == null) {
        ChoiceMenu(choice, chosen, place)
        return
    }
    val canChange = card.canChange(choice)
    PlainRow(
        place,
        supporting = {
            Column(Modifier.fillMaxWidth().padding(top = 4.dp).selectableGroup()) {
                for (line in lines) {
                    val shares = room.sharesOf(line)
                    Row(horizontalArrangement = Arrangement.spacedBy(ButtonGroupDefaults.ConnectedSpaceBetween)) {
                        line.forEachIndexed { index, option ->
                            ChoiceButton(
                                isChosen = option.value == chosen,
                                onChoose = { card.choose(choice, option, chosen) },
                                index = index,
                                count = line.size,
                                modifier = Modifier.weight(shares[index]).semantics { role = Role.RadioButton },
                                enabled = canChange,
                            ) { Text(option.label, maxLines = 1) }
                        }
                    }
                }
            }
        },
    ) { Text(choice.label) }
}

private fun CardSession.choose(choice: CardNode.Choice, option: CardNode.Option, chosen: String?) {
    if (option.value != chosen) change(choice, InputValue.Text(option.value))
}

@Composable
private fun ChoiceMenu(choice: CardNode.Choice, chosen: String?, place: Place) {
    val card = LocalCard.current
    var isOpen by remember { mutableStateOf(false) }
    val label = choice.options.firstOrNull { it.value == chosen }?.label.orEmpty()
    val trailing = @Composable {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, Modifier.widthIn(max = 160.dp), textAlign = TextAlign.End)
            Icon(Icons.Rounded.UnfoldMore, null, Modifier.padding(start = 4.dp).size(20.dp))
        }
    }
    if (!card.canChange(choice)) {
        PlainRow(place, trailing = trailing) { Text(choice.label) }
        return
    }
    Box {
        SegmentedListItem(
            onClick = { isOpen = true },
            modifier = Modifier.semantics { role = Role.DropdownList },
            shapes = shapesOf(place),
            colors = colorsOf(place, isMarked = false),
            contentPadding = paddingOf(place),
            trailingContent = trailing,
            content = { Text(choice.label) },
        )
        // At the end of the row, where the value is.
        Box(Modifier.align(Alignment.BottomEnd)) {
            DropdownMenu(isOpen, onDismissRequest = { isOpen = false }) {
                for (option in choice.options) {
                    DropdownMenuItem(
                        text = { Text(option.label) },
                        onClick = {
                            isOpen = false
                            card.choose(choice, option, chosen)
                        },
                        trailingIcon = if (option.value == chosen) ({ Icon(Icons.Rounded.Check, null) }) else null,
                    )
                }
            }
        }
    }
}

@Composable
private fun FoldRow(row: CardRow.Fold, isOpen: Boolean, place: Place) {
    val card = LocalCard.current
    SegmentedListItem(
        onClick = { card.setOpen(row.key, !isOpen) },
        modifier = Modifier.expands(isOpen),
        shapes = shapesOf(place),
        colors = colorsOf(place, isMarked = false),
        contentPadding = paddingOf(place),
        trailingContent = { ExpandChevron(isOpen) },
        content = { Text(row.title) },
    )
}

@Composable
private fun FoldBodyRow(blocks: List<CardBlock>, place: Place) {
    val room = LocalCardRoom.current
    PlainRow(place) {
        CompositionLocalProvider(LocalCardRoom provides room.inside(if (place.isInRow) 0f else ROW_PADDING)) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) { CardBlocks(blocks, isInRow = true) }
        }
    }
}
