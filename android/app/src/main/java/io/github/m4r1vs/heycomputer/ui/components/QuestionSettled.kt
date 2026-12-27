package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.wire.StatusNote

/** What was asked and answered in a turn stays readable without opening its steps. */
@Composable
fun SettledQuestions(
    notes: List<StatusNote>,
    modifier: Modifier = Modifier,
    /** Confirmed on this screen just now. These come in, the others are simply there. */
    answeredHere: List<StatusNote> = emptyList(),
) {
    val settled = settledQuestions(notes, answeredHere)
    if (settled.isEmpty()) return
    Column(modifier) {
        for (note in settled) {
            key(note.text) { SettledQuestion(note, isNew = answeredHere.any { it.text == note.text }) }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun SettledQuestion(note: StatusNote, isNew: Boolean) {
    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme
    AnimatedVisibility(
        visibleState = remember { MutableTransitionState(!isNew).apply { targetState = true } },
        enter = expandVertically(motion.defaultSpatialSpec(), expandFrom = Alignment.Top) + fadeIn(motion.slowEffectsSpec()),
    ) {
        Row(
            modifier = Modifier
                .padding(start = 12.dp, end = 12.dp, top = 8.dp)
                .semantics(mergeDescendants = true) { if (isNew) liveRegion = LiveRegionMode.Polite },
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                imageVector = Icons.Rounded.Check,
                contentDescription = null,
                modifier = Modifier.padding(top = 2.dp).size(16.dp),
                tint = colors.tertiary,
            )
            Text(
                text = buildAnnotatedString {
                    append("${note.text} ")
                    withStyle(SpanStyle(colors.onSurface, fontWeight = FontWeight.Bold)) {
                        append(answerLabel(note.answer.orEmpty()))
                    }
                },
                style = MaterialTheme.typography.bodyMedium,
                color = colors.onSurfaceVariant,
            )
        }
    }
}
