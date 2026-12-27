package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.neverEqualPolicy
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** What is heard so far, and how loud it is from 0 to 1. */
class ComposerListening(
    val transcript: String,
    val level: () -> Float,
    val onStop: () -> Unit,
    val stopLabel: String = "Stop dictation",
    /** A tap on the transcript. */
    val onEdit: () -> Unit = onStop,
    /** The turning button got as far as from one of its points to the next. */
    val onBeat: () -> Unit = {},
)

/** A running turn that can be cancelled, as soon as it [isReady]. */
class ComposerCancel(val isReady: Boolean, val onCancel: () -> Unit)

class ComposerNotice(val text: String, val isError: Boolean)

/**
 * The input bar of the whole app: a floating pill, and one button that turns into what can be done next.
 * Text that is too long to be beside the button gets the whole width above it. Text to send comes first, so that a follow-up can be sent while a turn
 * runs; Enter starts a new line.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun Composer(
    text: String,
    onTextChange: (String) -> Unit,
    placeholder: String,
    onSend: () -> Unit,
    onDictate: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    listening: ComposerListening? = null,
    cancel: ComposerCancel? = null,
    notice: ComposerNotice? = null,
    focusRequester: FocusRequester = remember { FocusRequester() },
    /** Where the writing goes on, in the root, for whoever watches it. Null while there is no field. */
    onCaret: ((Offset?) -> Unit)? = null,
) {
    val action = when {
        listening != null -> ComposerAction.STOP
        text.isNotBlank() -> ComposerAction.SEND
        cancel != null -> ComposerAction.CANCEL
        else -> ComposerAction.DICTATE
    }

    val keyboard = LocalSoftwareKeyboardController.current
    val edit by rememberUpdatedState {
        if (listening != null) {
            listening.onEdit()
        } else if (enabled) {
            focusRequester.requestFocus()
            keyboard?.show()
        }
    }

    Column(modifier = modifier.fillMaxWidth()) {
        Notice(notice)
        Surface(
            modifier = Modifier
                .fillMaxWidth()
                // The text takes up only a part of it.
                .pointerInput(Unit) { detectTapGestures { edit() } },
            shape = RoundedCornerShape(PILL_HEIGHT / 2),
            color = MaterialTheme.colorScheme.surfaceContainerHighest,
            shadowElevation = 6.dp,
        ) {
            BoxWithConstraints(
                // It grows upwards: the button at its lower end does not move.
                Modifier.animateContentSize(MaterialTheme.motionScheme.fastSpatialSpec(), Alignment.BottomStart),
            ) {
                val shown = if (listening != null) heard(text, listening.transcript) else text
                val besideButton = maxWidth - TEXT_INSET - BUTTON_INSET - BUTTON_SIZE - TEXT_GAP
                val isWrapped = wrapsWithin(besideButton, shown)
                val style = if (isWrapped) wrappedStyle() else lineStyle()
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = PILL_HEIGHT)
                        .padding(
                            if (isWrapped) {
                                PaddingValues(
                                    start = TEXT_INSET,
                                    end = TEXT_INSET,
                                    top = TEXT_INSET,
                                    bottom = BUTTON_INSET * 2 + BUTTON_SIZE,
                                )
                            } else {
                                PaddingValues(start = TEXT_INSET, end = BUTTON_INSET + BUTTON_SIZE + TEXT_GAP)
                            },
                        ),
                    contentAlignment = Alignment.CenterStart,
                ) {
                    if (listening != null) {
                        Transcript(shown, style, onEdit = listening.onEdit)
                    } else {
                        Field(text, onTextChange, placeholder, style, enabled, focusRequester, onCaret)
                    }
                }
                ComposerButton(
                    modifier = Modifier
                        .align(Alignment.BottomEnd)
                        .padding(BUTTON_INSET),
                    action = action,
                    enabled = when (action) {
                        ComposerAction.CANCEL -> cancel?.isReady == true
                        ComposerAction.STOP -> true
                        else -> enabled
                    },
                    label = when (action) {
                        ComposerAction.DICTATE -> "Start dictation"
                        ComposerAction.STOP -> listening?.stopLabel.orEmpty()
                        ComposerAction.SEND -> "Send"
                        ComposerAction.CANCEL -> "Cancel request"
                    },
                    level = listening?.level ?: { 0f },
                    onStopBeat = listening?.onBeat ?: {},
                    onClick = {
                        when (action) {
                            ComposerAction.DICTATE -> onDictate()
                            ComposerAction.STOP -> listening?.onStop?.invoke()
                            ComposerAction.SEND -> onSend()
                            ComposerAction.CANCEL -> cancel?.onCancel?.invoke()
                        }
                    },
                )
            }
        }
    }
}

/** One line, as large as the bar has room for. */
@Composable
private fun lineStyle(): TextStyle =
    MaterialTheme.typography.bodyLarge.copy(fontSize = 18.sp, lineHeight = 24.sp, letterSpacing = 0.sp)

@Composable
private fun wrappedStyle(): TextStyle =
    MaterialTheme.typography.bodyLarge.copy(fontSize = 16.sp, lineHeight = 20.sp, letterSpacing = 0.sp)

/** Asked for the one line only, whatever the bar looks like now: else it could go to and fro between both. */
@Composable
private fun wrapsWithin(width: Dp, text: String): Boolean {
    val measurer = rememberTextMeasurer(cacheSize = 1)
    val style = lineStyle()
    val widthPx = with(LocalDensity.current) { width.roundToPx() }.coerceAtLeast(0)
    return remember(measurer, style, widthPx, text) {
        measurer.measure(text, style, maxLines = 2, constraints = Constraints(maxWidth = widthPx)).lineCount > 1
    }
}

@Composable
private fun Field(
    text: String,
    onTextChange: (String) -> Unit,
    placeholder: String,
    style: TextStyle,
    enabled: Boolean,
    focusRequester: FocusRequester,
    onCaret: ((Offset?) -> Unit)?,
) {
    val field = remember { TextFieldState(text) }
    val currentText by rememberUpdatedState(text)
    val onChange by rememberUpdatedState(onTextChange)
    // What was typed can come back as [text] later than the next letter is typed. Only a text that was
    // not typed here, such as a dictated one, replaces what is in the field.
    val typed = remember { ArrayDeque<String>() }
    LaunchedEffect(text) {
        val echo = typed.indexOf(text)
        if (echo >= 0) {
            repeat(echo + 1) { typed.removeFirst() }
        } else if (!field.text.contentEquals(text)) {
            field.setTextAndPlaceCursorAtEnd(text)
        }
    }
    LaunchedEffect(field) {
        snapshotFlow { field.text.toString() }.collect {
            if (it != (typed.lastOrNull() ?: currentText)) {
                typed.addLast(it)
                onChange(it)
            }
        }
    }

    var layout by remember { mutableStateOf<(() -> TextLayoutResult?)?>(null) }
    var place by remember { mutableStateOf<LayoutCoordinates?>(null, neverEqualPolicy()) }
    val caret by rememberUpdatedState(onCaret)
    LaunchedEffect(field) {
        snapshotFlow {
            val at = place?.takeIf { it.isAttached }
            // For a moment the text can be longer than the one that is laid out.
            val laidOut = layout?.invoke()
            laidOut?.getCursorRect(field.selection.end.coerceAtMost(laidOut.layoutInput.text.length))
                ?.let { at?.localToRoot(it.center) }
        }.collect { caret?.invoke(it) }
    }
    DisposableEffect(Unit) { onDispose { caret?.invoke(null) } }

    val colors = MaterialTheme.colorScheme
    BasicTextField(
        state = field,
        enabled = enabled,
        textStyle = style.copy(color = colors.onSurface),
        cursorBrush = SolidColor(colors.primary),
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
        lineLimits = TextFieldLineLimits.MultiLine(maxHeightInLines = MAX_LINES),
        onTextLayout = { layout = it },
        modifier = Modifier
            .fillMaxWidth()
            .focusRequester(focusRequester),
        decorator = { content ->
            if (field.text.isEmpty()) {
                Text(
                    text = placeholder,
                    style = style,
                    color = colors.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            // Around the text itself, which moves when a long one is scrolled.
            Box(Modifier.onGloballyPositioned { place = it }) { content() }
        },
    )
}

private fun heard(typed: String, transcript: String): String =
    listOf(typed.trimEnd(), transcript).filter { it.isNotBlank() }.joinToString(" ")

@Composable
private fun Transcript(heard: String, style: TextStyle, onEdit: () -> Unit) {
    Text(
        text = heard.ifEmpty { "Listening…" },
        style = style,
        color = if (heard.isEmpty()) {
            MaterialTheme.colorScheme.onSurfaceVariant
        } else {
            MaterialTheme.colorScheme.onSurface
        },
        modifier = Modifier
            .fillMaxWidth()
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClickLabel = "Edit",
                onClick = onEdit,
            )
            .heightIn(max = 120.dp)
            // Its end stays in view.
            .verticalScroll(rememberScrollState(), reverseScrolling = true),
    )
}

@Composable
private fun Notice(notice: ComposerNotice?) {
    // The last one is still shown while it goes away.
    var shown by remember { mutableStateOf(notice) }
    if (notice != null) shown = notice
    AnimatedVisibility(
        visible = notice != null,
        enter = fadeIn() + expandVertically(),
        exit = fadeOut() + shrinkVertically(),
    ) {
        val current = shown ?: return@AnimatedVisibility
        val colors = MaterialTheme.colorScheme
        Surface(
            modifier = Modifier.padding(bottom = 8.dp),
            shape = CircleShape,
            color = if (current.isError) colors.errorContainer else colors.secondaryContainer,
            contentColor = if (current.isError) colors.onErrorContainer else colors.onSecondaryContainer,
            shadowElevation = 3.dp,
        ) {
            Text(
                text = current.text,
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            )
        }
    }
}

/** With one line of text. */
internal val PILL_HEIGHT = 80.dp
internal val BUTTON_SIZE = 48.dp
private val BUTTON_INSET = (PILL_HEIGHT - BUTTON_SIZE) / 2
private val TEXT_INSET = 24.dp
private val TEXT_GAP = 12.dp
private const val MAX_LINES = 6
