package io.github.m4r1vs.heycomputer.wear.notify

import io.github.m4r1vs.heycomputer.wear.service.WearConnectionService
import io.github.m4r1vs.heycomputer.wire.NotificationAction
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class WearNotificationPolicyTest {
    @Test
    fun offeredWatchActionsDropsCopyAndKeepsWatchFriendlyActions() {
        val actions = listOf(
            NotificationAction(id = "yes", label = "Yes"),
            NotificationAction(id = "no", label = "No"),
            NotificationAction(id = "reply", label = "Reply"),
            NotificationAction(id = "copy", label = "Copy"),
        )
        val forQuestion = WearNotificationPolicy.offeredWatchActions(
            actions = actions,
            conversationId = 10L,
            turnId = 20L,
            isQuestion = true,
        )
        assertEquals(listOf("yes", "no", "reply"), forQuestion.map { it.id })

        val forAnswer = WearNotificationPolicy.offeredWatchActions(
            actions = actions,
            conversationId = 10L,
            turnId = 20L,
            isQuestion = false,
        )
        assertEquals(listOf("reply"), forAnswer.map { it.id })
    }

    @Test
    fun formatWatchNotificationBodyReplacesRichMarkdown() {
        assertEquals(
            WearNotificationPolicy.RICH_ANSWER_PREVIEW,
            WearNotificationPolicy.formatWatchNotificationBody("| A | B |\n|---|---|\n| 1 | 2 |"),
        )
        assertEquals(
            "Rain starts at 4 PM.",
            WearNotificationPolicy.formatWatchNotificationBody("Rain starts at **4 PM**."),
        )
    }

    @Test
    fun servicePolicyRunsWhenEnrolledAndBackgroundOrLiveTurn() {
        assertFalse(WearConnectionService.shouldKeepRunning(isEnrolled = false, backgroundEnabled = true, isTurnLive = true))
        assertTrue(WearConnectionService.shouldKeepRunning(isEnrolled = true, backgroundEnabled = true, isTurnLive = false))
        assertTrue(WearConnectionService.shouldKeepRunning(isEnrolled = true, backgroundEnabled = false, isTurnLive = true))
        assertFalse(WearConnectionService.shouldKeepRunning(isEnrolled = true, backgroundEnabled = false, isTurnLive = false))
    }
}
