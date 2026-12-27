package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.runtime.BroadcastFrameClock
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.geometry.Offset
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class MascotRestTest {

    @Test
    fun restsWhenNothingHappensAndWakesAtOnce() = runTest {
        val mascot = MascotState(this)
        val resting = launch { mascot.restWhenQuiet() }
        pass(5_900)
        assertFalse(mascot.isResting)
        pass(200)
        assertTrue(mascot.isResting)

        mascot.wake()
        assertFalse(mascot.isResting)
        pass(5_900)
        assertFalse(mascot.isResting)
        pass(200)
        assertTrue(mascot.isResting)

        mascot.touch(Offset(900f, 900f), isOnIt = false)
        pass(1)
        assertFalse(mascot.isResting)
        resting.cancel()
    }

    @Test
    fun anotherMoodWakesIt() = runTest {
        val mascot = MascotState(this)
        val resting = launch { mascot.restWhenQuiet() }
        pass(6_100)
        assertTrue(mascot.isResting)

        mascot.mood = Mood.RUEFUL
        pass(1)
        assertFalse(mascot.isResting)
        resting.cancel()
    }

    @Test
    fun isNotOffendedByNudges() = runTest {
        val mascot = MascotState(this)
        repeat(5) {
            mascot.nudge()
            pass(200)
            assertEquals(Mood.SURPRISED, mascot.face)
        }
        // The first poke after all of them is still only a surprise.
        mascot.touch(Offset.Zero, isOnIt = true)
        mascot.release()
        pass(1)
        assertEquals(Mood.SURPRISED, mascot.face)
        pass(3_000)
        assertEquals(Mood.CALM, mascot.face)
    }

    /** A hidden window has no frames, but its effects go on. */
    @Test
    fun standsStillWithoutFramesAndGoesOnWithThem() = runTest {
        val frames = BroadcastFrameClock()
        val mascot = MascotState(this)
        var turns = 0
        val drifting = launch(frames) { mascot.drift() }
        val looping = launch(frames) {
            while (true) {
                pause(120)
                turns++
            }
        }
        val before = mascot.shape
        pass(60_000)
        assertEquals(0, turns)
        assertEquals(before, mascot.shape)

        frames.sendFrame(0)
        pass(1)
        assertEquals(1, turns)
        assertNotEquals(before, mascot.shape)
        drifting.cancel()
        looping.cancel()
    }

    private fun TestScope.pass(millis: Long) {
        // What was written becomes known to a `snapshotFlow` only with this, which a frame does otherwise.
        Snapshot.sendApplyNotifications()
        runCurrent()
        advanceTimeBy(millis)
        runCurrent()
        Snapshot.sendApplyNotifications()
        runCurrent()
    }
}
