package io.github.m4r1vs.heycomputer.data

import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus

/** The last turns of a conversation, oldest first. [hasMore] means that the server has older ones. */
data class LoadedTurns(
    val turns: List<TurnRecord> = emptyList(),
    val hasMore: Boolean = false,
    /** What a nudge cut short. The server leaves these out, but the nudge makes no sense without them. */
    val interrupted: List<TurnRecord> = emptyList(),
) {
    /** All there is to read, oldest first. */
    val shown: List<TurnRecord> by lazy {
        // One can have completed just before the nudge came.
        val cut = interrupted.filter { own -> turns.none { it.id == own.id && it.status == TurnStatus.COMPLETED } }
        if (cut.isEmpty()) turns else (turns.filter { turn -> cut.none { it.id == turn.id } } + cut).sortedBy { it.id }
    }

    fun withInterrupted(turn: ActiveTurnSnapshot): LoadedTurns {
        val id = turn.turnId ?: return this
        val record = TurnRecord(
            id = id,
            lane = Lane.THREAD,
            status = TurnStatus.CANCELLED,
            // The first turn of a conversation gives it its number.
            conversationId = turn.conversationId ?: id,
            createdAtMs = turn.startedAtMs,
            request = turn.promptText,
            answer = turn.streamedMarkdown,
            statusNotes = turn.statusNotes,
        )
        return copy(interrupted = interrupted.filterNot { it.id == id } + record)
    }

    fun withoutInterrupted(turnId: Long): LoadedTurns =
        if (interrupted.any { it.id == turnId }) copy(interrupted = interrupted.filterNot { it.id == turnId }) else this

    /** After the newest [page] was fetched again. Older turns that were loaded before it stay. */
    fun withNewest(page: LoadedTurns): LoadedTurns {
        val fresh = page.copy(interrupted = interrupted)
        val firstOfPage = page.turns.firstOrNull()?.id ?: return fresh
        // Without a common turn, some between the two may be missing.
        val isConnected = turns.any { it.id >= firstOfPage }
        if (!page.hasMore || !isConnected) return fresh
        val older = turns.filter { it.id < firstOfPage }
        return if (older.isEmpty()) fresh else copy(turns = older + page.turns)
    }

    /** [page] holds the turns before the first one of these. */
    fun withOlder(page: LoadedTurns): LoadedTurns = copy(turns = page.turns + turns, hasMore = page.hasMore)

    companion object {
        const val PAGE_SIZE = 20L
    }
}
