package io.github.m4r1vs.heycomputer.ui.theme

import java.io.File
import java.nio.ByteBuffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LargeWordsTest {
    @Test
    fun aNameIsInOneFont() {
        for (name in listOf("Waiting for Zoë", "Käsespätzle", "Łukasz", "Šime → 2 von 3", "", "Drei 🍋")) {
            assertTrue(name, hasReforma(name))
        }
        for (name in listOf("Wartet auf Doğan", "Ayşe", "Dvořák", "Kęstutis", "Erdős", "Борщ", "ラーメン")) {
            assertFalse(name, hasReforma(name))
        }
    }

    @Test
    fun anAccentOfItsOwnIsPartOfItsLetter() {
        assertTrue(hasReforma("Zoe\u0308"))
        assertFalse(hasReforma("Dog\u0306an"))
    }

    @Test
    fun theLettersAreThoseOfTheFont() {
        val expected = REFORMA_LETTERS.flatten()
        for (face in listOf("blanca", "gris", "negra")) {
            val font = File("src/main/res/font/reforma_1969_$face.otf")
            assertEquals(face, expected, characters(font).filter(Character::isAlphabetic))
        }
    }

    /** What the `cmap` of the font has a glyph for: its table for Windows, which is in format 4. */
    private fun characters(font: File): List<Int> {
        val data = ByteBuffer.wrap(font.readBytes())
        fun short(at: Int) = data.getShort(at).toInt() and 0xFFFF
        val cmap = (0 until short(4)).map { 12 + 16 * it }.first { data.getInt(it) == 0x636D6170 }.let { data.getInt(it + 8) }
        val table = (0 until short(cmap + 2)).map { cmap + 4 + 8 * it }
            .first { short(it) == 3 && short(it + 2) == 1 }.let { cmap + data.getInt(it + 4) }
        assertEquals(4, short(table))
        val size = short(table + 6)
        return (0 until size step 2).flatMap { segment ->
            val end = short(table + 14 + segment)
            val start = short(table + 16 + size + segment)
            val delta = short(table + 16 + 2 * size + segment)
            val offsetAt = table + 16 + 3 * size + segment
            val offset = short(offsetAt)
            (start..end).filter {
                val glyph = if (offset == 0) (it + delta) and 0xFFFF else short(offsetAt + offset + 2 * (it - start))
                glyph != 0 && it != 0xFFFF
            }
        }
    }
}
