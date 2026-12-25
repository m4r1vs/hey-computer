package io.github.m4r1vs.heycomputer.data

import io.github.m4r1vs.heycomputer.wire.TurnRecord

/** The last turns of a conversation, oldest first. [hasMore] means that the server has older ones. */
data class LoadedTurns(
    val turns: List<TurnRecord> = emptyList(),
    val hasMore: Boolean = false,
) {
    /** After the newest [page] was fetched again. Older turns that were loaded before it stay. */
    fun withNewest(page: LoadedTurns): LoadedTurns {
        val firstOfPage = page.turns.firstOrNull()?.id ?: return page
        // Without a common turn, some between the two may be missing.
        val isConnected = turns.any { it.id >= firstOfPage }
        if (!page.hasMore || !isConnected) return page
        val older = turns.filter { it.id < firstOfPage }
        return if (older.isEmpty()) page else LoadedTurns(older + page.turns, hasMore)
    }

    /** [page] holds the turns before the first one of these. */
    fun withOlder(page: LoadedTurns): LoadedTurns = LoadedTurns(page.turns + turns, page.hasMore)

    companion object {
        const val PAGE_SIZE = 20L
    }
}
