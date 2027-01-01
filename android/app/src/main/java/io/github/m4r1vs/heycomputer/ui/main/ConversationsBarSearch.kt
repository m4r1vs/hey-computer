package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.progressSemantics
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.clearText
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalRippleConfiguration
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RippleConfiguration
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.launch

/**
 * The search, as an icon and as the bar that this icon becomes. It lies over the whole row, but only what it
 * shows can be touched.
 */
@Composable
internal fun SearchField(
    state: ConversationsBarState,
    isLoading: Boolean,
    onOpen: () -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme
    val keyboard = LocalSoftwareKeyboardController.current
    val isOpen = state.isSearching
    val interaction = remember { MutableInteractionSource() }
    val isPressed by interaction.collectIsPressedAsState()
    val isGrown by remember(state) { derivedStateOf { state.progress > 0.02f } }
    // The circle is there as soon as the finger is, before it is clear that this is a tap.
    val isContained = isPressed || isOpen || isGrown
    val size by animateFloatAsState(if (isContained) 1f else 0.6f, motion.fastSpatialSpec(), label = "size")
    val fill by animateFloatAsState(if (isContained) 1f else 0f, motion.fastEffectsSpec(), label = "fill")
    val wave = rememberEdgeWave(isLoading)
    val container = remember { Path() }
    val line = remember { Path() }

    // The text is as wide as it will be in the end from the start: the bar uncovers it, so that nothing is laid
    // out anew on the way.
    Layout(
        modifier = modifier
            .fillMaxWidth()
            .height(BAR_ROW)
            .then(
                if (isLoading) {
                    Modifier.progressSemantics().semantics { contentDescription = SharedCopy.shared.list.searching }
                } else {
                    Modifier
                },
            )
            .drawWithContent {
                val progress = state.progress
                val bounds = searchBounds(progress, this.size.width)
                val shown = if (progress > 0f) bounds else Rect(bounds.center, bounds.width / 2 * size)
                wave.trace(container, shown, this)
                drawPath(container, colors.surfaceContainerHigh, alpha = fill.coerceIn(0f, 1f))
                clipPath(container) { this@drawWithContent.drawContent() }
                if (wave.alpha.value > 0f) {
                    wave.traceLine(line, shown, this)
                    drawPath(
                        path = line,
                        color = colors.primary,
                        alpha = wave.alpha.value.coerceIn(0f, 1f) * part(progress, 0.6f, 1f),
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
                        contentDescription = if (isOpen) SharedCopy.shared.action.close else SharedCopy.shared.list.search
                    },
                ) {
                    SearchToBack({ state.progress }, colors.onSurfaceVariant)
                }
            }
            BasicTextField(
                state = state.textField,
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onSurface),
                cursorBrush = SolidColor(colors.primary),
                lineLimits = TextFieldLineLimits.SingleLine,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                onKeyboardAction = { keyboard?.hide() },
                onTextLayout = { state.writtenText = it },
                modifier = Modifier
                    .focusRequester(state.focus)
                    // Read from the state and not from this composition: it is true within the tap that opens the
                    // bar already, so that the keyboard starts with it.
                    .focusProperties { canFocus = state.isSearching }
                    .then(
                        if (isOpen) {
                            Modifier.semantics { contentDescription = SharedCopy.shared.list.search }
                        } else {
                            Modifier.clearAndSetSemantics {}
                        },
                    ),
                decorator = { text ->
                    Box(contentAlignment = Alignment.CenterStart) {
                        if (state.textField.text.isEmpty()) {
                            Text(
                                text = SharedCopy.shared.list.search,
                                style = MaterialTheme.typography.bodyLarge,
                                color = colors.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.clearAndSetSemantics {},
                            )
                        }
                        Box(Modifier.onGloballyPositioned { state.writtenPlace = it }) { text() }
                    }
                },
            )
            Box(contentAlignment = Alignment.Center) {
                AnimatedVisibility(
                    visible = isOpen && state.textField.text.isNotEmpty(),
                    enter = scaleIn(motion.fastSpatialSpec(), initialScale = 0.4f) + fadeIn(motion.fastEffectsSpec()),
                    exit = scaleOut(motion.fastSpatialSpec(), targetScale = 0.4f) + fadeOut(motion.fastEffectsSpec()),
                ) {
                    IconButton(
                        onClick = {
                            state.textField.clearText()
                            state.focus.requestFocus()
                            keyboard?.show()
                        },
                    ) {
                        Icon(Icons.Rounded.Close, contentDescription = SharedCopy.shared.list.clearSearch, tint = colors.onSurfaceVariant)
                    }
                }
            }
        },
    ) { measurables, constraints ->
        val width = constraints.maxWidth
        val target = BAR_BUTTON.roundToPx()
        val textWidth = width - 2 * (SEARCH_MARGIN + BAR_END + BAR_BUTTON + TEXT_GAP).roundToPx()
        val button = measurables[0].measure(Constraints.fixed(target, target))
        val text = measurables[1].measure(Constraints.fixed(textWidth.coerceAtLeast(0), SEARCH_HEIGHT.roundToPx()))
        val clear = measurables[2].measure(Constraints.fixed(target, target))
        layout(width, constraints.maxHeight) {
            val progress = state.progress
            val bounds = searchBounds(progress, width.toFloat())
            val lead = bounds.left + lerp(bounds.width / 2, SEARCH_HEIGHT.toPx() / 2, part(progress, 0f, 0.4f))
            val top = (constraints.maxHeight - target) / 2
            button.place((lead - target / 2).roundToInt(), top)
            // Last in, first out.
            val arrived = part(progress, 0.62f, 0.98f)
            val textLeft = (lead + target / 2 + (TEXT_GAP + 16.dp * (1f - arrived)).toPx()).roundToInt()
            text.placeWithLayer(
                // Invisible is not untouchable: at rest it would lie over the settings and take their taps.
                x = if (arrived > 0f) textLeft else width,
                y = (constraints.maxHeight - text.height) / 2,
            ) { alpha = arrived }
            if (arrived > 0f) {
                clear.placeWithLayer((bounds.right - SEARCH_HEIGHT.toPx() / 2 - target / 2).roundToInt(), top) {
                    alpha = arrived
                }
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

    private fun follow(path: Path, bar: Rect, density: Density, from: Float, to: Float, inset: Float) =
        with(density) {
            val steps = ((to - from) * (bar.width + bar.height) / STEP.toPx()).roundToInt().coerceAtLeast(1)
            for (i in 0..steps) {
                val point = edgePoint(
                    bar = bar,
                    way = lerp(from, to, i / steps.toFloat()),
                    inset = inset,
                    height = HEIGHT.toPx() * swell.value,
                    wavelength = LENGTH.toPx(),
                    phase = phase,
                )
                if (i == 0) path.moveTo(point.x, point.y) else path.lineTo(point.x, point.y)
            }
        }

    companion object {
        val LINE = 3.dp
        private val HEIGHT = 2.5.dp
        private val LENGTH = 36.dp
        private val STEP = 2.dp
        private const val LINE_ENDS = 0.06f
        const val WAVES_PER_SECOND = 1.4f
    }
}

@Composable
private fun rememberEdgeWave(isLoading: Boolean): EdgeWave {
    val wave = remember { EdgeWave() }
    val motion = MaterialTheme.motionScheme
    LaunchedEffect(isLoading) {
        if (!isLoading && wave.alpha.value == 0f) return@LaunchedEffect
        // Without animations there is still a line, but a flat one that does not move.
        val canMove = currentCoroutineContext()[MotionDurationScale]?.scaleFactor != 0f
        val flow = launch {
            if (!canMove) return@launch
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
            if (canMove) wave.swell.animateTo(1f, motion.defaultSpatialSpec())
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

private val TEXT_GAP = 4.dp
private const val HEAD_STEPS = 16
