package io.github.m4r1vs.heycomputer.ui.components

import org.junit.Assert.assertEquals
import org.junit.Test

class PatienceTest {
    @Test
    fun threeQuickPokesAreAnOffence() {
        val patience = Patience()
        assertEquals(Reactions.Surprise, patience.poke(0L))
        assertEquals(Reactions.Surprise, patience.poke(1_000L))
        assertEquals(Reactions.Offence, patience.poke(2_000L))
        assertEquals(Reactions.Offence, patience.poke(3_000L))
    }

    @Test
    fun itForgets() {
        val patience = Patience()
        patience.poke(0L)
        patience.poke(1_000L)
        assertEquals(Reactions.Surprise, patience.poke(10_000L))
        assertEquals(Reactions.Surprise, patience.poke(10_500L))
        assertEquals(Reactions.Offence, patience.poke(11_000L))
    }
}
