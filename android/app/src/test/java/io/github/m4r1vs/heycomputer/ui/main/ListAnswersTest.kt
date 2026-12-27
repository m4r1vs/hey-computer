package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.TurnOrigin
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import java.io.IOException
import java.lang.reflect.Proxy
import kotlin.coroutines.Continuation
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ListAnswersTest {
    private val connection = MutableStateFlow<WsConnectionState>(WsConnectionState.Connected("phone", null))
    private val sent = mutableListOf<Any?>()
    private var result: Result<Unit> = Result.success(Unit)
    private var asked = listOf(asking(conversation = 7, askedAtMs = 1L))

    private val question = QuestionKey(7, 1L)

    // Only what an answer needs. A Result is an inline class, and so comes out of the proxy unboxed.
    private val backend = Proxy.newProxyInstance(
        javaClass.classLoader,
        arrayOf(HeyComputerBackend::class.java),
    ) { _, method, args ->
        when {
            method.name == "getConnectionState" -> connection

            method.name.startsWith("answerQuestion") -> {
                assertTrue(args.last() is Continuation<*>)
                sent += args[1]
                unboxed(result)
            }

            method.name.startsWith("fetchHistoryFeed") ->
                unboxed(Result.success(Reply.HistoryFeed(nowMs = 0L, items = emptyList(), activeThreads = asked)))

            else -> error("Unexpected call of ${method.name}")
        }
    } as HeyComputerBackend

    @Test
    fun aSecondTapIsNoSecondAnswer() = runTest {
        val answers = ListAnswers(backend, this)
        assertTrue(answers.give(question, isYes = true))
        assertFalse(answers.give(question, isYes = false))
        advanceUntilIdle()
        assertFalse(answers.give(question, isYes = false))
        assertEquals(listOf<Any?>("yes"), sent)
        assertEquals(GivenAnswer.Accepted(isYes = true), answers.given[question])
        assertEquals(1, answers.outcomes)
    }

    @Test
    fun withoutAConnectionItIsNotKeptForLater() = runTest {
        connection.value = WsConnectionState.Error("Cannot reach the server")
        val answers = ListAnswers(backend, this)
        answers.give(question, isYes = true)
        advanceUntilIdle()
        assertTrue(answers.given[question] is GivenAnswer.Failed)

        connection.value = WsConnectionState.Connected("phone", null)
        advanceUntilIdle()
        assertEquals(emptyList<Any?>(), sent)
        // It can be tried again.
        assertTrue(answers.give(question, isYes = true))
        advanceUntilIdle()
        assertEquals(listOf<Any?>("yes"), sent)
    }

    @Test
    fun aConnectionThatOnlyBlinksIsWaitedFor() = runTest {
        connection.value = WsConnectionState.Connecting
        val answers = ListAnswers(backend, this)
        answers.give(question, isYes = false)
        advanceTimeBy(1_000L)
        assertEquals(GivenAnswer.Sending(isYes = false), answers.given[question])
        connection.value = WsConnectionState.Connected("phone", null)
        advanceUntilIdle()
        assertEquals(listOf<Any?>("no"), sent)
    }

    @Test
    fun oneThatCameTooLateSaysSoForAMoment() = runTest {
        result = Result.failure(IOException("No question is waiting for an answer."))
        asked = listOf(asking(conversation = 7, askedAtMs = 2L))
        val answers = ListAnswers(backend, this)
        answers.give(question, isYes = true)
        runCurrent()
        assertEquals(GivenAnswer.TooLate, answers.given[question])
        advanceUntilIdle()
        assertEquals(emptyMap<QuestionKey, GivenAnswer>(), answers.given)
    }

    private fun unboxed(result: Result<*>): Any? =
        result.fold(onSuccess = { it }, onFailure = { Result::class.java.getDeclaredField("value").apply { isAccessible = true }.get(result) })

    private fun asking(conversation: Long, askedAtMs: Long) = HistoryActiveThread(
        id = conversation * 10,
        conversationId = conversation,
        lane = Lane.THREAD,
        status = TurnStatus.NEEDS_ATTENTION,
        createdAtMs = 0L,
        elapsedSecs = 1L,
        title = "Conversation",
        request = "Request",
        origin = TurnOrigin.TYPED,
        pendingQuestion = PendingQuestion("Shall I?", QuestionKind.YES_NO, askedAtMs),
    )
}
