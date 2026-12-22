package io.github.m4r1vs.heycomputer.notify

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NotificationStatePolicyTest {
    @Test
    fun formatElapsedChipHandlesBoundsAndLengthLimit() {
        val cases = listOf(
            0L to "0:00",
            5_000L to "0:05",
            83_000L to "1:23",
            3_599_000L to "59:59",
            3_900_000L to "1h05m",
            -10_000L to "0:00",
            (1200L * 3600L * 1000L) to "999h59m",
        )
        for ((elapsedMs, expected) in cases) {
            val formatted = formatElapsedChip(elapsedMs)
            assertEquals("elapsedMs=$elapsedMs", expected, formatted)
            assertTrue("chip '$formatted' exceeds 7 chars", formatted.length <= 7)
        }
    }

    @Test
    fun computeLiveProgressReturnsExpectedMilestones() {
        assertEquals(
            15,
            computeLiveProgress(
                hasTurnId = false,
                hasStatusOrProgress = false,
                hasStreamedText = false,
                hasPendingQuestion = false,
            ),
        )
        assertEquals(
            25,
            computeLiveProgress(
                hasTurnId = true,
                hasStatusOrProgress = false,
                hasStreamedText = false,
                hasPendingQuestion = false,
            ),
        )
        assertEquals(
            40,
            computeLiveProgress(
                hasTurnId = true,
                hasStatusOrProgress = true,
                hasStreamedText = false,
                hasPendingQuestion = false,
            ),
        )
        assertEquals(
            75,
            computeLiveProgress(
                hasTurnId = true,
                hasStatusOrProgress = true,
                hasStreamedText = true,
                hasPendingQuestion = false,
            ),
        )
        assertEquals(
            90,
            computeLiveProgress(
                hasTurnId = true,
                hasStatusOrProgress = true,
                hasStreamedText = true,
                hasPendingQuestion = true,
            ),
        )
    }

    @Test
    fun buildLiveContentHandlesQuestionElapsedTitleTruncationAndLastLine() {
        val streaming = buildLiveContent(
            promptText = "A".repeat(70),
            hasTurnId = true,
            progressStatus = "Working",
            latestStatusNote = "Tool call",
            streamedMarkdown = "First line\n\nSecond line   \n   \n",
            pendingQuestionText = null,
            elapsedMs = 83_000L,
        )
        assertFalse(streaming.isQuestion)
        assertEquals("1:23", streaming.shortCriticalText)
        assertEquals(75, streaming.progressPercent)
        assertEquals("Second line", streaming.text)
        assertTrue(streaming.title.length <= 50)
        assertTrue(streaming.title.endsWith("…"))

        val question = buildLiveContent(
            promptText = "Deploy check",
            hasTurnId = true,
            progressStatus = "Waiting",
            latestStatusNote = null,
            streamedMarkdown = "Draft answer",
            pendingQuestionText = "Proceed with restart?",
            elapsedMs = 83_000L,
        )
        assertTrue(question.isQuestion)
        assertEquals("Reply?", question.shortCriticalText)
        assertEquals(90, question.progressPercent)
        assertEquals("Proceed with restart?", question.text)
    }

    @Test
    fun deduplicatorSuppressesViewedLocalCompletedAndDuplicateEventsWithBoundedEviction() {
        val dedup = TurnNotificationDeduplicator(maxEntries = 2)

        // Viewed turn is suppressed locally and on later server push.
        assertFalse(dedup.shouldNotifyLocalCompletion(turnId = 10L, isUserViewing = true))
        assertFalse(dedup.shouldNotifyLocalCompletion(turnId = 10L, isUserViewing = false))
        assertFalse(dedup.shouldNotifyServerPush(eventId = "evt-10", turnId = 10L, isUserViewing = false))

        // Local completion deduplicates later server push for the same turnId.
        assertTrue(dedup.shouldNotifyLocalCompletion(turnId = 20L, isUserViewing = false))
        dedup.recordNotified(eventId = null, turnId = 20L)
        assertFalse(dedup.shouldNotifyServerPush(eventId = "evt-20", turnId = 20L, isUserViewing = false))

        // Duplicate eventId is suppressed.
        assertTrue(dedup.shouldNotifyServerPush(eventId = "evt-a", turnId = null, isUserViewing = false))
        dedup.recordNotified(eventId = "evt-a", turnId = null)
        assertFalse(dedup.shouldNotifyServerPush(eventId = "evt-a", turnId = null, isUserViewing = false))

        // Bounded FIFO eviction drops oldest notified eventId ("evt-a") once maxEntries=2 is exceeded.
        dedup.recordNotified(eventId = "evt-b", turnId = null)
        dedup.recordNotified(eventId = "evt-c", turnId = null)
        assertFalse(dedup.shouldNotifyServerPush(eventId = "evt-b", turnId = null, isUserViewing = false))
        assertFalse(dedup.shouldNotifyServerPush(eventId = "evt-c", turnId = null, isUserViewing = false))
        assertTrue(dedup.shouldNotifyServerPush(eventId = "evt-a", turnId = null, isUserViewing = false))

        // Bounded FIFO eviction drops oldest viewed turnId (10L) once maxEntries=2 is exceeded.
        dedup.markViewed(30L)
        dedup.markViewed(40L)
        assertFalse(dedup.shouldNotifyLocalCompletion(turnId = 30L, isUserViewing = false))
        assertFalse(dedup.shouldNotifyLocalCompletion(turnId = 40L, isUserViewing = false))
        assertTrue(dedup.shouldNotifyLocalCompletion(turnId = 10L, isUserViewing = false))
    }

    @Test
    fun notificationIdForNeverCollidesWithLiveNotificationId() {
        val samples = listOf(
            Triple(null, null, null),
            Triple(0L, null, null),
            Triple(1L, 2L, "evt-1"),
            Triple(null, 999L, null),
            Triple(null, null, "morning-brief-2026-12-21"),
            Triple(-1L, -2L, ""),
        )
        for ((conversationId, turnId, eventId) in samples) {
            val id = notificationIdFor(conversationId, turnId, eventId)
            assertTrue("Expected notificationId >= 2000, got $id", id >= 2000)
            assertTrue("notificationId collided with LIVE_NOTIFICATION_ID", id != LIVE_NOTIFICATION_ID)
        }
    }
}
