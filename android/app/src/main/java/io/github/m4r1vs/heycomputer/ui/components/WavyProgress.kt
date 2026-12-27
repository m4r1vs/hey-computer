package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.foundation.layout.height
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp

/** Material's thick form: in the thin one the dot at the end is as high as the bar. */
private val THICKNESS = 8.dp

/** What the waves need above and below the bar. */
private val HEIGHT = 14.dp

/** [progress] is null while nobody knows. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun WavyProgress(
    progress: Float?,
    modifier: Modifier = Modifier,
) {
    val width = with(LocalDensity.current) { THICKNESS.toPx() }
    val stroke = remember(width) { Stroke(width, cap = StrokeCap.Round) }
    val place = modifier.height(HEIGHT)
    when {
        progress == null -> LinearWavyProgressIndicator(place, stroke = stroke, trackStroke = stroke)
        // Its waves would go on.
        isMotionOff() -> LinearWavyProgressIndicator(
            { progress },
            place,
            stroke = stroke,
            trackStroke = stroke,
            amplitude = { 0f },
            waveSpeed = 0.dp,
        )
        else -> LinearWavyProgressIndicator({ progress }, place, stroke = stroke, trackStroke = stroke)
    }
}

/** Whether the user has turned animations off. */
@Composable
internal fun isMotionOff(): Boolean =
    rememberCoroutineScope().coroutineContext[MotionDurationScale]?.scaleFactor == 0f
