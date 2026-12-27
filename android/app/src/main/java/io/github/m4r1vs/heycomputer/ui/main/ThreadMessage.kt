package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.ui.composer.ANSWER_FIRST
import io.github.m4r1vs.heycomputer.ui.composer.NO_CONNECTION

/** What a message does that is sent in an open thread. */
internal sealed interface ThreadMessage {
    /** It stays in the bar for now. [reason] says why, if that is for longer than a moment. */
    data class NotYet(val reason: String? = null) : ThreadMessage

    /** Steers the running [turn]. */
    data class Nudge(val turn: ActiveTurnSnapshot, val turnId: Long) : ThreadMessage

    /** Starts a turn, in a new conversation if there is none to [replyTo]. */
    data class Ask(val replyTo: Long?) : ThreadMessage
}

/** @param lastTurnId of the conversation, or the number of the conversation itself. */
internal fun threadMessage(
    live: ActiveTurnSnapshot?,
    isCancelling: Boolean,
    isConnected: Boolean,
    lastTurnId: Long?,
): ThreadMessage {
    val turnId = live?.turnId
    return when {
        isCancelling -> ThreadMessage.NotYet()

        // The server would take it for the answer, although it may have been written before the question came.
        live?.openQuestion != null -> ThreadMessage.NotYet(ANSWER_FIRST)

        live?.isStreaming != true -> ThreadMessage.Ask(lastTurnId)

        // Else it would look as if the turn had stopped, while the nudge still waits.
        !isConnected -> ThreadMessage.NotYet(NO_CONNECTION)

        turnId == null -> ThreadMessage.NotYet()

        else -> ThreadMessage.Nudge(live, turnId)
    }
}
