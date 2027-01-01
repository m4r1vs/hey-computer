package io.github.m4r1vs.heycomputer.ui.reference

import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.ui.GalleryBackend
import io.github.m4r1vs.heycomputer.ui.main.filterActiveThreads
import io.github.m4r1vs.heycomputer.ui.main.filterHistoryItems
import io.github.m4r1vs.heycomputer.wire.DeviceRole
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch

/**
 * A server on which something happens: `answerQuestion` works, and what follows is seen when the screen asks for
 * the feed again. The ride asks first; the first answer about the quotes gets lost; the photos want to be typed to.
 */
internal class LiveFeedBackend(
    /** Every answer comes too late. */
    private val isAnsweredElsewhere: Boolean = false,
    question: String = "Shall I move the 10:00 meeting to 10:30, so that there is time for a shower?",
    /** Of two conversations at the same time. */
    asksTwice: Boolean = false,
) : HeyComputerBackend by GalleryBackend {
    override val enrollmentState = MutableStateFlow<EnrollmentState>(ENROLLED)
    override val connectionState =
        MutableStateFlow<WsConnectionState>(WsConnectionState.Connected("reference", DeviceRole.MOBILE))
    override val cachedHistoryFeed = MutableStateFlow<Reply.HistoryFeed?>(null)

    private val scope = CoroutineScope(Dispatchers.Main)
    private val openedAtMs = System.currentTimeMillis()
    private var hasLostAnswer = false
    private var active = listOf(
        activeThread(
            RIDE,
            TurnStatus.NEEDS_ATTENTION,
            "Plan the ride to the office for tomorrow",
            elapsedSecs = 184L,
            question = ask(question),
        ),
        activeThread(
            QUOTES,
            if (asksTwice) TurnStatus.NEEDS_ATTENTION else TurnStatus.RUNNING,
            "Compare the three quotes for the kitchen and tell me which one leaves something out",
            elapsedSecs = 47L,
            latestStatus = "Reading quote-2.pdf",
            question = if (asksTwice) ask(QUOTES_QUESTION) else null,
        ),
        activeThread(PHOTOS, TurnStatus.QUEUED, "Back up the photos", elapsedSecs = 3L),
    )
    private var history = HISTORY + OLDER

    override suspend fun fetchHistoryFeed(limit: Long, query: String?): Result<Reply.HistoryFeed> {
        val words = query.orEmpty()
        delay(if (words.isBlank()) NETWORK_MS else SEARCH_MS)
        val passed = (System.currentTimeMillis() - openedAtMs) / 1_000L
        // As the server sorts it.
        val sorted = active.sortedWith(compareBy({ ORDER.indexOf(it.status) }, { it.id }))
            .map { it.copy(elapsedSecs = it.elapsedSecs + passed) }
        return Result.success(
            Reply.HistoryFeed(
                nowMs = 0L,
                items = filterHistoryItems(if (words.isBlank()) history else history + ARCHIVE, words),
                activeThreads = filterActiveThreads(sorted, words),
            ),
        )
    }

    override suspend fun answerQuestion(conversationId: Long, answer: String): Result<Unit> {
        delay(ANSWER_MS)
        if (isAnsweredElsewhere) {
            run(conversationId, "Moving the meeting to 10:30")
            return Result.failure(IOException("No question is waiting for an answer."))
        }
        if (conversationId == QUOTES && !hasLostAnswer) {
            hasLostAnswer = true
            return Result.failure(IOException("Cannot reach api.hc.example.com"))
        }
        val isYes = answer == "yes"
        scope.launch {
            if (conversationId == RIDE) {
                run(RIDE, if (isYes) "Moving the meeting to 10:30" else "Keeping the meeting at 10:00")
                delay(STEP_MS)
                val meeting = if (isYes) "The meeting is at 10:30 now." else "The meeting stays at 10:00."
                finish(RIDE, "Leave by 08:55. $meeting")
                run(PHOTOS, "Looking for new photos")
                delay(STEP_MS)
                change(QUOTES) {
                    it.copy(
                        status = TurnStatus.NEEDS_ATTENTION,
                        pendingQuestion = ask(QUOTES_QUESTION),
                    )
                }
            } else {
                run(QUOTES, if (isYes) "Writing to the second fitter" else "Adding up the three quotes")
                delay(STEP_MS)
                finish(QUOTES, "Quote 2 leaves out taking the old kitchen away.")
                change(PHOTOS) {
                    it.copy(
                        status = TurnStatus.NEEDS_ATTENTION,
                        pendingQuestion = ask("Which folder should they go to?", QuestionKind.OPEN),
                    )
                }
            }
        }
        return Result.success(Unit)
    }

    private fun run(id: Long, step: String) =
        change(id) { it.copy(status = TurnStatus.RUNNING, latestStatus = step, pendingQuestion = null) }

    private fun finish(id: Long, answer: String) {
        val done = active.firstOrNull { it.id == id } ?: return
        active = active - done
        history = listOf(historyItem(id, done.title, 1L, 0L, done.title, answer)) + history
    }

    private fun change(id: Long, to: (HistoryActiveThread) -> HistoryActiveThread) {
        active = active.map { if (it.id == id) to(it) else it }
    }

    private companion object {
        const val RIDE = 201L
        const val QUOTES = 202L
        const val PHOTOS = 203L
        const val NETWORK_MS = 120L
        const val SEARCH_MS = 700L
        const val DAY = 24L * 60L
        const val ANSWER_MS = 700L
        const val STEP_MS = 5_000L
        const val QUOTES_QUESTION = "Quote 2 leaves out taking the old kitchen away. Shall I ask?"
        val ORDER = listOf(TurnStatus.NEEDS_ATTENTION, TurnStatus.RUNNING, TurnStatus.QUEUED)

        fun ask(question: String, kind: QuestionKind = QuestionKind.YES_NO) =
            PendingQuestion(question, kind, askedAtMs = System.currentTimeMillis())

        /** Only a search finds these: they are too old for the feed. */
        val ARCHIVE: List<HistoryItem> = listOf(
            Triple("Which oven fits a 60 cm niche?", "Any built-in one. The kitchen plan says 59.8 cm.", 90L * DAY),
            Triple("Compare the train passes", "The monthly one pays off from 12 rides.", 90L * DAY),
        ).mapIndexed { index, (title, answer, minutesAgo) -> historyItem(500L + index, title, 1L, minutesAgo, title, answer) }

        /** Enough for the list to scroll. */
        val OLDER: List<HistoryItem> = listOf(
            Triple("Which bin goes out this week?", "The paper one, on Thursday before 7.", 4L * DAY),
            Triple("Book the usual court for Saturday", "Court 3 is booked from 10:00 to 11:30.", 5L * DAY),
            Triple("Why is the bathroom fan so loud?", "Most likely dust on the blades.", 6L * DAY),
            Triple("Find the warranty of the dishwasher", "It is in Documents/Kitchen and ends in March.", 8L * DAY),
            Triple("Rename the scans by date", "38 files are renamed.", 14L * DAY),
            Triple("What was the name of that Lisbon café?", "You wrote down Café Janis in May.", 21L * DAY),
        ).mapIndexed { index, (title, answer, minutesAgo) ->
            historyItem(400L + index, title, 1L + index % 3, minutesAgo, title, answer)
        }
    }
}
