package io.github.m4r1vs.heycomputer.wear.notify

import io.github.m4r1vs.heycomputer.wear.text.MarkdownDetector
import io.github.m4r1vs.heycomputer.wire.NotificationAction

/**
 * Watch-specific notification policy: drops phone-only actions like "copy" and avoids dumping
 * raw Markdown syntax into watch notifications.
 */
object WearNotificationPolicy {
    const val RICH_ANSWER_PREVIEW = "Rich answer — tap to open on phone"

    val WATCH_ANSWER_ACTIONS = listOf(
        NotificationAction(id = "reply", label = "Reply"),
    )

    fun offeredWatchActions(
        actions: List<NotificationAction>,
        conversationId: Long?,
        turnId: Long?,
        isQuestion: Boolean,
    ): List<NotificationAction> = actions.filter { action ->
        when (action.id) {
            "yes", "no" -> isQuestion && conversationId != null
            "reply" -> if (isQuestion) conversationId != null else turnId != null
            else -> false
        }
    }

    fun formatWatchNotificationBody(raw: String): String {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return "Tap to open"
        if (MarkdownDetector.requiresPhoneHandoff(trimmed)) {
            return RICH_ANSWER_PREVIEW
        }
        return MarkdownDetector.prepareWatchPlainText(trimmed).ifEmpty { "Tap to open" }
    }
}
