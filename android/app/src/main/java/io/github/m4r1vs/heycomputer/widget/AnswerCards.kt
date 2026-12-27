package io.github.m4r1vs.heycomputer.widget

import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** Of the cards of one group only the last is live: these are the others. [answers] are turns, the oldest first. */
internal fun replacedCards(answers: List<Pair<Long, List<WidgetSpec>>>): Set<CardKey> {
    val newest = mutableMapOf<String, CardKey>()
    val replaced = mutableSetOf<CardKey>()
    for ((turnId, widgets) in answers) {
        for (widget in widgets) {
            val key = CardKey(turnId, widget.id)
            val before = newest.put(widget.group ?: continue, key)
            // The live turn and its record are the same.
            if (before != null && before != key) replaced += before
            replaced -= key
        }
    }
    return replaced
}

/** Without reading the whole card. */
private val WidgetSpec.group: String?
    get() = (((view as? JsonObject)?.get("group")) as? JsonPrimitive)?.takeIf { it.isString }?.content

/** [text] of a card in the composer that holds [draft]: below it, and only once. */
internal fun withOffer(draft: String, text: String): String = when {
    text.isBlank() || draft == text || draft.endsWith("\n$text") -> draft
    draft.isBlank() -> text
    else -> "${draft.trimEnd()}\n$text"
}
