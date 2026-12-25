package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.core.TargetBasedAnimation
import androidx.compose.animation.core.VectorConverter
import androidx.compose.animation.core.spring
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.progressSemantics
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.LoadingIndicatorDefaults
import androidx.compose.material3.toPath
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.graphics.shapes.Morph
import io.github.m4r1vs.heycomputer.ui.components.rememberBeatClock

/**
 * Looks and moves like Material's LoadingIndicator, which does not tell when it changes its shape. This
 * one calls [onBeat] then.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun ListeningShape(color: Color, onBeat: () -> Unit, modifier: Modifier = Modifier) {
    val millis by rememberBeatClock(BEAT_MS, onBeat = onBeat)
    val morphs = remember {
        val shapes = LoadingIndicatorDefaults.IndeterminateIndicatorPolygons
        shapes.indices.map { Morph(shapes[it], shapes[(it + 1) % shapes.size]) }
    }
    val path = remember { Path() }

    Canvas(modifier.progressSemantics()) {
        val beat = millis / BEAT_MS
        val change = Change.getValueFromNanos(millis % BEAT_MS * 1_000_000)
        morphs[(beat % morphs.size).toInt()].toPath(change, path)
        val middle = path.getBounds().center
        val turned = (beat % 4 + change) * 90f + millis % TURN_MS * 360f / TURN_MS
        rotate(turned) {
            translate(center.x, center.y) {
                scale(size.minDimension * EXTENT, pivot = Offset.Zero) {
                    translate(-middle.x, -middle.y) { drawPath(path, color) }
                }
            }
        }
    }
}

/** From one shape to the next, a little beyond it and back. */
private val Change = TargetBasedAnimation(
    animationSpec = spring(dampingRatio = 0.6f, stiffness = 200f, visibilityThreshold = 0.1f),
    typeConverter = Float.VectorConverter,
    initialValue = 0f,
    targetValue = 1f,
)

private const val BEAT_MS = 650L
private const val TURN_MS = 4_666L

/** How much of the place the shape takes, so that its corners stay inside while it turns. */
private const val EXTENT = 0.68f
