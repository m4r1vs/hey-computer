package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModel
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.answerNow
import io.github.m4r1vs.heycomputer.data.isConnected
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * The answers given in the list that the feed does not know of yet.
 *
 * They outlive the screen. One that is turned would otherwise forget that an answer is on its way and ask again, and
 * a second answer goes to whatever is asked next. [scope] is one of the main thread, for the same reason not that of
 * the screen.
 */
internal class ListAnswers(
    private val repository: HeyComputerBackend,
    private val scope: CoroutineScope,
) : ViewModel() {
    var given by mutableStateOf(emptyMap<QuestionKey, GivenAnswer>())
        private set

    /** One more with each answer of which it is known what became of it. The feed has something new then. */
    var outcomes by mutableIntStateOf(0)
        private set

    /** Whether it is sent: not if the question already has an answer. */
    fun give(question: QuestionKey, isYes: Boolean): Boolean {
        val before = given[question]
        if (before != null && before !is GivenAnswer.Failed) return false
        given += question to GivenAnswer.Sending(isYes)
        scope.launch {
            val result = repository.answerNow(question.conversationId, if (isYes) "yes" else "no")
            val outcome = when {
                result.isSuccess -> GivenAnswer.Accepted(isYes)

                // It may have failed because the question was answered on another device.
                isGone(question) -> GivenAnswer.TooLate

                else -> GivenAnswer.Failed(isYes, result.exceptionOrNull()?.message ?: SharedCopy.shared.composer.answerNotSent)
            }
            given += question to outcome
            outcomes++
            if (outcome == GivenAnswer.TooLate) {
                delay(NOTE_MS)
                given -= question
            }
        }
        return true
    }

    /** The feed has [active] now. */
    fun settle(active: List<HistoryActiveThread>) {
        given = given.stillOpenIn(active)
    }

    /** Without an answer from the server nobody knows, and then it can be tried again. */
    private suspend fun isGone(question: QuestionKey): Boolean {
        if (!repository.isConnected) return false
        val feed = repository.fetchHistoryFeed(limit = 50).getOrNull() ?: return false
        return feed.activeThreads.none { it.questionKey() == question }
    }
}

/** How long a row says that its question was already answered. */
private const val NOTE_MS = 4_000L
