package io.github.m4r1vs.heycomputer.ui.theme

import androidx.compose.ui.text.font.FontFamily
import java.text.Normalizer

/**
 * For large words that can be a name. Reforma has the letters of Western Europe only, and a word with one letter of
 * another font looks broken, so such words are in the font of the system as a whole.
 */
internal fun familyOf(words: String): FontFamily = if (hasReforma(words)) Reforma1969FontFamily else FontFamily.Default

/** Whether Reforma has all letters of [words]. An arrow or an emoji may come from another font. */
internal fun hasReforma(words: String): Boolean = Normalizer.normalize(words, Normalizer.Form.NFC).codePoints()
    .allMatch { !Character.isAlphabetic(it) || REFORMA_LETTERS.any { letters -> it in letters } }

/** Written down, because `Paint.hasGlyph` also says yes to what a font of the system would lend. */
internal val REFORMA_LETTERS: List<IntRange> = listOf(
    0x41..0x5A, 0x61..0x7A, 0xAA..0xAA, 0xB5..0xB5, 0xBA..0xBA, 0xC0..0xD6, 0xD8..0xF6, 0xF8..0xFF, 0x131..0x131,
    0x141..0x142, 0x152..0x153, 0x160..0x161, 0x174..0x178, 0x17D..0x17E, 0x192..0x192, 0x2C6..0x2C7, 0x394..0x394,
    0x3A9..0x3A9, 0x3C0..0x3C0, 0x1E80..0x1E85, 0x1EF2..0x1EF3,
)
