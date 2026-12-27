package io.github.m4r1vs.heycomputer.ui.components

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/**
 * Shared motion parameters for the thinking wave: `assets/turn.json`, which the desktop apps read
 * as well (`assets/turn.js`). Lengths are in dp.
 */
@Serializable
data class TurnLook(val wave: Wave) {
    /** See `ThinkingWave` in `:app` and `WearThinkingWave` in `:wear`. */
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
