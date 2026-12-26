package io.github.m4r1vs.heycomputer.wear.ui

import android.content.Context
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager

class WearHaptics(context: Context) {
    private val vibrator: Vibrator? =
        context.applicationContext.getSystemService(VibratorManager::class.java)?.defaultVibrator

    fun click() = vibrate(VibrationEffect.EFFECT_CLICK)
    fun tick() = vibrate(VibrationEffect.EFFECT_TICK)
    fun doubleClick() = vibrate(VibrationEffect.EFFECT_DOUBLE_CLICK)

    private fun vibrate(effectId: Int) {
        val v = vibrator ?: return
        if (!v.hasVibrator()) return
        runCatching {
            v.vibrate(VibrationEffect.createPredefined(effectId))
        }
    }
}
