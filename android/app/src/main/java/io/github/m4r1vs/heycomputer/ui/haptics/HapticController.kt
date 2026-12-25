package io.github.m4r1vs.heycomputer.ui.haptics

import android.content.Context
import android.os.PowerManager
import android.os.SystemClock
import android.os.VibrationAttributes
import android.os.VibrationEffect
import android.os.VibratorManager

interface HapticsPlayer {
    fun play(cue: HapticCue)
}

object NoOpHapticsPlayer : HapticsPlayer {
    override fun play(cue: HapticCue) = Unit
}

class AndroidHapticController(
    context: Context,
    private val isEnabled: () -> Boolean,
) : HapticsPlayer {
    private val vibrator = context.applicationContext
        .getSystemService(VibratorManager::class.java)
        ?.defaultVibrator
    private val power = context.applicationContext.getSystemService(PowerManager::class.java)
    private val turns = HapticTurns()

    override fun play(cue: HapticCue) {
        if (!isEnabled()) return
        val vib = vibrator ?: return
        if (!vib.hasVibrator()) return
        val recipe = HapticPatternCatalog.recipeFor(cue)
        // The assistant's window still draws for a while after the screen went off.
        if (recipe.isAmbient && power?.isInteractive == false) return
        if (!turns.take(recipe, SystemClock.uptimeMillis())) return
        val effect = try {
            val primitiveIds = recipe.steps.map { it.primitive.toAndroidId() }.toIntArray()
            if (vib.areAllPrimitivesSupported(*primitiveIds)) {
                val composition = VibrationEffect.startComposition()
                for (step in recipe.steps) {
                    composition.addPrimitive(
                        step.primitive.toAndroidId(),
                        step.scale.coerceIn(0f, 1f),
                        step.delayMs,
                    )
                }
                composition.compose()
            } else if (vib.hasAmplitudeControl()) {
                VibrationEffect.createWaveform(
                    recipe.fallbackTimingsMs,
                    recipe.fallbackAmplitudes,
                    -1,
                )
            } else if (recipe.isAmbient) {
                // Without a way to make it weak, it would be a full click each time.
                return
            } else {
                val predefined = if (cue == HapticCue.ERROR || cue == HapticCue.SWITCH_TO_TYPING) {
                    VibrationEffect.EFFECT_TICK
                } else {
                    VibrationEffect.EFFECT_CLICK
                }
                VibrationEffect.createPredefined(predefined)
            }
        } catch (_: Throwable) {
            return
        }

        // Critical for S24 Ultra silent mode: USAGE_TOUCH / USAGE_GESTURE_INPUT respect Touch Haptics
        // instead of Notification haptics, which are muted when ringerMode is silent.
        val attributes = VibrationAttributes.Builder()
            .setUsage(
                if (recipe.isGesture) {
                    VibrationAttributes.USAGE_GESTURE_INPUT
                } else {
                    VibrationAttributes.USAGE_TOUCH
                },
            )
            .build()

        try {
            vib.vibrate(effect, attributes)
        } catch (_: Throwable) {
            // Best-effort haptics: never crash UI or voice overlay on vendor quirk.
        }
    }

    private fun HapticPrimitive.toAndroidId(): Int = when (this) {
        HapticPrimitive.CLICK -> VibrationEffect.Composition.PRIMITIVE_CLICK
        HapticPrimitive.TICK -> VibrationEffect.Composition.PRIMITIVE_TICK
        HapticPrimitive.LOW_TICK -> VibrationEffect.Composition.PRIMITIVE_LOW_TICK
    }
}
