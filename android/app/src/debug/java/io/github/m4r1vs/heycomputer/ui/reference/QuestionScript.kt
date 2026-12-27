package io.github.m4r1vs.heycomputer.ui.reference

import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch

/**
 * A turn that asks, for `overlay-question-demo` and `thread-question-demo`, and for each request in
 * `overlay-orb-demo` when it is given a script. The words in [script] say what
 * happens (`--es script "open slow fail"`):
 *
 * - `open`: it asks for text, else for yes or no. `long`: with many words.
 * - `slow`: the server takes its time with the answer. `fail`: the first one does not arrive.
 * - `elsewhere`: it is answered on another device. `next`: the next question follows at once.
 */
internal class QuestionScript(
    private val turn: MutableStateFlow<ActiveTurnSnapshot?>,
    private val scope: CoroutineScope,
    private val script: String,
) {
    private var job: Job? = null
    private var isFirstAnswer = true
    private var hasAskedNext = "next" !in script

    fun start(from: ActiveTurnSnapshot) {
        turn.value = from.copy(progressStatus = "Checking the calendar", streamedMarkdown = "")
        job = scope.launch {
            delay(1200)
            update { copy(progressStatus = "Planning the ride") }
            delay(1300)
            ask(
                when {
                    "long" in script -> LONG
                    "open" in script -> "Which address should I plan the ride from?"
                    else -> "Shall I move the 10:00 meeting to 10:30, so that there is time for a shower?"
                },
                if ("open" in script) QuestionKind.OPEN else QuestionKind.YES_NO,
            )
            if ("elsewhere" in script) {
                delay(2500)
                update { copy(pendingQuestion = null, progressStatus = "Planning the ride") }
                finish()
            }
        }
    }

    suspend fun answer(): Result<Unit> {
        delay(if ("slow" in script) 2500 else 120)
        if (isFirstAnswer && "fail" in script) {
            isFirstAnswer = false
            return Result.failure(IOException("Cannot reach api.hc.example.com"))
        }
        update { copy(pendingQuestion = null, progressStatus = "Planning the ride") }
        job?.cancel()
        job = scope.launch {
            if (hasAskedNext) {
                finish()
            } else {
                hasAskedNext = true
                delay(60)
                ask("What should I tell the others?", QuestionKind.OPEN)
            }
        }
        return Result.success(Unit)
    }

    private fun ask(question: String, kind: QuestionKind) =
        update { copy(progressStatus = "Waiting for your input", pendingQuestion = PendingQuestion(question, kind, 1L)) }

    private suspend fun finish() {
        delay(2600)
        val words = ANSWER.split(" ")
        for (count in 1..words.size) {
            update { copy(progressStatus = "Writing the answer", streamedMarkdown = words.take(count).joinToString(" ")) }
            delay(45)
        }
        update { copy(progressStatus = null, isStreaming = false, isCompleted = true) }
    }

    private fun update(change: ActiveTurnSnapshot.() -> ActiveTurnSnapshot) {
        turn.value = turn.value?.change()
    }

    private companion object {
        const val LONG = "The meeting at 10:00 overlaps with the ride by a quarter of an hour. Shall I move it to 10:30 " +
            "and tell the four people who accepted, or would you rather join the first part from your phone on the way?"
        const val ANSWER = "Leave by **09:20**. The ride takes 40 minutes, mostly along the river, and there is " +
            "time for a shower before the meeting."
    }
}

/** Set from the intent before a view is made. */
internal var questionScript = ""
