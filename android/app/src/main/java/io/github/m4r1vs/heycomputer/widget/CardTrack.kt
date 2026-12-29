package io.github.m4r1vs.heycomputer.widget

/** Half of a stop, in dp. */
internal const val STOP_RADIUS = 12f

/** Between the edge of the head and what stands in it. */
private const val EDGE = 16f

/** Between the words of two stops. */
private const val WORD_GAP = 8f

/** Along a line from left to right, in dp: where it leaves the other one, its stops, and where it comes back. */
internal class TrackPlaces(
    val leaves: Float,
    val joins: Float,
    /** How long each of its two curves is. */
    val bend: Float,
    val stops: List<Float>,
)

/**
 * The places of as many stops as there are [words], which are the widths of what stands below them. Null if they have
 * no room there. None is cut off: then the line goes from top to bottom, with the words beside it.
 */
internal fun CardRoom.trackAcross(words: List<Float>): TrackPlaces? {
    // The narrower, the less room is left at both ends.
    val wide = ((width - 340f) / 300f).coerceIn(0f, 1f)
    val turn = 42 + 42 * wide
    val leaves = EDGE + 40 * wide
    val joins = width - EDGE - STOP_RADIUS - 24 * wide
    val first = leaves + turn
    val last = joins - turn
    val stops = when (words.size) {
        0 -> emptyList()
        1 -> listOf((first + last) / 2)
        else -> words.indices.map { first + (last - first) / (words.size - 1) * it }
    }
    val hasRoom = words.indices.all { index ->
        val half = words[index] / 2
        val before = if (index == 0) EDGE else stops[index - 1] + words[index - 1] / 2 + WORD_GAP
        stops[index] - half >= before && stops[index] + half <= width - EDGE
    }
    return if (hasRoom) TrackPlaces(leaves, joins, bend = turn - 14 - 14 * wide, stops) else null
}

private val StopState.isPassed get() = this == StopState.PLAIN || this == StopState.DONE || this == StopState.WARN

/** The first stop that holds it up. Beyond it the line is only hinted at. */
internal val Track.held: Int? get() = stops.indexOfFirst { !it.state.isPassed }.takeIf { it >= 0 }

/** Whether nothing is left between it and the other line. */
internal val Track.isThrough: Boolean get() = held == null && (state == StopState.DONE || state == StopState.NOW)

/** The whole track as one sentence, for who hears it. */
internal val Track.spoken: String
    get() = (stops.map { listOfNotNull(it.label, it.value).joinToString(" ") } + listOfNotNull(into)).joinToString(", ")
