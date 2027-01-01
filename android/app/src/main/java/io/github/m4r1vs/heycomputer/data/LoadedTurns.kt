package io.github.m4r1vs.heycomputer.data

import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import io.github.m4r1vs.heycomputer.wire.TurnWidget
import io.github.m4r1vs.heycomputer.wire.WidgetSpec

/** The last turns of a conversation, oldest first. [hasMore] means that the server has older ones. */
data class LoadedTurns(
    val turns: List<TurnRecord> = emptyList(),
    val hasMore: Boolean = false,
    /**
     * What ended here without an answer: stopped, failed or cut short by a nudge, which makes no sense without it. The
     * server does not keep what such a turn had written.
     */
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
            status = if (turn.failReason in setOf(null, FailReason.CANCELLED)) TurnStatus.CANCELLED else TurnStatus.FAILED,
            // The first turn of a conversation gives it its number.
            conversationId = turn.conversationId ?: id,
            createdAtMs = turn.startedAtMs,
            // That of a card is only the name of what was pressed.
            request = if (turn.startedBy == null) turn.promptText else "",
            answer = turn.streamedMarkdown,
            widgets = turn.widgets,
            statusNotes = turn.statusNotes,
            failReason = turn.failReason?.name,
            errorMessage = turn.errorMessage,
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

    /** After the daemon has changed cards of turns that are loaded already. */
    fun withCards(changed: List<TurnWidget>): LoadedTurns {
        fun List<TurnRecord>.changed() = map { it.copy(widgets = it.widgets.withCards(it.id, changed)) }
        return copy(turns = turns.changed(), interrupted = interrupted.changed())
    }

    /** [page] holds the turns before the first one of these. */
    fun withOlder(page: LoadedTurns): LoadedTurns = copy(turns = page.turns + turns, hasMore = page.hasMore)

    companion object {
        const val PAGE_SIZE = 20L
    }
}

/** The widgets of the turn [turnId], with those of [changed] in the place of the ones they replace. */
internal fun List<WidgetSpec>.withCards(turnId: Long?, changed: List<TurnWidget>): List<WidgetSpec> = map { widget ->
    changed.lastOrNull { it.turnId == turnId && it.widget.id == widget.id }?.widget
        // The daemon names a slot only when it sends the turn.
        ?.let { it.copy(slot = it.slot ?: widget.slot) }
        ?: widget
}
