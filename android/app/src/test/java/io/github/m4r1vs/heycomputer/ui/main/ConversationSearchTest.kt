package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.TurnOrigin
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ConversationSearchTest {

    @Test
    fun blankQueryReturnsAllItems() {
        val active = listOf(
            activeThread(id = 1L, title = "Kitchen quotes"),
            activeThread(id = 2L, title = "Photo backup"),
        )
        val history = listOf(
            historyItem(id = 10L, title = "Next train"),
            historyItem(id = 11L, title = "Shopping list"),
        )

        assertEquals(active, filterActiveThreads(active, ""))
        assertEquals(active, filterActiveThreads(active, "   \t\n "))
        assertEquals(history, filterHistoryItems(history, ""))
        assertEquals(history, filterHistoryItems(history, "   "))
        assertTrue(activeThreadMatchesQuery(active[0], "  "))
        assertTrue(historyItemMatchesQuery(history[0], ""))
    }

    @Test
    fun historyItemMatchesSingleWordInWhatItSaysCaseInsensitively() {
        val item = historyItem(
            id = 7L,
            title = "Next Train to the Office",
            requestPreview = "What if I take the Bike instead?",
            answerPreview = "Leave by 08:55 along the river.",
            errorPreview = "Timeout reaching timetable",
            scheduleName = "Morning Commute",
            projectSlug = "city-transit",
        )

        assertTrue(historyItemMatchesQuery(item, "train"))
        assertTrue(historyItemMatchesQuery(item, "TRAIN"))
        assertTrue(historyItemMatchesQuery(item, "bike"))
        assertTrue(historyItemMatchesQuery(item, "river"))
        assertTrue(historyItemMatchesQuery(item, "timetable"))
        // The row would not show why it is there.
        assertFalse(historyItemMatchesQuery(item, "commute"))
        assertFalse(historyItemMatchesQuery(item, "city-transit"))
        assertFalse(historyItemMatchesQuery(item, "airplane"))
    }

    @Test
    fun historyItemRequiresEveryTokenForMultiWordQueries() {
        val commute = historyItem(
            id = 1L,
            title = "When does the next train leave?",
            requestPreview = "And if I take the bike instead?",
            answerPreview = "Leave by 08:55.",
        )
        val trainOnly = historyItem(
            id = 2L,
            title = "Train tickets to Berlin",
            requestPreview = "Book ICE for Friday",
            answerPreview = "Booked seat 42.",
        )

        val matched = filterHistoryItems(listOf(commute, trainOnly), "  TRAIN   bike ")
        assertEquals(listOf(commute), matched)
        assertTrue(filterHistoryItems(listOf(commute, trainOnly), "train submarine").isEmpty())
    }

    @Test
    fun activeThreadMatchesTitleRequestStatusAndQuestion() {
        val asking = activeThread(
            id = 201L,
            title = "Plan ride to office",
            request = "Check tomorrow weather",
            latestStatus = "Reading calendar",
            pendingQuestion = PendingQuestion(
                question = "Move the 10:00 sync to 10:30 for a shower?",
                kind = QuestionKind.YES_NO,
                askedAtMs = 1L,
            ),
            scheduleName = "Weekday Briefing",
            projectSlug = "commute-plan",
        )
        val quotes = activeThread(
            id = 202L,
            title = "Kitchen quotes",
            request = "Compare three PDFs",
            latestStatus = "Reading quote-2.pdf",
        )

        assertTrue(activeThreadMatchesQuery(asking, "SHOWER"))
        assertTrue(activeThreadMatchesQuery(asking, "calendar"))
        assertTrue(activeThreadMatchesQuery(asking, "weather"))
        assertFalse(activeThreadMatchesQuery(asking, "briefing"))
        assertFalse(activeThreadMatchesQuery(asking, "commute-plan"))
        assertTrue(activeThreadMatchesQuery(asking, "ride shower"))
        assertFalse(activeThreadMatchesQuery(asking, "ride kitchen"))

        assertEquals(listOf(quotes), filterActiveThreads(listOf(asking, quotes), "quote-2.pdf"))
        assertTrue(filterActiveThreads(listOf(asking, quotes), "nonexistent").isEmpty())
    }

    private fun activeThread(
        id: Long,
        title: String,
        request: String = title,
        latestStatus: String? = null,
        pendingQuestion: PendingQuestion? = null,
        scheduleName: String? = null,
        projectSlug: String? = null,
    ) = HistoryActiveThread(
        id = id,
        conversationId = id,
        lane = Lane.THREAD,
        status = if (pendingQuestion != null) TurnStatus.NEEDS_ATTENTION else TurnStatus.RUNNING,
        createdAtMs = id,
        elapsedSecs = 30L,
        title = title,
        request = request,
        origin = TurnOrigin.TYPED,
        scheduleName = scheduleName,
        projectSlug = projectSlug,
        latestStatus = latestStatus,
        pendingQuestion = pendingQuestion,
    )

    private fun historyItem(
        id: Long,
        title: String,
        requestPreview: String = title,
        answerPreview: String = "",
        errorPreview: String? = null,
        scheduleName: String? = null,
        projectSlug: String? = null,
    ) = HistoryItem(
        id = id,
        conversationId = id,
        turnCount = 1L,
        lane = Lane.THREAD,
        status = if (errorPreview == null) TurnStatus.COMPLETED else TurnStatus.FAILED,
        origin = TurnOrigin.TYPED,
        scheduleName = scheduleName,
        createdAtMs = id,
        createdLocal = "2026-01-01 12:00",
        createdDate = "2026-01-01",
        relativeTime = "5 minutes ago",
        title = title,
        requestPreview = requestPreview,
        answerPreview = answerPreview,
        widgetCount = 0L,
        hasAnswer = answerPreview.isNotBlank(),
        errorPreview = errorPreview,
        projectSlug = projectSlug,
    )
}
