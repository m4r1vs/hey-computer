package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.layout.layout
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.data.ClearedQuestion
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.ui.theme.needsYouContainer
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import kotlin.math.roundToInt

/**
 * The card of the [question] of a turn, which takes no room while there is none. It holds on to an answer until the
 * server took it, so [isSubmitting] has to follow [onAnswer] at once, and the question has to go once it is answered.
 * Where neither happens the answer comes back, with the [error]. [onAnswered] is for an answer that was given here and
 * has been confirmed. If the question was [cleared] with another one, that one was faster, and nothing is confirmed.
 */
@Composable
fun TurnQuestion(
    question: PendingQuestion?,
    isSubmitting: Boolean,
    error: String?,
    cleared: ClearedQuestion?,
    haptics: HapticsPlayer,
    onAnswer: (String) -> Unit,
    /** Ends the turn instead of answering. */
    onStop: () -> Unit,
    onAnswered: (question: String, answer: String) -> Unit,
    /** What was sent as the answer from elsewhere, with [onAnswer] or not. */
    writtenAnswer: String?,
    modifier: Modifier = Modifier,
    /** Between it and what follows. */
    below: Dp = 0.dp,
    /** How much higher it gets yet, in pixels, for who is to stand on what it is in. */
    onToGrow: (Float) -> Unit = {},
) {
    val scope = rememberCoroutineScope()
    val motion = MaterialTheme.motionScheme
    val stage = remember { QuestionStage(scope, motion, question, error.takeUnless { isSubmitting }) }
    SideEffect {
        stage.onAnswer = onAnswer
        stage.onAnswered = onAnswered
        stage.play = haptics::play
        stage.error = error
    }
    LaunchedEffect(stage, question, isSubmitting, cleared) {
        // Else the question would go without a word.
        writtenAnswer?.let(stage::answered)
        stage.see(question, isSubmitting, cleared)
    }

    val card = stage.card ?: return
    val color = MaterialTheme.colorScheme.needsYouContainer
    Box(
        modifier
            .fillMaxWidth()
            .layout { measurable, constraints ->
                // The content is where it will be from the first frame on, so it can also be hit there.
                val content = measurable.measure(constraints)
                stage.cardHeight = lerp(stage.heightBefore, content.height, stage.swap.value)
                val open = stage.height.value.coerceAtLeast(0f)
                val height = (stage.cardHeight * open).roundToInt().coerceAtMost(constraints.maxHeight)
                onToGrow((stage.cardHeight - height).toFloat())
                layout(content.width, height + (below.toPx() * open.coerceAtMost(1f)).roundToInt()) { content.place(0, 0) }
            }
            .drawBehind {
                // It is measured as high as its content, and drawn as far as it is open.
                val height = stage.cardHeight * stage.height.value.coerceAtLeast(0f)
                val corner = minOf(CORNER.toPx(), height / 2)
                drawRoundRect(color, size = size.copy(height = height), cornerRadius = CornerRadius(corner))
            },
    ) {
        key(card.question.askedAtMs, card.question.question) {
            QuestionContent(
                card = card,
                isEnabled = card.takesAnswer && !stage.isSubmitting,
                onAnswer = stage::answer,
                onStop = onStop,
            )
        }
    }
}

private val CORNER = 40.dp
