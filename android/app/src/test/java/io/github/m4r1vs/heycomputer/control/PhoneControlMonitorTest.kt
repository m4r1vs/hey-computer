package io.github.m4r1vs.heycomputer.control

import io.github.m4r1vs.heycomputer.wire.Actor
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.NodeExecAuth
import io.github.m4r1vs.heycomputer.wire.PhoneDeviceAction
import io.github.m4r1vs.heycomputer.wire.PhoneGlobalAction
import io.github.m4r1vs.heycomputer.wire.PhoneUiAction
import io.github.m4r1vs.heycomputer.wire.PhoneUiStep
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.ScrollDirection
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
        val monitor = monitor { Channel<Reply>().consumeAsFlow() }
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
    }
}
