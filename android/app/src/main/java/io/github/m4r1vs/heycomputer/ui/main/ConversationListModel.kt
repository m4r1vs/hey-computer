package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.runtime.Immutable
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.abs

/** In the order of the screen. */
internal enum class ConversationPhase { ASKS, RUNS, WAITS, DONE }

/** One question of one conversation. The next one that the same conversation asks is another. */
internal data class QuestionKey(val conversationId: Long, val askedAtMs: Long)

/** What became of an answer that was given in the list. The feed takes a moment to show it. */
internal sealed interface GivenAnswer {
    data class Sending(val isYes: Boolean) : GivenAnswer
    data class Accepted(val isYes: Boolean) : GivenAnswer
    data class Failed(val isYes: Boolean, val message: String) : GivenAnswer

    /** Somebody else was faster, or the question is no longer asked. */
    data object TooLate : GivenAnswer
}

@Immutable
internal data class ListedQuestion(
    val key: QuestionKey,
    val text: String,
    val isYesNo: Boolean,
    val answer: GivenAnswer?,
)

/** A row of the list, whatever its conversation is doing. */
@Immutable
internal data class ListedConversation(
    /** The conversation's, not the turn's: it stays the same from a question to its answer to the history. */
    val id: Long,
    val title: String,
    val phase: ConversationPhase,
    val line: String,
    val question: ListedQuestion? = null,
    /** On the clock that [settleStarts] was given. */
    val startedAtMs: Long? = null,
    /** Turns of the same conversation that wait behind this one. */
    val waitingTurns: Int = 0,
    val isFailed: Boolean = false,
    /** What is over: when it began, by the clock. */
    val atMs: Long? = null,
    /** What is over, and nobody has opened on any device. */
    val isUnseen: Boolean = false,
    /** Takes the place of [line] for a moment. */
    val note: String? = null,
    /** What the search also looks at, but the row does not show. */
    val hidden: List<String> = emptyList(),
)

internal fun HistoryActiveThread.questionKey(): QuestionKey? =
    if (status == TurnStatus.NEEDS_ATTENTION) QuestionKey(conversationId, pendingQuestion?.askedAtMs ?: 0L) else null

/**
 * One row for each conversation. The feed lists turns, so that a conversation may be in it more than once, and
 * a search also finds the past of one that is active. Then the row shows what is most urgent.
 */
internal fun listConversations(
    active: List<HistoryActiveThread>,
    history: List<HistoryItem>,
    answers: Map<QuestionKey, GivenAnswer> = emptyMap(),
    starts: Map<Long, Long> = emptyMap(),
): List<ListedConversation> {
    val turns = active.groupBy { it.conversationId }
    val running = active
        .map { it to it.phase(answers) }
        // As the server sorts them, so that a row is not moved again when the feed has seen the answer.
        .sortedWith(compareBy({ it.second }, { it.first.id }))
        .distinctBy { it.first.conversationId }
        .map { (thread, phase) ->
            thread.toRow(phase, answers, starts[thread.id], turns.getValue(thread.conversationId).size - 1)
        }
    val (unseen, seen) = history
        .distinctBy { it.conversationId }
        .filter { it.conversationId !in turns }
        .map { it.toRow(answers) }
        .partition { it.isUnseen }
    return running + unseen + seen
}

/** The rows below one [heading]. What is going on has none: each of its rows says what it is. */
@Immutable
internal data class ListedGroup(val heading: String?, val conversations: List<ListedConversation>)

/** What [listConversations] found: what goes on, what nobody has seen, and then day by day. */
internal fun groupConversations(
    conversations: List<ListedConversation>,
    today: LocalDate,
    zone: ZoneId,
): List<ListedGroup> {
    val copy = SharedCopy.shared
    val (done, active) = conversations.partition { it.phase == ConversationPhase.DONE }
    val (unseen, seen) = done.partition { it.isUnseen }
    val days = seen.groupBy { copy.time.day(dateOf(it.atMs ?: 0L, zone).toString(), today.toString()) }
    return buildList {
        if (active.isNotEmpty()) add(ListedGroup(null, active))
        if (unseen.isNotEmpty()) add(ListedGroup(copy.list.unseen, unseen))
        days.forEach { (day, rows) -> add(ListedGroup(day, rows)) }
    }
}

/**
 * The time at the end of a row that is over. Below the heading of an earlier day only the time of that day is left
 * to say.
 */
internal fun ListedConversation.timeText(nowMs: Long, zone: ZoneId): String? {
    val at = atMs ?: return null
    val date = dateOf(at, zone)
    val today = dateOf(nowMs, zone)
    if (!isUnseen && date != today) return CLOCK.format(Instant.ofEpochMilli(at).atZone(zone))
    return SharedCopy.shared.time.ago(at, nowMs, date.toString(), today.toString())
}

internal fun dateOf(atMs: Long, zone: ZoneId): LocalDate = Instant.ofEpochMilli(atMs).atZone(zone).toLocalDate()

/**
 * Those of [listConversations] that a search for [query] finds: by what an active one says now, or because it is in
 * [history], which holds only what was found. One that is found by its past is still active, and says so.
 */
internal fun foundConversations(
    query: String,
    active: List<HistoryActiveThread>,
    history: List<HistoryItem>,
    answers: Map<QuestionKey, GivenAnswer> = emptyMap(),
    starts: Map<Long, Long> = emptyMap(),
): List<ListedConversation> {
    val found = filterActiveThreads(active, query).mapTo(HashSet()) { it.conversationId }
    history.mapTo(found) { it.conversationId }
    return listConversations(active, history, answers, starts).filter { it.id in found }
}

private fun HistoryActiveThread.phase(answers: Map<QuestionKey, GivenAnswer>) = when (status) {
    TurnStatus.NEEDS_ATTENTION ->
        if (answers[questionKey()] is GivenAnswer.Accepted) ConversationPhase.RUNS else ConversationPhase.ASKS

    TurnStatus.RUNNING -> ConversationPhase.RUNS
    else -> ConversationPhase.WAITS
}

private fun HistoryActiveThread.toRow(
    phase: ConversationPhase,
    answers: Map<QuestionKey, GivenAnswer>,
    startedAtMs: Long?,
    waitingTurns: Int,
): ListedConversation {
    val turn = SharedCopy.shared.turn
    val key = questionKey()
    val answer = answers[key]
    val asked = pendingQuestion
    return ListedConversation(
        id = conversationId,
        title = title.ifBlank { request.ifBlank { "Conversation #$conversationId" } },
        phase = phase,
        line = when {
            answer is GivenAnswer.Accepted -> "You answered “${answer.isYes.answerLabel}”"
            phase == ConversationPhase.ASKS -> asked?.question ?: turn.needsInput
            phase == ConversationPhase.RUNS -> latestStatus?.takeIf(String::isNotBlank) ?: turn.thinking
            else -> SharedCopy.shared.list.queued
        },
        question = if (phase == ConversationPhase.ASKS && key != null) {
            ListedQuestion(
                key = key,
                text = asked?.question ?: latestStatus.orEmpty(),
                isYesNo = asked?.kind == QuestionKind.YES_NO,
                answer = answer,
            )
        } else {
            null
        },
        startedAtMs = startedAtMs,
        waitingTurns = waitingTurns,
        note = answers.noteFor(conversationId),
        hidden = listOfNotNull(asked?.question, latestStatus, request),
    )
}

private fun HistoryItem.toRow(answers: Map<QuestionKey, GivenAnswer>): ListedConversation {
    val copy = SharedCopy.shared
    val isFailed = failed || status == TurnStatus.FAILED
    return ListedConversation(
        id = conversationId,
        title = title.ifBlank { "Conversation #$conversationId" },
        phase = ConversationPhase.DONE,
        line = when {
            isFailed -> copy.turn.failed
            status == TurnStatus.CANCELLED -> copy.turn.cancelled
            else -> answerPreview.takeIf(String::isNotBlank)
                ?: requestPreview.takeIf { it.isNotBlank() && it != title }
                ?: if (widgetCount > 0) copy.action.done else copy.fail.empty
        },
        isFailed = isFailed,
        atMs = createdAtMs,
        isUnseen = unseen,
        note = answers.noteFor(conversationId),
        hidden = listOfNotNull(answerPreview, requestPreview, errorPreview),
    )
}

private fun Map<QuestionKey, GivenAnswer>.noteFor(conversationId: Long): String? =
    ALREADY_ANSWERED.takeIf { any { it.key.conversationId == conversationId && it.value == GivenAnswer.TooLate } }

internal val Boolean.answerLabel: String
    get() = if (this) SharedCopy.shared.turn.yes else SharedCopy.shared.turn.no

/**
 * Whether a tap at [nowMs] is meant for the question that opened at [openedAtMs]. The next question opens where the
 * last one was, so that a double tap on Yes would answer both: the server takes an answer for whatever is asked at
 * the time, and nothing else would stop it.
 */
internal fun takesAnswer(given: GivenAnswer?, openedAtMs: Long, nowMs: Long): Boolean =
    nowMs - openedAtMs >= ANSWERABLE_AFTER_MS && (given == null || given is GivenAnswer.Failed)

/**
 * When each of the [active] turns started, on the clock of [nowMs]. The feed only says for how many whole seconds
 * one has been running. The old value stays unless it is clearly wrong, or the count would jump with each feed.
 */
internal fun settleStarts(
    known: Map<Long, Long>,
    active: List<HistoryActiveThread>,
    nowMs: Long,
): Map<Long, Long> = active.associate { thread ->
    val start = nowMs - thread.elapsedSecs * 1_000L
    val old = known[thread.id]
    thread.id to if (old != null && abs(old - start) <= START_TOLERANCE_MS) old else start
}

/** Only what the feed has not caught up with yet. */
internal fun Map<QuestionKey, GivenAnswer>.stillOpenIn(
    active: List<HistoryActiveThread>,
): Map<QuestionKey, GivenAnswer> {
    val asked = active.mapNotNull { it.questionKey() }.toSet()
    // One on its way still has to hear how it went, and the note goes by itself.
    return filter { (key, answer) -> key in asked || answer is GivenAnswer.Sending || answer == GivenAnswer.TooLate }
}

/**
 * The second line of a row in a search for [words]. The search also looks at texts that a row does not show. If
 * the title does not explain why the row is here, this line shows the place that does.
 */
internal fun excerpt(words: List<String>, title: String, usual: String, hidden: List<String>): String {
    val missing = words.firstOrNull { !title.contains(it, ignoreCase = true) } ?: return usual
    val found = (listOf(usual) + hidden).firstOrNull { it.contains(missing, ignoreCase = true) } ?: return usual
    val at = found.indexOf(missing, ignoreCase = true)
    if (at < EXCERPT_LEAD) return found
    val start = found.indexOf(' ', at - EXCERPT_LEAD).takeIf { it in 0 until at } ?: at
    return "…" + found.substring(start).trimStart()
}

/** [text] with [style] at each place where one of [words] is. */
internal fun marked(text: String, words: List<String>, style: SpanStyle): AnnotatedString = buildAnnotatedString {
    append(text)
    for (word in words.filter(String::isNotEmpty)) {
        var at = text.indexOf(word, ignoreCase = true)
        while (at >= 0) {
            addStyle(style, at, at + word.length)
            at = text.indexOf(word, at + word.length, ignoreCase = true)
        }
    }
}

private val CLOCK = DateTimeFormatter.ofPattern("HH:mm", Locale.ROOT)
private const val ALREADY_ANSWERED = "Already answered"
private const val ANSWERABLE_AFTER_MS = 500L
private const val EXCERPT_LEAD = 24
private const val START_TOLERANCE_MS = 1_500L
