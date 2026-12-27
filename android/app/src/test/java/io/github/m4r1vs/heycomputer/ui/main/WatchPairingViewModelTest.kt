package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.data.PairingLink
import io.github.m4r1vs.heycomputer.wear.ConnectedWatch
import io.github.m4r1vs.heycomputer.wear.WatchPairingTransport
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class WatchPairingViewModelTest {
    private class FakeTransport(
        var watchesResult: Result<List<ConnectedWatch>> = Result.success(
            listOf(ConnectedWatch("node-1", "Galaxy Watch7")),
        ),
        var sendResult: Result<Unit> = Result.success(Unit),
    ) : WatchPairingTransport {
        val sent = mutableListOf<Pair<String, PairingLink>>()

        override suspend fun connectedWatches(): Result<List<ConnectedWatch>> = watchesResult

        override suspend fun sendPairingLink(watchId: String, link: PairingLink): Result<Unit> {
            sent += watchId to link
            return sendResult
        }
    }

    @Test
    fun rejectsNonPairingCode() = runTest {
        val vm = WatchPairingViewModel(FakeTransport(), this)
        vm.open("https://example.com/not-pair")
        assertEquals(WatchPairingState.InvalidLink, vm.state.value)
    }

    @Test
    fun loadsConnectedWatchAndSendsPairingLink() = runTest {
        val transport = FakeTransport()
        val vm = WatchPairingViewModel(transport, this)
        val raw = "https://hc.example.com/pair#t=abcdefghijklmnopqrstuvwxyz123456"

        vm.open(raw)
        advanceUntilIdle()

        val ready = vm.state.value as WatchPairingState.Ready
        assertEquals(1, ready.watches.size)
        assertEquals("Galaxy Watch7", ready.watches.first().displayName)

        vm.sendTo(ready.watches.first())
        advanceUntilIdle()

        assertEquals(WatchPairingState.Sent("Galaxy Watch7"), vm.state.value)
        assertEquals(1, transport.sent.size)
        assertEquals("node-1", transport.sent.first().first)
        assertEquals("https://hc.example.com", transport.sent.first().second.dashboardUrl)
    }

    @Test
    fun reportsErrorWhenSendFails() = runTest {
        val transport = FakeTransport(sendResult = Result.failure(IllegalStateException("Disconnected")))
        val vm = WatchPairingViewModel(transport, this)

        vm.open("https://hc.example.com/pair#t=abcdefghijklmnopqrstuvwxyz123456")
        advanceUntilIdle()
        val ready = vm.state.value as WatchPairingState.Ready

        vm.sendTo(ready.watches.first())
        advanceUntilIdle()

        val failed = vm.state.value as WatchPairingState.Ready
        assertTrue(failed.error?.contains("Disconnected") == true)
    }
}
