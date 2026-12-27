package io.github.m4r1vs.heycomputer.ui.overlay

import kotlin.math.abs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class OrbGestureMathTest {

    private val screenWidth = 360f
    private val density = 1f
    // Orb rests 50dp inward from the right screen edge.
    private val startX = 310f
    private val startY = 400f

    @Test
    fun tapWithinSlopOpensTyping() {
        val tracker = OrbGestureTracker()
        val down = tracker.onDown(startX, startY, timeMs = 100L, screenWidthPx = screenWidth, density = density)
        assertTrue(down.isTouching)
        assertEquals(OrbGestureDirection.UNDECIDED, down.direction)

        val (moveSnap, moveResult) = tracker.onMove(startX + 5f, startY + 6f, timeMs = 130L, itemCount = 4)
        assertEquals(OrbGestureDirection.UNDECIDED, moveSnap.direction)
        assertEquals(OrbGestureResult.None, moveResult)

        val result = tracker.onUp(startX + 6f, startY + 5f, timeMs = 160L, itemCount = 4)
        assertEquals(OrbGestureResult.TapOpenTyping, result)
    }

    @Test
    fun swipeDownBelowThresholdAndLowVelocityCancelsCleanly() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)

        val (snap1, res1) = tracker.onMove(startX, startY + 20f, timeMs = 150L, itemCount = 4)
        assertEquals(OrbGestureDirection.DOWN, snap1.direction)
        assertFalse(snap1.downCommitted)
        assertEquals(OrbGestureResult.None, res1)

        val (snap2, res2) = tracker.onMove(startX, startY + 35f, timeMs = 350L, itemCount = 4)
        assertFalse(snap2.downCommitted)
        assertTrue(snap2.downProgress in 0.6f..0.75f)
        assertEquals(OrbGestureResult.None, res2)

        val upResult = tracker.onUp(startX, startY + 35f, timeMs = 450L, itemCount = 4)
        assertEquals(OrbGestureResult.None, upResult)
    }

    @Test
    fun swipeDownPastCommitThresholdPreservesOffsetAndVelocity() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX, startY + 25f, timeMs = 40L, itemCount = 4)

        val (committedSnap, moveRes) = tracker.onMove(startX, startY + 55f, timeMs = 80L, itemCount = 4)
        assertEquals(OrbGestureDirection.DOWN, committedSnap.direction)
        assertTrue(committedSnap.downCommitted)
        assertTrue(committedSnap.downProgress >= 1f)
        assertEquals(OrbGestureResult.None, moveRes)

        tracker.onMove(startX, startY + 70f, timeMs = 100L, itemCount = 4)
        val result = tracker.onUp(startX, startY + 70f, timeMs = 100L, itemCount = 4)

        assertTrue("expected SwipeDownOpenTyping, got $result", result is OrbGestureResult.SwipeDownOpenTyping)
        val swipe = result as OrbGestureResult.SwipeDownOpenTyping
        assertEquals(70f, swipe.visualOffsetY, 0.01f)
        assertEquals(750f, swipe.velocityYPxPerSec, 1f)
    }

    @Test
    fun swipeDownQuickFlickOpensTypingBeforeCommitThreshold() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX, startY + 12f, timeMs = 15L, itemCount = 4)

        val (snap, moveRes) = tracker.onMove(startX, startY + 25f, timeMs = 30L, itemCount = 4)
        assertEquals(OrbGestureDirection.DOWN, snap.direction)
        assertFalse(snap.downCommitted)
        assertEquals(OrbGestureResult.None, moveRes)

        val result = tracker.onUp(startX, startY + 25f, timeMs = 30L, itemCount = 4)
        assertTrue("expected SwipeDownOpenTyping, got $result", result is OrbGestureResult.SwipeDownOpenTyping)
        val swipe = result as OrbGestureResult.SwipeDownOpenTyping
        assertEquals(25f, swipe.visualOffsetY, 0.01f)
        assertTrue("expected flick velocity >= 550, got ${swipe.velocityYPxPerSec}", swipe.velocityYPxPerSec >= 550f)
    }

    @Test
    fun swipeDownHysteresisHoldsCommitUntilPulledAboveReleaseThreshold() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)

        val (crossed, _) = tracker.onMove(startX, startY + 56f, timeMs = 80L, itemCount = 4)
        assertTrue(crossed.downCommitted)

        // Pulling back to 45dp stays above downReleaseHysteresisDp (40dp), so commit holds.
        val (held, _) = tracker.onMove(startX, startY + 45f, timeMs = 160L, itemCount = 4)
        assertTrue(held.downCommitted)

        // Releasing from inside the hysteresis band still commits.
        val commitResult = tracker.onUp(startX, startY + 45f, timeMs = 240L, itemCount = 4)
        assertTrue(commitResult is OrbGestureResult.SwipeDownOpenTyping)

        // Start a second gesture and pull all the way back to 30dp (< 40dp) to uncommit.
        tracker.onDown(startX, startY, timeMs = 1000L, screenWidthPx = screenWidth, density = density)
        assertTrue(tracker.onMove(startX, startY + 56f, timeMs = 1080L, itemCount = 4).first.downCommitted)
        assertTrue(tracker.onMove(startX, startY + 45f, timeMs = 1160L, itemCount = 4).first.downCommitted)

        val (uncommitted, _) = tracker.onMove(startX, startY + 30f, timeMs = 1240L, itemCount = 4)
        assertFalse(uncommitted.downCommitted)

        val cancelResult = tracker.onUp(startX, startY + 30f, timeMs = 1320L, itemCount = 4)
        assertEquals(OrbGestureResult.None, cancelResult)
    }

    @Test
    fun swipeDownDeepPullAutoCommitsDuringMoveAndSubsequentUpReturnsNone() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        assertEquals(OrbGestureResult.None, tracker.onMove(startX, startY + 60f, timeMs = 50L, itemCount = 4).second)
        assertEquals(OrbGestureResult.None, tracker.onMove(startX, startY + 110f, timeMs = 100L, itemCount = 4).second)

        val (snap, autoResult) = tracker.onMove(startX, startY + 140f, timeMs = 150L, itemCount = 4)
        assertTrue("expected SwipeDownOpenTyping, got $autoResult", autoResult is OrbGestureResult.SwipeDownOpenTyping)
        assertTrue(snap.downCommitted)
        assertFalse(snap.isTouching)
        assertTrue(snap.dragOffset.y > 52f && snap.dragOffset.y < tracker.config.downRubberLimitDp)

        val swipe = autoResult as OrbGestureResult.SwipeDownOpenTyping
        assertEquals(snap.dragOffset.y, swipe.visualOffsetY, 0.01f)
        assertEquals(600f, swipe.velocityYPxPerSec, 1f)

        // Trailing moves and lift-off after auto-commit must be ignored.
        assertEquals(OrbGestureResult.None, tracker.onMove(startX, startY + 160f, timeMs = 180L, itemCount = 4).second)
        assertEquals(OrbGestureResult.None, tracker.onUp(startX, startY + 160f, timeMs = 200L, itemCount = 4))
    }

    @Test
    fun swipeLeftQuickReleaseOpensConversations() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)

        val (midSnap, _) = tracker.onMove(startX - 25f, startY, timeMs = 45L, itemCount = 4)
        assertEquals(OrbGestureDirection.LEFT, midSnap.direction)
        assertFalse(midSnap.pickerEngaged)

        val (engagedSnap, _) = tracker.onMove(startX - 45f, startY, timeMs = 90L, itemCount = 4)
        assertTrue(engagedSnap.pickerEngaged)
        assertFalse(engagedSnap.inCancelZone)

        val result = tracker.onUp(startX - 45f, startY, timeMs = 90L, itemCount = 4)
        assertEquals(OrbGestureResult.QuickFlickOpenConversations, result)
    }

    @Test
    fun swipeLeftHighVelocityFlickBeforePickerEngageOpensConversations() {
        val tracker = OrbGestureTracker()

        // Fast short flick released at 30dp (< 40dp picker engage threshold).
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        val (snap1, _) = tracker.onMove(startX - 30f, startY, timeMs = 30L, itemCount = 4)
        assertEquals(OrbGestureDirection.LEFT, snap1.direction)
        assertFalse(snap1.pickerEngaged)
        assertEquals(
            OrbGestureResult.QuickFlickOpenConversations,
            tracker.onUp(startX - 30f, startY, timeMs = 30L, itemCount = 4),
        )

        // High-velocity flick after holding past leftQuickFlickMaxDurationMs (260ms).
        tracker.onDown(startX, startY, timeMs = 1000L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX - 2f, startY, timeMs = 1280L, itemCount = 4)
        val (snap2, _) = tracker.onMove(startX - 30f, startY, timeMs = 1310L, itemCount = 4)
        assertFalse(snap2.pickerEngaged)
        assertEquals(
            OrbGestureResult.QuickFlickOpenConversations,
            tracker.onUp(startX - 30f, startY, timeMs = 1310L, itemCount = 4),
        )
    }

    @Test
    fun swipeLeftAndHoldWithoutScrubSelectsFirstConversation() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)

        val (engaged, _) = tracker.onMove(startX - 45f, startY, timeMs = 120L, itemCount = 4)
        assertTrue(engaged.pickerEngaged)
        assertEquals(PickerTarget.Item(0), engaged.pickerTarget)

        val (held, _) = tracker.onMove(startX - 45f, startY, timeMs = 340L, itemCount = 4)
        assertEquals(PickerTarget.Item(0), held.pickerTarget)

        val result = tracker.onUp(startX - 45f, startY, timeMs = 340L, itemCount = 4)
        assertEquals(OrbGestureResult.PickerSelectConversation(0), result)

        // Holding motionless with no intermediate move events before lift must also decay velocity.
        tracker.onDown(startX, startY, timeMs = 1000L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX - 45f, startY, timeMs = 1040L, itemCount = 4)
        assertEquals(
            OrbGestureResult.PickerSelectConversation(0),
            tracker.onUp(startX - 45f, startY, timeMs = 1360L, itemCount = 4),
        )
    }

    @Test
    fun swipeLeftAndHoldScrubDownThroughItemsVerifiesBoundaryHysteresis() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)

        // Engage picker at anchorY = startY (400f).
        val (engaged, _) = tracker.onMove(startX - 50f, startY, timeMs = 120L, itemCount = 4)
        assertTrue(engaged.pickerEngaged)
        assertEquals(PickerTarget.Item(0), engaged.pickerTarget)

        // Nominal 0->1 boundary is 44dp; deadband holds Item(0) until 44 + 7 = 51dp.
        assertEquals(PickerTarget.Item(0), tracker.onMove(startX - 50f, startY + 44f, timeMs = 180L, itemCount = 4).first.pickerTarget)
        assertEquals(PickerTarget.Item(0), tracker.onMove(startX - 50f, startY + 50f, timeMs = 210L, itemCount = 4).first.pickerTarget)
        assertEquals(PickerTarget.Item(1), tracker.onMove(startX - 50f, startY + 52f, timeMs = 240L, itemCount = 4).first.pickerTarget)

        // Jitter back above 44dp stays on Item(1) until below 44 - 7 = 37dp.
        assertEquals(PickerTarget.Item(1), tracker.onMove(startX - 50f, startY + 40f, timeMs = 270L, itemCount = 4).first.pickerTarget)

        // Advance to Item(2) past 88 + 7 = 95dp.
        assertEquals(PickerTarget.Item(1), tracker.onMove(startX - 50f, startY + 94f, timeMs = 300L, itemCount = 4).first.pickerTarget)
        assertEquals(PickerTarget.Item(2), tracker.onMove(startX - 50f, startY + 96f, timeMs = 330L, itemCount = 4).first.pickerTarget)

        // Advance to Item(3) past 132 + 7 = 139dp and verify jitter at 126dp (>= 132 - 7) holds Item(3).
        assertEquals(PickerTarget.Item(2), tracker.onMove(startX - 50f, startY + 138f, timeMs = 360L, itemCount = 4).first.pickerTarget)
        assertEquals(PickerTarget.Item(3), tracker.onMove(startX - 50f, startY + 140f, timeMs = 390L, itemCount = 4).first.pickerTarget)
        assertEquals(PickerTarget.Item(3), tracker.onMove(startX - 50f, startY + 126f, timeMs = 420L, itemCount = 4).first.pickerTarget)

        val result = tracker.onUp(startX - 50f, startY + 145f, timeMs = 450L, itemCount = 4)
        assertEquals(OrbGestureResult.PickerSelectConversation(3), result)
    }

    @Test
    fun swipeLeftAndHoldScrubUpClampsToFirstConversation() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX - 50f, startY, timeMs = 120L, itemCount = 4)

        // Scrubbing upward past the anchor clamps cleanly to Item(0).
        assertEquals(PickerTarget.Item(0), tracker.onMove(startX - 50f, startY - 40f, timeMs = 220L, itemCount = 4).first.pickerTarget)
        assertEquals(PickerTarget.Item(0), tracker.onMove(startX - 50f, startY - 120f, timeMs = 300L, itemCount = 4).first.pickerTarget)

        val result = tracker.onUp(startX - 50f, startY - 120f, timeMs = 340L, itemCount = 4)
        assertEquals(OrbGestureResult.PickerSelectConversation(0), result)
    }

    @Test
    fun swipeLeftAndHoldScrubDownPastLastItemSelectsSearchConversationsWithHysteresis() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX - 50f, startY, timeMs = 120L, itemCount = 4)

        // Advance to Item(3) first (past 132 + 7 = 139dp).
        assertEquals(
            PickerTarget.Item(3),
            tracker.onMove(startX - 50f, startY + 145f, timeMs = 220L, itemCount = 4).first.pickerTarget,
        )

        // Nominal Item(3)->SearchConversations boundary is 4*44 = 176dp; deadband holds until 183dp.
        assertEquals(
            PickerTarget.Item(3),
            tracker.onMove(startX - 50f, startY + 182f, timeMs = 260L, itemCount = 4).first.pickerTarget,
        )
        assertEquals(
            PickerTarget.SearchConversations,
            tracker.onMove(startX - 50f, startY + 183f, timeMs = 300L, itemCount = 4).first.pickerTarget,
        )

        // Upward jitter to 170dp (still >= 176 - 7 = 169dp) holds SearchConversations.
        assertEquals(
            PickerTarget.SearchConversations,
            tracker.onMove(startX - 50f, startY + 170f, timeMs = 340L, itemCount = 4).first.pickerTarget,
        )

        // Scrubbing further upward past 169dp returns to Item(3), then scrubbing down re-enters Search.
        assertEquals(
            PickerTarget.Item(3),
            tracker.onMove(startX - 50f, startY + 168f, timeMs = 380L, itemCount = 4).first.pickerTarget,
        )
        assertEquals(
            PickerTarget.SearchConversations,
            tracker.onMove(startX - 50f, startY + 190f, timeMs = 420L, itemCount = 4).first.pickerTarget,
        )

        val result = tracker.onUp(startX - 50f, startY + 190f, timeMs = 460L, itemCount = 4)
        assertEquals(OrbGestureResult.PickerSelectSearchConversations, result)
    }

    @Test
    fun swipeLeftFastWithVerticalScrubSelectsConversationInsteadOfQuickFlick() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX - 50f, startY, timeMs = 60L, itemCount = 4)

        // Scrub vertically by 55dp (> 28dp) well within the 260ms quick-flick window.
        val (scrubSnap, _) = tracker.onMove(startX - 55f, startY + 55f, timeMs = 160L, itemCount = 4)
        assertEquals(PickerTarget.Item(1), scrubSnap.pickerTarget)
        assertEquals(55f, scrubSnap.scrubOffsetY, 0.01f)

        val result = tracker.onUp(startX - 55f, startY + 55f, timeMs = 220L, itemCount = 4)
        assertEquals(OrbGestureResult.PickerSelectConversation(1), result)

        // Scrubbing down > 28dp then returning to Item(0) within 240ms must still suppress quick flick.
        tracker.onDown(startX, startY, timeMs = 1000L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX - 50f, startY, timeMs = 1050L, itemCount = 4)
        tracker.onMove(startX - 50f, startY + 35f, timeMs = 1130L, itemCount = 4)
        tracker.onMove(startX - 50f, startY, timeMs = 1200L, itemCount = 4)
        assertEquals(
            OrbGestureResult.PickerSelectConversation(0),
            tracker.onUp(startX - 50f, startY, timeMs = 1230L, itemCount = 4),
        )
    }

    @Test
    fun swipeLeftSlideBackToRightEdgeEntersCancelZoneWithHysteresisAndCancelsOnRelease() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        // Engage the picker past the 40dp leftward commit threshold first.
        tracker.onMove(startX - 50f, startY, timeMs = 80L, itemCount = 4)

        // Normal scrub lane: distFromRightEdge = 60dp (> 20 + 26 = 46dp) has zero cancel retraction.
        val (openSnap, _) = tracker.onMove(300f, startY, timeMs = 120L, itemCount = 4)
        assertTrue(openSnap.pickerEngaged)
        assertFalse(openSnap.inCancelZone)
        assertEquals(0f, openSnap.cancelProgress, 0.01f)

        tracker.onMove(300f, startY + 55f, timeMs = 200L, itemCount = 4)

        // Halfway through ramp: distFromRightEdge = 20 + 13 = 33dp -> x = 327f.
        val (midRampSnap, _) = tracker.onMove(327f, startY + 55f, timeMs = 280L, itemCount = 4)
        assertFalse(midRampSnap.inCancelZone)
        assertEquals(0.5f, midRampSnap.cancelProgress, 0.01f)
        assertEquals(PickerTarget.Item(1), midRampSnap.pickerTarget)

        // Inside tight cancel edge zone: distFromRightEdge = 15dp <= 20dp -> x = 345f.
        val (cancelSnap, _) = tracker.onMove(345f, startY + 55f, timeMs = 340L, itemCount = 4)
        assertTrue(cancelSnap.inCancelZone)
        assertEquals(1f, cancelSnap.cancelProgress, 0.01f)
        assertEquals(PickerTarget.None, cancelSnap.pickerTarget)

        // Hysteresis holds cancel zone until pulled left past 20 + 12 = 32dp.
        val (stillCancelled, _) = tracker.onMove(332f, startY + 55f, timeMs = 360L, itemCount = 4)
        assertTrue(stillCancelled.inCancelZone)
        assertEquals(1f, stillCancelled.cancelProgress, 0.01f)
        assertEquals(PickerTarget.None, stillCancelled.pickerTarget)

        val (edgeOfExit, _) = tracker.onMove(328f, startY + 55f, timeMs = 380L, itemCount = 4)
        assertTrue(edgeOfExit.inCancelZone)

        val result = tracker.onUp(328f, startY + 55f, timeMs = 400L, itemCount = 4)
        assertEquals(OrbGestureResult.PickerCancelled, result)

        // Sliding back past the 32dp exit hysteresis threshold before release recovers item selection.
        tracker.onDown(startX, startY, timeMs = 1000L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX - 50f, startY, timeMs = 1080L, itemCount = 4)
        tracker.onMove(300f, startY, timeMs = 1100L, itemCount = 4)
        assertTrue(tracker.onMove(345f, startY + 55f, timeMs = 1200L, itemCount = 4).first.inCancelZone)
        assertTrue(tracker.onMove(330f, startY + 55f, timeMs = 1260L, itemCount = 4).first.inCancelZone)

        val (justExited, _) = tracker.onMove(327f, startY + 55f, timeMs = 1300L, itemCount = 4)
        assertFalse(justExited.inCancelZone)
        assertEquals(0.5f, justExited.cancelProgress, 0.01f)
        assertEquals(PickerTarget.Item(1), justExited.pickerTarget)

        val (recovered, _) = tracker.onMove(300f, startY + 55f, timeMs = 1320L, itemCount = 4)
        assertFalse(recovered.inCancelZone)
        assertEquals(0f, recovered.cancelProgress, 0.01f)
        assertEquals(PickerTarget.Item(1), recovered.pickerTarget)
        assertEquals(
            OrbGestureResult.PickerSelectConversation(1),
            tracker.onUp(300f, startY + 55f, timeMs = 1350L, itemCount = 4),
        )
    }

    @Test
    fun swipeLeftWithZeroItemsSupportsQuickFlickSearchSelectionAndCancel() {
        val tracker = OrbGestureTracker()

        // Quick flick with zero items still opens default conversations view.
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        val (flickSnap, _) = tracker.onMove(startX - 45f, startY, timeMs = 80L, itemCount = 0)
        assertTrue(flickSnap.pickerEngaged)
        assertEquals(PickerTarget.SearchConversations, flickSnap.pickerTarget)
        assertEquals(
            OrbGestureResult.QuickFlickOpenConversations,
            tracker.onUp(startX - 45f, startY, timeMs = 80L, itemCount = 0),
        )

        // Hold with zero items focuses SearchConversations and selects it on release.
        tracker.onDown(startX, startY, timeMs = 1000L, screenWidthPx = screenWidth, density = density)
        val (holdSnap, _) = tracker.onMove(startX - 50f, startY, timeMs = 1120L, itemCount = 0)
        assertEquals(PickerTarget.SearchConversations, holdSnap.pickerTarget)
        assertEquals(
            PickerTarget.SearchConversations,
            tracker.onMove(startX - 50f, startY + 60f, timeMs = 1320L, itemCount = 0).first.pickerTarget,
        )
        assertEquals(
            OrbGestureResult.PickerSelectSearchConversations,
            tracker.onUp(startX - 50f, startY + 60f, timeMs = 1340L, itemCount = 0),
        )

        // Pushing into the right cancel edge with zero items still cancels cleanly.
        tracker.onDown(startX, startY, timeMs = 2000L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX - 50f, startY, timeMs = 2120L, itemCount = 0)
        val (cancelSnap, _) = tracker.onMove(345f, startY, timeMs = 2320L, itemCount = 0)
        assertTrue(cancelSnap.inCancelZone)
        assertEquals(PickerTarget.None, cancelSnap.pickerTarget)
        assertEquals(
            OrbGestureResult.PickerCancelled,
            tracker.onUp(345f, startY, timeMs = 2340L, itemCount = 0),
        )
    }

    @Test
    fun swipeUpResolvesToOtherAndNeverCommits() {
        val tracker = OrbGestureTracker()

        // Swipe up.
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        val (upSnap, upMoveRes) = tracker.onMove(startX, startY - 60f, timeMs = 60L, itemCount = 4)
        assertEquals(OrbGestureDirection.OTHER, upSnap.direction)
        assertFalse(upSnap.downCommitted)
        assertFalse(upSnap.pickerEngaged)
        assertTrue(upSnap.dragOffset.y < 0f && abs(upSnap.dragOffset.y) < 60f)
        assertEquals(OrbGestureResult.None, upMoveRes)
        assertEquals(OrbGestureResult.None, tracker.onUp(startX, startY - 60f, timeMs = 60L, itemCount = 4))
    }

    @Test
    fun swipeRightPushesItBackIntoTheEdge() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)

        val (early, _) = tracker.onMove(startX + 20f, startY, timeMs = 200L, itemCount = 4)
        assertEquals(OrbGestureDirection.RIGHT, early.direction)
        assertFalse(early.rightCommitted)
        assertEquals(20f, early.dragOffset.x, 0.01f)

        val (far, moveResult) = tracker.onMove(startX + 30f, startY, timeMs = 400L, itemCount = 4)
        assertTrue(far.rightCommitted)
        assertFalse(far.downCommitted)
        assertFalse(far.pickerEngaged)
        assertEquals(OrbGestureResult.None, moveResult)
        assertEquals(OrbGestureResult.PushedBack, tracker.onUp(startX + 30f, startY, timeMs = 600L, itemCount = 4))
    }

    @Test
    fun swipeRightCanBeTakenBack() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        assertTrue(tracker.onMove(startX + 30f, startY, timeMs = 300L, itemCount = 4).first.rightCommitted)
        // A little less is still far enough, so that it does not flicker.
        assertTrue(tracker.onMove(startX + 20f, startY, timeMs = 500L, itemCount = 4).first.rightCommitted)
        assertFalse(tracker.onMove(startX + 8f, startY, timeMs = 700L, itemCount = 4).first.rightCommitted)
        assertEquals(OrbGestureResult.None, tracker.onUp(startX + 8f, startY, timeMs = 900L, itemCount = 4))
    }

    @Test
    fun aQuickFlickToTheRightIsEnough() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX + 10f, startY, timeMs = 10L, itemCount = 4)
        assertEquals(OrbGestureResult.PushedBack, tracker.onUp(startX + 20f, startY, timeMs = 20L, itemCount = 4))
    }

    @Test
    fun aSwipeDownThatDriftsToTheRightNeverCloses() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        val (down, _) = tracker.onMove(startX + 38f, startY + 40f, timeMs = 60L, itemCount = 4)
        assertEquals(OrbGestureDirection.DOWN, down.direction)
        val other = OrbGestureTracker()
        other.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        assertEquals(
            OrbGestureDirection.OTHER,
            other.onMove(startX + 44f, startY - 40f, timeMs = 60L, itemCount = 4).first.direction,
        )
        assertEquals(OrbGestureResult.None, other.onUp(startX + 44f, startY - 40f, timeMs = 80L, itemCount = 4))
    }

    @Test
    fun swipeLeftSlowShortPullBeforeEngageSnapsBackToNone() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        val (snap, _) = tracker.onMove(startX - 30f, startY, timeMs = 350L, itemCount = 4)
        assertEquals(OrbGestureDirection.LEFT, snap.direction)
        assertFalse(snap.pickerEngaged)
        assertEquals(OrbGestureResult.None, tracker.onUp(startX - 30f, startY, timeMs = 400L, itemCount = 4))
    }

    @Test
    fun swipeDownReversedUpwardGivesDampedNegativeOffset() {
        val tracker = OrbGestureTracker()
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX, startY + 20f, timeMs = 40L, itemCount = 4)

        val (snap, _) = tracker.onMove(startX, startY - 20f, timeMs = 120L, itemCount = 4)
        assertEquals(OrbGestureDirection.DOWN, snap.direction)
        assertEquals(-3.6f, snap.dragOffset.y, 0.01f)
        assertEquals(0f, snap.downProgress, 0.001f)
        assertFalse(snap.downCommitted)
        assertEquals(OrbGestureResult.None, tracker.onUp(startX, startY - 20f, timeMs = 160L, itemCount = 4))
    }

    @Test
    fun onCancelReportsPickerCancelledOnlyWhenEngagedAndResetsTracker() {
        val tracker = OrbGestureTracker()

        // Cancel while picker is engaged.
        tracker.onDown(startX, startY, timeMs = 0L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX - 50f, startY, timeMs = 100L, itemCount = 4)
        assertEquals(OrbGestureResult.PickerCancelled, tracker.onCancel())
        assertEquals(OrbGestureResult.None, tracker.onCancel())
        assertEquals(OrbGestureResult.None, tracker.onUp(startX - 50f, startY, timeMs = 120L, itemCount = 4))

        // Cancel during a downward drag returns None.
        tracker.onDown(startX, startY, timeMs = 500L, screenWidthPx = screenWidth, density = density)
        tracker.onMove(startX, startY + 60f, timeMs = 560L, itemCount = 4)
        assertEquals(OrbGestureResult.None, tracker.onCancel())

        // Reusing the tracker starts a fresh gesture cleanly.
        tracker.onDown(startX, startY, timeMs = 1000L, screenWidthPx = screenWidth, density = density)
        assertEquals(OrbGestureResult.TapOpenTyping, tracker.onUp(startX, startY, timeMs = 1040L, itemCount = 4))
    }

    @Test
    fun highDensityAndLargeDuplicateTimestampsScaleAndComputeVelocityAccurately() {
        val tracker = OrbGestureTracker()
        val hiDensity = 3f
        val hiWidth = 1080f
        val hiX = 930f
        val hiY = 1200f
        val t0 = 1_770_000_000_000L

        tracker.onDown(hiX, hiY, timeMs = t0, screenWidthPx = hiWidth, density = hiDensity)
        val (mid, _) = tracker.onMove(hiX, hiY + 78f, timeMs = t0 + 40L, itemCount = 4)
        assertFalse(mid.downCommitted)

        // Duplicate 0-dt event must not corrupt velocity with NaN or Infinity.
        tracker.onMove(hiX, hiY + 78f, timeMs = t0 + 40L, itemCount = 4)

        val (committed, _) = tracker.onMove(hiX, hiY + 156f, timeMs = t0 + 80L, itemCount = 4)
        assertTrue(committed.downCommitted)

        val result = tracker.onUp(hiX, hiY + 156f, timeMs = t0 + 80L, itemCount = 4)
        assertTrue(result is OrbGestureResult.SwipeDownOpenTyping)
        val swipe = result as OrbGestureResult.SwipeDownOpenTyping
        assertEquals(156f, swipe.visualOffsetY, 0.01f)
        assertEquals(1950f, swipe.velocityYPxPerSec, 1f)
    }

    @Test
    fun rubberBandIsLinearNearZeroSymmetricMonotonicAndBounded() {
        val limit = 148f
        assertEquals(0f, rubberBand(0f, limit), 0f)
        assertEquals(52f, rubberBand(52f, limit), 1e-4f)
        assertEquals(-52f, rubberBand(-52f, limit), 1e-4f)

        val samples = listOf(0f, 20f, 52f, 81.4f, 100f, 148f, 300f, 1000f, 10_000f)
        var prev = -1f
        for (d in samples) {
            val y = rubberBand(d, limit)
            assertTrue("expected monotonic increase at d=$d (prev=$prev, y=$y)", y > prev)
            assertTrue("expected y < limit at d=$d (y=$y)", y < limit)
            assertEquals(-y, rubberBand(-d, limit), 1e-5f)
            prev = y
        }

        assertEquals(0f, rubberBand(50f, 0f), 0f)
        assertEquals(0f, rubberBand(50f, -10f), 0f)
        assertEquals(0f, rubberBand(Float.NaN, limit), 0f)
        assertEquals(limit, rubberBand(Float.POSITIVE_INFINITY, limit), 0f)
        assertEquals(-limit, rubberBand(Float.NEGATIVE_INFINITY, limit), 0f)
    }

    @Test
    fun teardropScalePreservesVolumeAndClampsBounds() {
        assertEquals(Vec2(1f, 1f), teardropScale(0f))
        assertEquals(Vec2(1f, 1f), teardropScale(-0.5f))
        assertEquals(Vec2(1f, 1f), teardropScale(Float.NaN))

        val atFull = teardropScale(1f)
        assertEquals(1.22f, atFull.y, 1e-4f)
        assertTrue(atFull.x < 1f)
        assertEquals(1f, atFull.x * atFull.x * atFull.y, 1e-4f)

        val atDeep = teardropScale(1.5f)
        assertEquals(1.33f, atDeep.y, 1e-4f)
        assertEquals(1f, atDeep.x * atDeep.x * atDeep.y, 1e-4f)
        assertEquals(atDeep, teardropScale(5f))
    }

    @Test
    fun resolvePickerTargetAppliesHysteresisInBothDirections() {
        val step = 44f
        val hyst = 7f

        // Moving down from Item(1) across 2*step = 88 requires >= 95.
        assertEquals(
            PickerTarget.Item(1),
            resolvePickerTarget(94f, 4, false, PickerTarget.Item(1), step, hyst),
        )
        assertEquals(
            PickerTarget.Item(2),
            resolvePickerTarget(95f, 4, false, PickerTarget.Item(1), step, hyst),
        )

        // Moving back up from Item(2) across 2*step = 88 requires < 81.
        assertEquals(
            PickerTarget.Item(2),
            resolvePickerTarget(81f, 4, false, PickerTarget.Item(2), step, hyst),
        )
        assertEquals(
            PickerTarget.Item(1),
            resolvePickerTarget(80.9f, 4, false, PickerTarget.Item(2), step, hyst),
        )

        // Crossing into bottom SearchConversations slot (4*step = 176) requires >= 183.
        assertEquals(
            PickerTarget.Item(3),
            resolvePickerTarget(182.9f, 4, false, PickerTarget.Item(3), step, hyst),
        )
        assertEquals(
            PickerTarget.SearchConversations,
            resolvePickerTarget(183f, 4, false, PickerTarget.Item(3), step, hyst),
        )

        // Exiting SearchConversations back up to Item(3) requires < 169.
        assertEquals(
            PickerTarget.SearchConversations,
            resolvePickerTarget(169f, 4, false, PickerTarget.SearchConversations, step, hyst),
        )
        assertEquals(
            PickerTarget.Item(3),
            resolvePickerTarget(168.9f, 4, false, PickerTarget.SearchConversations, step, hyst),
        )

        // Upward scrub clamps cleanly to Item(0).
        assertEquals(
            PickerTarget.Item(0),
            resolvePickerTarget(-80f, 4, false, PickerTarget.Item(0), step, hyst),
        )
        assertEquals(
            PickerTarget.Item(0),
            resolvePickerTarget(-80f, 4, false, PickerTarget.None, step, hyst),
        )

        // Zero items always selects SearchConversations unless in cancel zone.
        assertEquals(
            PickerTarget.SearchConversations,
            resolvePickerTarget(0f, 0, false, PickerTarget.None, step, hyst),
        )
        assertEquals(
            PickerTarget.None,
            resolvePickerTarget(0f, 0, true, PickerTarget.SearchConversations, step, hyst),
        )

        // Cancel zone always overrides any scrub offset.
        assertEquals(
            PickerTarget.None,
            resolvePickerTarget(200f, 4, true, PickerTarget.SearchConversations, step, hyst),
        )
    }
}
