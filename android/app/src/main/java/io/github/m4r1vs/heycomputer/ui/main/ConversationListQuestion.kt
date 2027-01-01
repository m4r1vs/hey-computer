package io.github.m4r1vs.heycomputer.ui.main

import android.os.SystemClock
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.YES_SHARE
import io.github.m4r1vs.heycomputer.ui.theme.longQuestion
import io.github.m4r1vs.heycomputer.ui.theme.needsYouMark
import io.github.m4r1vs.heycomputer.ui.theme.onNeedsYouContainer
import io.github.m4r1vs.heycomputer.ui.theme.onNeedsYouMark
import io.github.m4r1vs.heycomputer.ui.theme.question
import kotlinx.coroutines.delay

/**
 * The question of the open row with its answers. Without one it takes no room any more at once, as the row does,
 * but the last question is still there until it has faded.
 */
@Composable
internal fun ConversationQuestion(
    question: ListedQuestion?,
    onAnswer: (QuestionKey, isYes: Boolean) -> Unit,
    onOpen: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val motion = MaterialTheme.motionScheme
    val isAsked = question != null
    val shown by animateFloatAsState(
        if (isAsked) 1f else 0f,
        if (isAsked) motion.slowEffectsSpec() else motion.fastEffectsSpec(),
        label = "question",
    )
    var last by remember { mutableStateOf(question) }
    if (question != null) last = question
    val visible = last
    if (visible == null || !isAsked && shown <= 0f) return
    Box(
        Modifier
            .layout { measurable, constraints ->
                val placeable = measurable.measure(constraints)
                layout(placeable.width, if (isAsked) placeable.height else 0) { placeable.place(0, 0) }
            }
            .alpha(shown.coerceIn(0f, 1f))
            // One that has been answered is not there any more for those who hear the screen.
            .then(if (isAsked) Modifier else Modifier.clearAndSetSemantics {}),
    ) {
        key(visible.key) {
            Question(
                question = visible,
                isAsked = isAsked,
                onAnswer = { onAnswer(visible.key, it) },
                onOpen = onOpen,
                modifier = modifier,
            )
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Question(
    question: ListedQuestion,
    isAsked: Boolean,
    onAnswer: (Boolean) -> Unit,
    onOpen: () -> Unit,
    modifier: Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val given = question.answer
    // This is composed when its row opens, which may be long after the feed first had the question.
    val openedAtMs = remember { SystemClock.uptimeMillis() }
    fun canAnswer() = isAsked && takesAnswer(given, openedAtMs, SystemClock.uptimeMillis())
    val sending = when (given) {
        is GivenAnswer.Sending -> given.isYes
        is GivenAnswer.Accepted -> given.isYes
        else -> null
    }

    Column(modifier) {
        if (question.text.isNotBlank()) {
            Text(
                text = question.text,
                // Never cut off: what is asked is mostly at the end of it.
                style = MaterialTheme.typography.run {
                    if (question.text.length > LONG_QUESTION) longQuestion else this.question
                },
                color = colors.onNeedsYouContainer,
            )
        }
        if (given is GivenAnswer.Failed) NotSent(given, Modifier.padding(top = 12.dp))
        Row(
            Modifier.fillMaxWidth().padding(top = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (question.isYesNo) {
                Answer(true, given, sending, onClick = { if (canAnswer()) onAnswer(true) })
                Answer(false, given, sending, onClick = { if (canAnswer()) onAnswer(false) })
            } else {
                Button(
                    onClick = { if (canAnswer()) onOpen() },
                    shapes = ButtonDefaults.shapes(),
                    colors = ButtonDefaults.buttonColors(colors.needsYouMark, colors.onNeedsYouMark),
                    modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                ) { Text(SharedCopy.shared.action.answer, style = MaterialTheme.typography.titleMediumEmphasized) }
            }
        }
    }
}

/** The one that was chosen takes the whole row while it is [sending], and gives it back if that fails. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun RowScope.Answer(isYes: Boolean, given: GivenAnswer?, sending: Boolean?, onClick: () -> Unit) {
    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme
    val isAway = sending != null && sending != isYes
    val share by animateFloatAsState(if (isAway) 0f else 1f, motion.defaultSpatialSpec(), label = "share")
    if (isAway && share <= 0.01f) return
    val start = if (isYes) 0.dp else 4.dp
    val end = if (isYes) 4.dp else 0.dp
    val isSending = given is GivenAnswer.Sending && given.isYes == isYes
    Button(
        onClick = onClick,
        shapes = ButtonDefaults.shapes(),
        colors = if (isYes) {
            ButtonDefaults.buttonColors(colors.needsYouMark, colors.onNeedsYouMark)
        } else {
            ButtonDefaults.buttonColors(colors.onNeedsYouContainer.copy(alpha = 0.12f), colors.onNeedsYouContainer)
        },
        contentPadding = PaddingValues(horizontal = 12.dp),
        modifier = Modifier
            .weight((share * if (isYes) YES_SHARE else 1f - YES_SHARE).coerceAtLeast(0.01f))
            .padding(start = start, end = end)
            .heightIn(min = 48.dp)
            .alpha(share.coerceIn(0f, 1f))
            .semantics { if (isSending) stateDescription = "Sending" },
    ) {
        if (isSending) Sending()
        Text(
            text = if (given is GivenAnswer.Failed && given.isYes == isYes) {
                "Try “${isYes.answerLabel}” again"
            } else {
                isYes.answerLabel
            },
            style = MaterialTheme.typography.titleMediumEmphasized,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** Only if it takes long enough to wonder about. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Sending() {
    var isLate by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(LATE_MS)
        isLate = true
    }
    if (isLate) {
        LoadingIndicator(
            color = LocalContentColor.current,
            modifier = Modifier.padding(end = 8.dp).size(28.dp).clearAndSetSemantics {},
        )
    }
}

@Composable
private fun NotSent(failed: GivenAnswer.Failed, modifier: Modifier) {
    Surface(
        shape = MaterialTheme.shapes.medium,
        color = MaterialTheme.colorScheme.errorContainer,
        contentColor = MaterialTheme.colorScheme.onErrorContainer,
        modifier = modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite },
    ) {
        Text(
            text = "“${failed.isYes.answerLabel}” did not go through. ${failed.message}",
            style = MaterialTheme.typography.bodyMedium,
            modifier = Modifier.padding(12.dp),
        )
    }
}

private const val LATE_MS = 300L

/** In characters. About four lines of a headline. */
private const val LONG_QUESTION = 130
