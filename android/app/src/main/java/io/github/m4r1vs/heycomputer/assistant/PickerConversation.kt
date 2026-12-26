package io.github.m4r1vs.heycomputer.assistant

import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import java.util.Locale

const val MAX_PICKER_CONVERSATIONS = 6

data class PickerConversation(
    val conversationId: Long,
    val latestTurnId: Long,
    val title: String,
    val subtitle: String,
    val ageOrElapsed: String,
    val status: TurnStatus,
    val isActive: Boolean,
    val hasPendingQuestion: Boolean = false,
    val requestPreview: String = "",
    val answerPreview: String = "",
    val errorPreview: String? = null,
)

private val COMPACT_AGE_REGEX = Regex(
    """^(\d+)\s*(seconds?|secs?|s|minutes?|mins?|m|hours?|hrs?|h|days?|d|weeks?|wks?|w|months?|mos?|years?|yrs?|y)(?:\s+ago)?$""",
    RegexOption.IGNORE_CASE,
)

fun buildPickerConversations(
    feed: Reply.HistoryFeed,
    limit: Int = MAX_PICKER_CONVERSATIONS,
): List<PickerConversation> {
    val maxItems = limit.coerceAtLeast(0)
    if (maxItems == 0) return emptyList()

    val seen = HashSet<Long>(maxItems)
    val result = ArrayList<PickerConversation>(maxItems)

    for (thread in feed.activeThreads) {
        if (result.size >= maxItems) break
        if (!seen.add(thread.conversationId)) continue
        result += PickerConversation(
            conversationId = thread.conversationId,
            latestTurnId = thread.id,
            title = thread.title.ifBlank {
                thread.request.ifBlank { "Conversation #${thread.conversationId}" }
            },
            subtitle = thread.pendingQuestion?.question?.takeIf { it.isNotBlank() }
                ?: thread.latestStatus?.takeIf { it.isNotBlank() }
                ?: if (thread.status == TurnStatus.QUEUED) "Queued" else "Working…",
            ageOrElapsed = formatElapsed(thread.elapsedSecs),
            status = thread.status,
            isActive = true,
            hasPendingQuestion = thread.pendingQuestion != null,
            requestPreview = thread.request,
        )
    }

    for (item in feed.items) {
        if (result.size >= maxItems) break
        if (!seen.add(item.conversationId)) continue
        result += PickerConversation(
            conversationId = item.conversationId,
            latestTurnId = item.id,
            title = item.title.ifBlank {
                item.requestPreview.ifBlank { "Conversation #${item.conversationId}" }
            },
            subtitle = item.errorPreview?.takeIf { it.isNotBlank() }
                ?: item.answerPreview.takeIf { it.isNotBlank() }
                ?: item.requestPreview,
            ageOrElapsed = formatCompactAge(item.relativeTime.ifBlank { item.createdLocal }),
            status = item.status,
            isActive = false,
            hasPendingQuestion = false,
            requestPreview = item.requestPreview,
            answerPreview = item.answerPreview,
            errorPreview = item.errorPreview?.takeIf { it.isNotBlank() },
        )
    }

    return result
}

fun formatCompactAge(raw: String): String {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return ""
    val lower = trimmed.lowercase(Locale.ROOT)
    if (lower == "just now" || lower == "now") return "now"
    if (lower == "yesterday") return "1d"

    val match = COMPACT_AGE_REGEX.matchEntire(lower) ?: return trimmed
    val value = match.groupValues[1]
    val unitToken = match.groupValues[2]
    val unit = when {
        unitToken.startsWith("mo") -> "mo"
        unitToken.startsWith("s") -> "s"
        unitToken.startsWith("m") -> "m"
        unitToken.startsWith("h") -> "h"
        unitToken.startsWith("d") -> "d"
        unitToken.startsWith("w") -> "w"
        unitToken.startsWith("y") -> "y"
        else -> return trimmed
    }
    return "$value$unit"
}

private fun formatElapsed(elapsedSecs: Long): String {
    val clamped = elapsedSecs.coerceAtLeast(0L)
    val mins = clamped / 60L
    val rem = clamped % 60L
    return if (mins > 0L) {
        "${mins}m ${rem.toString().padStart(2, '0')}s"
    } else {
        "${rem}s"
    }
}
