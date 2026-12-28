package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Matrix
import androidx.compose.ui.graphics.Outline
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp

class ComposerNotice(val text: String, val isError: Boolean)

/** Above the bar, in the words of the [speaker] if there is one: their middle, from the start of the bar. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun Notice(notice: ComposerNotice?, speaker: Dp?) {
    // The last one is still shown while it goes away.
    var shown by remember { mutableStateOf(notice) }
    if (notice != null) shown = notice
    val motion = MaterialTheme.motionScheme
    // It comes out of the mouth.
    val isMirrored = LocalLayoutDirection.current == LayoutDirection.Rtl
    val from = TransformOrigin(if (isMirrored) 1f else 0f, SPOKEN_AT)
    AnimatedVisibility(
        visible = notice != null,
        enter = fadeIn(motion.fastEffectsSpec()) + expandVertically(motion.defaultSpatialSpec(), clip = false) +
            scaleIn(motion.defaultSpatialSpec(), if (speaker != null) 0.2f else 0.8f, from),
        exit = fadeOut(motion.fastEffectsSpec()) + shrinkVertically(motion.defaultSpatialSpec(), clip = false) +
            scaleOut(motion.fastSpatialSpec(), 0.8f, from),
    ) {
        val current = shown ?: return@AnimatedVisibility
        val colors = MaterialTheme.colorScheme
        Surface(
            modifier = Modifier
                .padding(start = if (speaker != null) speaker + BESIDE else 0.dp, bottom = ABOVE)
                .semantics { liveRegion = LiveRegionMode.Polite },
            shape = if (speaker != null) SpeechBubble else CircleShape,
            color = if (current.isError) colors.errorContainer else colors.secondaryContainer,
            contentColor = if (current.isError) colors.onErrorContainer else colors.onSecondaryContainer,
            shadowElevation = 3.dp,
        ) {
            Text(
                text = current.text,
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier.padding(
                    start = if (speaker != null) 14.dp + TAIL else 16.dp,
                    end = if (speaker != null) 14.dp else 16.dp,
                    top = 8.dp,
                    bottom = 8.dp,
                ),
            )
        }
    }
}

/** A rounded box, and at its start the tail that points to whoever speaks. */
private object SpeechBubble : Shape {
    override fun createOutline(size: Size, layoutDirection: LayoutDirection, density: Density): Outline {
        val tail = with(density) { TAIL.toPx() }
        val corner = with(density) { 16.dp.toPx() }.coerceAtMost(size.height / 2)
        val right = size.width
        val bottom = size.height
        fun around(x: Float, y: Float) = Rect(x - corner, y - corner, x + corner, y + corner)
        val path = Path().apply {
            moveTo(tail + corner, 0f)
            arcTo(around(right - corner, corner), -90f, 90f, false)
            arcTo(around(right - corner, bottom - corner), 0f, 90f, false)
            lineTo(tail + corner, bottom)
            // The lower corner runs out into the tail.
            quadraticTo(tail + corner * 0.35f, bottom, tail + corner * 0.15f, bottom - corner * 0.35f)
            quadraticTo(tail * 0.6f, bottom * SPOKEN_AT + corner * 0.25f, 0f, bottom * SPOKEN_AT)
            quadraticTo(tail * 0.9f, bottom * SPOKEN_AT, tail, bottom * SPOKEN_AT - corner * 0.4f)
            lineTo(tail, corner)
            arcTo(around(tail + corner, corner), 180f, 90f, false)
            close()
            if (layoutDirection == LayoutDirection.Rtl) {
                transform(Matrix().apply { translate(right); scale(-1f, 1f) })
            }
        }
        return Outline.Generic(path)
    }
}

/** From the middle of who speaks to the tip of the tail. */
internal val BESIDE = 30.dp
private val TAIL = 9.dp
private val ABOVE = 8.dp

/** How far down the bubble its tail points. */
private const val SPOKEN_AT = 0.72f
