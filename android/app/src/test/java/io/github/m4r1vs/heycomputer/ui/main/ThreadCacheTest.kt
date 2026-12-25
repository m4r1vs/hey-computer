package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.data.LoadedTurns
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import org.junit.Assert.assertEquals
import org.junit.Test

class ThreadCacheTest {
    private val cache = ThreadCache()

    private fun thread(id: Long) = LoadedTurns(
        listOf(
            TurnRecord(
                id = id,
                lane = Lane.THREAD,
                status = TurnStatus.COMPLETED,
                conversationId = id,
                createdAtMs = 0L,
                request = "Question",
                answer = "Answer",
            ),
        ),
    )

    @Test
    fun keepsTheThreadsThatWereOpenLast() {
        for (id in 1L..12L) cache[id] = thread(id)
        cache[1L]
        cache[13L] = thread(13L)
        assertEquals(thread(1L), cache[1L])
        assertEquals(LoadedTurns(), cache[2L])
        assertEquals(thread(13L), cache[13L])
    }

    @Test
    fun aThreadThatIsNotLoadedYetReplacesNothing() {
        cache[1L] = thread(1L)
        cache[1L] = LoadedTurns()
        cache[null] = thread(2L)
        assertEquals(thread(1L), cache[1L])
        assertEquals(LoadedTurns(), cache[null])
    }
}
