package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.NO_CONNECTION
import io.github.m4r1vs.heycomputer.ui.composer.ANSWER_FIRST
import io.github.m4r1vs.heycomputer.widget.CardChanges
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardMessage
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.WidgetSpec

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
    /** A card was told to start a turn, and the daemon has not answered yet. */
    isCardStarting: Boolean,
    lastTurnId: Long?,
): ThreadMessage {
    val turnId = live?.turnId
    return when {
        isCancelling -> ThreadMessage.NotYet()

        // The server would take it for the answer, although it may have been written before the question came.
        live?.openQuestion != null -> ThreadMessage.NotYet(ANSWER_FIRST)

        // It would run into that turn, and say the same changes again.
        live?.isStreaming != true && isCardStarting -> ThreadMessage.NotYet()

        live?.isStreaming != true -> ThreadMessage.Ask(lastTurnId)

        // Else it would look as if the turn had stopped, while the nudge still waits.
        !isConnected -> ThreadMessage.NotYet(NO_CONNECTION)

        turnId == null -> ThreadMessage.NotYet()

        else -> ThreadMessage.Nudge(live, turnId)
    }
}

/** Sends what [message] makes, or makes nothing and returns null if it has to stay in the bar. */
internal fun HeyComputerBackend.send(to: ThreadMessage, source: InputSource, message: () -> CardMessage): CardMessage? {
    val replyTo = when (to) {
        is ThreadMessage.NotYet -> return null
        is ThreadMessage.Nudge -> to.turnId
        is ThreadMessage.Ask -> to.replyTo
    }
    val sent = message()
    startAsk(
        text = sent.text,
        source = source,
        replyToTurnId = replyTo,
        forceNew = replyTo == null,
        isNudge = to is ThreadMessage.Nudge,
        onSettled = sent::settle,
    )
    return sent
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
