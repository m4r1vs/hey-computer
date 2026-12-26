package io.github.m4r1vs.heycomputer.ui.components

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/**
 * What the turns of every app of the assistant share, their words and the motion of the wave:
 * `assets/turn.json`, which the desktop viewers read as well (`assets/turn.js`). Lengths are in dp.
 */
@Serializable
internal data class TurnLook(val words: Words, val wave: Wave) {
    @Serializable
    data class Words(
        val thinking: String,
        val oneStep: String,
        val steps: String,
        val showSteps: String,
        val hideSteps: String,
        val needsAnswer: String,
        val question: String,
        val yes: String,
        val no: String,
        val answerHint: String,
        val sendAnswer: String,
        val copyAnswer: String,
    ) {
        fun steps(count: Int): String = if (count == 1) oneStep else steps.replace("{n}", count.toString())
    }

    /** See [ThinkingWave]. */
    @Serializable
    data class Wave(
        val height: Float,
        /** Of the height, where the water is when it is calm. */
        val middle: Float,
        val radius: Float,
        val gap: Float,
        val line: Float,
        val amplitude: Float,
        /** Of the amplitude, far away from the shape. */
        val calm: Float,
        val length: Float,
        val reach: Float,
        /** Of the width, how far the color of the shape goes to each side. */
        val fade: Float,
        /** Not at the edge, for the one still picture there is without animations. */
        val startMs: Long,
        val crossingMs: Float,
        val waveMs: Float,
        val shapeMs: Long,
        val changeMs: Long,
        val jump: Jump,
    )

    @Serializable
    data class Jump(val height: Float, val velocity: Float, val damping: Float, val stiffness: Float)

    companion object {
        private val json = Json { ignoreUnknownKeys = true }

        val shared: TurnLook by lazy {
            val file = checkNotNull(TurnLook::class.java.getResource("/turn.json")) { "turn.json is not in the app" }
            json.decodeFromString(file.readText())
        }
    }
}
