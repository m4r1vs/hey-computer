package io.github.m4r1vs.heycomputer.widget

import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.wire.WidgetSpec

/** A message as it is sent, with the changes that it tells Computer about. */
class CardMessage internal constructor(val text: String, private val onSettled: (isAccepted: Boolean) -> Unit = {}) {
    /** The server has accepted it, or never will. Only then it is known whether the changes were told. */
    fun settle(isAccepted: Boolean) = onSettled(isAccepted)
}

/**
 * What was changed on the cards of the shown conversation, for the message that is written there. The [answers] are
 * turns with their cards, the oldest first. What was told already is in [inputs], beside the changes themselves.
 */
class CardChanges(private val inputs: CardInputs, answers: List<Pair<Long, List<WidgetSpec>>>) {
    /** Those that can be used, the newest first. */
    private val cards: List<Pair<CardKey, Card>> = run {
        val replaced = replacedCards(answers)
        // The live turn and its record are the same, and the live one comes last.
        val views = buildMap {
            for ((turnId, widgets) in answers) for (widget in widgets) put(CardKey(turnId, widget.id), widget.view)
        }
        views.filterKeys { it !in replaced }
            .mapNotNull { (key, view) -> Card.of(view)?.takeIf(Card::isActive)?.let { key to it } }
            .asReversed()
    }

    /** What goes along with [text]: of the newest card that has something which does not stand there already. */
    fun waiting(text: String): List<CardInputs.Change> = cards.firstNotNullOfOrNull { (key, card) ->
        inputs.untold(key, card).filterNot { standsIn(text, it.line) }.ifEmpty { null }
    }.orEmpty()

    /** The next message goes without them. */
    fun leave(text: String) = waiting(text).forEach(inputs::leave)

    /**
     * [text] with what is [waiting] below it, to be sent at once. None of that is waiting any more, unless the message
     * does not arrive.
     */
    fun messageOf(text: String): CardMessage {
        inputs.takeBack()
        val changes = waiting(text)
        return message(withChanges(text, changes.map { it.line }, SharedCopy.shared.card.changes), text, changes)
    }

    /** [text] as it is, where nobody can see what would go along. */
    fun messageOfOnly(text: String): CardMessage {
        inputs.takeBack()
        return message(text, text, emptyList())
    }

    private fun message(whole: String, written: String, added: List<CardInputs.Change>): CardMessage {
        val told = cards.flatMap { (key, card) -> inputs.untold(key, card) }.filter { standsIn(written, it.line) } + added
        val sent = inputs.send(told)
        return CardMessage(whole) { isAccepted -> inputs.settle(sent, isAccepted) }
    }
}

/** Whether [line] stands in [text] already, also with something written behind it. */
private fun standsIn(text: String, line: String): Boolean =
    text.lineSequence().any { it.trim() == line || it.startsWith("$line ") }
