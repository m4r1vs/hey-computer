package io.github.m4r1vs.heycomputer.ui.main

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SetupBoardTest {

    @Test
    fun theFirstAnswersGoStraightToTheirGroups() {
        val board = board(SERVER to PASSED, MICROPHONE to OPEN, CLOCK to PASSED)

        assertEquals(listOf(MICROPHONE), board.open.ids())
        assertEquals(listOf(SERVER, CLOCK), board.passed.ids())
        assertTrue(board.confirmed.isEmpty())
    }

    @Test
    fun anOpenCheckIsConfirmedInItsPlaceBeforeItMoves() {
        val confirmed = board(SERVER to PASSED, MICROPHONE to OPEN, CLOCK to OPEN)
            .update(true, checks(SERVER to PASSED, MICROPHONE to PASSED, CLOCK to OPEN))

        assertEquals(listOf(MICROPHONE, CLOCK), confirmed.open.ids())
        assertEquals(setOf(MICROPHONE), confirmed.confirmed)
        assertEquals("2 things left", confirmed.text())

        val settled = confirmed.settle(MICROPHONE)
        assertEquals(listOf(CLOCK), settled.open.ids())
        assertEquals(listOf(MICROPHONE, SERVER), settled.passed.ids())
        assertEquals("1 thing left", settled.text())
    }

    @Test
    fun aConfirmedCheckThatOpensAgainStays() {
        val open = checks(SERVER to PASSED, MICROPHONE to OPEN)
        val board = SetupBoard().update(true, open)
            .update(true, checks(SERVER to PASSED, MICROPHONE to PASSED))
            .update(true, open)

        assertTrue(board.confirmed.isEmpty())
        assertEquals(board, board.settle(MICROPHONE))
    }

    @Test
    fun finishedChecksKeepTheirOrder() {
        val all = checks(SERVER to PASSED, MICROPHONE to PASSED, CLOCK to PASSED)
        val board = board(SERVER to PASSED, MICROPHONE to PASSED, CLOCK to OPEN)
            .update(true, all).settle(CLOCK).update(true, all)

        assertEquals(listOf(CLOCK, SERVER, MICROPHONE), board.passed.ids())
    }

    @Test
    fun aShortReconnectMovesNothing() {
        val ready = board(SERVER to PASSED, CLOCK to PASSED)
        val reconnecting = ready.update(true, checks(SERVER to CHECKING, CLOCK to PASSED))

        assertTrue(reconnecting.isReady)
        assertEquals("All set", reconnecting.text())

        val offline = reconnecting.update(true, checks(SERVER to OPEN, CLOCK to PASSED))
        assertEquals(listOf(SERVER), offline.open.ids())
        assertEquals("Computer cannot be reached from here right now", offline.headline().line)

        // Trying again does not make it fine.
        val retrying = offline.update(true, checks(SERVER to CHECKING, CLOCK to PASSED))
        assertEquals(listOf(SERVER), retrying.open.ids())
        assertTrue(retrying.confirmed.isEmpty())
    }

    @Test
    fun aCheckWithoutAnyAnswerIsNeitherOpenNorDone() {
        val board = board(SERVER to CHECKING, CLOCK to PASSED)

        assertEquals(listOf(CLOCK), board.passed.ids())
        assertFalse(board.isReady)
        assertEquals("Checking…", board.text())
        assertTrue(board.update(true, checks(SERVER to PASSED, CLOCK to PASSED)).isReady)
    }

    @Test
    fun withoutAnEnrollmentThereIsOnlyThePairing() {
        val board = board(SERVER to PASSED, CLOCK to OPEN).update(false, checks(SERVER to OPEN))

        assertEquals(SetupBoard(), board)
        assertFalse(board.isReady)
        assertEquals("Pair this phone", board.text())
        assertEquals("Pair this phone again", board.headline(isRevoked = true).words)
    }

    @Test
    fun aCheckThatIsGoneLeavesTheBoard() {
        val board = board(SERVER to PASSED, MICROPHONE to OPEN, CLOCK to PASSED).update(true, checks(SERVER to PASSED))

        assertTrue(board.open.isEmpty())
        assertEquals(listOf(SERVER), board.passed.ids())
    }

    @Test
    fun aReadyPhoneSaysThatTheKillSwitchIsOff() {
        val board = board(CLOCK to PASSED)
        assertEquals("Remote phone control is off", board.headline(isRemoteAllowed = false).line)
        assertEquals("All set", board.headline(isRemoteAllowed = false).words)
    }

    @Test
    fun boldMeansThatItNeedsYou() {
        assertTrue(SetupBoard().headline().needsYou)
        assertTrue(board(CLOCK to OPEN).headline().needsYou)
        assertFalse(board(CLOCK to PASSED).headline().needsYou)
    }

    private fun board(vararg results: Pair<SetupCheckId, CheckResult>) = SetupBoard().update(true, checks(*results))

    private fun checks(vararg results: Pair<SetupCheckId, CheckResult>) =
        results.map { (id, result) -> SetupCheck(id, result, status = result.name) }

    private fun List<SetupCheck>.ids() = map { it.id }

    private fun SetupBoard.text() = headline().run { "${count ?: ""}$words" }

    private companion object {
        val SERVER = SetupCheckId.SERVER
        val MICROPHONE = SetupCheckId.MICROPHONE
        val CLOCK = SetupCheckId.CLOCK
        val PASSED = CheckResult.PASSED
        val OPEN = CheckResult.OPEN
        val CHECKING = CheckResult.CHECKING
    }
}
