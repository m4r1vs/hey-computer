package io.github.m4r1vs.heycomputer.control

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class LocalPhraseRouterTest {
    private val router = LocalPhraseRouter()

    @Test
    fun matchesEnglishVariantsAndPunctuation() {
        val fiveMin = router.match("Set a 5-minute timer.") as LocalAction.SetTimer
        assertEquals(300, fiveMin.lengthSeconds)
        assertEquals("5-minute timer set", fiveMin.confirmationHeadline)

        val polite = router.match("Please set a 10 min timer!") as LocalAction.SetTimer
        assertEquals(600, polite.lengthSeconds)

        val decimal = router.match("set a 1.5 minute timer") as LocalAction.SetTimer
        assertEquals(90, decimal.lengthSeconds)
        assertEquals("1m 30s timer set", decimal.confirmationHeadline)

        val single = router.match("set a minute timer") as LocalAction.SetTimer
        assertEquals(60, single.lengthSeconds)
        assertEquals("1-minute timer set", single.confirmationHeadline)
    }

    @Test
    fun matchesEnglishNumberWords() {
        assertEquals(300, (router.match("set a five minute timer") as LocalAction.SetTimer).lengthSeconds)
        assertEquals(
            1_500,
            (router.match("set a twenty-five minute timer") as LocalAction.SetTimer).lengthSeconds,
        )
        assertEquals(60, (router.match("set an one min timer") as LocalAction.SetTimer).lengthSeconds)
    }

    @Test
    fun matchesGermanVariantsDecimalsAndCompoundWords() {
        val deFive = router.match("Stell einen 5-Minuten-Timer!") as LocalAction.SetTimer
        assertEquals(300, deFive.lengthSeconds)
        assertEquals("5-Minuten-Timer gestellt", deFive.confirmationHeadline)

        val deDecimalComma = router.match("Bitte stelle einen 1,5 Minuten Timer.") as LocalAction.SetTimer
        assertEquals(90, deDecimalComma.lengthSeconds)

        val deWord = router.match("setze einen fünf Minuten Timer") as LocalAction.SetTimer
        assertEquals(300, deWord.lengthSeconds)

        val deCompound = router.match("stell einen einundzwanzig minuten timer") as LocalAction.SetTimer
        assertEquals(1_260, deCompound.lengthSeconds)

        val deSingle = router.match("stell eine Minute Timer") as LocalAction.SetTimer
        assertEquals(60, deSingle.lengthSeconds)
        assertEquals("1-Minute-Timer gestellt", deSingle.confirmationHeadline)

        val bareDe = router.match("5 Minuten Timer.") as LocalAction.SetTimer
        assertEquals(300, bareDe.lengthSeconds)
        assertEquals("5-Minuten-Timer gestellt", bareDe.confirmationHeadline)

        assertEquals(300, (router.match("5-Minuten-Timer") as LocalAction.SetTimer).lengthSeconds)
        assertEquals(300, (router.match("fünf Minuten Timer") as LocalAction.SetTimer).lengthSeconds)
        assertEquals(90, (router.match("1,5 Minuten Timer") as LocalAction.SetTimer).lengthSeconds)
        assertEquals(60, (router.match("1 Minute Timer") as LocalAction.SetTimer).lengthSeconds)
        assertEquals(60, (router.match("eine Minute Timer") as LocalAction.SetTimer).lengthSeconds)
        assertEquals(600, (router.match("bitte 10 Minuten Timer") as LocalAction.SetTimer).lengthSeconds)
        assertEquals(300, (router.match("stell 5 Minuten Timer") as LocalAction.SetTimer).lengthSeconds)
    }

    @Test
    fun rejectsOutOfBoundsAndCompoundSentences() {
        assertNull(router.match("set a 0 minute timer"))
        assertNull(router.match("set a -5 minute timer"))
        assertNull(router.match("set a 1441 minute timer"))
        assertNull(router.match("Set a 5 minute timer and check the weather"))
        assertNull(router.match("wie stelle ich einen 5 Minuten Timer"))
        assertNull(router.match("5 Minuten Timer und weck mich"))
        assertNull(router.match("What is the weather?"))
        assertNull(router.match("   "))
    }
}
