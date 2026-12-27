package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Row
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow

/**
 * What is going on, as "1 needs your input · 2 running". Each part comes, counts and goes on its own. It leads to
 * the question, if there is one, with [onShowQuestion].
 */
@Composable
internal fun ConversationSummary(
    conversations: List<ListedConversation>,
    onShowQuestion: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val parts = PARTS.map { phase -> phase to conversations.count { it.phase == phase } }
    val isAsked = parts.first().second > 0
    val spoken = parts.filter { it.second > 0 }
        .joinToString { (phase, count) -> "$count ${phase.label(count)}" }
        .ifEmpty { NOTHING_RUNS }
    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme
    val enter = fadeIn(motion.defaultEffectsSpec()) + expandHorizontally(motion.defaultSpatialSpec(), Alignment.Start)
    val exit = fadeOut(motion.fastEffectsSpec()) + shrinkHorizontally(motion.defaultSpatialSpec(), Alignment.Start)

    Row(
        modifier
            .then(
                if (isAsked) {
                    // It is only words in the bar: a ripple would draw a box around them.
                    Modifier.clickable(interactionSource = null, indication = null, onClick = onShowQuestion)
                } else {
                    Modifier
                },
            )
            .clearAndSetSemantics {
                contentDescription = spoken
                liveRegion = LiveRegionMode.Polite
                if (isAsked) {
                    role = Role.Button
                    onClick("Show the question") {
                        onShowQuestion()
                        true
                    }
                }
            },
    ) {
        AnimatedVisibility(parts.all { it.second == 0 }, enter = enter, exit = exit) {
            Text(NOTHING_RUNS, maxLines = 1, softWrap = false)
        }
        parts.forEachIndexed { index, (phase, count) ->
            AnimatedVisibility(count > 0, enter = enter, exit = exit) {
                Row {
                    AnimatedVisibility(parts.take(index).any { it.second > 0 }, enter = enter, exit = exit) {
                        Text("  ·  ", maxLines = 1, softWrap = false)
                    }
                    // While it goes away it still says how many there were.
                    var shown by remember { mutableStateOf(count) }
                    if (count > 0) shown = count
                    val isUrgent = phase == ConversationPhase.ASKS
                    val color = if (isUrgent) colors.tertiary else Color.Unspecified
                    val weight = if (isUrgent) FontWeight.Bold else null
                    Rolling(shown) { Text("$it", color = color, fontWeight = weight) }
                    Text(
                        text = " ${phase.label(shown)}",
                        color = color,
                        fontWeight = weight,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

private fun ConversationPhase.label(count: Int): String = when (this) {
    ConversationPhase.ASKS -> if (count == 1) "needs your input" else "need your input"
    ConversationPhase.RUNS -> "running"
    ConversationPhase.WAITS -> "queued"
    ConversationPhase.DONE -> "done"
}

private val PARTS = listOf(ConversationPhase.ASKS, ConversationPhase.RUNS, ConversationPhase.WAITS)

private const val NOTHING_RUNS = "Nothing running"
