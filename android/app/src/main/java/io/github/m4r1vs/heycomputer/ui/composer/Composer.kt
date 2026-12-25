package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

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
 * The input bar of the whole app: a floating pill that grows with its text, and one button that turns
 * into what can be done next. Text to send comes first, so that a follow-up can be sent while a turn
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
) {
    val action = when {
        listening != null -> ComposerAction.STOP
        text.isNotBlank() -> ComposerAction.SEND
        cancel != null -> ComposerAction.CANCEL
        else -> ComposerAction.DICTATE
    }

    Column(modifier = modifier.fillMaxWidth()) {
        Notice(notice)
        Surface(
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(PILL_HEIGHT / 2),
            color = MaterialTheme.colorScheme.surfaceContainerHighest,
            shadowElevation = 6.dp,
        ) {
            Row(
                modifier = Modifier
                    // It grows upwards: the button at its lower end does not move.
                    .animateContentSize(MaterialTheme.motionScheme.fastSpatialSpec(), Alignment.BottomStart)
                    .padding((PILL_HEIGHT - BUTTON_SIZE) / 2),
                verticalAlignment = Alignment.Bottom,
            ) {
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = BUTTON_SIZE)
                        .padding(start = 18.dp, end = 8.dp, top = 14.dp, bottom = 14.dp),
                    contentAlignment = Alignment.CenterStart,
                ) {
                    if (listening != null) {
                        Transcript(typed = text, listening = listening)
                    } else {
                        Field(text, onTextChange, placeholder, enabled, focusRequester)
                    }
                }
                ComposerButton(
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

@Composable
private fun Field(
    text: String,
    onTextChange: (String) -> Unit,
    placeholder: String,
    enabled: Boolean,
    focusRequester: FocusRequester,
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

    val colors = MaterialTheme.colorScheme
    BasicTextField(
        state = field,
        enabled = enabled,
        textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onSurface),
        cursorBrush = SolidColor(colors.primary),
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
        lineLimits = TextFieldLineLimits.MultiLine(maxHeightInLines = MAX_LINES),
        modifier = Modifier
            .fillMaxWidth()
            .focusRequester(focusRequester),
        decorator = { content ->
            if (field.text.isEmpty()) {
                Text(
                    text = placeholder,
                    style = MaterialTheme.typography.bodyLarge,
                    color = colors.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            content()
        },
    )
}

@Composable
private fun Transcript(typed: String, listening: ComposerListening) {
    val heard = listOf(typed.trimEnd(), listening.transcript).filter { it.isNotBlank() }.joinToString(" ")
    Text(
        text = heard.ifEmpty { "Listening…" },
        style = MaterialTheme.typography.bodyLarge,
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
                onClick = listening.onEdit,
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
internal val PILL_HEIGHT = 64.dp
internal val BUTTON_SIZE = 52.dp
private const val MAX_LINES = 6
