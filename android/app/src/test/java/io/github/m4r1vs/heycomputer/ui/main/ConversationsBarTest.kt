package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.runtime.saveable.SaverScope
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.unit.Density
import kotlin.math.abs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ConversationsBarTest {
    private val density = Density(1f)
    private val width = 411f

    @Test
    fun theBarIsACircleAroundItsIconAndThenAPillWithinTheMargins() {
        val icon = density.searchBounds(0f, width)
        assertEquals(40f, icon.width, 0.01f)
        assertEquals(40f, icon.height, 0.01f)
        assertEquals(width - 76f, icon.center.x, 0.01f)

        val open = density.searchBounds(1f, width)
        assertEquals(Rect(12f, 4f, width - 12f, 60f), open)
    }

    @Test
    fun theBarGrowsWithoutAJumpAndIsNeverHigherThanWide() {
        var last = density.searchBounds(0f, width)
        for (step in 1..100) {
            val next = density.searchBounds(step / 100f, width)
            assertTrue("at $step", next.width >= next.height)
            assertTrue("at $step", next.left <= last.left && abs(next.left - last.left) < 5f)
            last = next
        }
    }

    @Test
    fun aSpringThatSwingsTooFarStaysOnTheScreenAndRound() {
        val beyond = density.searchBounds(1.03f, width)
        assertTrue(beyond.left > 0f && beyond.right < width)
        val before = density.searchBounds(-0.2f, width)
        assertEquals(before.width, before.height, 0.01f)
        assertTrue(before.width >= 32f)
    }

    @Test
    fun theListStandsStillWhileTheFiltersTakeThePlaceOfTheTitle() = with(density) {
        for (progress in listOf(-0.1f, 0f, 0.4f, 1f, 1.1f)) assertEquals(80f, headerRoom(progress, 80f, 1f), 0.01f)
    }

    @Test
    fun theListMovesUpWithoutFiltersAndALargeFontLeavesNoHole() = with(density) {
        assertEquals(80f, headerRoom(0f, 80f, 0f), 0.01f)
        assertEquals(40f, headerRoom(0.5f, 80f, 0f), 0.01f)
        assertEquals(0f, headerRoom(1.1f, 80f, 0f), 0.01f)
        assertEquals(120f, headerRoom(0f, 120f, 1f), 0.01f)
        assertEquals(88f, headerRoom(1f, 120f, 1f), 0.01f)
    }

    @Test
    fun theCollapsedTitleIsInTheMiddleOfTheRow() = with(density) {
        assertEquals(64f, titlePlace(0f, height = 60f, small = 0.6f).top, 0.01f)
        val place = titlePlace(1f, height = 60f, small = 0.6f)
        assertEquals(64f - place.top, place.top + 60f * place.scale, 0.01f)
    }

    @Test
    fun theRipplingEdgeMeetsTheUpperHalfAtBothEnds() {
        val bar = Rect(12f, 4f, 399f, 60f)
        fun at(way: Float) = edgePoint(bar, way, inset = 0f, height = 2.5f, wavelength = 36f, phase = 0.3f)
        assertEquals(bar.left, at(0f).x, 0.01f)
        assertEquals(bar.center.y, at(0f).y, 0.01f)
        assertEquals(bar.right, at(1f).x, 0.01f)
        assertEquals(bar.center.y, at(1f).y, 0.01f)
        for (step in 0..100) assertTrue(at(step / 100f).y <= bar.bottom + 2.5f)
    }

    @Test
    fun onlyFiltersThatFindSomethingAreOffered() {
        val none = ConversationFilter.offered(listOf(row(ConversationPhase.WAITS), row(ConversationPhase.DONE)), chosen = null)
        assertEquals(emptyList<ConversationFilter>(), none)
        val asks = ConversationFilter.offered(listOf(row(ConversationPhase.ASKS)), chosen = null)
        assertEquals(listOf(ConversationFilter.NEEDS_INPUT), asks)
        val both = ConversationFilter.offered(listOf(row(ConversationPhase.RUNS), row(ConversationPhase.ASKS)), chosen = null)
        assertEquals(ConversationFilter.entries.toList(), both)
    }

    @Test
    fun aChosenFilterCanStillBeSwitchedOffWhenItFindsNothing() {
        val offered = ConversationFilter.offered(emptyList(), chosen = ConversationFilter.RUNNING)
        assertEquals(listOf(ConversationFilter.RUNNING), offered)
    }

    @Test
    fun aClosedSearchAsksForNothingAndAReopenedOneStartsEmpty() {
        val state = ConversationsBarState(isSearching = true, text = "train", filter = ConversationFilter.RUNNING)
        assertEquals("train", state.query)
        assertTrue(state.isNarrowed)
        assertEquals(1f, state.progress, 0f)

        state.close()
        assertEquals("", state.query)
        assertNull(state.filter)
        assertFalse(state.isNarrowed)

        state.open()
        assertEquals("", state.query)
        assertNull(state.filter)
    }

    @Test
    fun aSearchThatIsAskedForAgainKeepsItsText() {
        val state = ConversationsBarState(isSearching = true, text = "train")
        state.openGrown()
        assertEquals("train", state.query)
    }

    @Test
    fun aSearchSurvivesANewActivity() {
        val state = ConversationsBarState(isSearching = true, text = "train", filter = ConversationFilter.NEEDS_INPUT)
        val saved = with(ConversationsBarState.Saver) { SaverScope { true }.save(state) }
        val restored = ConversationsBarState.Saver.restore(checkNotNull(saved))
        assertEquals("train", restored?.query)
        assertEquals(ConversationFilter.NEEDS_INPUT, restored?.filter)
        assertEquals(1f, restored?.progress)
    }

    private fun row(phase: ConversationPhase) = ListedConversation(id = 1L, title = "", phase = phase, line = "")
}
