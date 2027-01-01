package io.github.m4r1vs.heycomputer.ui.components

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/**
 * Shared motion parameters for the thinking wave: `assets/turn.json`, which the macOS app reads
 * as well (`WaveMotion.swift`). Lengths are in dp.
 */
@Serializable
data class TurnLook(val wave: Wave, val needsYou: NeedsYou) {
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

    @Serializable
    class NeedsYou(val light: Violet, val dark: Violet)

    /** [fill] is a card, [mark] what stands out on it, and [sign] what stands on anything else. As `#rrggbb`. */
    @Serializable
    class Violet(
        val fill: String,
        val ink: String,
        val mark: String,
        val markInk: String,
        val sign: String,
        val signInk: String,
    )

    companion object {
        private val json = Json { ignoreUnknownKeys = true }

        val shared: TurnLook by lazy {
            val file = checkNotNull(TurnLook::class.java.getResource("/turn.json")) { "turn.json is not in the app" }
            json.decodeFromString(file.readText())
        }
    }
}

/** A color of the files, as Android writes it. */
fun argb(hex: String): Int = (0xFF000000 or hex.drop(1).toLong(16)).toInt()
