package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow

/** The text as it is laid out now: what leaves the bar when it is sent. */
internal class WrittenText {
    var layout: () -> TextLayoutResult? = { null }

    /** How much of it is scrolled out of sight above. */
    var scrolled: () -> Int = { 0 }
}

/**
 * What was typed can come back later than the next letter is typed. Only a text that was not typed
 * here, such as the one of a card, replaces what is in the field.
 */
internal class TypedText {
    private val typed = ArrayDeque<String>()

    /** Whether [now], in the field, is news for the one who holds the text, which is [known] there. */
    fun isNews(now: String, known: String): Boolean {
        if (now == (typed.lastOrNull() ?: known)) return false
        typed.addLast(now)
        return true
    }

    /** Whether [text] comes from the field. What was typed before it does not come any more. */
    fun isEcho(text: String): Boolean {
        val echo = typed.indexOf(text)
        repeat(echo + 1) { typed.removeFirst() }
        return echo >= 0
    }
}

/** The state of a field whose [text] is held somewhere else, by the rules of [TypedText]. */
@Composable
internal fun rememberTypedField(text: String, onTextChange: (String) -> Unit): TextFieldState {
    val field = remember { TextFieldState(text) }
    val currentText by rememberUpdatedState(text)
    val onChange by rememberUpdatedState(onTextChange)
    val typed = remember { TypedText() }
    LaunchedEffect(text) {
        if (!typed.isEcho(text) && !field.text.contentEquals(text)) field.setTextAndPlaceCursorAtEnd(text)
    }
    LaunchedEffect(field) {
        snapshotFlow { field.text.toString() }.collect { if (typed.isNews(it, currentText)) onChange(it) }
    }
    return field
}

@Composable
internal fun ComposerField(
    text: String,
    onTextChange: (String) -> Unit,
    placeholder: String,
    /** It comes back as the text that was sent goes. */
    placeholderAlpha: () -> Float,
    style: TextStyle,
    enabled: Boolean,
    focusRequester: FocusRequester,
    onCaret: ((Offset?) -> Unit)?,
    written: WrittenText,
    modifier: Modifier = Modifier,
) {
    val field = rememberTypedField(text, onTextChange)

    var layout by remember { mutableStateOf<(() -> TextLayoutResult?)?>(null) }
    var place by remember { mutableStateOf<LayoutCoordinates?>(null, neverEqualPolicy()) }
    val scroll = rememberScrollState()
    val caret by rememberUpdatedState(onCaret)
    LaunchedEffect(field) {
        snapshotFlow {
            val at = place?.takeIf { it.isAttached }
            // For a moment the text can be longer than the one that is laid out.
            val laidOut = layout?.invoke()
            laidOut?.getCursorRect(field.selection.end.coerceAtMost(laidOut.layoutInput.text.length))?.center?.let {
                // The field scrolls inside of its place, and the caret can be scrolled out of sight.
                at?.localToRoot(Offset(it.x, (it.y - scroll.value).coerceIn(0f, at.size.height.toFloat())))
            }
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
        onTextLayout = {
            layout = it
            written.layout = it
            written.scrolled = { scroll.value }
        },
        scrollState = scroll,
        modifier = modifier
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
                    modifier = Modifier.graphicsLayer { alpha = placeholderAlpha() },
                )
            }
            Box(Modifier.onGloballyPositioned { place = it }) { content() }
        },
    )
}

internal const val MAX_LINES = 6
