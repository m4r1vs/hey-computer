package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import io.github.m4r1vs.heycomputer.ui.theme.question
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.TurnOrigin
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import java.time.ZoneId
import java.time.ZonedDateTime
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ConversationListModelTest {

    @Test
    fun aConversationKeepsItsKeyFromQuestionToHistory() {
        val asks = listConversations(listOf(asking(turn = 50, conversation = 7)), emptyList())
        val runs = listConversations(listOf(turn(50, 7, TurnStatus.RUNNING)), emptyList())
        val done = listConversations(emptyList(), listOf(done(turn = 50, conversation = 7)))

        assertEquals(listOf(7L, 7L, 7L), (asks + runs + done).map { it.id })
        assertEquals(
            listOf(ConversationPhase.ASKS, ConversationPhase.RUNS, ConversationPhase.DONE),
            (asks + runs + done).map { it.phase },
        )
    }

    @Test
    fun noConversationIsListedTwice() {
        val rows = listConversations(
            active = listOf(
                turn(12, 1, TurnStatus.QUEUED),
                turn(11, 1, TurnStatus.RUNNING),
                turn(13, 2, TurnStatus.QUEUED),
            ),
            // A search finds the past of an active one, and one conversation by several of its turns.
            history = listOf(done(3, 1), done(4, 5), done(5, 5)),
        )

        assertEquals(listOf(1L, 2L, 5L), rows.map { it.id })
        assertEquals(ConversationPhase.RUNS, rows[0].phase)
        assertEquals(1, rows[0].waitingTurns)
        assertEquals(0, rows[1].waitingTurns)
    }

    @Test
    fun oneThatIsFoundByItsPastStillAsks() {
        val rows = foundConversations(
            query = "answer",
            active = listOf(asking(turn = 50, conversation = 7), turn(51, 8, TurnStatus.RUNNING)),
            history = listOf(done(turn = 40, conversation = 7), done(turn = 41, conversation = 9)),
        )
        assertEquals(listOf(7L, 9L), rows.map { it.id })
        assertEquals(listOf(ConversationPhase.ASKS, ConversationPhase.DONE), rows.map { it.phase })
    }

    @Test
    fun whatAsksIsFirstAndTheHistoryKeepsItsOrder() {
        val rows = listConversations(
            active = listOf(turn(1, 1, TurnStatus.QUEUED), turn(2, 2, TurnStatus.RUNNING), asking(3, 3)),
            history = listOf(done(9, 9), done(4, 4), done(6, 6)),
        )
        assertEquals(listOf(3L, 2L, 1L, 9L, 4L, 6L), rows.map { it.id })
    }

    @Test
    fun anAcceptedAnswerRunsBeforeTheFeedSaysSo() {
        val active = listOf(asking(5, 5), asking(6, 6), turn(2, 2, TurnStatus.RUNNING))
        val answers = mapOf(QuestionKey(5, ASKED) to GivenAnswer.Accepted(isYes = true))

        val rows = listConversations(active, emptyList(), answers)

        assertEquals(listOf(6L, 2L, 5L), rows.map { it.id })
        assertEquals(ConversationPhase.RUNS, rows.last().phase)
        assertEquals("You answered “Yes”", rows.last().line)
        assertNull(rows.last().question)
        // The place that the server gives it as well.
        val seen = listOf(asking(6, 6), turn(2, 2, TurnStatus.RUNNING), turn(5, 5, TurnStatus.RUNNING))
        assertEquals(rows.map { it.id }, listConversations(seen, emptyList()).map { it.id })
    }

    @Test
    fun anAnswerBelongsToOneQuestionOnly() {
        val answers = mapOf(QuestionKey(5, ASKED) to GivenAnswer.Accepted(isYes = true))
        val next = asking(5, 5, askedAtMs = ASKED + 1)

        val row = listConversations(listOf(next), emptyList(), answers).single()

        assertEquals(ConversationPhase.ASKS, row.phase)
        assertNull(row.question?.answer)
        assertTrue(answers.stillOpenIn(listOf(next)).isEmpty())
    }

    @Test
    fun aFailedOrPendingAnswerStaysWithItsQuestion() {
        val active = listOf(asking(5, 5))
        for (answer in listOf(GivenAnswer.Sending(false), GivenAnswer.Failed(false, "Offline"))) {
            val answers = mapOf(QuestionKey(5, ASKED) to answer)
            val row = listConversations(active, emptyList(), answers.stillOpenIn(active)).single()
            assertEquals(ConversationPhase.ASKS, row.phase)
            assertEquals(answer, row.question?.answer)
        }
    }

    @Test
    fun onlyWhatStillMattersIsKept() {
        val answers = mapOf(
            QuestionKey(1, ASKED) to GivenAnswer.Sending(true),
            QuestionKey(2, ASKED) to GivenAnswer.Accepted(true),
            QuestionKey(3, ASKED) to GivenAnswer.Failed(true, "Offline"),
            QuestionKey(4, ASKED) to GivenAnswer.TooLate,
        )
        assertEquals(setOf(1L, 4L), answers.stillOpenIn(emptyList()).keys.map { it.conversationId }.toSet())
    }

    @Test
    fun aLateAnswerIsNotedWhereverTheConversationIsNow() {
        val answers = mapOf(QuestionKey(5, ASKED) to GivenAnswer.TooLate)
        assertEquals(
            listOf("Already answered", null),
            listConversations(
                listOf(turn(5, 5, TurnStatus.RUNNING), turn(6, 6, TurnStatus.RUNNING)),
                emptyList(),
                answers,
            ).map { it.note },
        )
        assertEquals(
            "Already answered",
            listConversations(emptyList(), listOf(done(5, 5)), answers).single().note,
        )
    }

    @Test
    fun onlyYesOrNoIsAnsweredInTheList() {
        val open = asking(5, 5, kind = QuestionKind.OPEN)
        // The server has a status without a question for a moment.
        val none = turn(6, 6, TurnStatus.NEEDS_ATTENTION)
        val rows = listConversations(listOf(asking(4, 4), open, none), emptyList())
        assertEquals(listOf(true, false, false), rows.map { it.question?.isYesNo })
    }

    @Test
    fun aRowAlwaysHasATitleAndALine() {
        val untitled = turn(8, 8, TurnStatus.RUNNING).copy(title = "", request = "", latestStatus = " ")
        assertEquals("Conversation #8", listConversations(listOf(untitled), emptyList()).single().title)
        assertEquals("Thinking…", listConversations(listOf(untitled), emptyList()).single().line)

        fun line(item: HistoryItem) = listConversations(emptyList(), listOf(item)).single()
        assertEquals("An answer", line(done(1, 1)).line)
        assertEquals("And then?", line(done(1, 1).copy(answerPreview = "", requestPreview = "And then?")).line)
        val cancelled = done(1, 1).copy(answerPreview = "", requestPreview = "", status = TurnStatus.CANCELLED)
        assertEquals("Stopped", line(cancelled).line)
        val failed = line(done(1, 1).copy(errorPreview = "Timed out", status = TurnStatus.FAILED))
        assertEquals("Could not answer", failed.line)
        assertTrue(failed.isFailed)
        assertFalse(line(done(1, 1).copy(errorPreview = "")).isFailed)
    }

    @Test
    fun theSecondTapOfADoubleTapDoesNotAnswerTheNextQuestion() {
        // The first question is answered at 10 000, and the next one opens in its place 120 ms later.
        assertTrue(takesAnswer(given = null, openedAtMs = 4_000L, nowMs = 10_000L))
        assertFalse(takesAnswer(GivenAnswer.Sending(true), openedAtMs = 4_000L, nowMs = 10_100L))
        assertFalse(takesAnswer(given = null, openedAtMs = 10_120L, nowMs = 10_200L))
        assertFalse(takesAnswer(given = null, openedAtMs = 10_120L, nowMs = 10_619L))
        assertTrue(takesAnswer(given = null, openedAtMs = 10_120L, nowMs = 10_620L))
    }

    @Test
    fun onlyAFailedAnswerCanBeGivenAgain() {
        fun again(given: GivenAnswer) = takesAnswer(given, openedAtMs = 0L, nowMs = 5_000L)
        assertTrue(again(GivenAnswer.Failed(true, "Timed out")))
        assertFalse(again(GivenAnswer.Accepted(true)))
        assertFalse(again(GivenAnswer.TooLate))
    }

    @Test
    fun theTimeDoesNotJumpWithTheFeed() {
        val first = settleStarts(emptyMap(), listOf(turn(1, 1, TurnStatus.RUNNING, elapsedSecs = 10)), 100_000L)
        assertEquals(90_000L, first[1L])
        // The same turn, 4.9 seconds later, of which the server counts 4.
        val next = settleStarts(first, listOf(turn(1, 1, TurnStatus.RUNNING, elapsedSecs = 14)), 104_900L)
        assertEquals(90_000L, next[1L])
        // It waited until now, and starts to count anew.
        val started = settleStarts(next, listOf(turn(1, 1, TurnStatus.RUNNING, elapsedSecs = 0)), 109_000L)
        assertEquals(109_000L, started[1L])
        assertTrue(settleStarts(started, emptyList(), 110_000L).isEmpty())
    }

    @Test
    fun theSecondLineShowsWhyARowWasFound() {
        val hidden = listOf("The bike garage at the office opens at eight, but only on workdays", "commute")
        assertEquals("Usual", excerpt(emptyList(), "Title", "Usual", hidden))
        assertEquals("Usual", excerpt(listOf("title"), "Title", "Usual", hidden))
        assertEquals("commute", excerpt(listOf("commute"), "Title", "Usual", hidden))
        assertEquals(
            "…at the office opens at eight, but only on workdays",
            excerpt(listOf("eight"), "Title", "Usual", hidden),
        )
        assertEquals("Usual", excerpt(listOf("nowhere"), "Title", "Usual", hidden))
    }

    @Test
    fun everyPlaceOfEveryWordIsMarked() {
        val style = SpanStyle(fontWeight = FontWeight.Bold)
        val text = marked("The train, the Train and the bike", listOf("train", "bike", ""), style)
        assertEquals(listOf(4 to 9, 15 to 20, 29 to 33), text.spanStyles.map { it.start to it.end })
        assertEquals("The train, the Train and the bike", text.text)
    }

    @Test
    fun whatNobodyHasSeenStandsBeforeTheDays() {
        val now = NOON.toInstant().toEpochMilli()
        fun at(turn: Long, time: ZonedDateTime, isUnseen: Boolean = false, hasFailed: Boolean = false) =
            done(turn, turn).copy(
                createdAtMs = time.toInstant().toEpochMilli(),
                unseen = isUnseen,
                status = if (hasFailed) TurnStatus.FAILED else TurnStatus.COMPLETED,
            )

        val rows = listConversations(
            active = listOf(turn(20, 20, TurnStatus.RUNNING)),
            history = listOf(
                at(9, NOON.minusMinutes(3), hasFailed = true),
                at(8, NOON.minusHours(2)),
                at(7, NOON.minusDays(1).plusHours(3), isUnseen = true),
                at(6, NOON.minusDays(1)),
                at(5, NOON.minusDays(24)),
            ),
        )
        val groups = groupConversations(rows, NOON.toLocalDate(), NOON.zone)

        assertEquals(
            listOf(
                null to listOf(20L),
                "Not seen yet" to listOf(7L),
                "Today" to listOf(9L, 8L),
                "Yesterday" to listOf(6L),
                "Tue 8 December 2026" to listOf(5L),
            ),
            groups.map { (heading, listed) -> heading to listed.map { it.id } },
        )
        assertEquals(
            listOf(null, "21h ago", "3m ago", "2h ago", "12:00", "12:00"),
            groups.flatMap { it.conversations }.map { it.timeText(now, NOON.zone) },
        )
    }

    private fun turn(turn: Long, conversation: Long, status: TurnStatus, elapsedSecs: Long = 1L) = HistoryActiveThread(
        id = turn,
        conversationId = conversation,
        lane = Lane.THREAD,
        status = status,
        createdAtMs = 0L,
        elapsedSecs = elapsedSecs,
        title = "Conversation $conversation",
        request = "Request",
        origin = TurnOrigin.TYPED,
    )

    private fun asking(
        turn: Long,
        conversation: Long,
        askedAtMs: Long = ASKED,
        kind: QuestionKind = QuestionKind.YES_NO,
    ) = turn(turn, conversation, TurnStatus.NEEDS_ATTENTION)
        .copy(pendingQuestion = PendingQuestion("Shall I?", kind, askedAtMs))

    private fun done(turn: Long, conversation: Long) = HistoryItem(
        id = turn,
        conversationId = conversation,
        turnCount = 1L,
        lane = Lane.THREAD,
        status = TurnStatus.COMPLETED,
        origin = TurnOrigin.TYPED,
        createdAtMs = 0L,
        createdLocal = "2026-01-01 12:00",
        createdDate = "2026-01-01",
        relativeTime = "4m",
        title = "Conversation $conversation",
        requestPreview = "Request",
        answerPreview = "An answer",
        widgetCount = 0L,
        hasAnswer = true,
    )

    private companion object {
        const val ASKED = 1_000L
        val NOON: ZonedDateTime = ZonedDateTime.of(2027, 1, 1, 12, 0, 0, 0, ZoneId.of("Europe/Berlin"))
    }
}
