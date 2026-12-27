package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot

/** What a message does that is sent in an open thread. */
internal sealed interface ThreadMessage {
    /** It has to wait until the server knows the turn, or has ended it. */
    data object NotYet : ThreadMessage

    data class Answer(val conversationId: Long) : ThreadMessage

    /** Steers the running [turn]. */
    data class Nudge(val turn: ActiveTurnSnapshot, val turnId: Long) : ThreadMessage

    /** Starts a turn, in a new conversation if there is none to [replyTo]. */
    data class Ask(val replyTo: Long?) : ThreadMessage
}

/** @param lastTurnId of the conversation, or the number of the conversation itself. */
internal fun threadMessage(live: ActiveTurnSnapshot?, isCancelling: Boolean, lastTurnId: Long?): ThreadMessage {
    val asking = live?.takeIf { it.openQuestion != null }?.conversationId
    val turnId = live?.turnId
    return when {
        isCancelling -> ThreadMessage.NotYet

        // The server would take a nudge for the answer, so it is one and says so.
        asking != null -> ThreadMessage.Answer(asking)

        live?.isStreaming != true -> ThreadMessage.Ask(lastTurnId)

        turnId == null -> ThreadMessage.NotYet

        else -> ThreadMessage.Nudge(live, turnId)
    }
}
