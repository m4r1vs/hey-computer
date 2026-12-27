package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.wire.StatusNote

/**
 * What a turn did and asked: a small pill that grows into a card with all steps. While the turn [isRunning]
 * it names the [current] one.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun TurnSteps(
    notes: List<StatusNote>,
    modifier: Modifier = Modifier,
    isRunning: Boolean = false,
    current: String? = null,
    /** Beyond this height the list scrolls on its own. */
    maxListHeight: Dp = Dp.Unspecified,
) {
    if (notes.isEmpty() && !isRunning) return
    var wantsExpanded by rememberSaveable { mutableStateOf(false) }
    val isExpanded = wantsExpanded && notes.isNotEmpty()
    val words = SharedCopy.shared.turn
    val label = when {
        isRunning -> current?.takeIf(String::isNotBlank) ?: words.thinking
        else -> words.steps(notes.size)
    }

    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme
    val corner by animateDpAsState(if (isExpanded) 20.dp else 14.dp, motion.defaultSpatialSpec(), label = "stepsCorner")
    val turn by animateFloatAsState(if (isExpanded) 180f else 0f, motion.defaultSpatialSpec(), label = "stepsChevron")

    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(corner.coerceAtLeast(0.dp)),
        color = colors.surfaceContainerHighest,
    ) {
        Column(Modifier.animateContentSize(motion.defaultSpatialSpec())) {
            Row(
                modifier = Modifier
                    .then(if (isExpanded) Modifier.fillMaxWidth() else Modifier)
                    .clickable(enabled = notes.isNotEmpty(), role = Role.Button) { wantsExpanded = !wantsExpanded }
                    .heightIn(min = 28.dp)
                    .padding(start = 12.dp, end = if (notes.isEmpty()) 12.dp else 8.dp, top = 5.dp, bottom = 5.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                AnimatedContent(
                    targetState = label,
                    transitionSpec = {
                        (slideInVertically(motion.defaultSpatialSpec()) { it } + fadeIn(motion.defaultEffectsSpec()))
                            .togetherWith(
                                slideOutVertically(motion.defaultSpatialSpec()) { -it } +
                                    fadeOut(motion.fastEffectsSpec()),
                            )
                            .using(SizeTransform(clip = false))
                    },
                    modifier = Modifier.weight(1f, fill = isExpanded),
                    label = "currentStep",
                ) { text ->
                    Text(
                        text = text,
                        style = MaterialTheme.typography.labelMedium,
                        color = if (isRunning) colors.primary else colors.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (notes.isNotEmpty()) {
                    Icon(
                        imageVector = Icons.Rounded.ExpandMore,
                        contentDescription = if (isExpanded) words.hideSteps else words.showSteps,
                        modifier = Modifier.size(16.dp).rotate(turn),
                        tint = colors.onSurfaceVariant,
                    )
                }
            }
            AnimatedVisibility(
                visible = isExpanded,
                enter = fadeIn(motion.defaultEffectsSpec()),
                exit = fadeOut(motion.fastEffectsSpec()),
            ) {
                StepList(notes, maxListHeight)
            }
        }
    }
}

@Composable
private fun StepList(notes: List<StatusNote>, maxHeight: Dp) {
    val colors = MaterialTheme.colorScheme
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .then(
                if (maxHeight == Dp.Unspecified) {
                    Modifier
                } else {
                    // The newest one is in view.
                    Modifier.heightIn(max = maxHeight).verticalScroll(rememberScrollState(), reverseScrolling = true)
                },
            )
            .padding(start = 12.dp, end = 12.dp, top = 4.dp, bottom = 12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        for (note in notes) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                val answer = note.answer?.takeIf(String::isNotBlank)
                Box(Modifier.width(12.dp).height(16.dp), Alignment.Center) {
                    if (answer == null) {
                        Box(Modifier.size(4.dp).background(colors.primary, CircleShape))
                    } else {
                        Icon(Icons.Rounded.Check, contentDescription = null, Modifier.size(12.dp), colors.tertiary)
                    }
                }
                Text(
                    text = buildAnnotatedString {
                        append(note.text)
                        if (answer != null) {
                            append(" ")
                            withStyle(SpanStyle(colors.onSurface, fontWeight = FontWeight.Bold)) {
                                append(answerLabel(answer))
                            }
                        }
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.onSurfaceVariant,
                )
            }
        }
    }
}
