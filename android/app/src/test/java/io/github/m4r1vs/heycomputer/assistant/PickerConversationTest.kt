package io.github.m4r1vs.heycomputer.assistant

import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.TurnOrigin
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PickerConversationTest {

    @Test
    fun activeThreadsAppearFirstAndDeduplicateHistoryItems() {
        val feed = Reply.HistoryFeed(
            nowMs = 1_000L,
            activeThreads = listOf(
                activeThread(
                    id = 501L,
                    conversationId = 10L,
                    status = TurnStatus.NEEDS_ATTENTION,
                    title = "Commute plan",
                    request = "Plan ride",
                    elapsedSecs = 184L,
                    latestStatus = "Checking weather",
                    pendingQuestion = PendingQuestion(
                        question = "Move meeting to 10:30?",
                        kind = QuestionKind.YES_NO,
                        askedAtMs = 900L,
                    ),
                ),
                // Duplicate conversationId in activeThreads is skipped.
                activeThread(
                    id = 502L,
                    conversationId = 10L,
                    status = TurnStatus.RUNNING,
                    title = "Duplicate active",
                    request = "Duplicate",
                    elapsedSecs = 12L,
                ),
                activeThread(
                    id = 503L,
                    conversationId = 11L,
                    status = TurnStatus.RUNNING,
                    title = "Kitchen quotes",
                    request = "Compare quotes",
                    elapsedSecs = 47L,
                    latestStatus = "Reading quote-2.pdf",
                ),
            ),
            items = listOf(
                // Already represented as an active thread -> skipped.
                historyItem(
                    id = 400L,
                    conversationId = 10L,
                    title = "Commute plan",
                    relativeTime = "12 minutes ago",
                ),
                historyItem(
                    id = 401L,
                    conversationId = 20L,
                    title = "Shopping list",
                    requestPreview = "Add oat milk",
                    answerPreview = "Added oat milk.",
                    relativeTime = "yesterday",
                ),
                // Duplicate conversationId in items -> skipped.
                historyItem(
                    id = 399L,
                    conversationId = 20L,
                    title = "Shopping list older",
                    relativeTime = "2 days ago",
                ),
            ),
        )

        val result = buildPickerConversations(feed)

        assertEquals(listOf(10L, 11L, 20L), result.map { it.conversationId })

        val first = result[0]
        assertTrue(first.isActive)
        assertTrue(first.hasPendingQuestion)
        assertEquals(501L, first.latestTurnId)
        assertEquals("Commute plan", first.title)
        assertEquals("Move meeting to 10:30?", first.subtitle)
        assertEquals("3m 04s", first.ageOrElapsed)
        assertEquals("Plan ride", first.requestPreview)

        val second = result[1]
        assertTrue(second.isActive)
        assertFalse(second.hasPendingQuestion)
        assertEquals("Reading quote-2.pdf", second.subtitle)
        assertEquals("47s", second.ageOrElapsed)

        val third = result[2]
        assertFalse(third.isActive)
        assertFalse(third.hasPendingQuestion)
        assertEquals(401L, third.latestTurnId)
        assertEquals("Added oat milk.", third.subtitle)
        assertEquals("1d", third.ageOrElapsed)
        assertNull(third.errorPreview)
    }

    @Test
    fun capsListToLimitAndHandlesZeroOrNegativeLimit() {
        val feed = Reply.HistoryFeed(
            nowMs = 0L,
            activeThreads = listOf(
                activeThread(id = 1L, conversationId = 1L, status = TurnStatus.RUNNING),
                activeThread(id = 2L, conversationId = 2L, status = TurnStatus.QUEUED),
            ),
            items = (3L..12L).map { id ->
                historyItem(id = id * 10, conversationId = id, title = "Conv $id")
            },
        )

        assertEquals(MAX_PICKER_CONVERSATIONS, buildPickerConversations(feed).size)
        assertEquals(listOf(1L, 2L, 3L), buildPickerConversations(feed, limit = 3).map { it.conversationId })
        assertEquals(listOf(1L), buildPickerConversations(feed, limit = 1).map { it.conversationId })
        assertTrue(buildPickerConversations(feed, limit = 0).isEmpty())
        assertTrue(buildPickerConversations(feed, limit = -5).isEmpty())
    }

    @Test
    fun fallbackTitlesSubtitlesAndElapsedFormatting() {
        val feed = Reply.HistoryFeed(
            nowMs = 0L,
            activeThreads = listOf(
                activeThread(
                    id = 100L,
                    conversationId = 1L,
                    status = TurnStatus.QUEUED,
                    title = "",
                    request = "",
                    elapsedSecs = -5L,
                    latestStatus = "   ",
                ),
                activeThread(
                    id = 101L,
                    conversationId = 2L,
                    status = TurnStatus.RUNNING,
                    title = "   ",
                    request = "Check flights",
                    elapsedSecs = 60L,
                    latestStatus = null,
                ),
            ),
            items = listOf(
                historyItem(
                    id = 200L,
                    conversationId = 3L,
                    status = TurnStatus.FAILED,
                    title = "",
                    requestPreview = "Turn off lights",
                    answerPreview = "",
                    errorPreview = "Timed out",
                    relativeTime = "",
                    createdLocal = "2026-01-01 12:00",
                ),
                historyItem(
                    id = 201L,
                    conversationId = 4L,
                    title = "",
                    requestPreview = "",
                    answerPreview = "",
                    errorPreview = "   ",
                    relativeTime = "just now",
                ),
                historyItem(
                    id = 202L,
                    conversationId = 5L,
                    title = "Fallback to request",
                    requestPreview = "Only request preview",
                    answerPreview = "   ",
                    relativeTime = "45 seconds ago",
                ),
            ),
        )

        val result = buildPickerConversations(feed)

        assertEquals("Conversation #1", result[0].title)
        assertEquals("Queued", result[0].subtitle)
        assertEquals("0s", result[0].ageOrElapsed)

        assertEquals("Check flights", result[1].title)
        assertEquals("Working…", result[1].subtitle)
        assertEquals("1m 00s", result[1].ageOrElapsed)

        assertEquals("Turn off lights", result[2].title)
        assertEquals("Timed out", result[2].subtitle)
        assertEquals("Timed out", result[2].errorPreview)
        assertEquals("2026-01-01 12:00", result[2].ageOrElapsed)

        assertEquals("Conversation #4", result[3].title)
        assertEquals("", result[3].subtitle)
        assertNull(result[3].errorPreview)
        assertEquals("now", result[3].ageOrElapsed)

        assertEquals("Only request preview", result[4].subtitle)
        assertEquals("45s", result[4].ageOrElapsed)
    }

    @Test
    fun formatCompactAgeHandlesCommonRelativeStrings() {
        assertEquals("12m", formatCompactAge("12 minutes ago"))
        assertEquals("1m", formatCompactAge("1 minute ago"))
        assertEquals("2h", formatCompactAge("2 hours ago"))
        assertEquals("3d", formatCompactAge("3 days ago"))
        assertEquals("1d", formatCompactAge("yesterday"))
        assertEquals("1d", formatCompactAge("Yesterday"))
        assertEquals("now", formatCompactAge("just now"))
        assertEquals("now", formatCompactAge("now"))
        assertEquals("45s", formatCompactAge("45 seconds ago"))
        assertEquals("2w", formatCompactAge("2 weeks ago"))
        assertEquals("4m", formatCompactAge("4m ago"))
        assertEquals("12m", formatCompactAge("12m"))
        assertEquals("2026-01-01 12:00", formatCompactAge("  2026-01-01 12:00  "))
        assertEquals("", formatCompactAge("   "))
    }

    private fun activeThread(
        id: Long,
        conversationId: Long,
        status: TurnStatus,
        title: String = "Active $conversationId",
        request: String = "Request $conversationId",
        elapsedSecs: Long = 10L,
        latestStatus: String? = null,
        pendingQuestion: PendingQuestion? = null,
    ) = HistoryActiveThread(
        id = id,
        conversationId = conversationId,
        lane = Lane.THREAD,
        status = status,
        createdAtMs = 0L,
        elapsedSecs = elapsedSecs,
        title = title,
        request = request,
        origin = TurnOrigin.TYPED,
        latestStatus = latestStatus,
        pendingQuestion = pendingQuestion,
    )

    private fun historyItem(
        id: Long,
        conversationId: Long,
        status: TurnStatus = TurnStatus.COMPLETED,
        title: String = "Item $conversationId",
        requestPreview: String = "Req $conversationId",
        answerPreview: String = "Ans $conversationId",
        errorPreview: String? = null,
        relativeTime: String = "5 minutes ago",
        createdLocal: String = "2026-01-01 12:00",
    ) = HistoryItem(
        id = id,
        conversationId = conversationId,
        turnCount = 1L,
        lane = Lane.THREAD,
        status = status,
        origin = TurnOrigin.TYPED,
        createdAtMs = 0L,
        createdLocal = createdLocal,
        createdDate = "2026-01-01",
        relativeTime = relativeTime,
        title = title,
        requestPreview = requestPreview,
        answerPreview = answerPreview,
        widgetCount = 0L,
        hasAnswer = errorPreview == null,
        errorPreview = errorPreview,
    )
}
