package io.github.m4r1vs.heycomputer.widget

import kotlinx.serialization.Serializable

/*
 * The course of a card, without drawing it: which of its points is chosen, and where they stand. All measures are in
 * dp. `ui/card/CourseView.kt` draws it.
 */

/** The point that the reader has chosen: there is one for all courses of a card. It is never sent. */
internal data class ChosenPoint(val course: Int, val point: Int)

/**
 * What the reader looks at in a card, as [CardInputs] keeps it. The next version of the card can have it at another
 * place or not at all, so it goes by its [name].
 */
@Serializable
internal data class Pick(val part: Int, val at: Int, val name: String) {
    fun placeIn(names: List<String>): Int? = at.takeIf { names.getOrNull(it) == name } ?: names.indexOf(name).takeIf { it >= 0 }
}

internal fun ChosenPoint.picked(courses: List<CardNode.Course>): Pick? =
    courses.getOrNull(course)?.points?.getOrNull(point)?.let { Pick(course, point, it.label) }

internal fun Pick.pointIn(courses: List<CardNode.Course>): ChosenPoint? {
    val points = courses.getOrNull(part)?.points ?: return null
    return placeIn(points.map { it.label })?.takeIf { points[it].cover != null }?.let { ChosenPoint(part, it) }
}

internal fun coursesOf(card: Card): List<CardNode.Course> = buildList {
    card.walk { if (it is CardNode.Course) add(it) }
}

/** The point that [cover][CardPlan.cover] is about. [index] is the place of this course in its card. */
internal fun CardNode.Course.marked(index: Int, chosen: ChosenPoint?): Int? = when {
    chosen == null -> current?.takeIf { it in points.indices }
    chosen.course == index -> chosen.point
    else -> null
}

/** Pressing the marked point goes back to the cover of the card, as does pressing the current one. */
internal fun CardNode.Course.pressed(index: Int, point: Int, chosen: ChosenPoint?): ChosenPoint? = when {
    point == current || chosen == ChosenPoint(index, point) -> null
    points[point].cover == null -> chosen
    else -> ChosenPoint(index, point)
}

internal fun CardNode.Course.canPress(point: Int): Boolean = point == current || points[point].cover != null

internal fun coverOf(plan: CardPlan, courses: List<CardNode.Course>, chosen: ChosenPoint?): CardCover? =
    chosen?.let { courses.getOrNull(it.course)?.points?.getOrNull(it.point)?.cover } ?: plan.cover

internal fun degrees(value: Int): String = "$value°".replace('-', '−')

/** All that stands in the column of [point], for whoever does not see it. */
internal fun CardNode.Course.words(point: Int, bad: String): String = with(points[point]) {
    listOfNotNull(
        label,
        cover?.title,
        high?.let(::degrees),
        low?.let(::degrees),
        amountText?.let { "${amountLabel.orEmpty()} $it".trim() },
        extra?.let { "${extraLabel.orEmpty()} $it".trim() },
        bad.takeIf { tone == Tone.BAD },
    ).joinToString(", ")
}

/** Neighbours that have a value. Between two of these is a gap. */
internal fun runsOf(values: List<Any?>): List<IntRange> = buildList {
    values.forEachIndexed { index, value ->
        val last = lastOrNull()
        when {
            value == null -> Unit
            last != null && last.last == index - 1 -> set(lastIndex, last.first..index)
            else -> add(index..index)
        }
    }
}

/**
 * The columns of a course. If they would be too narrow to read or to press, they are wider than the card and scroll,
 * and the last one in view is cut in half, which shows that there are more.
 */
internal class CourseColumns(course: CardNode.Course, room: CardRoom) {
    val isScrolling: Boolean

    /** Of one column. */
    val each: Float

    /** Of what marks one, which is not as wide as a column of three. */
    val mark: Float

    init {
        val count = course.points.size.coerceAtLeast(1)
        val longest = course.points.maxOfOrNull { it.label.length } ?: 0
        val least = (longest * 7.5f + 4f).coerceIn(MIN_COLUMN, MAX_COLUMN) * room.fontScale.coerceAtLeast(1f)
        val even = room.width / count
        isScrolling = even < least && count > 1
        each = if (isScrolling) room.width / ((room.width / least - 0.5f).toInt().coerceAtLeast(1) + 0.5f) else even
        mark = maxOf(least, MOST_MARK).coerceAtMost(each - 2f)
    }

    val width: Float = each * course.points.size

    fun center(point: Int): Float = (point + 0.5f) * each
}

private const val MIN_COLUMN = 40f

private const val MOST_MARK = 72f

/** A longer label is cut off. */
private const val MAX_COLUMN = 90f

/** From the warmest to the coldest of all points, from the top down. */
internal class CourseHeights(course: CardNode.Course) {
    private val isOfDays = course.isOfDays
    private val coldest: Float
    private val warmest: Float

    /** Hours that are about as warm have none: straight through the card, it would look like a control to drag. */
    val hasLine: Boolean

    /** For days it is that of the grooves, which are all the same. For a line it is no more than the numbers need. */
    val height: Float

    init {
        val all = course.points.flatMap { listOfNotNull(it.low, it.high) }
        val low = (all.minOrNull() ?: 0).toFloat()
        val high = (all.maxOrNull() ?: 0).toFloat()
        // Where little changes, it is to look like that.
        val missing = ((if (isOfDays) 5 else 4) - (high - low)).coerceAtLeast(0f) / 2
        coldest = low - missing
        warmest = high + missing
        hasLine = !isOfDays && high - low >= 2
        height = when {
            isOfDays -> GROOVE_HEIGHT
            hasLine -> ((high - low) * DEGREE).coerceIn(24f, 88f)
            else -> 0f
        }
    }

    /** In a groove, the round ends of a bar are around its degrees. */
    fun y(value: Int): Float {
        val end = if (isOfDays) GROOVE_WIDTH / 2 else 0f
        return end + (warmest - value) * (height - 2 * end) / (warmest - coldest)
    }

    /** Where the bar of a day begins and ends. Without a difference it is a dot. */
    fun bar(low: Int, high: Int): Pair<Float, Float> = (y(high) - GROOVE_WIDTH / 2) to (y(low) + GROOVE_WIDTH / 2)

    companion object {
        const val GROOVE_WIDTH = 8f
        private const val GROOVE_HEIGHT = 64f
        private const val DEGREE = 5.5f
    }
}

/** Whether its amounts are drawn. So little that all of it would be a straight line only has its numbers. */
internal val CardNode.Course.hasBand: Boolean
    get() {
        val most = points.maxOfOrNull { it.amount ?: 0 } ?: 0
        return most == 0 || most >= if (isOfDays) LEAST_OF_DAYS else LEAST_OF_HOURS
    }

/** 1 mm. In the scale of `weather.rs`, 1000 is 10 mm in a day, or more if there is one with more. */
private const val LEAST_OF_DAYS = 100

/** 1 mm as well. There, 1000 is 4 mm in an hour. */
private const val LEAST_OF_HOURS = 250
