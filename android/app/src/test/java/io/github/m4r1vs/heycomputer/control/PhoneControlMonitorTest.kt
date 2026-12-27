package io.github.m4r1vs.heycomputer.control

import androidx.compose.ui.geometry.Offset
import io.github.m4r1vs.heycomputer.ui.overlay.PillPlace
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.Actor
import io.github.m4r1vs.heycomputer.wire.GesturePoint
import io.github.m4r1vs.heycomputer.wire.GestureStroke
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.NodeExecAuth
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.PhoneDeviceAction
import io.github.m4r1vs.heycomputer.wire.PhoneGlobalAction
import io.github.m4r1vs.heycomputer.wire.PhoneUiAction
import io.github.m4r1vs.heycomputer.wire.PhoneUiStep
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.ScrollDirection
import io.github.m4r1vs.heycomputer.wire.ThreadRunState
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import java.io.IOException
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.consumeAsFlow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PhoneControlMonitorTest {
    private val auth = NodeExecAuth(turnId = 7L, conversationId = 3L, actor = Actor.HUMAN, lane = Lane.THREAD)
    private val cancelled = mutableListOf<Long>()

    private fun TestScope.monitor(follow: (Long) -> Flow<Reply>) = PhoneControlMonitor(
        scope = backgroundScope,
        follow = follow,
        cancelTurn = { cancelled += it; Result.failure(IOException("offline")) },
        centerOfNode = { ScreenPoint(it.toFloat(), 5f) },
    )

    private val PhoneControlMonitor.deed get() = control.value?.deed

    @Test
    fun staysUntilTheTurnEndsAndThinksInBetween() = runTest {
        val replies = Channel<Reply>(Channel.UNLIMITED)
        val monitor = monitor { replies.consumeAsFlow() }
        monitor.during(auth, PhoneUiAction.CaptureTree()) {
            assertEquals(PhoneDeed.LOOKING, monitor.deed)
        }
        assertEquals(PhoneDeed.LOOKING, monitor.deed)
        advanceTimeBy(PhoneControlMonitor.LOOK_AFTERGLOW_MS + 1)
        assertEquals(PhoneDeed.THINKING, monitor.deed)

        monitor.during(auth, PhoneUiAction.ClickNode(index = 4)) {
            assertEquals(PhoneDeed.TAPPING, monitor.deed)
            assertEquals(ScreenPoint(4f, 5f), monitor.control.value?.target)
        }
        advanceTimeBy(PhoneControlMonitor.AFTERGLOW_MS + 1)
        assertNull(monitor.control.value?.target)

        replies.send(Reply.Answer(id = 7L, text = "Done"))
        runCurrent()
        assertNull(monitor.control.value)
    }

    @Test
    fun endsWhenTheTurnIsOverBeforeItCouldBeFollowed() = runTest {
        var attempts = 0
        val monitor = monitor {
            if (attempts++ == 0) flow { throw IOException("connection lost") } else flowOf(Reply.Error("not running"))
        }
        monitor.during(auth, PhoneUiAction.CaptureTree()) {}
        advanceTimeBy(PhoneControlMonitor.RETRY_MS - 1)
        assertEquals(PhoneDeed.THINKING, monitor.deed)
        advanceTimeBy(2)
        assertNull(monitor.control.value)
        assertEquals(2, attempts)
    }

    @Test
    fun onlyWhatShowsOnTheDisplayCounts() = runTest {
        val monitor = monitor { flow { throw IOException("offline") } }
        monitor.during(auth, PhoneDeviceAction.GetState) {}
        monitor.during(auth, PhoneUiAction.GlobalAction(PhoneGlobalAction.MEDIA_PLAY_PAUSE)) {}
        assertNull(monitor.control.value)
        monitor.during(auth, PhoneDeviceAction.LaunchApp(appName = "Maps")) {}
        assertEquals(PhoneDeed.OPENING, monitor.deed)
    }

    @Test
    fun contentGoesAgainstTheFinger() = runTest {
        val monitor = monitor { flow { throw IOException("offline") } }
        monitor.during(auth, PhoneUiAction.Swipe(startX = 500, startY = 1500, endX = 500, endY = 400)) {}
        assertEquals(ScrollDirection.DOWN, monitor.control.value?.direction)
        monitor.during(auth, PhoneUiAction.Swipe(startX = 100, startY = 800, endX = 900, endY = 820)) {}
        assertEquals(ScrollDirection.LEFT, monitor.control.value?.direction)
    }

    @Test
    fun toolsLearnWhereTheFingerGoesAndForHowLong() = runTest {
        val monitor = monitor { flow { throw IOException("offline") } }
        monitor.during(auth, PhoneUiAction.Swipe(startX = 5, startY = 90, endX = 5, endY = 10, durationMs = 800)) {}
        val swipe = monitor.control.value
        assertEquals(ScreenPoint(5f, 90f), swipe?.target)
        assertEquals(ScreenPoint(5f, 10f), swipe?.end)
        assertEquals(800, swipe?.fingerMs)

        monitor.during(auth, PhoneUiAction.ClickNode(index = 4, longClick = true)) {}
        assertEquals(PhoneControlMonitor.LONG_CLICK_MS, monitor.control.value?.fingerMs)
        assertNull(monitor.control.value?.end)

        monitor.during(auth, PhoneUiAction.GlobalAction(PhoneGlobalAction.HOME)) {}
        assertEquals(PhoneGlobalAction.HOME, monitor.control.value?.global)
    }

    @Test
    fun onlyLooksAndOpeningsDoNotWaitForTheTool() = runTest {
        val monitor = monitor { flow { throw IOException("offline") } }
        suspend fun waited(action: PhoneUiAction): Long {
            val before = testScheduler.currentTime
            var at = 0L
            monitor.during(auth, action) { at = testScheduler.currentTime }
            return at - before
        }
        assertEquals(0L, waited(PhoneUiAction.Screenshot()))
        assertEquals(PhoneControlMonitor.LOOK_AHEAD_MS, waited(PhoneUiAction.Tap(x = 1, y = 2)))
        assertEquals(PhoneControlMonitor.LOOK_AHEAD_MS, waited(PhoneUiAction.SetText(index = 1, text = "x")))
        assertEquals(PhoneControlMonitor.LOOK_AHEAD_MS, waited(PhoneUiAction.GlobalAction(PhoneGlobalAction.BACK)))
        assertEquals(PhoneControlMonitor.LOOK_AHEAD_MS, waited(PhoneUiAction.TapNode(index = 4)))
        assertEquals(PhoneControlMonitor.LOOK_AHEAD_MS, waited(PhoneUiAction.HideKeyboard()))
        assertEquals(PhoneControlMonitor.LOOK_AHEAD_MS, waited(PhoneUiAction.ScrollCollect(maxSwipes = 10)))
        assertEquals(PhoneDeed.SCROLLING, monitor.deed)
        assertEquals(ScrollDirection.DOWN, monitor.control.value?.direction)
        assertEquals(0L, waited(PhoneUiAction.WaitMs(ms = 100)))

        suspend fun waitedStep(step: PhoneUiStep): Long {
            val before = testScheduler.currentTime
            var at = 0L
            monitor.duringBatchStep(auth, step) { at = testScheduler.currentTime }
            return at - before
        }
        assertEquals(0L, waitedStep(PhoneUiStep.CaptureTree()))
        assertEquals(0L, waitedStep(PhoneUiStep.WaitMs(ms = 100)))
        assertEquals(PhoneControlMonitor.BATCH_LOOK_AHEAD_MS, waitedStep(PhoneUiStep.TapNode(index = 4)))
        assertEquals(PhoneControlMonitor.BATCH_LOOK_AHEAD_MS, waitedStep(PhoneUiStep.HideKeyboard))
    }

    @Test
    fun leavesByItselfWhenTheEndCannotBeHeard() = runTest {
        var attempts = 0
        val monitor = monitor { attempts++; flow { throw IOException("offline") } }
        monitor.during(auth, PhoneUiAction.CaptureTree()) {}
        advanceTimeBy(PhoneControlMonitor.IDLE_MS - 1)
        assertEquals(PhoneDeed.THINKING, monitor.deed)
        assertTrue(attempts > 1)
        advanceTimeBy(2)
        assertNull(monitor.control.value)
        val before = attempts
        advanceTimeBy(PhoneControlMonitor.RETRY_MS * 3)
        assertEquals(before, attempts)
    }

    @Test
    fun stoppingHoldsWithoutTheServer() = runTest {
        val finished = mutableListOf<FinishedTurnSummary>()
        val replies = Channel<Reply>(Channel.UNLIMITED)
        val monitor = PhoneControlMonitor(
            scope = backgroundScope,
            follow = { replies.consumeAsFlow() },
            cancelTurn = { cancelled += it; Result.failure(IOException("offline")) },
            onControlFinished = { finished += it },
        )
        monitor.during(auth, PhoneUiAction.CaptureTree()) {}
        monitor.stop()
        monitor.stop()
        runCurrent()
        assertEquals(PhoneDeed.STOPPED, monitor.deed)
        assertEquals(listOf(7L), cancelled)
        assertTrue(monitor.isStopped(7L))
        advanceTimeBy(PhoneControlMonitor.FAREWELL_MS + 1)
        assertNull(monitor.control.value)
        assertTrue(monitor.isStopped(7L))
        assertTrue(finished.isEmpty())
    }

    @Test
    fun aTurnThatANudgeCutShortDoesNotTakeThePlaceOfTheNudge() = runTest {
        suspend fun finishedAfter(reason: FailReason): List<FinishedTurnSummary> {
            val replies = Channel<Reply>(Channel.UNLIMITED)
            val finished = mutableListOf<FinishedTurnSummary>()
            val monitor = PhoneControlMonitor(
                scope = backgroundScope,
                follow = { replies.consumeAsFlow() },
                cancelTurn = { Result.success(Unit) },
                onControlFinished = { finished += it },
            )
            monitor.during(auth, PhoneUiAction.CaptureTree()) {}
            replies.send(Reply.Failed(id = 7L, reason = reason, message = "stopped"))
            runCurrent()
            assertNull(monitor.control.value)
            return finished
        }
        assertEquals(0, finishedAfter(FailReason.CANCELLED).size)
        assertEquals(1, finishedAfter(FailReason.TIMEOUT).size)
    }

    @Test
    fun questionAndNaturalCompletionTriggerAutoOpenCallbacks() = runTest {
        val replies = Channel<Reply>(Channel.UNLIMITED)
        val questions = mutableListOf<Pair<Long, Long>>()
        val finished = mutableListOf<FinishedTurnSummary>()
        val monitor = PhoneControlMonitor(
            scope = backgroundScope,
            follow = { replies.consumeAsFlow() },
            cancelTurn = { Result.success(Unit) },
            onQuestionAsked = { convId, turnId -> questions += convId to turnId },
            onControlFinished = { finished += it },
        )

        monitor.during(auth, PhoneUiAction.CaptureTree()) {}
        replies.send(
            Reply.ThreadSnapshot(
                conversationId = 3L,
                turnId = 7L,
                status = ThreadRunState.RUNNING,
                request = "Compare followers",
                textSoFar = "",
            ),
        )
        runCurrent()

        replies.send(
            Reply.Question(
                id = 7L,
                conversationId = 3L,
                question = PendingQuestion(
                    question = "Continue?",
                    kind = QuestionKind.YES_NO,
                    askedAtMs = 1_000L,
                ),
            ),
        )
        runCurrent()
        assertNull(monitor.control.value)
        assertEquals(listOf(3L to 7L), questions)

        // Agent resumes phone control after user answers, then completes naturally.
        monitor.during(auth, PhoneUiAction.Tap(x = 500, y = 900)) {}
        assertEquals(PhoneDeed.TAPPING, monitor.deed)
        replies.send(Reply.Answer(id = 7L, text = "All done!"))
        runCurrent()
        assertNull(monitor.control.value)
        assertEquals(1, finished.size)
        assertEquals("Compare followers", finished.single().promptText)
        assertEquals("All done!", finished.single().answerMarkdown)
    }

    @Test
    fun aFinishedTurnHasTheWidgetsSinceTheLastReset() = runTest {
        fun widget(id: String) = WidgetSpec(id = id, kind = "map", title = id)
        val replies = Channel<Reply>(Channel.UNLIMITED)
        val finished = mutableListOf<FinishedTurnSummary>()
        val monitor = PhoneControlMonitor(
            scope = backgroundScope,
            follow = { replies.consumeAsFlow() },
            cancelTurn = { Result.success(Unit) },
            onControlFinished = { finished += it },
        )
        monitor.during(auth, PhoneUiAction.CaptureTree()) {}
        replies.send(
            Reply.ThreadSnapshot(
                conversationId = 3L,
                turnId = 7L,
                status = ThreadRunState.RUNNING,
                request = "Plan a route",
                textSoFar = "",
                widgets = listOf(widget("before")),
            ),
        )
        replies.send(Reply.Reset(id = 7L))
        replies.send(Reply.Widget(id = 7L, widget = widget("after")))
        replies.send(Reply.Answer(id = 7L, text = ""))
        runCurrent()
        assertEquals(listOf(widget("after")), finished.single().widgets)
    }

    @Test
    fun aFailedTurnKeepsItsWidgets() = runTest {
        val widget = WidgetSpec(id = "route", kind = "map", title = "Route")
        val replies = Channel<Reply>(Channel.UNLIMITED)
        val finished = mutableListOf<FinishedTurnSummary>()
        val monitor = PhoneControlMonitor(
            scope = backgroundScope,
            follow = { replies.consumeAsFlow() },
            cancelTurn = { Result.success(Unit) },
            onControlFinished = { finished += it },
        )
        monitor.during(auth, PhoneUiAction.CaptureTree()) {}
        replies.send(Reply.Widget(id = 7L, widget = widget))
        replies.send(Reply.Failed(id = 7L, reason = FailReason.TIMEOUT, message = "too slow"))
        runCurrent()
        assertEquals("too slow", finished.single().errorMessage)
        assertEquals(listOf(widget), finished.single().widgets)
    }

    @Test
    fun pulseSwipeSynchronizesRepeatingScrollCoordsWithZeroLookAhead() = runTest {
        val monitor = monitor { Channel<Reply>().consumeAsFlow() }
        monitor.pulseSwipe(auth, ScreenPoint(540f, 1800f), ScreenPoint(540f, 700f), 240)
        val ctrl = monitor.control.value
        assertEquals(PhoneDeed.SCROLLING, ctrl?.deed)
        assertEquals(ScrollDirection.DOWN, ctrl?.direction)
        assertEquals(ScreenPoint(540f, 1800f), ctrl?.target)
        assertEquals(ScreenPoint(540f, 700f), ctrl?.end)
        assertEquals(240, ctrl?.fingerMs)
        assertEquals(0, ctrl?.lookAheadMs)
        assertEquals(true, ctrl?.isExecuting)
    }

    @Test
    fun pillAsideOffsetClearsTopTargetsWithGuaranteedHeadroom() {
        val place = PillPlace(
            width = 1080f,
            displayHeight = 2400f,
            barsBottom = 132f,
            corner = 72f,
            density = 2.625f,
        )
        // Mid-screen target needs no dodge.
        assertEquals(0f, place.asideOffsetFor(listOf(Offset(540f, 1140f))))

        // Top search bar target under pill triggers downward dodge with >= TARGET_CLEARANCE.
        val searchY = 245f
        val offset = place.asideOffsetFor(listOf(Offset(540f, searchY)))
        assertTrue(offset >= PillPlace.MIN_ASIDE * place.density - 0.1f)
        assertTrue((place.pillTop + offset) - searchY >= PillPlace.TARGET_CLEARANCE * place.density - 0.1f)
    }

    @Test
    fun gesturePathAndPinchMapToDraggingAndZoomingDeeds() = runTest {
        val monitor = monitor { Channel<Reply>().consumeAsFlow() }
        val drag = PhoneUiAction.GesturePath(
            strokes = listOf(
                GestureStroke(
                    points = listOf(GesturePoint(300, 1400), GesturePoint(300, 600)),
                    holdStartMs = 600,
                    durationMs = 400,
                    holdEndMs = 200,
                ),
            ),
        )
        monitor.during(auth, drag) {
            val ctrl = monitor.control.value
            assertEquals(PhoneDeed.DRAGGING, ctrl?.deed)
            assertEquals(600, ctrl?.holdStartMs)
            assertEquals(400, ctrl?.fingerMs)
            assertEquals(200, ctrl?.holdEndMs)
            assertEquals(ScreenPoint(300f, 1400f), ctrl?.path?.first())
            assertEquals(ScreenPoint(300f, 600f), ctrl?.path?.last())
        }

        monitor.pulseGestureStroke(
            auth = auth,
            path = listOf(ScreenPoint(100f, 200f), ScreenPoint(400f, 200f), ScreenPoint(400f, 500f)),
            holdStartMs = 0,
            durationMs = 350,
            holdEndMs = 100,
        )
        val pulsed = monitor.control.value
        assertEquals(PhoneDeed.DRAGGING, pulsed?.deed)
        assertEquals(0, pulsed?.lookAheadMs)
        assertEquals(3, pulsed?.path?.size)
        assertEquals(100, pulsed?.holdEndMs)

        monitor.during(
            auth,
            PhoneUiAction.Pinch(x = 540, y = 1200, startDistance = 200, endDistance = 600, durationMs = 350),
        ) {
            val ctrl = monitor.control.value
            assertEquals(PhoneDeed.ZOOMING, ctrl?.deed)
            assertTrue((ctrl?.path?.size ?: 0) >= 2)
            assertTrue((ctrl?.secondaryPath?.size ?: 0) >= 2)
        }
    }
}
