package io.github.m4r1vs.heycomputer.ui.components

import io.github.m4r1vs.heycomputer.wire.FailReason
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
    val schedules: Schedules,
    val thinking: Thinking,
    val turn: Turn,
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
        val unconfigured: String,
        val networkError: String,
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
            FailReason.UNCONFIGURED -> unconfigured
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
