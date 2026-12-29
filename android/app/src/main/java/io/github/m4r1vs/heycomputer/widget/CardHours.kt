package io.github.m4r1vs.heycomputer.widget

/*
 * The hours in the head of a card, without drawing them: where everything stands, and which row is chosen. All measures
 * are in dp. `ui/card/HoursView.kt` draws it.
 */

/** What the words in the hours are, which decides how large they are. */
internal enum class HoursText { PANE, ENTRY, ASIDE }

/** Something with a place in the hours. */
internal data class HoursPlace(val left: Float, val top: Float, val right: Float, val bottom: Float) {
    val width get() = right - left
    val height get() = bottom - top
    val middle get() = (top + bottom) / 2
}

/** Words that begin at [left] and stand around [middle]. */
internal data class HoursTitle(val text: String, val kind: HoursText, val left: Float, val middle: Float)

/** Whether there is something to draw. Of a week, the rows are what is chosen from, also if all of them are empty. */
internal val Hours.isDrawn: Boolean
    get() = rows.size > 1 || rows.isNotEmpty() && (panes.isNotEmpty() || rows[0].spans.any { it.look != Look.FREE })

/**
 * Where everything stands between [left] and [right]. The [labels] of the days are that wide, with the space after
 * them. [widthOf] measures words.
 */
internal class HoursPlaces(
    private val hours: Hours,
    val left: Float,
    val right: Float,
    labels: Float,
    private val fontScale: Float,
    private val widthOf: (String, HoursText) -> Float,
) {
    val isWeek = hours.rows.size > 1

    /** Of the first hour. */
    val start = if (isWeek) left + labels else left
    private val scale = fontScale.coerceIn(1f, 1.3f)

    /** The mark of the time stands out above a single row. */
    val top = if (isWeek) 0f else NOW_ABOVE
    val rowHeight = if (isWeek) WEEK_ROW * scale else DAY_ROW * scale
    val bottom = top + rowHeight * hours.rows.size

    /** With the hours below it. */
    val height = bottom + TICK_GAP + 16 * fontScale.coerceAtLeast(1f)

    fun x(minute: Int): Float {
        val whole = (hours.to.toFloat() - hours.from).coerceAtLeast(1f)
        return start + (right - start) * (minute.toFloat() - hours.from) / whole
    }

    fun row(index: Int) = HoursPlace(left, top + index * rowHeight, right, top + (index + 1) * rowHeight)

    private val spanInset = if (isWeek) 8 * scale else 0f

    /** Cut off at the edges. Null if nothing of it is between them. */
    fun span(span: Span, row: Int): HoursPlace? {
        if (span.to < hours.from || span.to == hours.from && span.from < hours.from || span.from >= hours.to) return null
        val from = maxOf(x(span.from), start)
        // Two after each other are two, also where there is no time between them.
        val to = maxOf(minOf(x(span.to), right) - 1.5f, from + LEAST)
        val room = rowHeight - 2 * spanInset
        // Something is left also of one of many.
        val gap = minOf(if (isWeek) 2f else 4f, room / span.lanes / 3)
        val each = (room - (span.lanes - 1) * gap) / span.lanes
        val above = row(row).top + spanInset + span.lane * (each + gap)
        return HoursPlace(from, above, to, above + each)
    }

    /** Those that share a day lie in each other. */
    fun pane(index: Int): HoursPlace? {
        val pane = hours.panes[index]
        val last = pane.last.coerceAtMost(hours.rows.lastIndex)
        if (pane.first > last) return null
        val step = step(index)
        val inset = (if (isWeek) 3f else -6f) + minOf(step / 2, 3f)
        return HoursPlace(start - 4 + step, row(pane.first).top + inset, right + 4 - step, row(last).bottom - inset)
    }

    private fun step(index: Int): Float {
        val own = hours.panes[index]
        return 6f * hours.panes.take(index).count { it.first <= own.last && own.first <= it.last }
    }

    /** What has whole days says its name once: in the first of its rows that has room at the start. */
    private val paneTitles: Map<Int, HoursTitle> = buildMap {
        hours.panes.forEachIndexed { index, pane ->
            val from = start + 8 + step(index)
            val to = from + widthOf(pane.title, HoursText.PANE)
            val row = hours.rows.indices.firstOrNull { row ->
                row in pane.first..pane.last && row !in this && to <= right && hours.rows[row].spans.none { x(it.from) < to + 8 }
            }
            if (row != null) put(row, HoursTitle(pane.title, HoursText.PANE, from, row(row).middle))
        }
    }

    /** Null if it is not on it. */
    val rowOfNow: Int? = when {
        hours.now == null || hours.now !in hours.from..hours.to -> null
        isWeek -> hours.rows.indexOfFirst { it.isToday }.takeIf { it >= 0 }
        else -> 0
    }

    private class Taken(val from: Float, val to: Float, val lane: Int?)

    /** What something is called, and how long nothing is: as on a map, only where there is room. */
    fun titles(index: Int): List<HoursTitle> = buildList {
        val row = hours.rows[index]
        val taken = mutableListOf<Taken>()
        // In a lane that is not as high as its words, they would stand on those of the next one.
        fun laneOf(span: Span, place: HoursPlace) = span.lane.takeIf { span.lanes > 1 && place.height >= 15 * fontScale }
        fun isFree(from: Float, to: Float, lane: Int? = null) = from >= start && to <= right &&
            taken.none { it.from < to && it.to > from && (lane == null || it.lane == null || it.lane == lane) }
        fun put(text: String, kind: HoursText, from: Float, to: Float, middle: Float, lane: Int? = null) {
            add(HoursTitle(text, kind, from, middle))
            taken += Taken(from - 6, to + 6, lane)
        }
        val places = row.spans.map { span(it, index) }
        row.spans.zip(places) { span, place ->
            if (place != null && span.look != Look.FREE) taken += Taken(place.left, place.right, laneOf(span, place))
        }
        if (index == rowOfNow) hours.now?.let { taken += Taken(x(it) - 4, x(it) + 4, null) }
        paneTitles[index]?.let { put(it.text, it.kind, it.left, it.left + widthOf(it.text, it.kind), it.middle) }
        row.spans.zip(places) { span, place ->
            val title = span.title
            if (title == null || place == null) return@zip
            if (span.look == Look.FREE) {
                val own = widthOf(title, HoursText.ASIDE)
                val from = (place.left + place.right - own) / 2
                if (own + 12 <= place.width && isFree(from, from + own)) {
                    put(title, HoursText.ASIDE, from, from + own, row(index).middle)
                }
                return@zip
            }
            val own = widthOf(title, HoursText.ENTRY)
            val lane = laneOf(span, place)
            val after = place.right + TITLE_GAP
            val before = place.left - TITLE_GAP - own
            when {
                isFree(after, after + own + 2, lane) -> put(title, HoursText.ENTRY, after, after + own, place.middle, lane)
                isFree(before - 2, before + own, lane) -> put(title, HoursText.ENTRY, before, before + own, place.middle, lane)
            }
        }
        row.aside?.let { aside ->
            val own = widthOf(aside, HoursText.ASIDE)
            val from = listOf(right - own - 2, start + 2).firstOrNull { isFree(it, it + own) }
            if (from != null) put(aside, HoursText.ASIDE, from, from + own, row(index).middle)
        }
    }

    /** Where words that are [width] wide and stand around the time [at] begin, in the line of the hours. */
    fun tick(at: Int, width: Float): Float = (x(at) - width / 2).coerceIn(start - 4, maxOf(start - 4, right - width))

    /**
     * Every so many of them that none touches the next. [widthOfTick] measures one. The time itself is one of them, with
     * its own words that are [widthOfNow] wide.
     */
    fun ticks(widthOfTick: (String) -> Float, widthOfNow: Float?): List<Tick> {
        if (hours.ticks.isEmpty()) return emptyList()
        val each = if (hours.ticks.size > 1) x(hours.ticks[1].at) - x(hours.ticks[0].at) else right - start
        val widest = hours.ticks.maxOf { widthOfTick(it.text) }
        val every = EVERY.firstOrNull { each * it >= widest + 12 } ?: EVERY.last()
        val now = hours.now
        // At an edge one is moved inwards, and can come near the one beside it.
        var end = Float.NEGATIVE_INFINITY
        return hours.ticks.filterIndexed { index, tick ->
            if (index % every != 0) return@filterIndexed false
            val width = widthOfTick(tick.text)
            val place = tick(tick.at, width)
            val isBesideNow = now == null || widthOfNow == null ||
                tick(now, widthOfNow).let { place + width + 8 <= it || it + widthOfNow + 8 <= place }
            (isBesideNow && place >= end + 6).also { if (it) end = place + width }
        }
    }

    /** Between the days, if it is about several in one row. */
    val midnights: List<Float>
        get() = if (hours.to - hours.from.toLong() !in 2L * DAY + 1..MOST_DAYS * DAY) emptyList() else {
            (hours.from + DAY until hours.to step DAY).map(::x)
        }
}

private const val DAY = 1440
private const val MOST_DAYS = 60L
private const val WEEK_ROW = 48f
private const val DAY_ROW = 60f
private const val NOW_ABOVE = 12f
private const val TICK_GAP = 10f
private const val TITLE_GAP = 7f

/** Of an entry that takes no time. */
private const val LEAST = 3f
private val EVERY = listOf(1, 2, 3, 4, 6, 8, 12, 24)

/**
 * How wide the times in front of what is planned are, of which the widest is [widest]. A long one wraps. Null if they
 * would leave too little for the rest, which is so with large text.
 */
internal fun CardRoom.agendaTimes(widest: Float): Float? {
    val scale = fontScale.coerceAtLeast(1f)
    val times = widest.coerceAtMost(MOST_TIMES * scale)
    return times.takeIf { width - it - AROUND_TIMES >= LEAST_WORDS * scale }
}

/** "ganztägig" fits, and "day 10 of 14" has two lines. */
private const val MOST_TIMES = 80f
private const val AROUND_TIMES = 40f
private const val LEAST_WORDS = 130f

/**
 * What a row is about, for whoever does not see it. Its page has the whole name of the day, and all that is planned: in
 * the hours, only some of it has room for its name.
 */
internal fun Hours.words(row: Int, pages: CardNode.Pages?): String = with(rows[row]) {
    val heading = pages?.pages?.getOrNull(row)?.firstNotNullOfOrNull { (it as? CardNode.Section)?.title }
    val name = heading ?: listOfNotNull(label, note).joinToString(" ")
    val planned = entriesOf(pages?.pages?.getOrNull(row).orEmpty()).filter { it.look.isEntry }.map { it.title }
    val drawn = panes.filter { row in it.first..it.last }.map { it.title } +
        listOfNotNull(aside) + spans.filter { it.look.isEntry }.mapNotNull { it.title }
    (listOf(name) + planned.ifEmpty { drawn }).joinToString(", ")
}

private fun entriesOf(nodes: List<CardNode>): List<Entry> =
    nodes.flatMap { (it as? CardNode.Agenda)?.entries ?: entriesOf(it.children) }

private val Look.isEntry get() = this == Look.SOLID || this == Look.CLEAR

internal fun pagesOf(card: Card): CardNode.Pages? {
    var found: CardNode.Pages? = null
    card.walk { if (found == null) found = it as? CardNode.Pages }
    return found
}

/** What the days of a week are called. */
internal val Hours.dayNames: List<String> get() = rows.map { listOfNotNull(it.label, it.note).joinToString(" ") }

/** The page to show if the row at [chosen] is the one that the reader has chosen. */
internal fun CardNode.Pages.shown(chosen: Int?): Int = chosen ?: current

/** What is chosen after a press on [row]. Null for what the card is about at first, to which a second press goes back. */
internal fun CardNode.Pages.pressed(row: Int, chosen: Int?): Int? = row.takeUnless { it == chosen || it == current }
