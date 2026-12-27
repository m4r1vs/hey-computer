package io.github.m4r1vs.heycomputer.widget

import androidx.compose.runtime.mutableStateMapOf
import java.util.concurrent.atomic.AtomicLong
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull

/** One card, wherever it is shown: the conversation and the assistant have the same turn. */
data class CardKey(val turnId: Long, val cardId: String)

/**
 * What the reader has done to the cards and not sent yet: ticks, levels, typed text, unfolded parts. There is one
 * for the app, so that it is still there after scrolling, streaming and a rotation, and in both places a card is
 * shown.
 *
 * It holds only what differs from the card. When the daemon changes what an input holds or what stands beside it,
 * that wins, but a card that arrives again unchanged takes nothing back.
 *
 * It goes into the saved state of the activity and nowhere else: this can be typed text, so it is not written to a
 * file and not logged.
 */
class CardInputs {
    private data class Edit(
        val value: InputValue,
        /** What the card held then. */
        val over: InputValue?,
        /** The hash of [words], which is the same in the next process. */
        val beside: Int,
    )

    private data class Entry(
        val edits: Map<String, Edit> = emptyMap(),
        val folds: Map<String, Boolean> = emptyMap(),
        /** The highest one was changed last. */
        val changed: Long,
    )

    private val entries = mutableStateMapOf<CardKey, Entry>()
    private val changes = AtomicLong()

    @Volatile
    private var isUntouched = true

    /** What every input of [card] holds, as it is shown and as it is sent. */
    fun values(key: CardKey, card: Card): Map<String, InputValue> {
        val own = card.initialValues()
        val edits = entries[key]?.edits.orEmpty()
        if (edits.isEmpty() || !card.isActive) return own
        return own + valid(edits, card, own).mapValues { it.value.value }
    }

    /** Changes nothing if the daemon would refuse [value], or if the card is done. */
    fun set(key: CardKey, card: Card, control: CardNode.Control, value: InputValue) {
        val name = control.name ?: return
        if (!card.isActive || !control.accepts(value)) return
        val over = control.initialValue()
        change(key) { entry ->
            entry.copy(edits = if (value == over) entry.edits - name else entry.edits + (name to Edit(value, over, control.words().hashCode())))
        }
    }

    /** Takes back a change. With null in [before], for an input that held nothing, it holds what the card says. */
    fun restore(key: CardKey, card: Card, control: CardNode.Control, before: InputValue?) {
        if (before != null) return set(key, card, control, before)
        val name = control.name ?: return
        change(key) { it.copy(edits = it.edits - name) }
    }

    /** Null if the reader has not touched the part called [name]. */
    fun isOpen(key: CardKey, name: String): Boolean? = entries[key]?.folds?.get(name)

    fun setOpen(key: CardKey, name: String, isOpen: Boolean) =
        change(key) { it.copy(folds = it.folds + (name to isOpen)) }

    /**
     * For every new copy of a card. What the daemon has overruled is forgotten here, or it would come back when an
     * input happens to hold its old value again.
     */
    fun onCard(key: CardKey, card: Card) {
        val entry = entries[key] ?: return
        val kept = if (card.isActive) valid(entry.edits, card, card.initialValues()) else emptyMap()
        if (kept.size == entry.edits.size) return
        if (kept.isEmpty() && entry.folds.isEmpty()) entries.remove(key) else entries[key] = entry.copy(edits = kept)
    }

    /** For another server, whose turns have the same numbers. */
    fun clear() {
        isUntouched = false
        entries.clear()
    }

    /** The cards that were changed last, as many as fit into [maxBytes] of a parcel. Null if there are none. */
    fun save(maxBytes: Int = MAX_SAVED_BYTES): String? {
        // A parcel holds text as UTF-16.
        var room = maxBytes / 2 - 2
        val saved = entries.toMap().entries.sortedByDescending { it.value.changed }.mapNotNull { (key, entry) ->
            val card = SavedCard(
                turn = key.turnId,
                card = key.cardId,
                edits = entry.edits.mapValues { (_, edit) ->
                    SavedEdit(edit.value.toJson(), edit.over?.toJson() ?: JsonNull, edit.beside)
                },
                folds = entry.folds,
            )
            Json.encodeToString(card).takeIf { it.length < room }?.also { room -= it.length + 1 }
        }
        return if (saved.isEmpty()) null else saved.joinToString(",", "[", "]")
    }

    /**
     * Takes back what [save] gave, after the process was stopped. While it lives, what is here is newer than any
     * saved state, so then this does nothing.
     */
    fun restore(saved: String) {
        if (!isUntouched) return
        isUntouched = false
        val cards = runCatching { Json.decodeFromString<List<SavedCard>>(saved) }.getOrNull() ?: return
        for (card in cards.asReversed()) {
            val edits = card.edits.mapNotNull { (name, edit) ->
                InputValue.of(edit.value)?.let { name to Edit(it, InputValue.of(edit.over), edit.beside) }
            }
            entries[CardKey(card.turn, card.card)] = Entry(edits.toMap(), card.folds, changes.incrementAndGet())
        }
    }

    private fun valid(edits: Map<String, Edit>, card: Card, own: Map<String, InputValue>): Map<String, Edit> {
        if (edits.isEmpty()) return edits
        val controls = buildMap {
            card.walk { node -> if (node is CardNode.Control) node.name?.let { put(it, node) } }
        }
        return edits.filter { (name, edit) ->
            val control = controls[name] ?: return@filter false
            edit.over == own[name] && control.accepts(edit.value) && control.words().hashCode() == edit.beside
        }
    }

    private fun change(key: CardKey, change: (Entry) -> Entry) {
        isUntouched = false
        val now = changes.incrementAndGet()
        val entry = change(entries[key] ?: Entry(changed = now)).copy(changed = now)
        if (entry.edits.isEmpty() && entry.folds.isEmpty()) entries.remove(key) else entries[key] = entry
    }

    @Serializable
    private data class SavedCard(
        val turn: Long,
        val card: String,
        val edits: Map<String, SavedEdit> = emptyMap(),
        val folds: Map<String, Boolean> = emptyMap(),
    )

    @Serializable
    private data class SavedEdit(val value: JsonElement, val over: JsonElement, val beside: Int)

    companion object {
        /** All saved state of the app has to fit into one transaction of 1 MB, which others use too. */
        const val MAX_SAVED_BYTES = 64 * 1024
    }
}
