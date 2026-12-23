package io.github.m4r1vs.heycomputer.notify

import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.NotificationAction

const val LIVE_NOTIFICATION_ID = 1001
const val LIVE_CHANNEL_ID = "hey_computer_live_turn"
const val COMPLETED_CHANNEL_ID = "hey_computer_completed_turns"

private const val NOTIFICATION_ID_BASE = 2000
private const val NOTIFICATION_ID_SPAN = 1_000_000
private const val DEFAULT_TITLE = "Hey Computer"
private const val DEFAULT_LIVE_TEXT = "Thinking…"
private const val QUESTION_TITLE = "Needs your reply"
private const val QUESTION_CHIP_TEXT = "Reply?"
private const val MAX_LIVE_TEXT_CHARS = 100
private const val MAX_COPY_CHARS = 50_000
private const val MAX_ELAPSED_HOURS = 999L
private val WHITESPACE_REGEX = Regex("\\s+")

data class LiveNotificationContent(
    val title: String,
    val text: String,
    val shortCriticalText: String,
    val progressPercent: Int,
    val isQuestion: Boolean,
)

fun formatElapsedChip(elapsedMs: Long): String {
    val totalSeconds = elapsedMs.coerceAtLeast(0L) / 1000L
    return if (totalSeconds < 3600L) {
        val mins = totalSeconds / 60L
        val secs = totalSeconds % 60L
        "$mins:${secs.toString().padStart(2, '0')}"
    } else {
        val rawHours = totalSeconds / 3600L
        val hours = rawHours.coerceAtMost(MAX_ELAPSED_HOURS)
        val mins = if (rawHours > MAX_ELAPSED_HOURS) 59L else (totalSeconds % 3600L) / 60L
        "${hours}h${mins.toString().padStart(2, '0')}m"
    }
}

fun computeLiveProgress(
    hasTurnId: Boolean,
    hasStatusOrProgress: Boolean,
    hasStreamedText: Boolean,
    hasPendingQuestion: Boolean,
): Int = when {
    hasPendingQuestion -> 90
    hasStreamedText -> 75
    hasStatusOrProgress -> 40
    hasTurnId -> 25
    else -> 15
}

/**
 * Worded like the notifications of the server, see `src/notify/compose.rs`. The answer and the
 * question come without markup, which a notification cannot show.
 */
fun buildLiveContent(
    hasTurnId: Boolean,
    progressStatus: String?,
    latestStatusNote: String?,
    streamedText: String,
    pendingQuestionText: String?,
    elapsedMs: Long,
): LiveNotificationContent {
    val isQuestion = !pendingQuestionText.isNullOrBlank()
    val streamedPreview = streamedText
        .lineSequence()
        .map { it.trim() }
        .lastOrNull { it.isNotEmpty() }
    val rawText = when {
        isQuestion -> pendingQuestionText
        !streamedPreview.isNullOrBlank() -> streamedPreview
        !progressStatus.isNullOrBlank() -> progressStatus
        !latestStatusNote.isNullOrBlank() -> latestStatusNote
        else -> DEFAULT_LIVE_TEXT
    }
    return LiveNotificationContent(
        title = if (isQuestion) QUESTION_TITLE else DEFAULT_TITLE,
        text = compactNotificationText(rawText, MAX_LIVE_TEXT_CHARS, DEFAULT_LIVE_TEXT),
        shortCriticalText = if (isQuestion) QUESTION_CHIP_TEXT else formatElapsedChip(elapsedMs),
        progressPercent = computeLiveProgress(
            hasTurnId = hasTurnId,
            hasStatusOrProgress = !progressStatus.isNullOrBlank() || !latestStatusNote.isNullOrBlank(),
            hasStreamedText = streamedText.isNotBlank(),
            hasPendingQuestion = isQuestion,
        ),
        isQuestion = isQuestion,
    )
}

/** The words of `FailReason::headline` in `src/protocol.rs`. */
fun failReasonTitle(reason: FailReason?): String = when (reason) {
    FailReason.CANCELLED -> "Request cancelled"
    FailReason.TIMEOUT -> "Request timed out"
    FailReason.LIMIT_REACHED -> "Limit reached"
    FailReason.AGENT_DOWN -> "The assistant is not running"
    FailReason.KEYRING_LOCKED -> "Keyring is locked"
    FailReason.AGENT_ERROR -> "The assistant refused the request"
    FailReason.DENIED -> "Command refused"
    FailReason.EMPTY -> "No answer"
    FailReason.UNCONFIGURED -> "Automation is not set up"
    FailReason.NETWORK_ERROR -> "Network error"
    null -> "Request failed"
}

/** The buttons under an answer, as the server sends them with one. */
val ANSWER_ACTIONS = listOf(
    NotificationAction(id = "reply", label = "Reply"),
    NotificationAction(id = "copy", label = "Copy"),
)

/** The buttons this app offers. Opening is what a tap on the notification does. */
fun offeredActions(
    actions: List<NotificationAction>,
    conversationId: Long?,
    turnId: Long?,
    isQuestion: Boolean,
    text: String,
): List<NotificationAction> = actions.filter { action ->
    when (action.id) {
        "yes", "no" -> isQuestion && conversationId != null
        "reply" -> if (isQuestion) conversationId != null else turnId != null
        // The text travels inside the button, where there is not room for any length.
        "copy" -> text.isNotEmpty() && text.length <= MAX_COPY_CHARS
        else -> false
    }
}

fun compactNotificationText(raw: String, maxChars: Int, fallback: String): String {
    val collapsed = raw.trim().replace(WHITESPACE_REGEX, " ")
    if (collapsed.isEmpty()) return fallback
    if (maxChars <= 0) return ""
    if (collapsed.length <= maxChars) return collapsed
    if (maxChars == 1) return "…"
    return collapsed.take(maxChars - 1).trimEnd() + "…"
}

class TurnNotificationDeduplicator(private val maxEntries: Int = 128) {
    private val viewedTurnIds = LinkedHashSet<Long>()
    private val notifiedTurnIds = LinkedHashSet<Long>()
    private val notifiedEventIds = LinkedHashSet<String>()

    @Synchronized
    fun markViewed(turnId: Long) {
        if (turnId > 0L) {
            addBounded(viewedTurnIds, turnId)
        }
    }

    @Synchronized
    fun shouldNotifyLocalCompletion(turnId: Long?, isUserViewing: Boolean): Boolean {
        if (isUserViewing) {
            if (turnId != null && turnId > 0L) {
                addBounded(viewedTurnIds, turnId)
            }
            return false
        }
        if (turnId != null && turnId > 0L) {
            return turnId !in viewedTurnIds && turnId !in notifiedTurnIds
        }
        return true
    }

    @Synchronized
    fun shouldNotifyServerPush(eventId: String?, turnId: Long?, isUserViewing: Boolean): Boolean {
        if (isUserViewing) {
            if (turnId != null && turnId > 0L) {
                addBounded(viewedTurnIds, turnId)
            }
            return false
        }
        if (!eventId.isNullOrBlank() && eventId in notifiedEventIds) {
            return false
        }
        if (turnId != null && turnId > 0L && (turnId in viewedTurnIds || turnId in notifiedTurnIds)) {
            return false
        }
        return true
    }

    @Synchronized
    fun recordNotified(eventId: String?, turnId: Long?, turnGoesOn: Boolean = false) {
        if (!eventId.isNullOrBlank()) {
            addBounded(notifiedEventIds, eventId)
        }
        // After a question the answer is still to come.
        if (!turnGoesOn && turnId != null && turnId > 0L) {
            addBounded(notifiedTurnIds, turnId)
        }
    }

    @Synchronized
    fun clearViewed() {
        viewedTurnIds.clear()
    }

    private fun <T> addBounded(set: LinkedHashSet<T>, value: T) {
        if (maxEntries <= 0 || value in set) return
        if (set.size >= maxEntries) {
            val iterator = set.iterator()
            if (iterator.hasNext()) {
                iterator.next()
                iterator.remove()
            }
        }
        set.add(value)
    }
}

fun notificationIdFor(conversationId: Long?, turnId: Long?, eventId: String?): Int {
    val key = when {
        conversationId != null -> "c:$conversationId"
        turnId != null -> "t:$turnId"
        !eventId.isNullOrBlank() -> "e:$eventId"
        else -> "default"
    }
    return ((key.hashCode() and 0x7FFF_FFFF) % NOTIFICATION_ID_SPAN) + NOTIFICATION_ID_BASE
}
