package io.github.m4r1vs.heycomputer.ui.components

import io.github.m4r1vs.heycomputer.wire.FailReason
import java.time.LocalDate
import java.time.temporal.ChronoUnit
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/**
 * Shared user-facing copy loaded from `assets/copy.json`, the single source of truth across
 * all Hey Computer apps.
 */
@Serializable
data class SharedCopy(
    val brand: Brand,
    val ask: Ask,
    val sections: Sections,
    val list: List,
    val schedules: Schedules,
    val thinking: Thinking,
    val turn: Turn,
    val composer: Composer,
    val action: Action,
    val time: Time,
    val fail: Fail,
    val status: Status,
    val empty: Empty,
    val coding: Coding,
    val card: Card,
) {
    @Serializable
    data class Brand(
        val app: String,
        val ai: String,
        val windowTitleWith: String,
    )

    @Serializable
    data class Ask(
        val action: String,
        val placeholder: String,
        val queuePlaceholder: String,
        val emptySubtitle: String,
    )

    @Serializable
    data class Sections(
        val conversations: String,
        val activeConversations: String,
        val projects: String,
        val schedules: String,
        val memory: String,
        val coding: String,
        val codingSessions: String,
    )

    @Serializable
    data class Schedules(
        val pause: String,
        val paused: String,
        val resume: String,
        val resumed: String,
        val delete: String,
        val deleted: String,
        val managedPauseHint: String,
    )

    @Serializable
    data class Thinking(
        val deep: String,
        val carbon: String,
    )

    @Serializable
    data class Turn(
        val thinking: String,
        val streaming: String,
        val queued: String,
        val resuming: String,
        val takenIn: String,
        val retrying: String,
        val waitingForInput: String,
        val waitingForCoding: String,
        val oneStep: String,
        val steps: String,
        val showSteps: String,
        val hideSteps: String,
        val needsInput: String,
        val needsInputShort: String,
        val question: String,
        val yes: String,
        val no: String,
        val answerHint: String,
        val otherAnswerHint: String,
        val sendAnswer: String,
        val copyAnswer: String,
        val cancelled: String,
        val failed: String,
        val failedDetail: String,
        val refused: String,
        val noOutput: String,
    ) {
        fun steps(count: Int): String = if (count == 1) oneStep else steps.replace("{n}", count.toString())
    }

    /** The list of conversations: questions, running, queued, finished and not seen, then by day ([Time.day]). */
    @Serializable
    data class List(
        val all: String,
        val search: String,
        val clearSearch: String,
        val searching: String,
        val loading: String,
        val noMatches: String,
        val noMatchesHint: String,
        val running: String,
        val queued: String,
        val moreQueued: String,
        val unseen: String,
        val needsInput: String,
        val needInput: String,
        val spoken: String,
        val oneTurn: String,
        val turns: String,
        val open: String,
        val notLoaded: String,
        val onlyThisDevice: String,
    ) {
        /** How many conversations wait for the reader. Nothing for none. */
        fun waiting(count: Int): String = when (count) {
            0 -> ""
            1 -> needsInput
            else -> needInput.replace("{n}", count.toString())
        }

        /** Nothing for a conversation of one turn. */
        fun turns(count: Long): String = if (count <= 1) "" else turns.replace("{n}", count.toString())
    }

    /** The one button of the composer, and a message that waits for the running turn. */
    @Serializable
    data class Composer(
        val send: String,
        val stop: String,
        val dictate: String,
        val stopDictating: String,
        val listening: String,
        val nothingHeard: String,
        val queue: String,
        val waiting: String,
        val nudge: String,
        val nudgeNow: String,
        val nudgeHint: String,
        val remove: String,
        val edit: String,
        val attach: String,
        val removeAttachment: String,
        val notAttached: String,
        val notSent: String,
        val notQueued: String,
        val notNudged: String,
        val notRemoved: String,
        val notStopped: String,
        val answerNotSent: String,
    )

    /** What a button, a menu or a key does, by the same word everywhere. */
    @Serializable
    data class Action(
        val copy: String,
        val copied: String,
        val copyCode: String,
        val nothingToCopy: String,
        val readAloud: String,
        val stopReading: String,
        val nothingToRead: String,
        val info: String,
        val export: String,
        val nothingToExport: String,
        val refresh: String,
        val reply: String,
        val answer: String,
        val open: String,
        val openInApp: String,
        val more: String,
        val less: String,
        val expanded: String,
        val collapsed: String,
        val back: String,
        val close: String,
        val cancel: String,
        val done: String,
        val save: String,
        val find: String,
        val shortcuts: String,
        val notOpened: String,
    )

    /** Days and times of day. `tests/fixtures/copy-times.json` has the cases that all hosts follow. */
    @Serializable
    data class Time(
        val today: String,
        val yesterday: String,
        val day: String,
        val dayOfYear: String,
        val justNow: String,
        val minutesAgo: String,
        val hoursAgo: String,
        val daysAgo: String,
        val seconds: String,
        val minutes: String,
        val hours: String,
        val weekdays: kotlin.collections.List<String>,
        val months: kotlin.collections.List<String>,
    ) {
        /**
         * The heading of a day: "Today", "Yesterday", "Tue 29 December", and with the year if it is another one.
         * Both dates are local, as "2026-12-29". What is no date is given back.
         */
        fun day(date: String, today: String): String {
            val day = parsed(date) ?: return date
            val now = parsed(today) ?: return date
            return when (ChronoUnit.DAYS.between(day, now)) {
                0L -> this.today
                1L -> yesterday
                else -> (if (day.year == now.year) this.day else dayOfYear)
                    .replace("{weekday}", weekdays[day.dayOfWeek.value - 1])
                    .replace("{day}", day.dayOfMonth.toString())
                    .replace("{month}", months[day.monthValue - 1])
                    .replace("{year}", day.year.toString())
            }
        }

        /** How long ago something was, and after a week its day. [date] is the local date of [atMs]. */
        fun ago(atMs: Long, nowMs: Long, date: String, today: String): String {
            fun fill(form: String, n: Long) = form.replace("{n}", n.toString())
            val minutes = (nowMs - atMs).coerceAtLeast(0) / 60_000
            return when {
                minutes < 1 -> justNow
                minutes < 60 -> fill(minutesAgo, minutes)
                minutes < 1440 -> fill(hoursAgo, minutes / 60)
                else -> {
                    val day = parsed(date)
                    val now = parsed(today)
                    val days = if (day == null || now == null) 0 else ChronoUnit.DAYS.between(day, now)
                    if (days in 2..6) fill(daysAgo, days) else day(date, today)
                }
            }
        }

        /** How long something has been running: "48s", "1m 12s", "2h 5m". */
        fun elapsed(secs: Long): String {
            val form = if (secs < 60) seconds else if (secs < 3600) minutes else hours
            return form
                .replace("{h}", (secs / 3600).toString())
                .replace("{m}", (secs / 60 % 60).toString())
                .replace("{s}", (secs % 60).toString())
                .replace("{n}", secs.toString())
        }

        private fun parsed(date: String): LocalDate? = runCatching { LocalDate.parse(date) }.getOrNull()
    }

    @Serializable
    data class Fail(
        val cancelled: String,
        val timeout: String,
        val limitReached: String,
        val agentDown: String,
        val keyringLocked: String,
        val agentError: String,
        val denied: String,
        val empty: String,
        val networkError: String,
        val mayHaveArrived: String,
        val unknown: String,
    ) {
        fun title(reason: FailReason?): String = when (reason) {
            FailReason.CANCELLED -> cancelled
            FailReason.TIMEOUT -> timeout
            FailReason.LIMIT_REACHED -> limitReached
            FailReason.AGENT_DOWN -> agentDown
            FailReason.KEYRING_LOCKED -> keyringLocked
            FailReason.AGENT_ERROR -> agentError
            FailReason.DENIED -> denied
            FailReason.EMPTY -> empty
            FailReason.NETWORK_ERROR -> networkError
            null -> unknown
        }
    }

    @Serializable
    data class Status(
        val connected: String,
        val connecting: String,
        val offline: String,
        val revoked: String,
        val error: String,
    )

    @Serializable
    data class Empty(
        val conversations: String,
        val projects: String,
        val schedules: String,
        val codingSessions: String,
    )

    @Serializable
    data class Coding(
        val takeover: String,
        val handback: String,
    )

    @Serializable
    data class Card(
        val done: String,
        val superseded: String,
        val good: String,
        val warn: String,
        val bad: String,
        val send: String,
        val changes: String,
        val changesChipOne: String,
        val changesChipMany: String,
        val changesRemove: String,
        val cut: String,
        val unavailable: String,
    )

    companion object {
        private val json = Json { ignoreUnknownKeys = true }

        val shared: SharedCopy by lazy {
            val file = checkNotNull(SharedCopy::class.java.getResource("/copy.json")) {
                "copy.json is not in the app"
            }
            json.decodeFromString(file.readText())
        }
    }
}
