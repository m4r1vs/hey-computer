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

    /** Below each other, usually [Item]s. If they are [isNumbered], they are steps: 1, 2, 3 stand in front of them. */
    data class Rows(override val children: List<CardNode>, val isNumbered: Boolean = false) : CardNode

    /** One row. With [name] and [checked] it can be ticked, and its [action] runs when the tick changes. */
    data class Item(
        val title: String,
        val subtitle: String? = null,
        /** Short and set apart: a time, a reference, a count. Beside a [portion] it says the same and is not shown. */
        val meta: String? = null,
        val icon: CardIcon? = null,
        val tone: Tone = Tone.NEUTRAL,
        val url: String? = null,
        override val name: String? = null,
        val checked: Boolean? = null,
        override val action: CardAction? = null,
        override val children: List<CardNode> = emptyList(),
        val portion: Portion? = null,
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

    /**
     * The head of a card, with a picture. If it is the first child, it takes the place of the card's own title and
     * subtitle. For this one and the two below, the daemon sends the same in older elements as well. That is not read:
     * it is no part of the card for whoever knows these.
     */
    data class Cover(val cover: CardCover) : CardNode

    /** Values over time, from left to right. A row of which no point has a value is left out. */
    data class Course(
        /** What the bars are, with their unit. */
        val amountLabel: String?,
        val extraLabel: String?,
        /** The point that the cover of the card is about. */
        val current: Int?,
        val points: List<CoursePoint>,
    ) : CardNode {
        /** Then each point has a low and a high value. Otherwise they are a line through the high ones. */
        val isRange: Boolean get() = points.any { it.low != null }
    }

    /** Two parts, the narrow one first: beside each other where there is room. */
    data class Split(override val children: List<CardNode>) : CardNode

    /** A whole number that goes up and down by one. */
    data class Stepper(
        override val name: String,
        val label: String,
        val min: Long,
        val max: Long,
        val value: Long,
        /** What it shows for each value from [min] to [max]. */
        val texts: List<String>,
    ) : Control {
        override val action: CardAction? get() = null
    }

    /** An element this app does not know or could not read. Its children are drawn, and nothing of its own. */
    data class Unknown(override val children: List<CardNode>) : CardNode
}

/** A picture and what stands on it or below it. Everything can be missing. */
data class CardCover(
    /** Shown if there is no [url], or if that picture does not load. */
    val scene: Scene? = null,
    val url: String? = null,
    /** What the picture of [url] shows. */
    val alt: String = "",
    /** Small and first: where, or what sort of thing. */
    val over: String? = null,
    /** Below [over]: when. */
    val overNote: String? = null,
    /** The one large number, with its sign. */
    val figure: String? = null,
    val title: String? = null,
    val note: String? = null,
    /** Below the picture. */
    val figures: List<Figure> = emptyList(),
)

data class Figure(val label: String, val value: String, val unit: String? = null)

/** One time of a [CardNode.Course]. What is missing is not known, which is not 0. */
data class CoursePoint(
    val label: String,
    val sky: Sky? = null,
    /** Degrees. */
    val low: Int? = null,
    val high: Int? = null,
    /** How high its bar is, in thousandths of a full one. */
    val amount: Int? = null,
    val amountText: String? = null,
    val extra: String? = null,
    /** Of [extra]. */
    val tone: Tone = Tone.NEUTRAL,
    /** Takes the place of the card's cover while this point is chosen. */
    val cover: CardCover? = null,
)

/** How much of an item there is, for each value of the stepper [of]. Without [of] there is one amount, and it stands. */
data class Portion(
    val of: String?,
    val amounts: List<String>,
    /** As many as [amounts], or none. The unit can go with the amount: 500 g and 1 kg. */
    val units: List<String> = emptyList(),
)

/** The pictures of `assets/scenes`, by the names of their files. */
enum class Scene {
    SUN, PARTLY, CLOUD, FOG, RAIN, STORM, SNOW, DUSK, NIGHT, NIGHT_CLOUD, NIGHT_RAIN, CITRUS, BERRY, HERB, GRAIN,
    COCOA, SEA,
}

/** The small drawing of a [CoursePoint]. */
enum class Sky { SUN, PARTLY, CLOUD, FOG, DRIZZLE, RAIN, DOWNPOUR, SLEET, SNOW, THUNDER, WIND, NIGHT, PARTLY_NIGHT }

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
