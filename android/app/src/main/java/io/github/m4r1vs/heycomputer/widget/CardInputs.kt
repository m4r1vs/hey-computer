package io.github.m4r1vs.heycomputer.widget

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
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
 * shown. Beside that there is what the reader looks at: the day or the point that was pressed.
 *
 * It holds only what differs from the card. When the daemon changes what an input holds or what stands beside it,
 * that wins, but a card that arrives again unchanged takes nothing back.
 *
 * Beside that, it knows which of these changes a message has told Computer about: see [untold].
 *
 * It goes into the saved state of the activity and nowhere else: this can be typed text, so it is not written to a
 * file and not logged.
 */
class CardInputs {
    internal data class Edit(
        val value: InputValue,
        /** What the card held then. */
        val over: InputValue?,
        /** The hash of [words], which is the same in the next process. */
        val beside: Int,
    )

    private data class Entry(
        val edits: Map<String, Edit> = emptyMap(),
        val folds: Map<String, Boolean> = emptyMap(),
        /** What Computer knows from a message that has arrived. It can differ from the card, or be the same again. */
        val told: Map<String, Edit> = emptyMap(),
        /** What the reader did not want to tell. */
        val left: Map<String, InputValue> = emptyMap(),
        val picks: Map<String, Pick> = emptyMap(),
        /** The highest one was changed last. */
        val changed: Long,
    ) {
        val isEmpty: Boolean get() = edits.isEmpty() && folds.isEmpty() && told.isEmpty() && left.isEmpty() && picks.isEmpty()
    }

    /** What an input holds and no message has told, with the [line] that would. */
    class Change internal constructor(
        internal val key: CardKey,
        internal val name: String,
        val line: String,
        internal val now: Edit,
    )

    /** What a message says that the server has not accepted yet. */
    internal class Sent(val edits: Map<CardKey, Map<String, Edit>>)

    private val entries = mutableStateMapOf<CardKey, Entry>()
    private val changes = AtomicLong()

    /**
     * There is one at most, as the next message cancels the one before it. Without a connection it can take long, and
     * it ends with the process, so it is not [Entry.told] yet and not saved.
     */
    private var onItsWay by mutableStateOf<Sent?>(null)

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
            entry.copy(
                edits = if (value == over) entry.edits - name else entry.edits + (name to control.edit(value)),
                left = entry.left - name,
            )
        }
    }

    /** Takes back a change. With null in [before], for an input that held nothing, it holds what the card says. */
    fun restore(key: CardKey, card: Card, control: CardNode.Control, before: InputValue?) {
        if (before != null) return set(key, card, control, before)
        val name = control.name ?: return
        change(key) { it.copy(edits = it.edits - name) }
    }

    /**
     * What a message can tell about [card], in its order. An input that was changed, told and changed back is a part
     * of it, one that has an action of its own is not.
     */
    fun untold(key: CardKey, card: Card): List<Change> {
        val entry = entries[key]
        val sent = onItsWay?.edits?.get(key)
        if (!card.isActive || entry == null && sent == null) return emptyList()
        val values = values(key, card)
        val known = stillMeant(entry?.told.orEmpty(), card) + stillMeant(sent.orEmpty(), card)
        return buildList {
            card.walk { node ->
                val name = (node as? CardNode.Control)?.name ?: return@walk
                val value = values[name] ?: return@walk
                if (value == (known[name]?.value ?: node.initialValue()) || value == entry?.left?.get(name)) return@walk
                val line = node.changeText(value) ?: return@walk
                add(Change(key, name, line, node.edit(value)))
            }
        }
    }

    /** Computer has got [changes]. */
    fun tell(changes: List<Change>) = tell(changes.byCard())

    /** A message with [changes] is on its way. What comes of it goes to [settle]. */
    internal fun send(changes: List<Change>): Sent = Sent(changes.byCard()).also { onItsWay = it }

    /** Before the next message is made, which cancels the one that is on its way: what that says is untold again. */
    fun takeBack() {
        onItsWay = null
    }

    internal fun settle(sent: Sent, isAccepted: Boolean) {
        if (onItsWay !== sent) return
        onItsWay = null
        if (isAccepted) tell(sent.edits)
    }

    private fun tell(edits: Map<CardKey, Map<String, Edit>>) =
        edits.forEach { (key, told) -> change(key) { it.copy(told = it.told + told) } }

    private fun List<Change>.byCard(): Map<CardKey, Map<String, Edit>> =
        groupBy { it.key }.mapValues { (_, changes) -> changes.associate { it.name to it.now } }

    /** No message tells [change], until the input is changed again. */
    fun leave(change: Change) = change(change.key) { it.copy(left = it.left + (change.name to change.now.value)) }

    /** Null if the reader has not touched the part called [name]. */
    fun isOpen(key: CardKey, name: String): Boolean? = entries[key]?.folds?.get(name)

    fun setOpen(key: CardKey, name: String, isOpen: Boolean) =
        change(key) { it.copy(folds = it.folds + (name to isOpen)) }

    /** What the reader looks at in the part called [name], if that is not what the card shows at first. */
    internal fun pick(key: CardKey, name: String): Pick? = entries[key]?.picks?.get(name)

    internal fun setPick(key: CardKey, name: String, pick: Pick?) =
        change(key) { it.copy(picks = if (pick == null) it.picks - name else it.picks + (name to pick)) }

    /**
     * For every new copy of a card. What the daemon has overruled is forgotten here, or it would come back when an
     * input happens to hold its old value again.
     */
    fun onCard(key: CardKey, card: Card) {
        val entry = entries[key] ?: return
        val kept = if (card.isActive) valid(entry.edits, card, card.initialValues()) else emptyMap()
        val told = stillMeant(entry.told, card)
        if (kept.size == entry.edits.size && told.size == entry.told.size) return
        put(key, entry.copy(edits = kept, told = told))
    }

    /** For another server, whose turns have the same numbers. */
    fun clear() {
        isUntouched = false
        onItsWay = null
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
                edits = entry.edits.mapValues { it.value.toSaved() },
                folds = entry.folds,
                told = entry.told.mapValues { it.value.toSaved() },
                left = entry.left.mapValues { it.value.toJson() },
                picks = entry.picks,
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
            entries[CardKey(card.turn, card.card)] = Entry(
                edits = card.edits.toEdits(),
                folds = card.folds,
                told = card.told.toEdits(),
                left = card.left.mapNotNull { (name, value) -> InputValue.of(value)?.let { name to it } }.toMap(),
                picks = card.picks,
                changed = changes.incrementAndGet(),
            )
        }
    }

    private fun CardNode.edit(value: InputValue) = Edit(value, initialValue(), words().hashCode())

    private fun Edit.toSaved() = SavedEdit(value.toJson(), over?.toJson() ?: JsonNull, beside)

    private fun Map<String, SavedEdit>.toEdits(): Map<String, Edit> = mapNotNull { (name, edit) ->
        InputValue.of(edit.value)?.let { name to Edit(it, InputValue.of(edit.over), edit.beside) }
    }.toMap()

    private fun valid(edits: Map<String, Edit>, card: Card, own: Map<String, InputValue>): Map<String, Edit> =
        stillMeant(edits, card, own) { control, edit -> control.accepts(edit.value) }

    /** Of [edits] those whose input still holds what it did in the card, and beside the same words. */
    private fun stillMeant(
        edits: Map<String, Edit>,
        card: Card,
        own: Map<String, InputValue> = card.initialValues(),
        fits: (CardNode, Edit) -> Boolean = { _, _ -> true },
    ): Map<String, Edit> {
        if (edits.isEmpty()) return edits
        val controls = buildMap {
            card.walk { node -> if (node is CardNode.Control) node.name?.let { put(it, node) } }
        }
        return edits.filter { (name, edit) ->
            val control = controls[name] ?: return@filter false
            edit.over == own[name] && fits(control, edit) && control.words().hashCode() == edit.beside
        }
    }

    private fun change(key: CardKey, change: (Entry) -> Entry) {
        isUntouched = false
        val now = changes.incrementAndGet()
        put(key, change(entries[key] ?: Entry(changed = now)).copy(changed = now))
    }

    private fun put(key: CardKey, entry: Entry) {
        if (entry.isEmpty) entries.remove(key) else entries[key] = entry
    }

    @Serializable
    private data class SavedCard(
        val turn: Long,
        val card: String,
        val edits: Map<String, SavedEdit> = emptyMap(),
        val folds: Map<String, Boolean> = emptyMap(),
        val told: Map<String, SavedEdit> = emptyMap(),
        val left: Map<String, JsonElement> = emptyMap(),
        val picks: Map<String, Pick> = emptyMap(),
    )

    @Serializable
    private data class SavedEdit(val value: JsonElement, val over: JsonElement, val beside: Int)

    companion object {
        /** All saved state of the app has to fit into one transaction of 1 MB, which others use too. */
        const val MAX_SAVED_BYTES = 64 * 1024
    }
}
