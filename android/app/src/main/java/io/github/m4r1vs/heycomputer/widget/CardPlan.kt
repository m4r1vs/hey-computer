package io.github.m4r1vs.heycomputer.widget

import io.github.m4r1vs.heycomputer.markdown.imageAddress
import kotlin.math.roundToLong

/*
 * How a card is laid out and what of it can be used: all that can be decided without drawing. `ui/card` draws it.
 */

/** [count] stands beside the title. */
internal class CardPlan(
    val count: CardNode.Count?,
    val blocks: List<CardBlock>,
    /** The name of the one button with the most weight, if there is one. */
    val filled: String?,
    /** Whether the card is about one thing: a picture if there is one, and one part, whose title is the larger one. */
    val isFeature: Boolean,
    /** Takes the place of the title and the subtitle. */
    val cover: CardCover? = null,
)

/** What stands below each other in a card. */
internal sealed interface CardBlock {
    /** With a heading of its own, and at its end a [count] or a [stepper]. */
    data class Part(
        val title: String?,
        val count: CardNode.Count?,
        val blocks: List<CardBlock>,
        val stepper: CardNode.Stepper? = null,
    ) : CardBlock

    /** What to do, one after the other. */
    data class Steps(val steps: List<CardNode.Item>) : CardBlock

    /** The narrow part first, beside each other where there is room, see [splitWidths]. */
    data class Split(val parts: List<List<CardBlock>>) : CardBlock

    /** Rows that belong together and share one outline. */
    data class Rows(val rows: List<CardRow>) : CardBlock

    /** The one thing to see first, on a surface of its own. */
    data class Highlight(val row: CardRow.Entry) : CardBlock {
        /** It says something in large words of its own. Otherwise it is a row like the others, in another color. */
        val isStatement: Boolean
            get() = row.body.any { ((it as? CardBlock.Single)?.node as? CardNode.Text)?.role == TextRole.LEAD }
    }

    /** Beside each other where there is room, see [columnsFor]. */
    data class Cells(val cells: List<List<CardBlock>>) : CardBlock

    /** Badges, in one line. */
    data class Facts(val badges: List<CardNode.Badge>) : CardBlock

    data class Buttons(val buttons: List<CardNode.Button>) : CardBlock

    /** Of which one is shown. They are those of [node], in its order. */
    data class Pages(val node: CardNode.Pages, val pages: List<List<CardBlock>>) : CardBlock

    /** An element that stands for itself. */
    data class Single(val node: CardNode) : CardBlock
}

internal sealed interface CardRow {
    /** Badges and buttons of an item have places of their own in it, wherever they stood. */
    data class Entry(
        val item: CardNode.Item,
        val facts: List<CardNode.Badge>,
        val body: List<CardBlock>,
        val buttons: List<CardNode.Button>,
        /** Its place in a list of steps. */
        val number: Int? = null,
    ) : CardRow {
        val title: String get() = if (number == null) item.title else "$number. ${item.title}"
    }

    /** A toggle, a slider or a choice. */
    data class Input(val control: CardNode.Control) : CardRow

    /** [key] is its name in [CardInputs]. */
    data class Fold(val key: String, val title: String, val opensAtFirst: Boolean, val body: List<CardBlock>) : CardRow
}

internal fun planOf(card: Card): CardPlan {
    val planner = Planner()
    val count = card.children.firstNotNullOfOrNull { it as? CardNode.Count }
    val head = card.children.firstOrNull() as? CardNode.Cover
    val blocks = planner.blocks(card.children, skipped = listOfNotNull(count, head))
    return CardPlan(count, blocks, filled = blocks.firstAccent()?.name, isFeature = isFeature(card), head?.cover)
}

private fun isFeature(card: Card): Boolean {
    if (!card.subtitle.isNullOrEmpty()) return false
    val part = card.children.dropWhile { it is CardNode.Image }.singleOrNull() as? CardNode.Section ?: return false
    return !part.title.isNullOrEmpty() &&
        part.children.all { it is CardNode.Text || it is CardNode.Row || it is CardNode.Button || it is CardNode.Badge }
}

internal fun CardRow.Entry.hasButton(name: String): Boolean = buttons.any { it.name == name }

/** Whether what came of [name] stands right below this. Below a button of a row, it stands in that row. */
internal fun CardBlock.isPlaceFor(name: String): Boolean = when (this) {
    is CardBlock.Buttons -> buttons.any { it.name == name }
    is CardBlock.Single -> (node as? CardNode.Control)?.name == name ||
        node is CardNode.Agenda && node.entries.any { it.button?.name == name }
    is CardBlock.Rows -> rows.any {
        when (it) {
            is CardRow.Entry -> it.item.name == name
            is CardRow.Input -> it.control.name == name
            is CardRow.Fold -> false
        }
    }
    is CardBlock.Part, is CardBlock.Cells, is CardBlock.Highlight, is CardBlock.Facts, is CardBlock.Steps,
    is CardBlock.Split, is CardBlock.Pages,
    -> false
}

/** Whether [name] has such a place at all. */
internal fun List<CardBlock>.hasPlaceFor(name: String): Boolean = any { block ->
    block.isPlaceFor(name) || when (block) {
        is CardBlock.Part -> block.blocks.hasPlaceFor(name)
        is CardBlock.Cells -> block.cells.any { it.hasPlaceFor(name) }
        is CardBlock.Split -> block.parts.any { it.hasPlaceFor(name) }
        is CardBlock.Pages -> block.pages.any { it.hasPlaceFor(name) }
        is CardBlock.Highlight -> block.row.hasPlaceFor(name)
        is CardBlock.Rows -> block.rows.any {
            when (it) {
                is CardRow.Entry -> it.hasPlaceFor(name)
                is CardRow.Fold -> it.body.hasPlaceFor(name)
                is CardRow.Input -> false
            }
        }
        is CardBlock.Facts, is CardBlock.Buttons, is CardBlock.Single, is CardBlock.Steps -> false
    }
}

private fun CardRow.Entry.hasPlaceFor(name: String) = hasButton(name) || body.hasPlaceFor(name)

private fun List<CardBlock>.firstAccent(): CardNode.Button? = firstNotNullOfOrNull { block ->
    when (block) {
        is CardBlock.Buttons -> block.buttons.firstOrNull { it.tone == Tone.ACCENT && it.action != null }
        is CardBlock.Part -> block.blocks.firstAccent()
        is CardBlock.Cells -> block.cells.firstNotNullOfOrNull { it.firstAccent() }
        is CardBlock.Split -> block.parts.firstNotNullOfOrNull { it.firstAccent() }
        // A button of one row or page is about that, not about the card.
        is CardBlock.Highlight, is CardBlock.Rows, is CardBlock.Pages, is CardBlock.Facts, is CardBlock.Single,
        is CardBlock.Steps,
        -> null
    }
}

private class Planner {
    private val foldKeys = mutableMapOf<String, Int>()

    fun blocks(
        nodes: List<CardNode>,
        scope: String = "",
        /** Those that have a place elsewhere. */
        skipped: List<CardNode> = emptyList(),
        isList: Boolean = false,
        isNumbered: Boolean = false,
    ): List<CardBlock> {
        val blocks = mutableListOf<CardBlock>()
        // Rows of one parent join, two lists beside each other stay two.
        val open = mutableListOf<CardRow>()
        fun close() {
            if (open.isNotEmpty()) blocks += CardBlock.Rows(open.toList())
            open.clear()
        }
        var isLineOpen = false
        // Those of a `row` are one line, and what comes after it is another.
        fun buttons(buttons: List<CardNode.Button>, isLine: Boolean) {
            if (buttons.isEmpty()) return
            close()
            val last = blocks.lastOrNull()
            val joins = isLineOpen && !isLine
            isLineOpen = !isLine
            if (last is CardBlock.Buttons && joins) {
                blocks[blocks.lastIndex] = CardBlock.Buttons(last.buttons + buttons)
            } else {
                blocks += CardBlock.Buttons(buttons)
            }
        }
        fun facts(badges: List<CardNode.Badge>) {
            if (badges.isEmpty()) return
            close()
            blocks += CardBlock.Facts(badges)
        }
        var number = 0
        fun add(node: CardNode) {
            if (skipped.any { it === node }) return
            when (node) {
                is CardNode.Item -> if (node.tone == Tone.ACCENT && !isList) {
                    close()
                    blocks += CardBlock.Highlight(entry(node, scope))
                } else {
                    open += entry(node, scope, number = if (isNumbered) ++number else null)
                }
                is CardNode.Toggle, is CardNode.Slider, is CardNode.Choice -> open += CardRow.Input(node)
                is CardNode.Disclosure -> {
                    val key = foldKey(scope, node.title)
                    open += CardRow.Fold(key, node.title, node.isOpen, blocks(node.children, "$key/"))
                }
                is CardNode.Rows -> {
                    close()
                    if (node.isNumbered && node.children.isNotEmpty() && node.children.all(::isPlainStep)) {
                        blocks += CardBlock.Steps(node.children.filterIsInstance<CardNode.Item>())
                    } else {
                        blocks += blocks(node.children, scope, isList = true, isNumbered = node.isNumbered)
                    }
                }
                is CardNode.Row -> {
                    facts(node.children.filterIsInstance<CardNode.Badge>())
                    node.children.filterNot { it is CardNode.Badge || it is CardNode.Button }.forEach(::add)
                    buttons(node.children.filterIsInstance<CardNode.Button>(), isLine = true)
                }
                is CardNode.Section -> {
                    close()
                    val count = node.children.firstNotNullOfOrNull { it as? CardNode.Count }
                    // Beside a count there is no room for it.
                    val stepper = if (count != null || node.title.isNullOrEmpty()) {
                        null
                    } else {
                        node.children.firstNotNullOfOrNull { it as? CardNode.Stepper }
                    }
                    val inner = blocks(
                        node.children,
                        "$scope${node.title.orEmpty()}/",
                        skipped = listOfNotNull(count, stepper),
                    )
                    blocks += CardBlock.Part(node.title, count, inner, stepper)
                }
                is CardNode.Grid -> {
                    close()
                    val cells = node.children.map { blocks(listOf(it), scope) }.filter { it.isNotEmpty() }
                    blocks += CardBlock.Cells(cells)
                }
                is CardNode.Split -> {
                    close()
                    val parts = node.children.map { blocks(listOf(it), scope) }.filter { it.isNotEmpty() }
                    if (parts.isNotEmpty()) blocks += CardBlock.Split(parts)
                }
                is CardNode.Pages -> {
                    close()
                    blocks += CardBlock.Pages(node, node.pages.mapIndexed { page, nodes -> blocks(nodes, "$scope$page/") })
                }
                is CardNode.Badge -> facts(listOf(node))
                is CardNode.Button -> buttons(listOf(node), isLine = false)
                is CardNode.Unknown -> node.children.forEach(::add)
                // Only a choice has options.
                is CardNode.Option -> Unit
                is CardNode.Text, is CardNode.Code, is CardNode.Diff, is CardNode.Progress, is CardNode.Image,
                is CardNode.Count, is CardNode.Field, is CardNode.Cover, is CardNode.Course, is CardNode.Stepper,
                is CardNode.Agenda, is CardNode.People, CardNode.Divider,
                -> {
                    close()
                    blocks += CardBlock.Single(node)
                }
            }
        }
        nodes.forEach(::add)
        close()
        return blocks
    }

    /** Only to be read. One with a tick or a link is a row like the others, with its number in front of its title. */
    private fun isPlainStep(node: CardNode) = node is CardNode.Item && node.name == null && node.url == null &&
        node.icon == null && node.portion == null && node.tone == Tone.NEUTRAL && node.children.isEmpty()

    private fun entry(item: CardNode.Item, scope: String, number: Int? = null): CardRow.Entry {
        val facts = mutableListOf<CardNode.Badge>()
        val buttons = mutableListOf<CardNode.Button>()
        val rest = mutableListOf<CardNode>()
        fun sort(nodes: List<CardNode>) {
            for (node in nodes) {
                when (node) {
                    is CardNode.Badge -> facts += node
                    is CardNode.Button -> buttons += node
                    is CardNode.Row, is CardNode.Unknown -> sort(node.children)
                    else -> rest += node
                }
            }
        }
        sort(item.children)
        return CardRow.Entry(item, facts, blocks(rest, "$scope${item.name ?: item.title}/"), buttons, number)
    }

    /** By titles and not by position, so that a part stays open when the daemon adds one above it. */
    private fun foldKey(scope: String, title: String): String {
        val key = scope + title
        val before = foldKeys.merge(key, 1, Int::plus)!! - 1
        return if (before == 0) key else "$key#$before"
    }
}

/** [cells] in one column. Single rows join, as they would without the grid. */
internal fun stacked(cells: List<List<CardBlock>>): List<CardBlock> {
    val blocks = mutableListOf<CardBlock>()
    for (block in cells.flatten()) {
        val last = blocks.lastOrNull()
        if (block is CardBlock.Rows && block.rows.size == 1 && last is CardBlock.Rows) {
            blocks[blocks.lastIndex] = CardBlock.Rows(last.rows + block.rows)
        } else {
            blocks += block
        }
    }
    return blocks
}

/** How much room there is. [width] is in dp. */
internal data class CardRoom(val width: Float, val fontScale: Float) {
    fun inside(padding: Float) = copy(width = (width - padding).coerceAtLeast(0f))
}

/** What a row takes from the width of its card, both sides together. */
internal const val ROW_PADDING = 32f

private const val MIN_CELL_WIDTH = 260f
internal const val CELL_GAP = 16f

internal fun CardRoom.columnsFor(cells: Int): Int {
    val least = MIN_CELL_WIDTH * fontScale.coerceAtLeast(1f)
    return ((width + CELL_GAP) / (least + CELL_GAP)).toInt().coerceIn(1, cells.coerceIn(1, 3))
}

private const val MIN_SPLIT_WIDTH = 500f

/** Of the two parts of a split beside each other. Null if they stand below each other. */
internal fun CardRoom.splitWidths(): Pair<Float, Float>? {
    if (width < MIN_SPLIT_WIDTH * fontScale.coerceAtLeast(1f)) return null
    val gap = if (width < 600f) 28f else 40f
    val narrow = ((width - gap) * 0.46f).coerceAtMost(300f * fontScale.coerceAtLeast(1f))
    return narrow to width - gap - narrow
}

/** Whether the widest text of [stepper] has room beside its [heading]. Otherwise it is below it. */
internal fun CardRoom.hasStepperAtEnd(heading: String, stepper: CardNode.Stepper): Boolean {
    val text = stepper.texts.maxOfOrNull(String::length) ?: 0
    return (heading.length * 9f + text * 7.5f) * fontScale + 130f <= width
}

internal const val FIGURE_GAP = 16f

/**
 * How many figures of a cover stand beside each other. [figures] are their widths. None is cut off, and none is left
 * alone in a last line: rather than that, all of them are below each other, which is 1.
 */
internal fun CardRoom.figureColumns(figures: List<Float>): Int {
    // Three and two are calmer than five.
    val most = if (figures.size == 5) 3 else figures.size
    return (most downTo 2).firstOrNull { columns ->
        val isLonely = figures.size > columns && figures.size % columns == 1
        !isLonely && figures.columns(columns).sum() + (columns - 1) * FIGURE_GAP <= width
    } ?: 1
}

/**
 * How wide each of [columns] is for the [figures]: all the same if they fit into that, else what each needs and a part
 * of the rest. Not over all of a wide card, unless one needs it: what belongs together would be far apart.
 */
internal fun CardRoom.figureWidths(figures: List<Float>, columns: Int): List<Float> {
    val room = width - (columns - 1) * FIGURE_GAP
    val needed = figures.columns(columns)
    val same = room / columns
    val widths = if (needed.all { it <= same }) needed.map { same } else needed.map { it + (room - needed.sum()) / columns }
    return widths.zip(needed) { width, least -> width.coerceAtMost(maxOf(MOST_FIGURE, least)) }
}

private const val MOST_FIGURE = 176f

/** How wide the word and the number of a figure are in one line each. */
internal data class FigureSize(val label: Float, val value: Float) {
    val width get() = maxOf(label, value)
}

/** The widest that the number at the end of a line can be. A long one is no reason to take the room of its word. */
internal val CardRoom.mostOfLine: Float get() = width * 0.6f

/**
 * One of [covers] for each height that their figures can have. Those that fit into their lines are as high as any other
 * with as many of them, but not those that wrap.
 */
internal fun CardRoom.figureShapes(covers: List<List<FigureSize>>): List<Int> = covers.indices.distinctBy { index ->
    val figures = covers[index]
    val columns = figureColumns(figures.map { it.width })
    val wrapping = figures.filter {
        when {
            columns > 1 -> false
            figures.size > 1 -> it.value > mostOfLine || it.label + FIGURE_GAP + it.value > width
            else -> it.width > width
        }
    }
    Triple(figures.size, columns, wrapping)
}

/** What the widest in each of [count] columns needs. */
private fun List<Float>.columns(count: Int): List<Float> =
    List(count) { column -> filterIndexed { index, _ -> index % count == column }.maxOrNull() ?: 0f }

/** Whether an amount that is [amount] wide leaves a title beside it enough room for its words. */
internal fun CardRoom.hasAmountBeside(amount: Float): Boolean =
    width - LEADING_ROOM - amount >= LEAST_TITLE * fontScale.coerceAtLeast(1f)

/** The box to tick and the space around it. */
private const val LEADING_ROOM = 96f
private const val LEAST_TITLE = 110f

/** Whether [meta] can stand at the end of its row. Otherwise it has a line of its own, or the title would get none. */
internal fun CardRoom.hasMetaAtEnd(meta: String): Boolean = fits(meta, 0.3f)

/**
 * The same for the one state of a row. It stands below the meta there, which leaves a hole beside the title unless
 * the row is wide. Otherwise it is below the subtitle.
 */
internal fun CardRoom.hasStateAtEnd(state: String): Boolean = width > WIDE_ROW && fits(state, 0.42f)

/** As on the other hosts. */
private const val WIDE_ROW = 480f

private fun CardRoom.fits(text: String, share: Float) = text.length * 7.5f * fontScale <= width * share

/**
 * The options of a choice as lines of connected buttons: one line, or two if the words need it. Null if it has to be
 * a menu.
 */
internal fun CardRoom.linesOf(options: List<CardNode.Option>): List<List<CardNode.Option>>? {
    if (options.size !in 1..5) return null
    val room = inside(ROW_PADDING).width
    val splits = listOf(listOf(options)) +
        // The fuller line first, if it is the same otherwise.
        (options.size - 1 downTo 1).map { listOf(options.take(it), options.drop(it)) }
            .sortedBy { lines -> lines.maxOf { needOf(it) } }
    return splits.firstOrNull { lines -> lines.all { needOf(it) <= room } }
}

private fun CardRoom.needOf(line: List<CardNode.Option>) = line.sumOf { widthOf(it).toDouble() }

private fun CardRoom.widthOf(option: CardNode.Option) = option.label.length * 8.5f * fontScale + 20f

/** How a [line] shares the width: the same for each if the words allow it. */
internal fun CardRoom.sharesOf(line: List<CardNode.Option>): List<Float> {
    val each = inside(ROW_PADDING).width / line.size
    return if (line.all { widthOf(it) <= each }) line.map { 1f } else line.map(::widthOf)
}

/** The nearest value the slider can have. */
internal fun CardNode.Slider.nearest(raw: Float): Long = nearest(raw.roundToLong())

/** The marks between its ends. More than a few would be a pattern and no help. */
internal val CardNode.Slider.marks: Int
    get() {
        val size = step.coerceAtLeast(1)
        val steps = (max - min) / size
        return if ((max - min) % size == 0L && steps in 2..10) steps.toInt() - 1 else 0
    }

internal enum class CardState {
    LIVE,

    /** What it was for has happened. */
    DONE,

    /** The conversation has a newer card of the same group. */
    REPLACED,
}

/** What decides about its controls: nothing here can be used beside a newer card, done or not. */
internal fun stateOf(isActive: Boolean, isReplaced: Boolean): CardState = when {
    isReplaced -> CardState.REPLACED
    isActive -> CardState.LIVE
    else -> CardState.DONE
}

/** What the card says of itself. That it has happened is more than that there is a newer one. */
internal fun shownStateOf(isActive: Boolean, isReplaced: Boolean): CardState =
    if (isActive) stateOf(isActive, isReplaced) else CardState.DONE

/** What the place where a card is shown can do. */
internal data class CardAbilities(
    /** An answer is on its way in this conversation. */
    val isAnswering: Boolean = false,
    /** Whether text for the composer has somewhere to go. */
    val canCompose: Boolean = true,
    /** Whether the daemon can be asked to do something itself. */
    val hasDaemonActions: Boolean = false,
)

internal enum class Access {
    READY,

    /** Once the answer is there. */
    BUSY,

    /** This app cannot do it yet. */
    LATER,

    /** Shown, but it does nothing. */
    DEAD,

    /** Not shown. */
    GONE,
}

internal val CardAction?.startsTurn: Boolean
    get() = this is CardAction.Prompt || this is CardAction.Submit || this is CardAction.Host && sends

/** The one place that decides whether a button of a card, or an input with an action, can be used. */
internal fun accessTo(action: CardAction?, state: CardState, abilities: CardAbilities): Access = when {
    action is CardAction.Url -> if (imageAddress(action.url) != null) Access.READY else Access.DEAD
    state == CardState.REPLACED -> Access.GONE
    else -> when (action) {
        null -> if (state == CardState.DONE) Access.GONE else Access.DEAD
        is CardAction.Unknown -> Access.DEAD
        is CardAction.Host -> when {
            !abilities.hasDaemonActions -> Access.LATER
            action.sends && abilities.isAnswering -> Access.BUSY
            else -> Access.READY
        }
        is CardAction.Submit -> when {
            !abilities.hasDaemonActions -> Access.LATER
            abilities.isAnswering -> Access.BUSY
            else -> Access.READY
        }
        is CardAction.Prompt -> if (abilities.isAnswering) Access.BUSY else Access.READY
        is CardAction.Compose -> if (abilities.canCompose) Access.READY else Access.BUSY
        is CardAction.Url -> Access.READY
    }
}

/** Whether the reader can change what [control] holds. One without an action only holds it. */
internal fun canChange(control: CardNode.Control, state: CardState, abilities: CardAbilities): Boolean {
    if (state != CardState.LIVE) return false
    val action = control.action ?: return true
    val access = accessTo(action, state, abilities)
    // Typing sends nothing yet.
    return access == Access.READY || (control is CardNode.Field && access == Access.BUSY)
}

/** Whether something of the card has to wait for a later version of this app. */
internal fun hasLaterActions(card: Card, state: CardState, abilities: CardAbilities): Boolean {
    var found = false
    card.walk { node ->
        val action = (node as? CardNode.Control)?.action ?: return@walk
        if (accessTo(action, state, abilities) == Access.LATER) found = true
    }
    return found
}
