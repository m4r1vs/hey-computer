package io.github.m4r1vs.heycomputer.ui.lab

import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.markdown.AssistantMarkdown
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.TurnSteps
import io.github.m4r1vs.heycomputer.ui.composer.Composer
import io.github.m4r1vs.heycomputer.ui.composer.ComposerCancel
import io.github.m4r1vs.heycomputer.ui.haptics.AndroidHapticController
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.StatusNoteKind
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * The moment when Computer needs an answer in the middle of a turn: the shape that rolls on the thinking
 * wave comes to rest and is then itself the card with the question ([QuestionStage]).
 *
 * States: "" (yes or no), "open", "twice" (the next question catches the card on its way back), "swap" (the
 * next one is there before the card left), "long" and "roboto" (to compare the headline).
 * The refresh button plays it again.
 */
@Composable
internal fun QuestionPrototype(state: String) {
    var run by remember { mutableIntStateOf(0) }
    key(run) { QuestionThread(state, onReplay = { run++ }) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun QuestionThread(state: String, onReplay: () -> Unit) {
    val (before, asked) = LabData.thread.turns
    val words = SharedCopy.shared.turn
    val motion = MaterialTheme.motionScheme
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val haptics = remember { AndroidHapticController(context) { true } }

    var step by remember { mutableStateOf("Checking the calendar") }
    var answer by remember { mutableStateOf("") }
    var isDone by remember { mutableStateOf(false) }
    val settled = remember { mutableStateListOf<StatusNote>() }
    var hasFocus by remember { mutableStateOf(false) }
    var isTyping by remember { mutableStateOf(false) }

    val stage = remember { QuestionStageState(scope, motion, haptics) }

    fun ask(question: LabQuestion) {
        step = words.waitingForInput
        stage.ask(question)
    }

    stage.onSettled = { question, reply ->
        settled += StatusNote(
            100L + settled.size,
            StatusNoteKind.QUESTION,
            question.headline,
            answer = reply,
        )
        val isLast = question === OPEN || state !in setOf("twice", "swap")
        if (isLast || state == "twice") step = question.next
        scope.launch {
            if (isLast) {
                delay(1500)
                val words = question.outcome(reply).split(" ")
                for (count in 1..words.size) {
                    answer = words.take(count).joinToString(" ")
                    delay(45)
                }
                isDone = true
            } else if (state == "twice") {
                // The server is quick: the card is about halfway back.
                delay(130)
                ask(OPEN)
            }
        }
    }
    stage.onAnswer = { if (state == "swap" && it === MEETING) scope.launch { delay(150); ask(OPEN) } }

    LaunchedEffect(Unit) {
        delay(LEAD_MS)
        ask(
            when (state) {
                "open" -> OPEN
                "long" -> LONG
                "roboto" -> MEETING.copy(isRoboto = true)
                "roboto-long" -> LONG.copy(isRoboto = true)
                else -> MEETING
            },
        )
    }

    val density = LocalDensity.current
    val keyboard = with(density) { WindowInsets.ime.getBottom(density).toDp() }
    val cardInView = remember { BringIntoViewRequester() }
    LaunchedEffect(keyboard, hasFocus) {
        // Until the keyboard is gone, or the input bar would jump in front of the card.
        isTyping = hasFocus || (isTyping && keyboard > 0.dp)
        if (hasFocus) cardInView.bringIntoView()
    }

    Column(Modifier.fillMaxSize()) {
        TopAppBar(
            title = {
                Text(
                    text = before.request,
                    style = MaterialTheme.typography.titleMedium,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            navigationIcon = {
                val back = LocalOnBackPressedDispatcherOwner.current?.onBackPressedDispatcher
                IconButton(onClick = { back?.onBackPressed() }) {
                    Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                }
            },
            actions = {
                IconButton(onClick = onReplay) {
                    Icon(Icons.Rounded.Refresh, contentDescription = "Play again")
                }
            },
        )
        Box(Modifier.weight(1f)) {
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(bottom = if (isTyping) keyboard else 0.dp)
                    .verticalScroll(rememberScrollState())
                    .padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = if (isTyping) 16.dp else 128.dp),
                verticalArrangement = Arrangement.spacedBy(24.dp),
            ) {
                Turn(before.request) { AssistantMarkdown(before.answer, streaming = false) }
                Turn(asked.request) {
                    QuestionStage(
                        state = stage,
                        modifier = Modifier.bringIntoViewRequester(cardInView),
                        onTyping = { hasFocus = it },
                    )
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        TurnSteps(
                            notes = asked.statusNotes.orEmpty() + settled,
                            isRunning = true,
                            current = step,
                        )
                        for (note in settled) key(note) { SettledQuestion(note) }
                    }
                    if (answer.isNotEmpty()) AssistantMarkdown(answer, streaming = !isDone)
                }
            }
            var draft by remember { mutableStateOf("") }
            Composer(
                text = draft,
                onTextChange = { draft = it },
                placeholder = SharedCopy.shared.ask.placeholder,
                onSend = { draft = "" },
                onDictate = {},
                cancel = ComposerCancel(isReady = true, onCancel = onReplay),
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    // While the card is typed into, this bar stays behind the keyboard: one place to write at a time.
                    .then(if (isTyping) Modifier else Modifier.imePadding())
                    .navigationBarsPadding()
                    .padding(horizontal = 12.dp, vertical = 8.dp),
            )
        }
    }
}

@Composable
private fun Turn(request: String, content: @Composable ColumnScope.() -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Surface(
            modifier = Modifier.align(Alignment.End).widthIn(max = 320.dp),
            shape = ShapeDefaults.Large,
            color = MaterialTheme.colorScheme.surfaceContainerHighest,
        ) {
            Text(
                text = request,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurface,
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
            )
        }
        content()
    }
}

/** What was asked and answered stays readable without opening the steps. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun SettledQuestion(note: StatusNote) {
    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme
    AnimatedVisibility(
        visibleState = remember { MutableTransitionState(false).apply { targetState = true } },
        enter = expandVertically(motion.defaultSpatialSpec()) + fadeIn(motion.slowEffectsSpec()),
    ) {
        Row(
            modifier = Modifier.padding(start = 12.dp, end = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                imageVector = Icons.Rounded.Check,
                contentDescription = null,
                modifier = Modifier.size(16.dp),
                tint = MaterialTheme.colorScheme.tertiary,
            )
            Text(
                text = buildAnnotatedString {
                    append("${note.text} → ")
                    withStyle(SpanStyle(colors.onSurface, fontWeight = FontWeight.Bold)) { append(note.answer) }
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

internal data class LabQuestion(
    val headline: String,
    val reason: String?,
    val isOpen: Boolean,
    /** What Computer does after the answer. */
    val next: String,
    val isRoboto: Boolean = false,
    val outcome: (answer: String) -> String,
)

private val MEETING = LabQuestion(
    headline = "Move the meeting to 10:30?",
    reason = "Then there is time for a shower after the ride.",
    isOpen = false,
    next = "Planning the ride",
) {
    if (it == "yes") {
        "The meeting is now at **10:30**. Leave by **09:20**: 40 minutes along the river, then time for a shower."
    } else {
        "The meeting stays at 10:00. Leave by **08:55**: 40 minutes along the river, without a shower."
    }
}

/** As Computer asks today, in one sentence. */
private val LONG = MEETING.copy(
    headline = "Shall I move the 10:00 meeting to 10:30, so that there is time for a shower?",
    reason = null,
)

private val OPEN = LabQuestion(
    headline = "What should I tell the others?",
    reason = "Four people have accepted the 10:00 invitation.",
    isOpen = true,
    next = "Writing to four people",
) { "All four know. Leave by **09:20**: 40 minutes along the river, then time for a shower." }

/** Long enough to see the wave as it is, short enough for a recording. */
private const val LEAD_MS = 3000L
