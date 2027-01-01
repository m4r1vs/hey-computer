package io.github.m4r1vs.heycomputer.assistant

import androidx.compose.material.icons.rounded.Check
import io.github.m4r1vs.heycomputer.ui.theme.question
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.TurnOrigin
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import java.time.ZoneId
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
                    createdAtMs = NOW,
                ),
                historyItem(
                    id = 401L,
                    conversationId = 20L,
                    title = "Shopping list",
                    requestPreview = "Add oat milk",
                    answerPreview = "Added oat milk.",
                    createdAtMs = NOW - 26L * HOUR,
                ),
                // Duplicate conversationId in items -> skipped.
                historyItem(
                    id = 399L,
                    conversationId = 20L,
                    title = "Shopping list older",
                    createdAtMs = NOW - 50L * HOUR,
                ),
            ),
        )

        val result = pickerConversations(feed)

        assertEquals(listOf(10L, 11L, 20L), result.map { it.conversationId })

        val first = result[0]
        assertTrue(first.isActive)
        assertTrue(first.hasPendingQuestion)
        assertEquals(501L, first.latestTurnId)
        assertEquals("Commute plan", first.title)
        assertEquals("Move meeting to 10:30?", first.subtitle)
        assertEquals("3m 4s", first.ageOrElapsed)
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
        assertEquals("Yesterday", third.ageOrElapsed)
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
                    createdAtMs = NOW - 2L * HOUR,
                ),
                historyItem(
                    id = 201L,
                    conversationId = 4L,
                    title = "",
                    requestPreview = "",
                    answerPreview = "",
                    errorPreview = "   ",
                    createdAtMs = NOW,
                ),
                historyItem(
                    id = 202L,
                    conversationId = 5L,
                    title = "Fallback to request",
                    requestPreview = "Only request preview",
                    answerPreview = "   ",
                    createdAtMs = NOW - 100L * HOUR,
                ),
            ),
        )

        val result = pickerConversations(feed)

        assertEquals("Conversation #1", result[0].title)
        assertEquals("Queued", result[0].subtitle)
        assertEquals("0s", result[0].ageOrElapsed)

        assertEquals("Check flights", result[1].title)
        assertEquals("Thinking…", result[1].subtitle)
        assertEquals("1m 0s", result[1].ageOrElapsed)

        assertEquals("Turn off lights", result[2].title)
        assertEquals("Could not answer", result[2].subtitle)
        assertTrue(result[2].isFailed)
        assertEquals("Timed out", result[2].errorPreview)
        assertEquals("2h ago", result[2].ageOrElapsed)

        assertEquals("Conversation #4", result[3].title)
        assertEquals("", result[3].subtitle)
        assertNull(result[3].errorPreview)
        assertEquals("Just now", result[3].ageOrElapsed)

        assertEquals("Only request preview", result[4].subtitle)
        assertEquals("4d ago", result[4].ageOrElapsed)
    }

    @Test
    fun whatNobodyHasSeenComesBeforeTheRest() {
        val feed = Reply.HistoryFeed(
            nowMs = NOW,
            activeThreads = listOf(activeThread(id = 1L, conversationId = 1L, status = TurnStatus.QUEUED)),
            items = listOf(
                historyItem(id = 40L, conversationId = 4L),
                historyItem(id = 30L, conversationId = 3L).copy(unseen = true),
                historyItem(id = 20L, conversationId = 2L),
            ),
        )
        assertEquals(listOf(1L, 3L, 4L, 2L), pickerConversations(feed).map { it.conversationId })
    }

    private fun pickerConversations(feed: Reply.HistoryFeed) =
        buildPickerConversations(feed, nowMs = NOW, zone = ZoneId.of("UTC"))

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
        createdAtMs: Long = NOW - 5L * 60_000L,
    ) = HistoryItem(
        id = id,
        conversationId = conversationId,
        turnCount = 1L,
        lane = Lane.THREAD,
        status = status,
        origin = TurnOrigin.TYPED,
        createdAtMs = createdAtMs,
        createdLocal = "2026-01-01 12:00",
        createdDate = "2026-01-01",
        relativeTime = "",
        title = title,
        requestPreview = requestPreview,
        answerPreview = answerPreview,
        widgetCount = 0L,
        hasAnswer = errorPreview == null,
        errorPreview = errorPreview,
    )

    private companion object {
        const val HOUR = 3_600_000L

        /** 2027-01-01, 12:00 UTC. */
        const val NOW = 1_798_804_800_000L
    }
}
