package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

internal fun heard(typed: String, transcript: String): String =
    listOf(typed.trimEnd(), transcript).filter { it.isNotBlank() }.joinToString(" ")

/** The words of the text, as ranges. */
internal fun wordsOf(text: String): List<IntRange> = WORD.findAll(text).map { it.range }.toList()

private val WORD = Regex("\\S+")

/** The last word has weight, until the next one takes it over. */
internal fun withNewestWord(text: String): AnnotatedString = buildAnnotatedString {
    append(text)
    wordsOf(text).lastOrNull()?.let {
        addStyle(SpanStyle(fontWeight = FontWeight.SemiBold), it.first, it.last + 1)
    }
}

/**
 * The words that were not there a moment ago, each on its way in. The recognizer also changes its mind
 * about earlier ones: from the first that is different on, all are new.
 */
internal class ArrivingWords(private var text: String) {
    class Word(val range: IntRange) {
        val arrived = Animatable(0f)
    }

    var words: List<Word> = emptyList()
        private set

    fun hear(next: String) {
        if (next == text) return
        val before = wordsOf(text).map { text.substring(it) }
        val now = wordsOf(next)
        val same = now.indices.firstOrNull { next.substring(now[it]) != before.getOrNull(it) } ?: now.size
        // Those that are still on their way do not start again.
        val underway = words.filter { it.arrived.value < 1f && it.range in now.take(same) }
        words = underway + now.drop(same).map(::Word)
        text = next
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun Transcript(
    /** What was in the field before it listened. */
    typed: String,
    heard: String,
    style: TextStyle,
    onEdit: () -> Unit,
    written: WrittenText,
    modifier: Modifier = Modifier,
) {
    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme
    val arriving = remember { ArrivingWords(typed) }
    // Within the composition, so that a new word is not seen in its place before it moves there.
    val words = remember(heard) {
        arriving.hear(heard)
        arriving.words
    }
    LaunchedEffect(words) {
        val pause = (LONGEST_PAUSE_MS / words.size.coerceAtLeast(1)).coerceAtMost(PAUSE_MS)
        words.forEachIndexed { index, word ->
            launch {
                if (word.arrived.value == 0f) delay(index * pause)
                word.arrived.animateTo(1f, motion.fastSpatialSpec())
            }
        }
    }

    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    val scroll = rememberScrollState()
    Text(
        text = if (heard.isEmpty()) AnnotatedString(SharedCopy.shared.composer.listening) else withNewestWord(heard),
        style = style,
        color = if (heard.isEmpty()) colors.onSurfaceVariant else colors.onSurface,
        onTextLayout = {
            layout = it
            written.layout = { it.takeIf { heard.isNotEmpty() } }
            // Counted from the end.
            written.scrolled = { scroll.maxValue - scroll.value }
        },
        modifier = modifier
            .fillMaxWidth()
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClickLabel = "Edit",
                onClick = onEdit,
            )
            .heightIn(max = with(LocalDensity.current) { (style.lineHeight * MAX_LINES).toDp() })
            // Its end stays in view.
            .verticalScroll(scroll, reverseScrolling = true)
            .drawWithContent {
                val text = layout
                if (text == null || heard.isEmpty() || words.all { it.arrived.value == 1f }) {
                    drawContent()
                } else {
                    drawArriving(text, words)
                }
            },
    )
}

private fun DrawScope.drawArriving(text: TextLayoutResult, words: List<ArrivingWords.Word>) {
    val length = text.layoutInput.text.length
    fun part(from: Int, to: Int) = text.getPathForRange(from.coerceAtMost(length), to.coerceAtMost(length))
    // What is between them is there already.
    var from = 0
    for (range in words.map { it.range.first..it.range.last + 1 } + listOf(length..length)) {
        if (range.first > from) clipPath(part(from, range.first)) { drawText(text) }
        from = range.last
    }
    for (word in words) {
        val arrived = word.arrived.value
        if (arrived <= 0f) continue
        translate(left = (1f - arrived) * COMES_BY.toPx()) {
            clipPath(part(word.range.first, word.range.last + 1)) {
                drawText(text, topLeft = Offset.Zero, alpha = arrived.coerceIn(0f, 1f))
            }
        }
    }
}

/** From the side of the button, where the sound comes from too. */
private val COMES_BY = 18.dp
private const val PAUSE_MS = 45L
private const val LONGEST_PAUSE_MS = 240L
