package io.github.m4r1vs.heycomputer.data

import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import org.junit.Assert.assertEquals
import org.junit.Test

class LoadedTurnsTest {
    private fun loaded(ids: Iterable<Long>, hasMore: Boolean) = LoadedTurns(
        ids.map {
            TurnRecord(
                id = it,
                lane = Lane.THREAD,
                status = TurnStatus.COMPLETED,
                conversationId = 1L,
                createdAtMs = 0L,
                request = "",
                answer = "",
            )
        },
        hasMore,
    )

    @Test
    fun olderTurnsGoInFront() {
        assertEquals(
            loaded(1L..6L, hasMore = false),
            loaded(4L..6L, hasMore = true).withOlder(loaded(1L..3L, hasMore = false)),
        )
    }

    @Test
    fun aNewTurnKeepsTheOlderOnes() {
        val all = loaded(1L..6L, hasMore = false)
        assertEquals(loaded(1L..7L, hasMore = false), all.withNewest(loaded(5L..7L, hasMore = true)))
    }

    @Test
    fun turnsWithAGapBetweenThemAreNotJoined() {
        val page = loaded(8L..9L, hasMore = true)
        assertEquals(page, loaded(1L..6L, hasMore = false).withNewest(page))
    }

    @Test
    fun aWholeConversationReplacesWhatWasLoaded() {
        val whole = loaded(listOf(1L, 3L), hasMore = false)
        assertEquals(whole, loaded(1L..3L, hasMore = true).withNewest(whole))
        assertEquals(loaded(1L..3L, hasMore = true), LoadedTurns().withNewest(loaded(1L..3L, hasMore = true)))
    }
}
