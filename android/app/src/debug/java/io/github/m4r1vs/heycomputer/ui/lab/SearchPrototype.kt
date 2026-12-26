package io.github.m4r1vs.heycomputer.ui.lab

import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsDraggedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalRippleConfiguration
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RippleConfiguration
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.ToggleButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.coerceAtLeast
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.composer.Composer
import io.github.m4r1vs.heycomputer.ui.main.filterActiveThreads
import io.github.m4r1vs.heycomputer.ui.main.filterHistoryItems
import io.github.m4r1vs.heycomputer.ui.main.label
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Search that grows out of its icon.
 *
 * One number says how far the search is open. A spring drives it after a tap, the finger during a back
 * gesture. The bar's bounds and everything that makes room for it are computed from that number while
 * laying out and drawing, so the bar can be stopped, held and reversed anywhere, and it is one text field
 * from beginning to end.
 *
 * The list stays where it is. Search narrows it instead of replacing it.
 */
@Composable
internal fun SearchPrototype(state: String) {
    val motion = MaterialTheme.motionScheme
    val scope = rememberCoroutineScope()
    val keyboard = LocalSoftwareKeyboardController.current
    val focusManager = LocalFocusManager.current
    val fieldFocus = remember { FocusRequester() }
    val field = rememberTextFieldState()
    val listState = rememberLazyListState()

    var isSearching by remember { mutableStateOf(false) }
    val open = remember { Animatable(0f) }
    // What the finger was doing when it let go, so that the spring carries on from there.
    var releaseVelocity by remember { mutableFloatStateOf(0f) }

    var filter by remember { mutableStateOf<Filter?>(null) }
    // A closing bar still shows its text, but no longer filters by it.
    val query = if (isSearching) field.text.toString().trim() else ""
    val activeFilter = if (isSearching) filter else null

    // Older conversations are only on the server. It has answered for [answeredQuery].
    var fromServer by remember { mutableStateOf(emptyList<HistoryItem>()) }
    var answeredQuery by remember { mutableStateOf("") }
    val isLoading = query.isNotEmpty() && query != answeredQuery
    LaunchedEffect(query) {
        if (query.isEmpty()) {
            answeredQuery = ""
            fromServer = emptyList()
        } else {
            delay(SERVER_MS)
            fromServer = (fromServer + filterHistoryItems(SearchData.older, query)).distinctBy { it.id }
            answeredQuery = query
        }
    }

    fun openSearch() {
        field.clearText()
        filter = null
        releaseVelocity = 0f
        isSearching = true
        fieldFocus.requestFocus()
        keyboard?.show()
    }

    fun closeSearch(velocity: Float = 0f) {
        releaseVelocity = velocity
        isSearching = false
        keyboard?.hide()
        focusManager.clearFocus()
    }

    LaunchedEffect(isSearching) {
        if (isSearching) launch { listState.animateScrollToItem(0) }
        val velocity = if (releaseVelocity != 0f) releaseVelocity else open.velocity
        if (isSearching) {
            // It changes the whole screen, and the keyboard comes up with it.
            open.animateTo(1f, motion.slowSpatialSpec(), velocity)
        } else {
            open.animateTo(0f, motion.defaultSpatialSpec(), velocity)
            field.clearText()
            filter = null
        }
    }

    PredictiveBackHandler(enabled = isSearching) { events ->
        val start = open.value
        var last = start
        var lastNanos = 0L
        var velocity = 0f
        try {
            events.collect { event ->
                val value = start * (1f - PULL * BackGesture.transform(event.progress))
                val now = System.nanoTime()
                if (lastNanos != 0L && now > lastNanos) velocity = (value - last) * 1e9f / (now - lastNanos)
                last = value
                lastNanos = now
                open.snapTo(value)
            }
            closeSearch(velocity.coerceIn(-MAX_VELOCITY, 0f))
        } catch (e: CancellationException) {
            // This coroutine is cancelled as well, so the way back needs another one.
            scope.launch { open.animateTo(1f, motion.defaultSpatialSpec()) }
            throw e
        }
    }

    val isDragged by listState.interactionSource.collectIsDraggedAsState()
    LaunchedEffect(isDragged) { if (isDragged && isSearching) keyboard?.hide() }
    LaunchedEffect(query, activeFilter) { if (isSearching) listState.animateScrollToItem(0) }

    val active = filterActiveThreads(LabData.active, query).filter { activeFilter?.shows(it) ?: true }
    val pool = if (query.isEmpty()) SearchData.recent else SearchData.recent + fromServer
    val history = filterHistoryItems(pool, query).filter { activeFilter?.shows(it) ?: true }
    val progress = { open.value }

    Box(Modifier.fillMaxSize()) {
        Results(
            listState = listState,
            active = active,
            history = history,
            words = remember(query) { query.split(' ').filter(String::isNotBlank) },
            isAnswered = !isLoading,
            header = {
                Header(
                    progress = progress,
                    isSearching = isSearching,
                    filter = filter,
                    onFilter = { filter = it },
                )
            },
        )
        Dock(progress, isSearching, Modifier.align(Alignment.BottomCenter))
        TopRow(
            progress = progress,
            isScrolled = remember {
                derivedStateOf { listState.firstVisibleItemIndex > 0 || listState.firstVisibleItemScrollOffset > 120 }
            }.value,
        )
        SearchBar(
            progress = progress,
            isOpen = isSearching,
            takesFocus = { isSearching },
            isLoading = isLoading,
            field = field,
            focus = fieldFocus,
            onOpen = ::openSearch,
            onClose = { closeSearch() },
            onClear = {
                field.clearText()
                fieldFocus.requestFocus()
                keyboard?.show()
            },
            onSearch = { keyboard?.hide() },
        )
    }
}

// ---- The bar ----

/** Where the bar is: a circle around the icon at 0, a pill across the screen at 1. */
private fun Density.barBounds(progress: Float, width: Float): Rect {
    val middle = ROW_HEIGHT.toPx() / 2
    val icon = width - ICON_FROM_END.toPx()
    val radius = ICON_CONTAINER.toPx() / 2
    if (progress <= 0f) {
        // The spring swings past the icon. The circle gives a little, instead of becoming an ellipse.
        val squeezed = radius * (1f + progress * SQUEEZE).coerceIn(0.8f, 1f)
        return Rect(Offset(icon, middle), squeezed)
    }
    val left = lerp(icon - radius, BAR_MARGIN.toPx(), progress)
    val right = lerp(icon + radius, width - BAR_MARGIN.toPx(), progress)
    // It is a full-height drop early on, and stretches from then on.
    val height = lerp(ICON_CONTAINER.toPx(), BAR_HEIGHT.toPx(), part(progress, 0f, 0.4f))
    return Rect(left, middle - height / 2, maxOf(right, left + height), middle + height / 2)
}

@Composable
private fun SearchBar(
    progress: () -> Float,
    isOpen: Boolean,
    /** As [isOpen], but already true within the tap that opens it, so that the keyboard starts with the bar. */
    takesFocus: () -> Boolean,
    isLoading: Boolean,
    field: TextFieldState,
    focus: FocusRequester,
    onOpen: () -> Unit,
    onClose: () -> Unit,
    onClear: () -> Unit,
    onSearch: () -> Unit,
) {
    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme
    val interaction = remember { MutableInteractionSource() }
    val isPressed by interaction.collectIsPressedAsState()
    val isMoving by remember { derivedStateOf { progress() > 0.02f } }
    // The circle is there as soon as the finger is, before it is clear that this is a tap.
    val isContained = isPressed || isOpen || isMoving
    val size by animateFloatAsState(if (isContained) 1f else 0.6f, motion.fastSpatialSpec(), label = "size")
    val fill by animateFloatAsState(if (isContained) 1f else 0f, motion.fastEffectsSpec(), label = "fill")
    val wave = rememberEdgeWave(isLoading)
    val container = remember { Path() }
    val line = remember { Path() }

    // The text field is as wide as it will be in the end from the start: the bar uncovers it, so that
    // nothing is laid out anew on the way.
    Layout(
        modifier = Modifier
            .statusBarsPadding()
            .fillMaxWidth()
            .height(ROW_HEIGHT)
            .drawWithContent {
                val bounds = barBounds(progress(), this.size.width)
                val shown = if (progress() > 0f) bounds else Rect(bounds.center, bounds.width / 2 * size)
                wave.trace(container, shown, this)
                drawPath(container, colors.surfaceContainerHigh, alpha = fill)
                clipPath(container) { this@drawWithContent.drawContent() }
                if (wave.alpha.value > 0f) {
                    wave.traceLine(line, shown, this)
                    drawPath(
                        path = line,
                        color = colors.primary,
                        alpha = wave.alpha.value.coerceIn(0f, 1f) * part(progress(), 0.6f, 1f),
                        style = Stroke(EdgeWave.LINE.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round),
                    )
                }
            },
        content = {
            // The circle that becomes the bar answers the press already. A ripple would travel along with it.
            CompositionLocalProvider(LocalRippleConfiguration provides if (isOpen) RippleConfiguration() else null) {
                IconButton(
                    onClick = if (isOpen) onClose else onOpen,
                    interactionSource = interaction,
                    modifier = Modifier.semantics {
                        contentDescription = if (isOpen) "Close search" else "Search conversations"
                    },
                ) {
                    SearchToBack(progress, colors.onSurfaceVariant)
                }
            }
            BasicTextField(
                state = field,
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onSurface),
                cursorBrush = SolidColor(colors.primary),
                lineLimits = TextFieldLineLimits.SingleLine,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                onKeyboardAction = { onSearch() },
                modifier = Modifier
                    .focusRequester(focus)
                    .focusProperties { canFocus = takesFocus() }
                    .then(if (isOpen) Modifier else Modifier.clearAndSetSemantics {}),
                decorator = { text ->
                    Box(contentAlignment = Alignment.CenterStart) {
                        if (field.text.isEmpty()) {
                            Text(
                                text = HINT,
                                style = MaterialTheme.typography.bodyLarge,
                                color = colors.onSurfaceVariant,
                                maxLines = 1,
                            )
                        }
                        text()
                    }
                },
            )
            Box(contentAlignment = Alignment.Center) {
                AnimatedVisibility(
                    visible = isOpen && field.text.isNotEmpty(),
                    enter = scaleIn(motion.fastSpatialSpec(), initialScale = 0.4f) + fadeIn(motion.fastEffectsSpec()),
                    exit = scaleOut(motion.fastSpatialSpec(), targetScale = 0.4f) + fadeOut(motion.fastEffectsSpec()),
                ) {
                    IconButton(onClick = onClear) {
                        Icon(Icons.Rounded.Close, contentDescription = "Clear search", tint = colors.onSurfaceVariant)
                    }
                }
            }
        },
    ) { measurables, constraints ->
        val width = constraints.maxWidth
        val target = TARGET.roundToPx()
        val textWidth = width - 2 * (BAR_MARGIN + BAR_END + TARGET + TEXT_GAP).roundToPx()
        val button = measurables[0].measure(Constraints.fixed(target, target))
        val text = measurables[1].measure(Constraints.fixed(textWidth, BAR_HEIGHT.roundToPx()))
        val clear = measurables[2].measure(Constraints.fixed(target, target))
        layout(width, constraints.maxHeight) {
            val now = progress()
            val bounds = barBounds(now, width.toFloat())
            val lead = bounds.left + lerp(bounds.width / 2, BAR_HEIGHT.toPx() / 2, part(now, 0f, 0.4f))
            val top = (constraints.maxHeight - target) / 2
            button.place((lead - target / 2).roundToInt(), top)
            // Last in, first out.
            val arrived = part(now, 0.62f, 0.98f)
            val textLeft = (lead + target / 2 + (TEXT_GAP + 16.dp * (1f - arrived)).toPx()).roundToInt()
            text.placeWithLayer(
                // Invisible is not untouchable: at rest it would lie over the settings and take their taps.
                x = if (arrived > 0f) textLeft else width,
                y = (constraints.maxHeight - text.height) / 2,
            ) { alpha = arrived }
            clear.placeWithLayer((bounds.right - BAR_HEIGHT.toPx() / 2 - target / 2).roundToInt(), top) {
                alpha = arrived
            }
        }
    }
}

/**
 * The magnifier, whose ring opens and unbends into the head of the back arrow, while the handle grows
 * into its shaft. Both are drawn along one axis, which turns from the diagonal to the horizontal.
 */
@Composable
private fun SearchToBack(progress: () -> Float, color: Color) {
    val path = remember { Path() }
    Box(
        Modifier
            .padding(12.dp)
            .fillMaxSize()
            .drawBehind {
                val unit = size.width / 24f
                val change = part(progress(), 0.35f, 0.9f)
                path.rewind()
                for (side in intArrayOf(-1, 1)) {
                    for (step in 0..HEAD_STEPS) {
                        // From where the ring meets the handle, around it, to its far side.
                        val way = step / HEAD_STEPS.toFloat()
                        val angle = PI.toFloat() * way
                        val x = lerp(-3.54f + 5.5f * cos(angle), lerp(-0.7f, -7f, way), change)
                        val y = side * lerp(5.5f * sin(angle), lerp(6.3f, 0f, way), change)
                        if (step == 0) path.moveTo(x * unit, y * unit) else path.lineTo(x * unit, y * unit)
                    }
                }
                path.moveTo(lerp(1.96f, -7f, change) * unit, 0f)
                path.lineTo(lerp(10.2f, 7f, change) * unit, 0f)
                path.translate(center)
                rotate(45f * (1f - change)) {
                    drawPath(path, color, style = Stroke(2f * unit, cap = StrokeCap.Round, join = StrokeJoin.Round))
                }
            },
    )
}

/** The lower edge of the bar, which ripples while the server is searching. */
private class EdgeWave {
    /** The height of the wave. It rings around 0 when it settles, as its spring does. */
    val swell = Animatable(0f, visibilityThreshold = 0.04f)
    val alpha = Animatable(0f)

    /** How much of the edge the line has reached, from its middle. */
    val reach = Animatable(0f)
    var phase by mutableFloatStateOf(0f)

    fun trace(path: Path, bar: Rect, density: Density) {
        path.rewind()
        if (swell.value == 0f) {
            path.addRoundRect(RoundRect(bar, CornerRadius(bar.height / 2)))
            return
        }
        follow(path, bar, density, 0f, 1f, inset = 0f)
        path.arcTo(Rect(bar.right - bar.height, bar.top, bar.right, bar.bottom), 0f, -90f, false)
        path.arcTo(Rect(bar.left, bar.top, bar.left + bar.height, bar.bottom), 270f, -90f, false)
        path.close()
    }

    fun traceLine(path: Path, bar: Rect, density: Density) {
        path.rewind()
        val half = (0.5f - LINE_ENDS) * reach.value.coerceIn(0f, 1f)
        if (half > 0f) follow(path, bar, density, 0.5f - half, 0.5f + half, with(density) { LINE.toPx() / 2 })
    }

    /** Along the lower half of the pill, from the middle of its left end to that of its right one. */
    private fun follow(path: Path, bar: Rect, density: Density, from: Float, to: Float, inset: Float) {
        val radius = bar.height / 2
        val bend = PI.toFloat() / 2 * radius
        val straight = bar.width - 2 * radius
        val length = 2 * bend + straight
        val step = with(density) { 2.dp.toPx() }
        val height = with(density) { HEIGHT.toPx() } * swell.value
        val wavelength = with(density) { LENGTH.toPx() }
        val steps = ((to - from) * length / step).roundToInt().coerceAtLeast(1)
        for (i in 0..steps) {
            val s = length * lerp(from, to, i / steps.toFloat())
            // Calm at both ends, where it joins the upper half.
            val shore = part(minOf(s, length - s), bend * 0.6f, bend * 2f)
            val out = radius - inset + height * shore * sin(2 * PI.toFloat() * (s / wavelength - phase))
            val x: Float
            val y: Float
            when {
                s < bend -> {
                    x = bar.left + radius - out * cos(s / radius)
                    y = bar.center.y + out * sin(s / radius)
                }
                s <= bend + straight -> {
                    x = bar.left + radius + (s - bend)
                    y = bar.center.y + out
                }
                else -> {
                    val angle = (length - s) / radius
                    x = bar.right - radius + out * cos(angle)
                    y = bar.center.y + out * sin(angle)
                }
            }
            if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
        }
    }

    companion object {
        val LINE = 3.dp
        val HEIGHT = 2.5.dp
        val LENGTH = 36.dp
        const val LINE_ENDS = 0.06f
        const val WAVES_PER_SECOND = 1.4f
    }
}

@Composable
private fun rememberEdgeWave(isLoading: Boolean): EdgeWave {
    val wave = remember { EdgeWave() }
    val motion = MaterialTheme.motionScheme
    LaunchedEffect(isLoading) {
        if (!isLoading && wave.alpha.value == 0f) return@LaunchedEffect
        val flow = launch {
            var last = withFrameNanos { it }
            while (true) {
                withFrameNanos {
                    wave.phase = (wave.phase + (it - last) / 1e9f * EdgeWave.WAVES_PER_SECOND) % 1f
                    last = it
                }
            }
        }
        if (isLoading) {
            launch { wave.alpha.animateTo(1f, motion.fastEffectsSpec()) }
            launch { wave.reach.animateTo(1f, motion.defaultSpatialSpec()) }
            wave.swell.animateTo(1f, motion.defaultSpatialSpec())
        } else {
            // First flat, then gone.
            wave.swell.animateTo(0f, motion.defaultSpatialSpec())
            wave.alpha.animateTo(0f, motion.defaultEffectsSpec())
            wave.reach.snapTo(0f)
            flow.cancel()
        }
    }
    return wave
}

// ---- What makes room for it ----

/** What the bar covers: the small title of a scrolled list, and the settings, which it pushes aside. */
@Composable
private fun TopRow(progress: () -> Float, isScrolled: Boolean) {
    val background = MaterialTheme.colorScheme.surface
    val small by animateFloatAsState(
        if (isScrolled) 1f else 0f,
        MaterialTheme.motionScheme.defaultEffectsSpec(),
        label = "small title",
    )
    val isOut by remember { derivedStateOf { progress() > 0.3f } }
    val density = LocalDensity.current
    Box(
        Modifier
            .fillMaxWidth()
            // Rows that scroll below the bar cannot be tapped through it.
            .pointerInput(Unit) {}
            .drawBehind {
                drawRect(background)
                val fade = 12.dp.toPx()
                drawRect(
                    Brush.verticalGradient(listOf(background, Color.Transparent), size.height, size.height + fade),
                    topLeft = Offset(0f, size.height),
                    size = size.copy(height = fade),
                )
            }
            .statusBarsPadding()
            .height(ROW_HEIGHT),
    ) {
        Text(
            text = SharedCopy.shared.sections.conversations,
            style = LabType.headline,
            modifier = Modifier
                .align(Alignment.CenterStart)
                .padding(start = 16.dp)
                .graphicsLayer { alpha = small * (1f - part(progress(), 0f, 0.4f)) }
                .clearAndSetSemantics {},
        )
        IconButton(
            onClick = {},
            enabled = !isOut,
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = 4.dp)
                .graphicsLayer {
                    // As far as the end of the bar moves, which so seems to push it.
                    translationX = with(density) { (ICON_FROM_END + ICON_CONTAINER / 2 - BAR_MARGIN).toPx() } *
                        progress().coerceAtLeast(0f)
                    alpha = 1f - part(progress(), 0f, 0.35f)
                }
                .then(if (isOut) Modifier.clearAndSetSemantics {} else Modifier),
        ) {
            Icon(
                Icons.Rounded.Settings,
                contentDescription = "Setup",
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/** The title, or the filters in its place. They are equally high, so the list below stands still. */
@Composable
private fun Header(progress: () -> Float, isSearching: Boolean, filter: Filter?, onFilter: (Filter?) -> Unit) {
    Box(Modifier.fillMaxWidth().height(HEADER_HEIGHT), contentAlignment = Alignment.CenterStart) {
        Text(
            text = SharedCopy.shared.sections.conversations,
            style = LabType.screen,
            maxLines = 1,
            modifier = Modifier
                .graphicsLayer {
                    val gone = part(progress(), 0.25f, 0.55f)
                    alpha = 1f - gone
                    translationY = -20.dp.toPx() * gone
                }
                .then(if (isSearching) Modifier.clearAndSetSemantics {} else Modifier.semantics { heading() }),
        )
        Filters(progress, isSearching, filter, onFilter)
    }
}

/** What typing cannot ask for: the search looks at the words of a conversation, not at its state. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Filters(progress: () -> Float, isSearching: Boolean, filter: Filter?, onFilter: (Filter?) -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .then(if (isSearching) Modifier else Modifier.clearAndSetSemantics {}),
        horizontalArrangement = Arrangement.spacedBy(ButtonGroupDefaults.ConnectedSpaceBetween),
    ) {
        Filter.entries.forEachIndexed { index, entry ->
            ToggleButton(
                checked = filter == entry,
                // Not disabled while it closes, which would turn all three grey before they are gone.
                onCheckedChange = { if (isSearching) onFilter(entry.takeIf { _ -> it }) },
                shapes = when (index) {
                    0 -> ButtonGroupDefaults.connectedLeadingButtonShapes()
                    Filter.entries.lastIndex -> ButtonGroupDefaults.connectedTrailingButtonShapes()
                    else -> ButtonGroupDefaults.connectedMiddleButtonShapes()
                },
                contentPadding = PaddingValues(horizontal = 12.dp),
                modifier = Modifier
                    .weight(entry.weight)
                    .graphicsLayer {
                        val start = 0.5f + 0.08f * (Filter.entries.lastIndex - index)
                        val arrived = part(progress(), start, start + 0.34f)
                        alpha = arrived
                        translationY = 16.dp.toPx() * (1f - arrived)
                    },
            ) {
                Text(entry.label, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** The input bar of the app leaves downwards while the search opens, and the keyboard takes its place. */
@Composable
private fun Dock(progress: () -> Float, isSearching: Boolean, modifier: Modifier = Modifier) {
    val background = MaterialTheme.colorScheme.surface
    var draft by remember { mutableStateOf("") }
    var isFocused by remember { mutableStateOf(false) }
    Box(
        modifier
            .fillMaxWidth()
            .graphicsLayer { translationY = size.height * progress().coerceIn(0f, 1f) }
            .drawBehind {
                drawRect(Brush.verticalGradient(listOf(Color.Transparent, background), endY = 40.dp.toPx()))
            }
            .then(if (isFocused) Modifier.imePadding() else Modifier)
            .navigationBarsPadding()
            .padding(horizontal = 12.dp, vertical = 8.dp)
            .onFocusChanged { isFocused = it.hasFocus }
            .focusProperties { canFocus = !isSearching }
            .then(if (isSearching) Modifier.clearAndSetSemantics {} else Modifier),
    ) {
        Composer(
            text = draft,
            onTextChange = { draft = it },
            placeholder = SharedCopy.shared.ask.placeholder,
            onSend = { draft = "" },
            onDictate = {},
        )
    }
}

// ---- The list ----

@Composable
private fun Results(
    listState: LazyListState,
    active: List<HistoryActiveThread>,
    history: List<HistoryItem>,
    words: List<String>,
    isAnswered: Boolean,
    header: @Composable () -> Unit,
) {
    val status = WindowInsets.statusBars.asPaddingValues()
    val navigation = WindowInsets.navigationBars.asPaddingValues()
    val ime = WindowInsets.ime.asPaddingValues()
    LazyColumn(
        state = listState,
        modifier = Modifier.fillMaxSize(),
        contentPadding = remember(status, navigation, ime) { ListPadding(status, navigation, ime) },
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        item(key = "header") { header() }
        if (active.isNotEmpty()) {
            item(key = "active") {
                GroupTitle(SharedCopy.shared.sections.activeConversations, active.size, moving())
            }
            itemsIndexed(active, key = { _, it -> "active-${it.id}" }) { index, thread ->
                Segment(isFirst = index == 0, isLast = index == active.lastIndex, modifier = moving()) {
                    ActiveRow(thread, words)
                }
            }
        }
        if (history.isNotEmpty()) {
            item(key = "history") { GroupTitle("History", history.size, moving()) }
            itemsIndexed(history, key = { _, it -> "history-${it.id}" }) { index, item ->
                Segment(isFirst = index == 0, isLast = index == history.lastIndex, modifier = moving()) {
                    HistoryRow(item, words)
                }
            }
        }
        if (active.isEmpty() && history.isEmpty() && isAnswered) {
            item(key = "nothing") {
                Text(
                    text = "No matching conversations",
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    modifier = moving()
                        .fillMaxWidth()
                        .padding(vertical = 40.dp)
                        .semantics { liveRegion = LiveRegionMode.Polite },
                )
            }
        }
    }
}

/** Read while the list is laid out, so that the moving keyboard does not recompose it in each frame. */
private class ListPadding(
    private val status: PaddingValues,
    private val navigation: PaddingValues,
    private val ime: PaddingValues,
) : PaddingValues {
    override fun calculateLeftPadding(layoutDirection: LayoutDirection): Dp = 16.dp
    override fun calculateRightPadding(layoutDirection: LayoutDirection): Dp = 16.dp
    override fun calculateTopPadding(): Dp = status.calculateTopPadding() + ROW_HEIGHT
    override fun calculateBottomPadding(): Dp =
        maxOf(ime.calculateBottomPadding(), navigation.calculateBottomPadding() + DOCK_HEIGHT) + 16.dp
}

@Composable
private fun LazyItemScope.moving(): Modifier {
    val motion = MaterialTheme.motionScheme
    return Modifier.animateItem(
        // Slower than the way out: where one row takes the place of another, both texts would show at once.
        fadeInSpec = motion.slowEffectsSpec(),
        placementSpec = motion.defaultSpatialSpec(),
        // Out of the way before the rows below it arrive.
        fadeOutSpec = motion.fastEffectsSpec(),
    )
}

@Composable
private fun GroupTitle(title: String, count: Int, modifier: Modifier) {
    Row(
        modifier = modifier.fillMaxWidth().padding(top = 14.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = title,
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.semantics { heading() },
        )
        Surface(shape = CircleShape, color = MaterialTheme.colorScheme.surfaceContainerHighest) {
            Text(
                text = count.toString(),
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
            )
        }
    }
}

/** One row of a group. The large corners go to whichever rows are first and last now. */
@Composable
private fun Segment(isFirst: Boolean, isLast: Boolean, modifier: Modifier, content: @Composable () -> Unit) {
    val interaction = remember { MutableInteractionSource() }
    val isPressed by interaction.collectIsPressedAsState()
    val spec = MaterialTheme.motionScheme.fastSpatialSpec<Dp>()
    val top by animateDpAsState(if (isFirst || isPressed) OUTER_CORNER else INNER_CORNER, spec, label = "top")
    val bottom by animateDpAsState(if (isLast || isPressed) OUTER_CORNER else INNER_CORNER, spec, label = "bottom")
    val above = top.coerceAtLeast(0.dp)
    val below = bottom.coerceAtLeast(0.dp)
    Surface(
        onClick = {},
        interactionSource = interaction,
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(above, above, below, below),
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        Column(
            modifier = Modifier.heightIn(min = 72.dp).padding(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically),
        ) {
            content()
        }
    }
}

@Composable
private fun ActiveRow(thread: HistoryActiveThread, words: List<String>) {
    val colors = MaterialTheme.colorScheme
    val (container, content) = when (thread.status) {
        TurnStatus.NEEDS_ATTENTION -> colors.tertiaryContainer to colors.onTertiaryContainer
        TurnStatus.RUNNING -> colors.primaryContainer to colors.onPrimaryContainer
        else -> colors.surfaceContainerHighest to colors.onSurfaceVariant
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f)) {
            Surface(shape = CircleShape, color = container) {
                Text(
                    text = thread.status.label,
                    style = MaterialTheme.typography.labelSmall,
                    color = content,
                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                )
            }
        }
        val seconds = thread.elapsedSecs
        Aside(if (seconds < 60) "${seconds}s" else "${seconds / 60}m ${(seconds % 60).toString().padStart(2, '0')}s")
    }
    RowTitle(thread.title, words)
    val detail = detail(
        words = words,
        title = thread.title,
        usual = thread.pendingQuestion?.question ?: thread.latestStatus.orEmpty(),
        others = listOf(thread.pendingQuestion?.question, thread.latestStatus, thread.request),
    )
    if (detail.isNotEmpty()) RowDetail(detail, words)
}

@Composable
private fun HistoryRow(item: HistoryItem, words: List<String>) {
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.weight(1f)) { RowTitle(item.title, words) }
        Aside(item.relativeTime, Modifier.padding(top = 4.dp))
    }
    RowDetail(
        text = detail(
            words = words,
            title = item.title,
            usual = item.answerPreview.ifBlank { item.errorPreview ?: item.requestPreview },
            others = listOf(item.requestPreview, item.answerPreview, item.errorPreview),
        ),
        words = words,
    )
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun RowTitle(text: String, words: List<String>) {
    Text(
        text = marked(text, words),
        style = MaterialTheme.typography.titleMedium,
        color = MaterialTheme.colorScheme.onSurface,
        maxLines = 2,
        overflow = TextOverflow.Ellipsis,
    )
}

@Composable
private fun RowDetail(text: String, words: List<String>) {
    Text(
        text = marked(text, words),
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

@Composable
private fun Aside(text: String, modifier: Modifier = Modifier) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelSmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = modifier,
    )
}

/** [text] with each place where one of [words] was found in the emphasized weight and the accent color. */
@Composable
private fun marked(text: String, words: List<String>): AnnotatedString {
    val style = SpanStyle(color = MaterialTheme.colorScheme.primary, fontWeight = FontWeight.Bold)
    return remember(text, words, style) {
        buildAnnotatedString {
            append(text)
            for (word in words) {
                var at = text.indexOf(word, ignoreCase = true)
                while (at >= 0) {
                    addStyle(style, at, at + word.length)
                    at = text.indexOf(word, at + word.length, ignoreCase = true)
                }
            }
        }
    }
}

/**
 * The second line of a row. The search also looks at texts that a row does not show. If the title does not
 * explain why the row is here, this line shows the place that does.
 */
private fun detail(words: List<String>, title: String, usual: String, others: List<String?>): String {
    val missing = words.firstOrNull { !title.contains(it, ignoreCase = true) } ?: return usual
    val found = (listOf(usual) + others.filterNotNull()).firstOrNull { it.contains(missing, ignoreCase = true) }
        ?: return usual
    val at = found.indexOf(missing, ignoreCase = true)
    if (at < EXCERPT_LEAD) return found
    val start = found.indexOf(' ', at - EXCERPT_LEAD).takeIf { it in 0 until at } ?: at
    return "…" + found.substring(start).trimStart()
}

private enum class Filter(val weight: Float) {
    NEEDS_INPUT(1.5f), RUNNING(1f), TODAY(1f);

    val label: String
        get() = when (this) {
            NEEDS_INPUT -> SharedCopy.shared.turn.needsInput
            RUNNING -> TurnStatus.RUNNING.label
            TODAY -> "Today"
        }

    fun shows(thread: HistoryActiveThread): Boolean = when (this) {
        NEEDS_INPUT -> thread.status == TurnStatus.NEEDS_ATTENTION
        RUNNING -> thread.status == TurnStatus.RUNNING
        TODAY -> true
    }

    fun shows(item: HistoryItem): Boolean =
        this == TODAY && ("minute" in item.relativeTime || "hour" in item.relativeTime)
}

/** How far [value] is on the way from [from] to [to], eased at both ends and never beyond them. */
private fun part(value: Float, from: Float, to: Float): Float {
    val way = ((value - from) / (to - from)).coerceIn(0f, 1f)
    return way * way * (3f - 2f * way)
}

private val ROW_HEIGHT = 64.dp
private val HEADER_HEIGHT = 72.dp
private val DOCK_HEIGHT = 96.dp
private val BAR_HEIGHT = 56.dp
private val BAR_MARGIN = 12.dp
private val BAR_END = 4.dp
private val TARGET = 48.dp
private val TEXT_GAP = 4.dp
private val ICON_CONTAINER = 40.dp

/** From the end of the screen to the middle of the search icon, with the settings between them. */
private val ICON_FROM_END = 76.dp
private val OUTER_CORNER = 20.dp
private val INNER_CORNER = 4.dp
private const val HINT = "Search conversations…"
private const val HEAD_STEPS = 16
private const val SQUEEZE = 6f
private const val EXCERPT_LEAD = 24
private const val SERVER_MS = 900L

/** A finger that pulls all the way leaves this much of the way to the spring. */
private const val PULL = 0.68f
private const val MAX_VELOCITY = 12f
/** Follows the finger more evenly than the gesture of [CardStack]: here it is the whole way that it controls. */
private val BackGesture = CubicBezierEasing(0.25f, 0.5f, 0.5f, 1f)

private object SearchData {
    private val pattern = LabData.history.first { it.errorPreview == null }

    private fun item(id: Long, age: String, title: String, answer: String) = pattern.copy(
        id = id,
        conversationId = id,
        turnCount = 1L,
        relativeTime = age,
        title = title,
        requestPreview = title,
        answerPreview = answer,
    )

    /** What the phone has at hand. */
    val recent: List<HistoryItem> = LabData.history.take(2) + listOf(
        item(401L, "5 hours ago", "Paint for the kitchen walls", "Two coats on 31 m² take about 7 litres."),
    ) + LabData.history.drop(2).take(1) + listOf(
        item(402L, "yesterday", "Repack the first-aid kit", "Plasters and the cold pack are missing."),
        item(403L, "yesterday", "Descale the coffee machine", "Done. The descaler is in the kitchen, top left."),
        item(404L, "2 days ago", "Find a train to Hamburg", "The ICE at 17:32 is direct and has seats left."),
    ) + LabData.history.drop(3) + listOf(
        item(405L, "4 days ago", "Make a 10 km training plan", "Three runs a week, one of them slow and long."),
        item(406L, "5 days ago", "Sort the photos from the lake", "Sorted into 4 albums. 38 were blurred."),
        item(407L, "last week", "Which oven fits a 60 cm niche?", "Any built-in one. The kitchen plan says 59.8 cm."),
        item(408L, "last week", "Cancel the gym membership", "The letter is ready. The notice period is one month."),
    )

    /** What only the server still has. */
    val older: List<HistoryItem> = listOf(
        item(501L, "last month", "More kitchen sockets", "He agreed to two more, next to the window."),
        item(502L, "2 months ago", "Kitchen tap below a low window", "One that folds down. Two models are 27 cm high."),
        item(503L, "3 months ago", "Compare the train passes", "The monthly one pays off from 12 rides."),
    )
}
