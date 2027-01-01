package io.github.m4r1vs.heycomputer.assistant

import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.theme.question
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import java.time.Instant
import java.time.ZoneId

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
    val isFailed: Boolean = false,
    val isUnseen: Boolean = false,
    val requestPreview: String = "",
    val answerPreview: String = "",
    val errorPreview: String? = null,
)

fun buildPickerConversations(
    feed: Reply.HistoryFeed,
    limit: Int = MAX_PICKER_CONVERSATIONS,
    nowMs: Long = System.currentTimeMillis(),
    zone: ZoneId = ZoneId.systemDefault(),
): List<PickerConversation> {
    val maxItems = limit.coerceAtLeast(0)
    if (maxItems == 0) return emptyList()

    val copy = SharedCopy.shared
    val today = Instant.ofEpochMilli(nowMs).atZone(zone).toLocalDate().toString()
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
                ?: if (thread.status == TurnStatus.QUEUED) copy.list.queued else copy.turn.thinking,
            ageOrElapsed = copy.time.elapsed(thread.elapsedSecs.coerceAtLeast(0L)),
            status = thread.status,
            isActive = true,
            hasPendingQuestion = thread.pendingQuestion != null,
            requestPreview = thread.request,
        )
    }

    // In the order of the list in the app.
    for (item in feed.items.sortedBy { !it.unseen }) {
        if (result.size >= maxItems) break
        if (!seen.add(item.conversationId)) continue
        val isFailed = item.failed || item.status == TurnStatus.FAILED
        val date = Instant.ofEpochMilli(item.createdAtMs).atZone(zone).toLocalDate().toString()
        result += PickerConversation(
            conversationId = item.conversationId,
            latestTurnId = item.id,
            title = item.title.ifBlank {
                item.requestPreview.ifBlank { "Conversation #${item.conversationId}" }
            },
            subtitle = when {
                isFailed -> copy.turn.failed
                item.status == TurnStatus.CANCELLED -> copy.turn.cancelled
                else -> item.answerPreview.ifBlank { item.requestPreview }
            },
            ageOrElapsed = copy.time.ago(item.createdAtMs, nowMs, date, today),
            status = item.status,
            isActive = false,
            isFailed = isFailed,
            isUnseen = item.unseen,
            requestPreview = item.requestPreview,
            answerPreview = item.answerPreview,
            errorPreview = item.errorPreview?.takeIf { it.isNotBlank() },
        )
    }

    return result
}

