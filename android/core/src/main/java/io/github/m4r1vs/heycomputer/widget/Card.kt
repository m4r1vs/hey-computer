package io.github.m4r1vs.heycomputer.widget

import io.github.m4r1vs.heycomputer.markdown.CodeToken
import kotlinx.serialization.json.JsonElement

/*
 * A card as the tree of elements that the daemon makes of it: `src/widget/tree.rs`, `Card` in
 * `docs/openapi.json`. The daemon has its limits for size and depth, and checked what Computer wrote.
 */

/** The root of a tree, and never inside one. */
data class Card(
    val title: String,
    val subtitle: String? = null,
    /** Of the cards of one group in a conversation only the newest is live. */
    val group: String? = null,
    /**
     * Otherwise it is done: what it was for has happened. Then its inputs are read-only, and a button
     * works if, and only if, it still has an action.
     */
    val isActive: Boolean,
    val children: List<CardNode> = emptyList(),
) {
    /** Every element below the card, parents before their children. */
    fun walk(visit: (CardNode) -> Unit) {
        fun go(nodes: List<CardNode>) {
            for (node in nodes) {
                visit(node)
                go(node.children)
            }
        }
        go(children)
    }

    companion object {
        /** Null if [view] is no card at all. What is odd inside it costs only that part, see [CardReader]. */
        fun of(view: JsonElement?): Card? = CardReader.card(view)
    }
}

sealed interface CardNode {
    val children: List<CardNode> get() = emptyList()

    /** An element with a name, which its card has only once. */
    sealed interface Control : CardNode {
        /** Null for an item that is only shown. */
        val name: String?
        val action: CardAction?
    }

    /** A part of the card with a heading of its own. */
    data class Section(val title: String?, override val children: List<CardNode>) : CardNode

    /** Side by side, wrapping when there is no room. */
    data class Row(override val children: List<CardNode>) : CardNode

    /** Cells of equal width. */
    data class Grid(override val children: List<CardNode>) : CardNode

    /** Below each other, usually [Item]s. */
    data class Rows(override val children: List<CardNode>) : CardNode

    /** One row. With [name] and [checked] it can be ticked, and its [action] runs when the tick changes. */
    data class Item(
        val title: String,
        val subtitle: String? = null,
        /** Short and set apart: a time, a reference, a count. */
        val meta: String? = null,
        val icon: CardIcon? = null,
        val tone: Tone = Tone.NEUTRAL,
        val url: String? = null,
        override val name: String? = null,
        val checked: Boolean? = null,
        override val action: CardAction? = null,
        override val children: List<CardNode> = emptyList(),
    ) : Control

    /** Folded away until asked for. */
    data class Disclosure(
        val title: String,
        val isOpen: Boolean,
        override val children: List<CardNode>,
    ) : CardNode

    data class Text(val text: String, val role: TextRole, val tone: Tone) : CardNode

    data class Badge(val text: String, val tone: Tone, val icon: CardIcon?) : CardNode

    data class Code(val lang: String?, val lines: List<List<Run>>) : CardNode

    /** What goes, then what comes. */
    data class Diff(val lang: String?, val lines: List<DiffLine>) : CardNode

    data class Progress(val value: Long, val max: Long, val label: String?) : CardNode

    data class Image(val url: String, val alt: String, val aspect: Aspect) : CardNode

    data object Divider : CardNode

    /** How many of the controls that can be ticked and whose name starts with the segment [of] are: [countText]. */
    data class Count(val of: String, val label: String) : CardNode

    data class Button(
        override val name: String,
        val label: String,
        val tone: Tone,
        val icon: CardIcon?,
        override val action: CardAction?,
    ) : Control

    data class Toggle(
        override val name: String,
        val label: String,
        val checked: Boolean,
        override val action: CardAction?,
    ) : Control

    data class Slider(
        override val name: String,
        val label: String,
        val min: Long,
        val max: Long,
        val step: Long,
        val value: Long,
        val unit: String?,
        override val action: CardAction?,
    ) : Control

    /** One of its [Option]s, whose value is [value]. */
    data class Choice(
        override val name: String,
        val label: String,
        val value: String?,
        override val action: CardAction?,
        override val children: List<CardNode>,
    ) : Control {
        val options: List<Option> get() = children.filterIsInstance<Option>()
    }

    data class Option(val value: String, val label: String) : CardNode

    /** A line of text to type. Its [action] runs when the line is sent. */
    data class Field(
        override val name: String,
        val label: String,
        val value: String?,
        override val action: CardAction?,
    ) : Control

    /** An element this app does not know or could not read. Its children are drawn, and nothing of its own. */
    data class Unknown(override val children: List<CardNode>) : CardNode
}

/** What a control does. The text is what the person sees happen. */
sealed interface CardAction {
    /** Asks Computer [text]. */
    data class Prompt(val text: String) : CardAction

    /** Puts [text] into the composer and sends nothing. [hint] is only the composer's placeholder. */
    data class Compose(val text: String, val hint: String?) : CardAction

    /** Opens the page. */
    data class Url(val url: String) : CardAction

    /** Asks Computer [text], together with what the inputs of the card hold. */
    data class Submit(val text: String) : CardAction

    /** Something the daemon does itself. What it is, only the daemon knows. */
    data class Host(
        val id: String,
        /** Whether it starts a turn, as a prompt does. */
        val sends: Boolean = false,
    ) : CardAction

    /** An action this app does not know. The control cannot be used. */
    data object Unknown : CardAction
}

/** What something means, never a color. */
enum class Tone { NEUTRAL, ACCENT, GOOD, WARN, BAD }

enum class TextRole {
    BODY,

    /** The one sentence the card is about. */
    LEAD,

    /** Beside the point: a remark, a reason, what was left out. */
    NOTE,

    /** Somebody else's words. */
    QUOTE,
}

enum class Aspect { SQUARE, WIDE, TALL }

enum class CardIcon {
    CALENDAR, CLOCK, PLACE, PERSON, CHAT, MAIL, VIDEO, TRAIN, BUS, TASK, CHECK, WARNING, ERROR, INFO, LIGHT,
    MUSIC, PLAY, LINK, CODE, BRANCH, MEMORY, NOTE,
}

/** Neighbouring characters of one line that are colored alike. */
data class Run(val token: CodeToken, val text: String)

data class DiffLine(val op: DiffOp, val runs: List<Run>)

enum class DiffOp { SAME, DEL, ADD }
