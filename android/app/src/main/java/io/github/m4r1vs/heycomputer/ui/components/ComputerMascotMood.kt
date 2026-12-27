package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.ui.geometry.Offset

/**
 * What the face says beside where it looks. The brows go up by units of the glyph, [frown] turns their inner
 * ends down, [open] is the height of the pupils, [tilt] turns the whole face.
 */
internal enum class Mood(
    val liftLeft: Float = 0f,
    val liftRight: Float = 0f,
    val frown: Float = 0f,
    val open: Float = 1f,
    val tilt: Float = 0f,
) {
    ASLEEP(liftLeft = -30f, liftRight = -30f, open = 0.07f),
    CALM,
    READING(liftLeft = 14f, liftRight = 14f),

    /** It is all ears: the brows go up further with the voice. */
    LISTENING(liftLeft = 34f, liftRight = 34f, frown = -2f),

    /** It wants to know something. */
    ASKING(liftLeft = 44f, liftRight = 104f, frown = -3f, tilt = -5f),
    BRACED(liftLeft = -40f, liftRight = -40f, frown = 5f, open = 0.62f),
    SURPRISED(liftLeft = 104f, liftRight = 104f, frown = -3f),
    HAPPY(liftLeft = 112f, liftRight = 112f, frown = -5f),

    /** The eyes closed in contentment, which is as much of a smile as the glyph can do. */
    BEAMING(liftLeft = 96f, liftRight = 96f, frown = -7f, open = 0.07f),
    OFFENDED(liftLeft = -62f, liftRight = -40f, frown = 15f, open = 0.5f, tilt = 3f),
    SULKING(liftLeft = -46f, liftRight = 6f, frown = 9f, open = 0.55f, tilt = -5f),
    PUZZLED(liftLeft = -34f, liftRight = 100f, frown = 3f, tilt = -9f),

    /** Its inner ends up, and not quite able to look. */
    RUEFUL(liftLeft = 26f, liftRight = 26f, frown = -17f, open = 0.78f, tilt = 4f),
}

/** Where it looks, from its middle in units of its size. The eyes turn inwards for what is [near]. */
internal class Gaze(val point: Offset, val near: Float = 0f) {
    companion object {
        /** Straight out of the screen. */
        val AtYou = Gaze(Offset.Zero)
    }
}

/** For so long it looks like that, and then takes the next one, or goes back to what it was up to. */
internal class Beat(val mood: Mood, val millis: Long, val gaze: Gaze = Gaze.AtYou)

internal object Reactions {
    val Greeting = listOf(Beat(Mood.ASLEEP, 450), Beat(Mood.HAPPY, 800))
    val Cheer = listOf(Beat(Mood.BEAMING, 650), Beat(Mood.HAPPY, 900))

    /** For what goes on at once. */
    val Nod = listOf(Beat(Mood.BEAMING, 420))

    /** A bump from the side of whoever wants something else, which it takes kindly: go on, then. */
    val Nudged = listOf(Beat(Mood.SURPRISED, 480)) + Nod

    /** Short, because the question itself is what matters. */
    val PerkUp = listOf(Beat(Mood.SURPRISED, 380))
    val Surprise = listOf(Beat(Mood.SURPRISED, 1_100))

    val Sorry = listOf(Beat(Mood.RUEFUL, 1_800))

    /** It holds on, and wonders what that was about. */
    val Rattled = listOf(Beat(Mood.BRACED, 380), Beat(Mood.PUZZLED, 1_000))

    /** It says what it thinks of that, and then leaves it at that. */
    val Offence = listOf(
        Beat(Mood.OFFENDED, 1_500),
        Beat(Mood.SULKING, 1_500, Gaze(Offset(0.9f, -0.25f))),
    )
}

/** One poke is a surprise, several in a row are an offence. */
internal class Patience {
    private var pokes = 0
    private var lastMs: Long? = null

    fun poke(nowMs: Long): List<Beat> {
        val isSoon = lastMs?.let { nowMs - it < FORGETS_AFTER_MS } == true
        pokes = if (isSoon) pokes + 1 else 1
        lastMs = nowMs
        return if (pokes < OFFENDED_AT) Reactions.Surprise else Reactions.Offence
    }

    private companion object {
        const val FORGETS_AFTER_MS = 2_200L
        const val OFFENDED_AT = 3
    }
}
