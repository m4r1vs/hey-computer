package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.widget.Card
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardKey
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.InputValue
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The changes on a card, in the bar. */
class ComposerChangesTest {
    private val two = ComposerChanges(listOf("✓ Water the plants", "✗ Run")) {}

    @Test
    fun theChipCountsTheChanges() {
        assertEquals("1 change on the card", changesLabel(1))
        assertEquals("12 changes on the card", changesLabel(12))
    }

    @Test
    fun theBarGrowsByTheChipAndItsList() {
        assertEquals(0, changesHeight(chip = 0, lines = 0, shared = 20))
        assertEquals(36, changesHeight(chip = 56, lines = 0, shared = 20))
        assertEquals(136, changesHeight(chip = 56, lines = 100, shared = 20))
    }

    private fun room(
        height: Int,
        isChipShown: Boolean = true,
        isWrapped: Boolean = true,
        line: Float = 20f,
        fitsBeside: Boolean = true,
    ) = Constraints(maxHeight = height)
        .barRoom(row = 80, inset = 24, line, chip = 36, isChipShown, fitsBeside, shared = 20, isWrapped)

    @Test
    fun theTextShowsFewerLinesSoThatTheChipCanStay() {
        assertEquals(BarRoom(Constraints.Infinity, isWrapped = true, ChipPlace.ABOVE), room(260))
        assertEquals(BarRoom(100, isWrapped = true, ChipPlace.ABOVE), room(259))
        assertEquals(BarRoom(40, isWrapped = true, ChipPlace.ABOVE), room(180))
        assertEquals(BarRoom(80, isWrapped = true, ChipPlace.ABOVE), room(184, isChipShown = false))
        assertEquals(BarRoom(Constraints.Infinity, isWrapped = false, ChipPlace.ABOVE), room(120, isWrapped = false))
        assertEquals(BarRoom(Constraints.Infinity, isWrapped = true, ChipPlace.ABOVE), room(Constraints.Infinity))
    }

    @Test
    fun withLittleRoomTheTextIsBesideTheButton() {
        assertEquals(BarRoom(40, isWrapped = false, ChipPlace.ABOVE), room(179))
        assertEquals(BarRoom(40, isWrapped = false, ChipPlace.ABOVE), room(116))
        assertEquals(BarRoom(30, isWrapped = false, ChipPlace.ABOVE), room(144, line = 30f))
        // At 2.625 pixels per dp.
        val rounded = Constraints(maxHeight = 320)
            .barRoom(210, 63, 52.5f, chip = 94, isChipShown = true, fitsBeside = true, shared = 53, isWrapped = true)
        assertEquals(BarRoom(105, isWrapped = false, ChipPlace.ABOVE), rounded)
    }

    @Test
    fun withoutRoomAboveTheTextTheChipIsBesideIt() {
        assertEquals(BarRoom(40, isWrapped = false, ChipPlace.BESIDE), room(115))
        assertEquals(BarRoom(24, isWrapped = false, ChipPlace.BESIDE), room(115, isWrapped = false, line = 24f))
        assertEquals(
            BarRoom(Constraints.Infinity, isWrapped = false, ChipPlace.BESIDE),
            room(115, isWrapped = false, isChipShown = false),
        )
        assertEquals(ChipPlace.BESIDE, room(130, line = 100f).chip)
    }

    @Test
    fun theChipGoesOnlyIfItFitsNowhere() {
        assertEquals(ChipPlace.ABOVE, room(116, fitsBeside = false).chip)
        assertEquals(ChipPlace.NONE, room(115, fitsBeside = false).chip)
    }

    @Test
    fun theListGetsOnlyWhatTheTextAndTheButtonLeave() {
        val small = Constraints(maxHeight = 300)
        assertEquals(184, small.roomAbove(116))
        assertEquals(0, small.roomAbove(320))
        assertEquals(Constraints.Infinity, Constraints().roomAbove(116))
        assertEquals(40, small.listRoom(260, line = 20f))
        assertEquals(0, small.listRoom(261, line = 20f))
        assertEquals(Constraints.Infinity, Constraints().listRoom(116, line = 20f))
    }

    @Test
    fun aLineIsCutOffWhereTheListGoesOn() {
        assertEquals(154.dp, seenHeight(20.dp))
    }

    @Test
    fun whatGoesAwayIsStillSeenMeanwhile() {
        val row = ChangesRow()
        row.show(two)
        row.toggle()
        assertTrue(row.isShown)
        assertTrue(row.isOpen)
        row.show(null)
        assertFalse(row.isShown)
        assertEquals(two, row.changes)
    }

    @Test
    fun theListOfTheNextChangesIsClosed() {
        val row = ChangesRow()
        row.show(two)
        row.toggle()
        row.show(null)
        row.show(ComposerChanges(listOf("✓ Run")) {})
        assertTrue(row.isShown)
        assertFalse(row.isOpen)
    }

    @Test
    fun aChipThatGoesAwayDoesNotOpen() {
        val row = ChangesRow()
        row.show(two)
        row.show(null)
        row.toggle()
        assertFalse(row.isOpen)
        row.show(two)
        assertFalse(row.isOpen)
    }

    @Test
    fun theMarkOfATickHasAColumnOfItsOwn() {
        val view = """{"title":"Plan","state":"active","children":[
            {"type":"item","name":"task.0","title":"Water the plants","checked":false},
            {"type":"item","name":"task.1","title":"Run","checked":true}]}"""
        val card = Card.of(Json.parseToJsonElement(view))!!
        val inputs = CardInputs()
        val key = CardKey(1L, "plan")
        for ((item, isOn) in card.children.zip(listOf(true, false))) {
            inputs.set(key, card, item as CardNode.Control, InputValue.Tick(isOn))
        }
        val lines = inputs.untold(key, card).map { it.line }
        assertEquals(listOf("✓" to "Water the plants", "✗" to "Run"), lines.map(::markAndWords))
        assertEquals(null to "Note: ✓ done", markAndWords("Note: ✓ done"))
    }
}
