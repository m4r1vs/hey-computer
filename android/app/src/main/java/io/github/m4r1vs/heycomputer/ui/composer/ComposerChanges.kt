package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.InputChip
import androidx.compose.material3.InputChipDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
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

/** A chip that says how many changes go along, and shows them when it is pressed. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun Changes(changes: ComposerChanges?, start: Dp, onHeight: (Dp) -> Unit) {
    // The last ones are still shown while they go away.
    var shown by remember { mutableStateOf(changes) }
    if (changes != null) shown = changes
    var isOpen by remember { mutableStateOf(false) }
    if (changes == null && isOpen) isOpen = false
    val motion = MaterialTheme.motionScheme
    val density = LocalDensity.current
    val corner = TransformOrigin(0f, 1f)
    val report by rememberUpdatedState(onHeight)
    DisposableEffect(Unit) { onDispose { report(0.dp) } }
    Box(Modifier.onSizeChanged { report(with(density) { it.height.toDp() }) }) {
        AnimatedVisibility(
            visible = changes != null,
            enter = fadeIn(motion.fastEffectsSpec()) + expandVertically(motion.defaultSpatialSpec(), clip = false) +
                scaleIn(motion.defaultSpatialSpec(), 0.8f, corner),
            exit = fadeOut(motion.fastEffectsSpec()) + shrinkVertically(motion.defaultSpatialSpec(), clip = false) +
                scaleOut(motion.fastSpatialSpec(), 0.8f, corner),
        ) {
            val current = shown ?: return@AnimatedVisibility
            Column(Modifier.padding(start = start)) {
                AnimatedVisibility(
                    visible = isOpen,
                    enter = fadeIn(motion.fastEffectsSpec()) + expandVertically(motion.defaultSpatialSpec(), Alignment.Bottom),
                    exit = fadeOut(motion.fastEffectsSpec()) + shrinkVertically(motion.defaultSpatialSpec(), Alignment.Bottom),
                ) { Lines(current.lines) }
                Chip(changesLabel(current.lines.size), isOpen, onOpen = { isOpen = !isOpen }, current.onRemove)
            }
        }
    }
}

@Composable
private fun Lines(lines: List<String>) {
    Surface(
        shape = MaterialTheme.shapes.large,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        // Taps on it do not get to what is behind it.
        modifier = Modifier.pointerInput(Unit) { detectTapGestures { } },
    ) {
        Column(
            modifier = Modifier
                .heightIn(max = MAX_LINES_HEIGHT)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            for (line in lines) Text(line, style = MaterialTheme.typography.bodyMedium)
        }
    }
}

@Composable
private fun Chip(label: String, isOpen: Boolean, onOpen: () -> Unit, onRemove: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Box(contentAlignment = Alignment.CenterEnd) {
        InputChip(
            selected = isOpen,
            onClick = onOpen,
            label = { Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis) },
            modifier = Modifier.expands(isOpen),
            // Only its place: it is a target of its own.
            trailingIcon = { Spacer(Modifier.size(InputChipDefaults.IconSize)) },
            colors = InputChipDefaults.inputChipColors(containerColor = colors.surfaceContainerLow),
        )
        val touches = remember { MutableInteractionSource() }
        Box(
            modifier = Modifier
                .size(48.dp)
                .clickable(touches, indication = null, role = Role.Button, onClick = onRemove)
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
                tint = if (isOpen) colors.onSecondaryContainer else colors.onSurfaceVariant,
            )
        }
    }
}

/** More of them are scrolled. */
private val MAX_LINES_HEIGHT = 200.dp
