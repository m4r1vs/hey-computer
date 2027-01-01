package io.github.m4r1vs.heycomputer.data

import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import io.github.m4r1vs.heycomputer.wire.TurnWidget
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import org.junit.Assert.assertEquals
import org.junit.Test

class LoadedTurnsTest {
    private fun loaded(ids: Iterable<Long>, hasMore: Boolean) = LoadedTurns(
        ids.map {
            TurnRecord(
                id = it,
                lane = Lane.THREAD,
                status = TurnStatus.COMPLETED,
                conversationId = 1L,
                createdAtMs = 0L,
                request = "",
                answer = "",
            )
        },
        hasMore,
    )

    @Test
    fun olderTurnsGoInFront() {
        assertEquals(
            loaded(1L..6L, hasMore = false),
            loaded(4L..6L, hasMore = true).withOlder(loaded(1L..3L, hasMore = false)),
        )
    }

    @Test
    fun aNewTurnKeepsTheOlderOnes() {
        val all = loaded(1L..6L, hasMore = false)
        assertEquals(loaded(1L..7L, hasMore = false), all.withNewest(loaded(5L..7L, hasMore = true)))
    }

    @Test
    fun turnsWithAGapBetweenThemAreNotJoined() {
        val page = loaded(8L..9L, hasMore = true)
        assertEquals(page, loaded(1L..6L, hasMore = false).withNewest(page))
    }

    @Test
    fun aWholeConversationReplacesWhatWasLoaded() {
        val whole = loaded(listOf(1L, 3L), hasMore = false)
        assertEquals(whole, loaded(1L..3L, hasMore = true).withNewest(whole))
        assertEquals(loaded(1L..3L, hasMore = true), LoadedTurns().withNewest(loaded(1L..3L, hasMore = true)))
    }

    private val cutShort = ActiveTurnSnapshot(
        turnId = 7L,
        conversationId = 1L,
        promptText = "What can I cook?",
        streamedMarkdown = "A stew with",
    )

    @Test
    fun whatANudgeCutShortStaysBeforeIt() {
        val nudged = loaded(1L..6L, hasMore = false).withInterrupted(cutShort)
        val later = nudged.withNewest(loaded((5L..6L) + 8L, hasMore = true))
        assertEquals((1L..8L).toList(), later.shown.map { it.id })
        assertEquals("A stew with", later.shown[6].answer)
        assertEquals("What can I cook?", later.shown[6].request)
        assertEquals((1L..6L) + 8L, later.turns.map { it.id })
        assertEquals(later.shown, nudged.withNewest(loaded((1L..6L) + 8L, hasMore = false)).shown)
    }

    @Test
    fun theWidgetsOfWhatANudgeCutShortStayToo() {
        val widgets = listOf(WidgetSpec(id = "trains", kind = "transit_board", title = "Trains"))
        val nudged = LoadedTurns().withInterrupted(cutShort.copy(streamedMarkdown = "", widgets = widgets))
        assertEquals(widgets, nudged.shown.single().widgets)
    }

    @Test
    fun aTurnThatCompletedJustBeforeTheNudgeIsShownOnce() {
        val nudged = loaded(1L..6L, hasMore = false).withInterrupted(cutShort)
        assertEquals(loaded(1L..8L, hasMore = false).turns, nudged.withNewest(loaded(1L..8L, hasMore = false)).shown)
    }

    @Test
    fun aQueuedRecordOfItGivesWay() {
        val queued = loaded(7L..7L, hasMore = false).turns.single().copy(status = TurnStatus.QUEUED)
        assertEquals("A stew with", LoadedTurns(listOf(queued)).withInterrupted(cutShort).shown.single().answer)
    }

    @Test
    fun theLastTurnIsShownAlsoIfItFailed() {
        val failed = loaded(7L..7L, hasMore = false).turns.single().copy(status = TurnStatus.FAILED)
        val shown = loaded(1L..6L, hasMore = false).withUnanswered(failed)
        assertEquals((1L..7L).toList(), shown.shown.map { it.id })
        assertEquals("loaded again", shown, shown.withNewest(loaded(1L..6L, hasMore = false)).withUnanswered(failed))
        assertEquals("nothing else in it", listOf(failed), LoadedTurns().withUnanswered(failed).shown)
    }

    @Test
    fun whatStillRunsIsNoTurnWithoutAnAnswer() {
        val running = loaded(7L..7L, hasMore = false).turns.single().copy(status = TurnStatus.RUNNING)
        assertEquals(LoadedTurns(), LoadedTurns().withUnanswered(running))
    }

    @Test
    fun aTurnThatGoesOnAfterAllIsNotInterrupted() {
        val before = loaded(1L..6L, hasMore = false)
        assertEquals(before, before.withInterrupted(cutShort).withoutInterrupted(7L))
    }

    @Test
    fun aChangedCardTakesThePlaceOfTheOneInItsTurn() {
        val trains = WidgetSpec(id = "trains", slot = "a", kind = "transit_board", title = "Trains")
        val plan = WidgetSpec(id = "plan", kind = "day_plan", title = "Plan")
        val widgets = listOf(trains, plan)
        val changed = listOf(TurnWidget(1L, trains.copy(slot = null, title = "Later trains")))
        assertEquals(listOf(trains.copy(title = "Later trains"), plan), widgets.withCards(1L, changed))
        assertEquals("another turn", widgets, widgets.withCards(2L, changed))
    }
}
