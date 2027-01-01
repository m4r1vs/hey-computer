package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.data.NO_CONNECTION
import io.github.m4r1vs.heycomputer.widget.CardChanges
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.WidgetSpec

/** What a message does that is sent in an open thread. */
internal sealed interface ThreadMessage {
    /** It stays in the bar for now. [reason] says why, if that is for longer than a moment. */
    data class NotYet(val reason: String? = null) : ThreadMessage

    /** Answers the open question. */
    data object Answer : ThreadMessage

    /** Waits for the end of the running turn [turnId]. */
    data class Queue(val turnId: Long) : ThreadMessage

    /** Starts a turn after the one to [replyTo]. */
    data class Ask(val replyTo: Long) : ThreadMessage
}

/** @param lastTurnId of the conversation, or the number of the conversation itself. */
internal fun threadMessage(
    live: ActiveTurnSnapshot?,
    isCancelling: Boolean,
    isConnected: Boolean,
    /** A card was told to start a turn, and the daemon has not answered yet. */
    isCardStarting: Boolean,
    lastTurnId: Long,
): ThreadMessage {
    val turnId = live?.turnId
    return when {
        isCancelling -> ThreadMessage.NotYet()

        live?.openQuestion != null -> if (isConnected) ThreadMessage.Answer else ThreadMessage.NotYet(NO_CONNECTION)

        // It would run into that turn, and say the same changes again.
        live?.isStreaming != true && isCardStarting -> ThreadMessage.NotYet()

        live?.isStreaming != true -> ThreadMessage.Ask(lastTurnId)

        // By the time there is one again, the turn can be over, and nobody knows what the message then does.
        !isConnected -> ThreadMessage.NotYet(NO_CONNECTION)

        turnId == null -> ThreadMessage.NotYet()

        else -> ThreadMessage.Queue(turnId)
    }
}

/** What the input bar can tell about the cards of [turns], and of the [live] one if that is shown. */
internal fun threadChanges(
    inputs: CardInputs,
    turns: List<TurnRecord>,
    live: Pair<Long, List<WidgetSpec>>?,
    isAsked: Boolean,
): CardChanges? {
    // The answer to a question of Computer is no message.
    if (isAsked) return null
    return CardChanges(inputs, turns.map { it.id to it.widgets } + listOfNotNull(live))
}
