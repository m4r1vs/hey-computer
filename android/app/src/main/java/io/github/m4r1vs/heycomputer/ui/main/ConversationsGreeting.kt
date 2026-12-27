package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Lightbulb
import androidx.compose.material.icons.rounded.Restaurant
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.toSize
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.ui.components.ComputerMascot
import io.github.m4r1vs.heycomputer.ui.components.MascotReadsAlong
import io.github.m4r1vs.heycomputer.ui.components.MascotState
import io.github.m4r1vs.heycomputer.ui.components.Mood
import io.github.m4r1vs.heycomputer.ui.components.Pastime
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.rememberMascotState

/**
 * The list of conversations when there is nothing to list: Computer itself, and something to ask it. With a
 * [query], that is what was searched for in vain.
 *
 * It fills the place between the title and the input bar, which goes along with the keyboard. For the mascot to
 * see touches everywhere, the screen passes its own [mascot] and is `watchedBy` it.
 */
@Composable
internal fun ConversationsGreeting(
    draft: String,
    /** Fills the input bar. It is empty when the suggestion that was in there is taken back. */
    onSuggest: (String) -> Unit,
    modifier: Modifier = Modifier,
    query: String? = null,
    /** Asks for what was not found: the input bar with that in it. */
    onAskInstead: (String) -> Unit = {},
    onClearSearch: () -> Unit = {},
    mascot: MascotState = rememberMascotState(sideways = 0.7f),
    /** On the screen, not below a card: nothing moves otherwise. */
    isVisible: Boolean = true,
    /** Of the field that is written in, in the root. */
    caret: () -> Offset? = { null },
) {
    val motion = MaterialTheme.motionScheme
    // Not clipped: half a line of text would look torn, a faint one does not.
    val appear = fadeIn(motion.defaultEffectsSpec()) +
        expandVertically(motion.defaultSpatialSpec(), Alignment.Top, clip = false)
    val disappear = fadeOut(motion.fastEffectsSpec()) +
        shrinkVertically(motion.defaultSpatialSpec(), Alignment.Top, clip = false)
    val foundNothing = !query.isNullOrBlank()

    val ime = WindowInsets.ime
    val density = LocalDensity.current
    // How far the keyboard is up, in each frame of its way.
    val keyboardPart = remember(ime, density) {
        { (ime.getBottom(density) / with(density) { 260.dp.toPx() }).coerceIn(0f, 1f) }
    }
    val isKeyboardOpen by remember(keyboardPart) { derivedStateOf { keyboardPart() > 0f } }
    val isLow = LocalConfiguration.current.screenHeightDp < 480

    LaunchedEffect(mascot) { if (!foundNothing) mascot.greet() }
    SideEffect {
        mascot.mood = if (foundNothing) Mood.PUZZLED else Mood.CALM
        mascot.pastime = if (foundNothing) Pastime.READ_AGAIN else Pastime.GLANCE_AROUND
    }
    MascotReadsAlong(mascot, if (foundNothing) query.orEmpty() else draft, isWriting = isKeyboardOpen && isVisible, caret)

    val suggestions = if (foundNothing) {
        val wanted = query.orEmpty().trim()
        listOf(
            Suggestion("${SharedCopy.shared.ask.action} “$wanted”", Icons.Rounded.Edit) { onAskInstead(wanted) },
            Suggestion("Clear search", Icons.Rounded.Close, onClick = onClearSearch),
        )
    } else {
        Ideas.map { (idea, icon) ->
            Suggestion(idea, icon, isSelected = draft == idea) { onSuggest(if (draft == idea) "" else idea) }
        }
    }
    val hasSuggestions = foundNothing || draft.isEmpty() || Ideas.any { it.first == draft }
    // On their way out, they are still the ones that were there.
    var shownSuggestions by remember { mutableStateOf(suggestions) }
    if (hasSuggestions) shownSuggestions = suggestions

    Stage(
        modifier = modifier,
        mascot = {
            ComputerMascot(
                mascot,
                Modifier.onGloballyPositioned {
                    val place = Rect(it.positionInRoot(), it.size.toSize())
                    mascot.bounds = { place }
                },
                isAwake = isVisible,
            )
        },
        headline = {
            AnimatedContent(
                targetState = foundNothing,
                transitionSpec = {
                    fadeIn(motion.defaultEffectsSpec()) togetherWith fadeOut(motion.fastEffectsSpec())
                },
                contentAlignment = Alignment.Center,
                label = "greetingHeadline",
            ) {
                Text(
                    text = if (it) "No matching conversations" else "Hi, I’m ${SharedCopy.shared.brand.ai}",
                    // There is room for a second line, so no word of these three has to be cut.
                    style = MaterialTheme.typography.headlineMedium.copy(hyphens = Hyphens.None),
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(horizontal = 24.dp).semantics {
                        heading()
                        if (it) liveRegion = LiveRegionMode.Polite
                    },
                )
            }
        },
        support = {
            // Who writes already does what it says.
            AnimatedVisibility(visible = !isKeyboardOpen, enter = appear, exit = disappear) {
                Crossfade(foundNothing, animationSpec = motion.defaultEffectsSpec(), label = "greetingSupport") {
                    Text(
                        text = if (it) {
                            "Try a different search term."
                        } else {
                            "Ask something below, or hold the side button."
                        },
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth().padding(start = 24.dp, end = 24.dp, top = 8.dp),
                    )
                }
            }
        },
        suggestions = {
            AnimatedVisibility(visible = hasSuggestions, enter = appear, exit = disappear) {
                SuggestionGroup(
                    isRow = { if (isLow) 1f else keyboardPart() },
                    modifier = Modifier.padding(top = 20.dp),
                ) {
                    shownSuggestions.forEach { SuggestionChip(it) }
                }
            }
        },
    )
}

/**
 * The mascot is as large as the rest leaves room for, in each frame anew: so it goes along with the keyboard
 * and with the lines that come and go, without an animation of its own.
 */
@Composable
private fun Stage(
    mascot: @Composable () -> Unit,
    headline: @Composable () -> Unit,
    support: @Composable () -> Unit,
    suggestions: @Composable () -> Unit,
    modifier: Modifier = Modifier,
) {
    Layout(
        contents = listOf(mascot, headline, support, suggestions),
        modifier = modifier,
    ) { (mascots, headlines, supports, chips), constraints ->
        val loose = Constraints(maxWidth = constraints.maxWidth)
        val texts = (headlines + supports + chips).map { it.measure(loose) }
        val margin = 12.dp.roundToPx()
        val height = constraints.maxHeight
        val gap = 20.dp.roundToPx()
        val room = height - texts.sumOf { it.height } - gap - 2 * margin
        // Rather none than one that pushes the text out.
        val size = if (room < MIN_MASCOT.roundToPx()) 0 else room.coerceAtMost(MAX_MASCOT.roundToPx())
        val creature = mascots.single().measure(Constraints.fixed(size, size))
        val spare = (room - size).coerceAtLeast(0)
        layout(constraints.maxWidth, height) {
            // Above the middle, where it looks centered between the title and the input bar.
            var y = margin + (spare * 0.42f).toInt()
            creature.place((constraints.maxWidth - size) / 2, y)
            if (size > 0) y += size + gap
            for (text in texts) {
                text.place((constraints.maxWidth - text.width) / 2, y)
                y += text.height
            }
        }
    }
}

/**
 * Below each other while there is room, and moved by the keyboard into one row that scrolls: the height is
 * better spent on the mascot. [isRow] goes from 0 to 1.
 */
@Composable
private fun SuggestionGroup(isRow: () -> Float, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Layout(content, modifier.fillMaxWidth().horizontalScroll(rememberScrollState())) { chips, constraints ->
        val part = isRow()
        val gap = 8.dp.roundToPx()
        val inset = 24.dp.roundToPx()
        val screen = constraints.minWidth
        val placeables = chips.map { it.measure(Constraints(maxWidth = screen - 2 * inset)) }
        val row = placeables.sumOf { it.width } + gap * (placeables.size - 1)
        val stack = placeables.sumOf { it.height } + gap * (placeables.size - 1)
        val height = lerp(stack, placeables.maxOf { it.height }, part)
        layout(lerp(screen, maxOf(screen, row + 2 * inset), part), height) {
            var x = maxOf(inset, (screen - row) / 2)
            var y = 0
            for (chip in placeables) {
                chip.place(lerp((screen - chip.width) / 2, x, part), lerp(y, 0, part))
                x += chip.width + gap
                y += chip.height + gap
            }
        }
    }
}

private class Suggestion(
    val text: String,
    val icon: ImageVector,
    val isSelected: Boolean = false,
    val onClick: () -> Unit,
)

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun SuggestionChip(suggestion: Suggestion) {
    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme
    val interactions = remember { MutableInteractionSource() }
    val isPressed by interactions.collectIsPressedAsState()
    val corner by animateDpAsState(
        when {
            isPressed -> 10.dp
            suggestion.isSelected -> 16.dp
            else -> 24.dp
        },
        motion.fastSpatialSpec(),
        label = "suggestionCorner",
    )
    val container by animateColorAsState(
        if (suggestion.isSelected) colors.secondaryContainer else colors.surfaceContainerHigh,
        motion.defaultEffectsSpec(),
        label = "suggestionContainer",
    )
    Surface(
        onClick = suggestion.onClick,
        shape = RoundedCornerShape(corner.coerceIn(0.dp, 24.dp)),
        color = container,
        contentColor = if (suggestion.isSelected) colors.onSecondaryContainer else colors.onSurface,
        interactionSource = interactions,
        modifier = Modifier.semantics { selected = suggestion.isSelected },
    ) {
        Row(
            modifier = Modifier.heightIn(min = 48.dp).padding(start = 16.dp, end = 20.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(suggestion.icon, null, Modifier.size(18.dp), tint = colors.primary)
            Text(
                suggestion.text,
                style = MaterialTheme.typography.labelLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/** Whoever asks these gets an answer, whatever Computer is connected to. */
private val Ideas = listOf(
    "What can you help me with?" to Icons.Rounded.AutoAwesome,
    "What can I cook in 20 minutes?" to Icons.Rounded.Restaurant,
    "Tell me something I don’t know" to Icons.Rounded.Lightbulb,
)

private val MIN_MASCOT = 72.dp
private val MAX_MASCOT = 216.dp
