package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.unit.dp

/** [progress] is null while nobody knows. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun WavyProgress(
    progress: Float?,
    modifier: Modifier = Modifier,
) {
    when {
        progress == null -> LinearWavyProgressIndicator(modifier)
        // Its waves would go on.
        isMotionOff() -> LinearWavyProgressIndicator({ progress }, modifier, amplitude = { 0f }, waveSpeed = 0.dp)
        else -> LinearWavyProgressIndicator(progress = { progress }, modifier = modifier)
    }
}

/** Whether the user has turned animations off. */
@Composable
internal fun isMotionOff(): Boolean =
    rememberCoroutineScope().coroutineContext[MotionDurationScale]?.scaleFactor == 0f
