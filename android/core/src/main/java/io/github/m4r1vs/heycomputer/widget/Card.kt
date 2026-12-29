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
     * subtitle. For this one and those below, the daemon sends the same in older elements as well. That is not read: it
     * is no part of the card for whoever knows these.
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
        /** What a point is. Null from a server that does not say it. */
        val per: Per? = null,
    ) : CardNode {
        /** Then each point has a bar from its low to its high value. Hours are a line through the high ones. */
        val isOfDays: Boolean get() = if (per == null) points.any { it.low != null } else per == Per.DAY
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

    /** What is planned, in the order of the day, with the free time and the ways between. */
    data class Agenda(val entries: List<Entry>) : CardNode {
        override val children: List<CardNode> get() = entries.mapNotNull { it.button }
    }

    /** Who is there, in groups by what they answered. */
    data class People(val groups: List<PeopleGroup>) : CardNode

    /**
     * One of [pages] is shown. The page at `n` belongs to the row at `n` of the hours in the cover of the card, and is
     * shown while that row is chosen. Until then it is the one at [current], which may be one that belongs to no row.
     */
    data class Pages(val current: Int, val pages: List<List<CardNode>>) : CardNode {
        /** On all of them, since each can be shown. */
        override val children: List<CardNode> get() = pages.flatten()
    }

    /** An element this app does not know or could not read. Its children are drawn, and nothing of its own. */
    data class Unknown(override val children: List<CardNode>) : CardNode
}

/** A picture and what stands on it or below it. Everything can be missing. */
data class CardCover(
    /** Shown if there is no other picture, or if that one does not load. */
    val scene: Scene? = null,
    val url: String? = null,
    /** The daemon has the picture, and there is no [url]. */
    val stored: Boolean = false,
    /** What the picture shows. */
    val alt: String = "",
    /** Small and first: where, or what sort of thing. */
    val over: String? = null,
    /** Below [over]: when. */
    val overNote: String? = null,
    /** The one large number, with its sign. */
    val figure: String? = null,
    val title: String? = null,
    val note: String? = null,
    /** Drawn where a picture would be, and instead of one. */
    val track: Track? = null,
    /** Below the words, over the whole width. */
    val hours: Hours? = null,
    /** Below the picture. */
    val figures: List<Figure> = emptyList(),
)

/** How far something has come: a line that leaves another one, passes its [stops] and comes back to it. */
data class Track(
    /** The other line. */
    val into: String?,
    /** Of its end, where it comes back. It is never one that only a stop can have. */
    val state: StopState,
    val isDraft: Boolean,
    val stops: List<Stop>,
)

data class Stop(val label: String, val value: String?, val state: StopState)

enum class StopState {
    /** Says something and holds nothing up. */
    PLAIN,
    DONE,

    /** As [DONE], with warnings. */
    WARN,

    /** What it waits for. */
    NOW,

    /** Not there yet. */
    OPEN,
    BAD,
}

/**
 * Time from left to right, and what is planned in it. All numbers are minutes from the midnight that a row begins
 * with. They can be below 0 or above 1440: a row shows what of it is between [from] and [to].
 */
data class Hours(
    val from: Int,
    val to: Int,
    /** When the data was read, on the row that is today, or the only one. */
    val now: Int? = null,
    val nowText: String? = null,
    val ticks: List<Tick> = emptyList(),
    /** One for a day, seven for a week. */
    val rows: List<HoursRow> = emptyList(),
    /** What takes whole rows. */
    val panes: List<Pane> = emptyList(),
)

data class Tick(val at: Int, val text: String)

data class HoursRow(
    val label: String? = null,
    val note: String? = null,
    val isToday: Boolean = false,
    /** Beside what is planned: a birthday takes no time. */
    val aside: String? = null,
    val spans: List<Span> = emptyList(),
)

data class Span(
    val from: Int,
    val to: Int,
    /** Those at one time stand below each other: which of [lanes] it is in. */
    val lane: Int = 0,
    val lanes: Int = 1,
    val look: Look = Look.SOLID,
    /** Shown where there is room. */
    val title: String? = null,
    /** Nobody knows when it ends, and [to] is only a place to stop drawing. */
    val isOpen: Boolean = false,
    /** Over already, or not what the card is about. */
    val isFaint: Boolean = false,
)

/** From the [first] to the [last] row. */
data class Pane(
    val first: Int,
    val last: Int,
    val title: String,
    val look: Look = Look.SOLID,
    /** Not if it began before the first row. */
    val begins: Boolean = true,
    val ends: Boolean = true,
)

/** Whose time it is. */
enum class Look {
    /** Work. */
    SOLID,

    /** Private. */
    CLEAR,

    /** Getting there. */
    WAY,

    /** Nothing is planned. */
    FREE,
}

/** One row of a [CardNode.Agenda]. */
data class Entry(
    val title: String,
    val at: String? = null,
    /** Below [at]: the end, or how long it takes. */
    val atNote: String? = null,
    val look: Look = Look.SOLID,
    /** 1 if it begins while one above it is not over. */
    val lane: Int = 0,
    val isFaint: Boolean = false,
    /** Is a journey itself: a flight, a night train. */
    val isJourney: Boolean = false,
    val subtitle: String? = null,
    val notes: List<EntryNote> = emptyList(),
    val url: String? = null,
    val button: CardNode.Button? = null,
)

/** What it is in the way of, that it is cancelled, the time elsewhere. */
data class EntryNote(val text: String, val icon: CardIcon? = null, val tone: Tone = Tone.NEUTRAL)

data class PeopleGroup(
    /** With how many there are. */
    val label: String,
    val answer: Answer,
    val people: List<Person>,
    /** How many are not among [people], in words. */
    val more: String? = null,
)

/** The [initials] stand where a picture would. No card has pictures of people. */
data class Person(val name: String, val initials: String, val note: String? = null)

enum class Answer { YES, MAYBE, OPEN, NO }

/** What a point of a [CardNode.Course] is. */
enum class Per { DAY, HOUR }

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
    SUN, PARTLY, FOG, RAIN, STORM, SNOW, DUSK, NIGHT, DRIZZLE, GALE, FOG_NIGHT, SNOW_SUN, SNOW_NIGHT,
    CLOUD, CLOUD_NIGHT, RAIN_NIGHT,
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

    /** On foot, or getting there in general. */
    WAY,
    BIKE, CAR, PLANE,

    /** It comes again. */
    AGAIN,
    GLOBE,
}

/** Neighbouring characters of one line that are colored alike. */
data class Run(val token: CodeToken, val text: String)

data class DiffLine(val op: DiffOp, val runs: List<Run>)

enum class DiffOp { SAME, DEL, ADD }
