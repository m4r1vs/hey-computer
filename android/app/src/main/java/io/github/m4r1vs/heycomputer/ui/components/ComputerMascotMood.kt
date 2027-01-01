package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.ui.geometry.Offset

/** Where it looks, from its middle in units of its size. The eyes turn inwards for what is [near]. */
internal class Gaze(val point: Offset, val near: Float = 0f) {
    companion object {
        /** Straight out of the screen. */
        val AtYou = Gaze(Offset.Zero)
    }
}

/** For so long it looks like that, and then takes the next one, or goes back to what it was up to. */
internal class Beat(val mood: Mood, val millis: Long, val gaze: Gaze = Gaze.AtYou)

/** The ones of every platform are in `face.json`. */
internal object Reactions {
    val Cheer = listOf(Beat(Mood.BEAMING, 650), Beat(Mood.HAPPY, 900))

    /** For what goes on at once. */
    val Nod = shared("nod")

    val Surprise = shared("surprise")

    /** It holds on, and wonders what that was about. */
    val Rattled = listOf(Beat(Mood.BRACED, 380), Beat(Mood.PUZZLED, 1_000))

    /** It says what it thinks of that, and then leaves it at that. */
    val Offence = shared("offence")

    private fun shared(name: String) = FaceLook.shared.reactions.getValue(name).map { beat ->
        Beat(beat.mood, beat.ms, Gaze(beat.look.toOffset()))
    }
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
