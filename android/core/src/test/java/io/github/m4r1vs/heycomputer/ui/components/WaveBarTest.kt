package io.github.m4r1vs.heycomputer.ui.components

import io.github.m4r1vs.heycomputer.ui.components.WaveBar.Phase
import io.github.m4r1vs.heycomputer.ui.components.WaveBar.State
import kotlin.math.abs
import kotlin.random.Random
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WaveBarTest {
    private val bar = WaveBar(Random(5))

    /** Each picture, and how far the face goes from one to the next. */
    private fun run(seconds: Double, until: () -> Boolean = { false }) {
        var last = Triple(bar.x, bar.y, bar.isFaceSeen)
        repeat((seconds * 120).toInt()) {
            if (until()) return
            bar.advance(1.0 / 120)
            val now = Triple(bar.x, bar.y, bar.isFaceSeen)
            if (last.third && now.third) assertTrue("$last $now", abs(now.second - last.second) + abs(now.first - last.first) < 20)
            last = now
        }
    }

    @Test
    fun theFilesAreRead() {
        assertEquals(Mood.entries.toSet(), FaceLook.shared.moods.keys)
        assertEquals(0.74, TurnLook.shared.vessel.level, 0.0)
        assertEquals("#6741be", TurnLook.shared.needsYou.dark.fill)
    }

    @Test
    fun itGoesUnderForWorkAndComesBackForTheAnswer() {
        bar.become(State.THINKING)
        assertEquals(Phase.DIVE, bar.phase)
        run(1.5)
        assertEquals(Phase.UNDER, bar.phase)
        bar.step()
        run(1.0)
        assertEquals(Phase.UNDER, bar.phase)
        // A card comes up above the bar, and it lands on that.
        bar.lineAt(0.0, goal = 200.0)
        bar.become(State.ANSWER)
        run(0.3)
        bar.lineAt(200.0)
        run(1.5)
        assertEquals(Phase.SEAT, bar.phase)
        assertEquals(1, bar.nods)
        assertEquals(-200 - 0.27 * 52, bar.y, 0.1)
    }

    @Test
    fun anAnswerDuringTheDiveLetsItFinishTheJump() {
        bar.become(State.THINKING)
        run(0.2)
        bar.become(State.STOPPED)
        assertEquals(Phase.DIVE, bar.phase)
        run(3.0)
        assertEquals(Phase.SEAT, bar.phase)
    }

    @Test
    fun nothingIsDrawnAtRestNorWhileItListens() {
        for (state in listOf(State.ANSWER, State.LISTENING)) {
            bar.become(state)
            run(30.0) { bar.nextIn() == null }
            assertNull("$state", bar.nextIn())
        }
    }

    @Test
    fun withoutMotionTheFaceStays() {
        bar.reduce(true)
        bar.become(State.THINKING)
        assertEquals(Phase.SEAT, bar.phase)
        assertEquals(Mood.THINKING, bar.mood)
        assertNull(bar.nextIn())
    }

    @Test
    fun aTurnThatRanBeforeHasItUnderAlready() {
        bar.become(State.THINKING, isNew = false)
        assertEquals(Phase.UNDER, bar.phase)
    }
}
