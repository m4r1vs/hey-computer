package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.SpringSpec
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.lerp as lerpOffset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.takeOrElse
import androidx.compose.ui.layout.FirstBaseline
import androidx.compose.ui.layout.LastBaseline
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFontFamilyResolver
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.util.lerp
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.roundToInt

/** How far the screen is from today's type (0) to the new one (1): where the words are, and what they look like. */
@Stable
internal class TypeMorph(place: State<Float>, look: State<Float>) {
    val place by place
    val look by look

    private operator fun State<Float>.getValue(owner: Any?, property: Any?): Float = value
}

internal val LocalTypeMorph = compositionLocalOf<TypeMorph> { error("No TypeMorph") }

@Composable
internal fun rememberTypeMorph(isNew: Boolean): TypeMorph {
    val target = if (isNew) 1f else 0f
    // Slow: the text of the full screen moves.
    val place = animateFloatAsState(target, MaterialTheme.motionScheme.slowSpatialSpec<Float>().precise(), label = "place")
    val look = animateFloatAsState(target, MaterialTheme.motionScheme.slowEffectsSpec<Float>().precise(), label = "look")
    return remember(place, look) { TypeMorph(place, look) }
}

/** A word travels hundreds of pixels per unit: at the usual threshold of 0.01 it would snap at the end. */
private fun FiniteAnimationSpec<Float>.precise(): FiniteAnimationSpec<Float> =
    if (this is SpringSpec) spring(dampingRatio, stiffness, visibilityThreshold = 0.0005f) else this

/**
 * Text that changes from one style to another in place. Each word goes from where the one style puts
 * it to where the other does, and fades over if that is in another line. Glyphs are drawn anew in every
 * size. At rest it is ordinary text.
 */
@Composable
internal fun MorphText(
    text: String,
    today: TextStyle,
    new: TextStyle,
    modifier: Modifier = Modifier,
    color: Color = Color.Unspecified,
    maxLines: Int = Int.MAX_VALUE,
) {
    val morph = LocalTypeMorph.current
    val density = LocalDensity.current
    val fonts = LocalFontFamilyResolver.current
    val direction = LocalLayoutDirection.current
    val ink = color.takeOrElse { LocalContentColor.current }
    val words = remember(text, today, new, maxLines, density, fonts, direction) {
        MorphingWords(TextMeasurer(fonts, density, direction, cacheSize = 0), text, today, new, maxLines)
    }
    Layout(
        modifier = modifier
            .semantics { this.text = AnnotatedString(text) }
            .drawBehind { with(words) { draw(morph.place, morph.look, ink) } },
    ) { _, constraints ->
        words.layOut(constraints.maxWidth)
        val place = morph.place
        val (from, to) = words.from to words.to
        fun between(a: Float, b: Float) = lerp(a, b, place).roundToInt().coerceAtLeast(0)
        layout(
            width = constraints.constrainWidthTo(between(from.size.width.toFloat(), to.size.width.toFloat())),
            height = max(constraints.minHeight, between(from.size.height.toFloat(), to.size.height.toFloat())),
            alignmentLines = mapOf(
                FirstBaseline to between(from.firstBaseline, to.firstBaseline),
                LastBaseline to between(from.lastBaseline, to.lastBaseline),
            ),
        ) {}
    }
}

private fun Constraints.constrainWidthTo(width: Int) = width.coerceIn(minWidth, maxWidth)

private class MorphingWords(
    private val measurer: TextMeasurer,
    private val text: String,
    private val today: TextStyle,
    private val new: TextStyle,
    private val maxLines: Int,
) {
    lateinit var from: TextLayoutResult private set
    lateinit var to: TextLayoutResult private set
    private var width = -1
    private var words: List<Word>? = null

    /** Only the weight of the same font differs, or not even that: then there is nothing to fade between. */
    private val sameLook = today.fontFamily == new.fontFamily && today.fontWeight == new.fontWeight &&
        today.fontStyle == new.fontStyle

    private class Word(
        val before: TextLayoutResult,
        val after: TextLayoutResult,
        /** The left end of the baseline. Null where the style cuts the text off before the word. */
        val start: Offset?,
        val end: Offset?,
        val lineBefore: Int,
        val lineAfter: Int,
    )

    fun layOut(maxWidth: Int) {
        if (maxWidth == width) return
        width = maxWidth
        words = null
        from = lay(today, maxWidth)
        to = lay(new, maxWidth)
    }

    private fun lay(style: TextStyle, maxWidth: Int) = measurer.measure(
        text = text,
        style = style,
        overflow = TextOverflow.Ellipsis,
        maxLines = maxLines,
        constraints = Constraints(maxWidth = maxWidth),
    )

    fun DrawScope.draw(place: Float, look: Float, color: Color) {
        when {
            place == 0f && look == 0f -> drawText(from, color)
            place == 1f && look == 1f -> drawText(to, color)
            else -> (words ?: split().also { words = it }).forEach { draw(it, place, look, color) }
        }
    }

    private fun DrawScope.draw(word: Word, place: Float, look: Float, color: Color) {
        val (start, end) = word.start to word.end
        if (start != null && end != null && !word.isElsewhere(start, end)) {
            val at = lerpOffset(start, end, place)
            if (sameLook) {
                one(word, word.after, new, at, place, 1f, color)
            } else {
                // Short, and the two overlap: neither a double image nor a pale line for long.
                val mix = ((look - 0.35f) / 0.3f).coerceIn(0f, 1f)
                one(word, word.before, today, at, place, 1f - mix, color)
                one(word, word.after, new, at, place, mix, color)
            }
        } else {
            // It would fly across the others: it goes and comes with the line it is in.
            if (start != null) {
                val at = lerpOffset(start, Offset(start.x, to.baselineOr(word.lineBefore, start.y)), place)
                one(word, word.before, today, at, place, 1f - look / 0.45f, color)
            }
            if (end != null) {
                val at = lerpOffset(Offset(end.x, from.baselineOr(word.lineAfter, end.y)), end, place)
                one(word, word.after, new, at, place, (look - 0.45f) / 0.55f, color)
            }
        }
    }

    /** More than what a larger size and another font make of the same line. */
    private fun Word.isElsewhere(start: Offset, end: Offset): Boolean {
        if (lineBefore != lineAfter) return true
        val expected = start.x * new.fontSize.value / today.fontSize.value
        return abs(end.x - expected) > expected * 0.2f + after.size.height
    }

    private fun DrawScope.one(
        word: Word,
        layout: TextLayoutResult,
        style: TextStyle,
        at: Offset,
        place: Float,
        alpha: Float,
        color: Color,
    ) {
        if (alpha <= 0f || layout.size.width == 0) return
        val width = lerp(word.before.size.width.toFloat(), word.after.size.width.toFloat(), place)
        val size = lerp(today.fontSize.value, new.fontSize.value, place)
        withTransform({
            translate(at.x, at.y - layout.firstBaseline)
            scale(
                scaleX = (width / layout.size.width).coerceAtLeast(0f),
                scaleY = (size / style.fontSize.value).coerceAtLeast(0f),
                pivot = Offset(0f, layout.firstBaseline),
            )
        }) { drawText(layout, color, alpha = alpha.coerceAtMost(1f)) }
    }

    private fun TextLayoutResult.baselineOr(line: Int, other: Float) =
        if (line < lineCount) getLineBaseline(line) else other

    private fun split(): List<Word> = WORD.findAll(text).flatMap { match ->
        // A word that one of the styles breaks in two travels as its letters.
        val isWhole = from.isOnOneLine(match.range) && to.isOnOneLine(match.range)
        if (isWhole) listOf(match.range) else match.range.map { it..it }
    }.map { range ->
        val part = text.substring(range)
        Word(
            before = measurer.measure(part, today, softWrap = false),
            after = measurer.measure(part, new, softWrap = false),
            start = from.baselineStart(range.first),
            end = to.baselineStart(range.first),
            lineBefore = from.getLineForOffset(range.first),
            lineAfter = to.getLineForOffset(range.first),
        )
    }.toList()

    private fun TextLayoutResult.isOnOneLine(range: IntRange) =
        getLineForOffset(range.first) == getLineForOffset(range.last)

    private fun TextLayoutResult.baselineStart(offset: Int): Offset? {
        val line = getLineForOffset(offset)
        if (line >= lineCount || offset >= getLineEnd(line, visibleEnd = true)) return null
        return Offset(getHorizontalPosition(offset, usePrimaryDirection = true), getLineBaseline(line))
    }

    private companion object {
        val WORD = Regex("\\S+")
    }
}
