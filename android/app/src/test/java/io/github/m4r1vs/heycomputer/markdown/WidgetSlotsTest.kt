package io.github.m4r1vs.heycomputer.markdown

import java.io.File
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class WidgetSlotsTest {
    @Serializable
    private data class Widget(val id: String, val slot: String? = null, val kind: String)

    @Serializable
    private data class Case(
        val name: String,
        val slots: List<String>,
        val widgets: List<Widget>,
        val claims: List<Int?>,
        val unplaced: List<Int>,
    )

    @Test
    fun everyCaseOfTheSharedFixture() {
        val fixtures = checkNotNull(System.getProperty("hc.fixtures.path"))
        val cases = Json.decodeFromString<List<Case>>(File(fixtures, "widget-slots.json").readText())
        assertTrue(cases.isNotEmpty())
        for (case in cases) {
            assertEquals(
                case.name,
                SlotClaims(case.claims, case.unplaced),
                claimSlots(case.slots, case.widgets.map { (it.slot ?: it.id) to it.kind }),
            )
        }
    }

    /** Not in the fixture, because the web views compare by Unicode. */
    @Test
    fun onlyAsciiSpaceAndCaseAreIgnored() {
        val none = SlotClaims(listOf(null), listOf(0))
        // A Kelvin sign, a dotless i, a no-break space and a vertical tab.
        assertEquals(none, claimSlots(listOf("kitchen"), listOf("\u212Aitchen" to "map")))
        assertEquals(none, claimSlots(listOf("trains"), listOf("tra\u0131ns" to "map")))
        assertEquals(none, claimSlots(listOf("trains"), listOf("\u00A0trains" to "map")))
        assertEquals(none, claimSlots(listOf("trains"), listOf("\u000Btrains" to "map")))
        assertEquals(
            SlotClaims(listOf(0), emptyList()),
            claimSlots(listOf("trains"), listOf("\u000C TRAINS\t\r\n" to "map")),
        )
    }
}
