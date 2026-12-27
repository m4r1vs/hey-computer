package io.github.m4r1vs.heycomputer.markdown

/** Both sides by their index in what [claimSlots] was given, since no name has to be unique. */
data class SlotClaims(
    /** For each slot its widget. Null while the widget is still to come, or for good in a complete answer. */
    val slots: List<Int?>,
    /** The widgets without a slot, which belong below the answer. */
    val unplaced: List<Int>,
)

/**
 * Gives each of the [widgets], an id and a kind, in order the first free slot of [targets] that names
 * its id, or else the first free one that names its kind. The id here is the name that Computer
 * wrote: `slot` of a widget that has one, else its `id`.
 *
 * The rules are those of `crates/hc-markdown/src/slots.rs`, and `tests/fixtures/widget-slots.json`
 * holds the cases for every host: a new rule starts there. A later slot can move an earlier widget, so
 * claim again whenever the answer grows.
 */
fun claimSlots(targets: List<String>, widgets: List<Pair<String, String>>): SlotClaims {
    val slots = arrayOfNulls<Int>(targets.size)
    val unplaced = mutableListOf<Int>()
    widgets.forEachIndexed { index, (id, kind) ->
        fun freeSlot(name: String): Int? =
            targets.indices.firstOrNull { slots[it] == null && names(targets[it], name) }
        val slot = freeSlot(id) ?: freeSlot(kind)
        if (slot != null) slots[slot] = index else unplaced += index
    }
    return SlotClaims(slots.toList(), unplaced)
}

/** Kotlin's own `trim` and `ignoreCase` go by Unicode, Rust compares ASCII only. */
private fun names(target: String, name: String): Boolean {
    val wanted = asciiKey(name)
    return wanted.isNotEmpty() && asciiKey(target) == wanted
}

private fun asciiKey(text: String): String = buildString {
    for (char in text.trim { it in ASCII_SPACE }) append(if (char in 'A'..'Z') char + ('a' - 'A') else char)
}

private const val ASCII_SPACE = " \t\n\r\u000C"
