package io.github.m4r1vs.heycomputer.widget

import kotlin.math.roundToInt

/*
 * The head of a card, without drawing it. All measures are in pixels. `ui/card/CoverView.kt` draws it.
 */

/** Of the digits of Reforma, as a part of their size. Nothing of them is below the baseline. */
private const val DIGIT_HEIGHT = 0.76f

/** How high a large number of that [size] is, with or without the sign of a degree. */
internal fun numberHeight(size: Float): Int = (DIGIT_HEIGHT * size).roundToInt()

/**
 * How high a [number] is with its [words], of which [below] is under the last baseline: beside each other they stand on
 * the same one.
 */
internal fun headHeight(number: Int, words: Int, below: Int, isBeside: Boolean): Int =
    if (isBeside) maxOf(number, words - below) + below else number + words

/** How much of a photo is left at [part] of its fade. Eased at both ends, or the eye would see a line where it begins. */
internal fun fadeAt(part: Float): Float = 1 - part * part * (3 - 2 * part)

/** The last part of a fade that words can stand on. */
internal const val MOST_LAP = 0.32f
