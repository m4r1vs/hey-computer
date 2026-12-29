package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.intl.LocaleList
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.unit.sp
import io.github.m4r1vs.heycomputer.widget.CardRoom
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CardWordsTest {
    private val phone = CardRoom(328f, 1f)
    private val body = TextStyle(fontSize = 16.sp)

    @Test
    fun aWordWithAnUmlautIsBrokenAsAGermanOne() {
        val long = body.hyphenatedIn("Datenschutzfolgenabschätzungsworkshop", phone.inside(80f))
        assertEquals(Hyphens.Auto, long.hyphens)
        assertEquals(LocaleList("de"), long.localeList)
        assertEquals("it has room", body, body.hyphenatedIn("Stand-up Plattform", phone))
        assertNull("the language of the phone", body.hyphenated("Featherstonehaugh").localeList)
    }

    @Test
    fun whatIsBesideATitleDoesNotTearIt() {
        val name = breakable("nor-1184-verbunduebergreifende-fahrpreise")
        assertFalse(hasRoomBeside("391 Commits", name, phone))
        assertTrue(hasRoomBeside("391 Commits", name, CardRoom(560f, 1f)))
        assertTrue(hasRoomBeside("6 Commits", breakable("nor-231-gruppenreservierung"), phone))
        assertFalse(hasRoomBeside("6 Commits", "gruppenreservierung", phone.copy(fontScale = 1.5f)))
    }
}
