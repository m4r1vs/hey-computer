package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.CalendarToday
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Train
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.unit.toSize
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.composer.Composer
import io.github.m4r1vs.heycomputer.ui.theme.Reforma1969FontFamily
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * The Conversations screen without a conversation: Computer itself is there instead of an icon, watches what
 * happens on the screen, and proposes something to ask.
 *
 * States: "" for the first start, "noresults" for a search that found nothing, "touches" to show the finger in a
 * recording.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun GreetingPrototype(state: String) {
    val motion = MaterialTheme.motionScheme
    // Not clipped: half a line of text would look torn, a faint one does not.
    val appear = fadeIn(motion.defaultEffectsSpec()) +
        expandVertically(motion.defaultSpatialSpec(), Alignment.Top, clip = false)
    val disappear = fadeOut(motion.fastEffectsSpec()) +
        shrinkVertically(motion.defaultSpatialSpec(), Alignment.Top, clip = false)
    val mascot = rememberMascotState()
    val haptics = LocalHapticFeedback.current
    val focus = LocalFocusManager.current
    val scope = rememberCoroutineScope()

    var draft by remember { mutableStateOf("") }
    var isSearching by remember { mutableStateOf(state == "noresults") }
    var query by remember { mutableStateOf(if (state == "noresults") "boat trip" else "") }
    val composerFocus = remember { FocusRequester() }
    val searchFocus = remember { FocusRequester() }
    var isWriting by remember { mutableStateOf(false) }
    var field by remember { mutableStateOf(Rect.Zero) }

    val text = if (isSearching) query else draft
    val foundNothing = isSearching && query.isNotBlank()

    LaunchedEffect(Unit) { if (!isSearching) mascot.greet() }
    LaunchedEffect(foundNothing) { mascot.isPuzzled = foundNothing }

    val caret = caretIn(field, text, isSearching)
    var isReading by remember { mutableStateOf(false) }
    // What was there from the start is no news.
    val known = remember { text }
    LaunchedEffect(text, isWriting) {
        if (!isWriting && (text.isBlank() || text == known)) {
            isReading = false
            return@LaunchedEffect
        }
        isReading = true
        // An answer to the search is there at once; a pause while writing is one to look up in.
        delay(if (isSearching) 900 else 2_400)
        isReading = false
        while (isWriting && !isSearching) {
            delay(1_600)
            isReading = true
            delay(1_800)
            isReading = false
        }
    }
    LaunchedEffect(caret, isReading) { mascot.attention = caret.takeIf { isReading } }

    val ime = WindowInsets.ime
    val density = LocalDensity.current
    // How far the keyboard is up, in each frame of its way.
    val keyboardPart = remember(ime, density) {
        { (ime.getBottom(density) / with(density) { 260.dp.toPx() }).coerceIn(0f, 1f) }
    }
    val isKeyboardOpen by remember(keyboardPart) { derivedStateOf { keyboardPart() > 0f } }
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    LaunchedEffect(keyboardPart, scrollBehavior) {
        // There is no list to scroll the large title away, so the keyboard does it.
        snapshotFlow { scrollBehavior.state.heightOffsetLimit * keyboardPart() }
            .collect { scrollBehavior.state.heightOffset = it }
    }

    val touchColor = MaterialTheme.colorScheme.tertiary.copy(alpha = 0.5f)
    Column(
        Modifier
            .fillMaxSize()
            .pointerInput(mascot) {
                // It watches each touch before the one who gets it, and leaves it to them.
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                    if (mascot.touch(down.position)) haptics.performHapticFeedback(HapticFeedbackType.ContextClick)
                    while (true) {
                        val change = awaitPointerEvent(PointerEventPass.Initial).changes.find { it.id == down.id }
                        if (change == null || !change.pressed) break
                        mascot.drag(change.position)
                    }
                    mascot.release()
                }
            }
            .drawWithContent {
                drawContent()
                val finger = mascot.finger
                if (state == "touches" && finger != null) drawCircle(touchColor, 18.dp.toPx(), finger)
            }
            .windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars)),
    ) {
        AnimatedContent(
            targetState = isSearching,
            transitionSpec = {
                fadeIn(motion.defaultEffectsSpec()) togetherWith fadeOut(motion.fastEffectsSpec()) using
                    SizeTransform { _, _ -> motion.defaultSpatialSpec() }
            },
            label = "greetingBar",
        ) { searching ->
            if (searching) {
                SearchBar(
                    query = query,
                    onQueryChange = { query = it },
                    focusRequester = searchFocus,
                    onFocusChange = { if (isSearching) isWriting = it },
                    onPlaced = { if (isSearching) field = it },
                    onClose = {
                        isSearching = false
                        query = ""
                        focus.clearFocus()
                    },
                )
            } else {
                LargeTopAppBar(
                    title = { Text(SharedCopy.shared.sections.conversations, fontFamily = Reforma1969FontFamily) },
                    actions = {
                        IconButton(
                            onClick = {
                                isSearching = true
                                scope.launch {
                                    withFrameNanos {}
                                    searchFocus.requestFocus()
                                }
                            },
                        ) { Icon(Icons.Rounded.Search, "Search conversations") }
                        IconButton(onClick = {}) { Icon(Icons.Rounded.Settings, "Setup") }
                    },
                    // Nothing scrolls below it, so it stays a part of the screen.
                    colors = TopAppBarDefaults.topAppBarColors(
                        scrolledContainerColor = MaterialTheme.colorScheme.surface,
                    ),
                    scrollBehavior = scrollBehavior,
                )
            }
        }

        val suggestions = if (foundNothing) {
            listOf(
                Suggestion("${SharedCopy.shared.ask.action} “${query.trim()}”", Icons.Rounded.Edit) {
                    draft = query.trim() + " "
                    query = ""
                    isSearching = false
                    scope.launch {
                        withFrameNanos {}
                        composerFocus.requestFocus()
                    }
                },
                Suggestion("Clear search", Icons.Rounded.Close) { query = "" },
            )
        } else {
            Ideas.map { (idea, icon) ->
                Suggestion(idea, icon, isSelected = draft == idea) {
                    // The keyboard stays away: it can be sent as it is.
                    draft = if (draft == idea) "" else idea
                }
            }
        }
        val hasSuggestions = foundNothing || !isSearching && (draft.isEmpty() || Ideas.any { it.first == draft })
        // On their way out, they are still the ones that were there.
        var shownSuggestions by remember { mutableStateOf(suggestions) }
        if (hasSuggestions) shownSuggestions = suggestions
        Stage(
            modifier = Modifier.weight(1f).fillMaxWidth(),
            mascot = { Mascot(mascot) },
            headline = {
                AnimatedContent(
                    targetState = if (foundNothing) "No matching conversations" else "Hi, I’m Computer",
                    transitionSpec = {
                        fadeIn(motion.defaultEffectsSpec()) togetherWith fadeOut(motion.fastEffectsSpec())
                    },
                    contentAlignment = Alignment.Center,
                    label = "greetingHeadline",
                ) {
                    Text(
                        text = it,
                        style = LabType.headline,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.padding(horizontal = 24.dp).semantics { heading() },
                    )
                }
            },
            support = {
                // Who writes already does what it says.
                AnimatedVisibility(
                    visible = !isKeyboardOpen,
                    enter = appear,
                    exit = disappear,
                ) {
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
                AnimatedVisibility(
                    visible = hasSuggestions,
                    enter = appear,
                    exit = disappear,
                ) {
                    SuggestionGroup(isRow = keyboardPart, modifier = Modifier.padding(top = 20.dp)) {
                        shownSuggestions.forEach { SuggestionChip(it) }
                    }
                }
            },
        )

        // The search has the screen for itself, as in the app.
        AnimatedVisibility(
            visible = !isSearching,
            enter = appear,
            exit = disappear,
        ) {
            Composer(
                text = draft,
                onTextChange = { draft = it },
                placeholder = SharedCopy.shared.ask.placeholder,
                onSend = {
                    draft = ""
                    focus.clearFocus()
                    mascot.cheer()
                },
                onDictate = {},
                focusRequester = composerFocus,
                modifier = Modifier
                    .padding(horizontal = 12.dp, vertical = 8.dp)
                    .onGloballyPositioned { if (!isSearching) field = Rect(it.positionInRoot(), it.size.toSize()) }
                    .onFocusChanged { if (!isSearching) isWriting = it.hasFocus },
            )
        }
    }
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
        val gap = 20.dp.roundToPx()
        val margin = 12.dp.roundToPx()
        val height = constraints.maxHeight
        val room = height - texts.sumOf { it.height } - gap - 2 * margin
        val size = room.coerceIn(MIN_MASCOT.roundToPx(), MAX_MASCOT.roundToPx())
        val creature = mascots.single().measure(Constraints.fixed(size, size))
        val spare = room - size
        layout(constraints.maxWidth, height) {
            // Above the middle, where it looks centered between the title and the composer.
            var y = margin + (spare * 0.42f).toInt()
            creature.place((constraints.maxWidth - size) / 2, y)
            y += size + gap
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
        contentColor = colors.onSurface,
        interactionSource = interactions,
        modifier = Modifier.semantics { selected = suggestion.isSelected },
    ) {
        Row(
            modifier = Modifier.height(48.dp).padding(start = 16.dp, end = 20.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(suggestion.icon, null, Modifier.size(18.dp), tint = colors.primary)
            Text(suggestion.text, style = MaterialTheme.typography.labelLarge, maxLines = 1)
        }
    }
}

/** The one of `ConversationsScreen`, which is private there. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SearchBar(
    query: String,
    onQueryChange: (String) -> Unit,
    focusRequester: FocusRequester,
    onFocusChange: (Boolean) -> Unit,
    onPlaced: (Rect) -> Unit,
    onClose: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val style = searchStyle().copy(color = colors.onSurface)
    TopAppBar(
        navigationIcon = {
            IconButton(onClick = onClose) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, "Close search") }
        },
        title = {
            BasicTextField(
                value = query,
                onValueChange = onQueryChange,
                singleLine = true,
                textStyle = style,
                cursorBrush = SolidColor(colors.primary),
                modifier = Modifier
                    .fillMaxWidth()
                    .focusRequester(focusRequester)
                    .onFocusChanged { onFocusChange(it.isFocused) }
                    .onGloballyPositioned { onPlaced(Rect(it.positionInRoot(), it.size.toSize())) },
                decorationBox = { content ->
                    Box(contentAlignment = Alignment.CenterStart) {
                        if (query.isEmpty()) {
                            Text("Search conversations…", style = style, color = colors.onSurfaceVariant)
                        }
                        content()
                    }
                },
            )
        },
        actions = {
            if (query.isNotEmpty()) {
                IconButton(onClick = { onQueryChange("") }) { Icon(Icons.Rounded.Close, "Clear search") }
            }
        },
    )
}

@Composable
private fun searchStyle(): TextStyle = MaterialTheme.typography.bodyLarge

/**
 * Where the text in [field] ends, in the root. The `Composer` keeps its caret to itself, so this lays the text
 * out once more with the measures of the `Composer`, and takes for granted that the writing goes on at its end.
 */
@Composable
private fun caretIn(field: Rect, text: String, isSearching: Boolean): Offset? {
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val base = MaterialTheme.typography.bodyLarge
    val searching = searchStyle()
    return remember(field, text, isSearching, density, base) {
        if (field.isEmpty) return@remember null
        with(density) {
            if (isSearching) {
                val width = measurer.measure(text, searching, softWrap = false).size.width
                return@with Offset((field.left + width).coerceAtMost(field.right), field.center.y)
            }
            val inset = 24.dp.toPx()
            val line = measurer.measure(text, base.copy(fontSize = 18.sp, letterSpacing = 0.sp), softWrap = false)
            if (line.size.width <= field.width - inset - 76.dp.toPx()) {
                return@with Offset(field.left + inset + line.size.width, field.center.y)
            }
            val lines = measurer.measure(
                text = text,
                style = base.copy(fontSize = 16.sp, lineHeight = 20.sp, letterSpacing = 0.sp),
                constraints = Constraints(maxWidth = (field.width - 2 * inset).toInt().coerceAtLeast(0)),
            )
            val end = lines.getCursorRect(text.length)
            Offset(field.left + inset + end.left, field.bottom - 80.dp.toPx() - end.height / 2)
        }
    }
}

private val Ideas = listOf(
    "What’s on my calendar today?" to Icons.Rounded.CalendarToday,
    "Next train to the office" to Icons.Rounded.Train,
    "Back up the photos" to Icons.Rounded.PhotoLibrary,
)

private val MIN_MASCOT = 72.dp
private val MAX_MASCOT = 216.dp
