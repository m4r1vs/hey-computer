package io.github.m4r1vs.heycomputer.widget

import androidx.compose.runtime.Stable
import androidx.compose.runtime.mutableStateMapOf
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.Request
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import java.io.IOException
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/** What a control of a card asks the daemon to do. [label] stands for the request until the daemon has worded it. */
class CardCall(val request: Request.WidgetAction, val conversationId: Long?, val label: String) {
    val key: CardKey get() = CardKey(request.turnId, request.widgetId)
}

/** [isAnswerLost] if the daemon may have done it all the same. */
class CardActionException(message: String, val isAnswerLost: Boolean) : IOException(message)

/** What an input held before it was changed. A choice can hold nothing. */
class Before(val value: InputValue?)

/** What the daemon has said about the last thing that was done on a card. */
data class CardNotice(val control: String, val text: String, val isError: Boolean)

/**
 * What the daemon does for the cards right now, and what came of it. There is one for the app, as of [CardInputs].
 *
 * Nothing is tried again by itself. If the daemon does not do it, the control goes back to what it held.
 * For the main thread.
 */
@Stable
class CardActions(
    private val scope: CoroutineScope,
    private val inputs: CardInputs,
    private val newId: () -> String = { UUID.randomUUID().toString() },
    /** Gets the cards of a turn anew, where nobody knows what the daemon has done. */
    private val refresh: suspend (turnId: Long) -> Unit = {},
    private val send: suspend (CardCall) -> Reply.WidgetActionResult?,
) {
    private data class Place(val key: CardKey, val control: String)

    private class Press(val rev: String, val values: Map<String, InputValue>, val id: String)

    /** Whether a turn starts with it. */
    private val running = mutableStateMapOf<Place, Boolean>()
    private val notices = mutableStateMapOf<CardKey, CardNotice>()

    /** Those without a definite answer. The same press again must not do the same again. */
    private val unanswered = mutableMapOf<Place, Press>()

    /** Whether something is about to start a turn. Until that is known, nothing else can. */
    val isStarting: Boolean get() = running.containsValue(true)

    fun isPending(key: CardKey, control: String): Boolean = Place(key, control) in running

    /** Whether a turn is about to start with what the card holds, so that this must stay as it is. */
    fun isHeld(key: CardKey): Boolean = running.any { (place, startsTurn) -> startsTurn && place.key == key }

    fun notice(key: CardKey): CardNotice? = notices[key]

    /** [before] if [control] is an input that was changed for this. */
    fun run(
        key: CardKey,
        conversationId: Long?,
        widget: WidgetSpec,
        card: Card,
        control: CardNode.Control,
        before: Before?,
    ) {
        val name = control.name ?: return
        val rev = widget.rev ?: return
        val place = Place(key, name)
        val startsTurn = control.action.startsTurn
        if (place in running || startsTurn && isStarting) return
        val values = inputs.values(key, card)
        val press = unanswered.remove(place)?.takeIf { it.rev == rev && it.values == values }
            ?: Press(rev, values, newId())
        val request = Request.WidgetAction(
            turnId = key.turnId,
            widgetId = key.cardId,
            rev = rev,
            control = name,
            values = values.mapValues { it.value.toJson() },
            actionId = press.id,
        )
        fun goBack() {
            if (before == null || inputs.values(key, card)[name] != values[name]) return
            inputs.restore(key, card, control, before.value)
        }
        /** What was sent does not stay in its field, or the next press would send it again. */
        fun emptyField() {
            if (control !is CardNode.Field || inputs.values(key, card)[name] != values[name]) return
            inputs.restore(key, card, control, null)
        }
        // The daemon gets all that the card holds.
        val untold = if (startsTurn) inputs.untold(key, card) else emptyList()
        running[place] = startsTurn
        notices.remove(key)
        scope.launch {
            var isAnswerLost = false
            try {
                val result = send(CardCall(request, conversationId, control.words().lineSequence().first()))
                if (result == null || result.isDone) {
                    emptyField()
                    inputs.tell(untold)
                }
                if (result != null) {
                    if (!result.isDone) goBack()
                    // The first attempt may be what the daemon is busy with.
                    if (result.reason == "busy") unanswered[place] = press
                    val text = result.message.ifBlank { if (result.isDone) "" else NOT_DONE }
                    if (text.isNotEmpty()) notices[key] = CardNotice(name, text, isError = !result.isDone)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: IOException) {
                goBack()
                isAnswerLost = (e as? CardActionException)?.isAnswerLost != false
                if (isAnswerLost) unanswered[place] = press
                notices[key] = CardNotice(name, e.message ?: NOT_DONE, isError = true)
            } finally {
                running.remove(place)
            }
            // Nothing waits for this. The control is free again, and a second press does nothing twice.
            if (isAnswerLost) refresh(key.turnId)
        }
    }

    /** For another server. */
    fun clear() {
        notices.clear()
        unanswered.clear()
    }

    private companion object {
        const val NOT_DONE = "That did not work"
    }
}
