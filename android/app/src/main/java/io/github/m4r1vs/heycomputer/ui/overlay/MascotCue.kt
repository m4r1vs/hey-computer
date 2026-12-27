package io.github.m4r1vs.heycomputer.ui.overlay

import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.ui.components.Beat
import io.github.m4r1vs.heycomputer.ui.components.Mood
import io.github.m4r1vs.heycomputer.ui.components.Reactions

/** What the mascot is about in a state of the overlay. */
internal data class MascotCue(val mood: Mood, val looksAt: LooksAt)

internal enum class LooksAt {
    YOU,

    /** Where the writing goes on in the input bar. */
    CARET,

    /** The text of the card below it. */
    TEXT,
}

internal val OverlayUiState.mascotCue: MascotCue
    get() = when (this) {
        OverlayUiState.NotEnrolled -> MascotCue(Mood.CALM, LooksAt.YOU)

        OverlayUiState.PermissionNeeded -> MascotCue(Mood.ASKING, LooksAt.YOU)

        is OverlayUiState.ModelDownloading -> MascotCue(Mood.CALM, LooksAt.YOU)

        is OverlayUiState.Listening -> MascotCue(Mood.LISTENING, LooksAt.YOU)

        is OverlayUiState.Editing -> MascotCue(Mood.READING, LooksAt.CARET)

        // Only on its way: it is in the wave then.
        is OverlayUiState.Streaming -> MascotCue(Mood.CALM, LooksAt.YOU)

        is OverlayUiState.Completed -> if (errorDetail != null) {
            MascotCue(Mood.RUEFUL, LooksAt.YOU)
        } else {
            MascotCue(Mood.READING, LooksAt.TEXT)
        }

        is OverlayUiState.LocalActionConfirmed ->
            MascotCue(if (isError) Mood.RUEFUL else Mood.HAPPY, LooksAt.YOU)

        is OverlayUiState.Error -> MascotCue(Mood.RUEFUL, LooksAt.YOU)
    }

/** The same, but while someone [isWriting] below an answer, its eyes are on that. */
internal fun OverlayUiState.mascotCue(isWriting: Boolean): MascotCue {
    val goesOn = isWriting && this is OverlayUiState.Completed && errorDetail == null
    return if (goesOn) MascotCue(Mood.READING, LooksAt.CARET) else mascotCue
}

/**
 * Whether it is the shape on the thinking wave, for as long as there is one: also next to an answer that is still
 * being written. So the card of a question is itself, too.
 */
internal val OverlayUiState.isInTheWave: Boolean get() = this is OverlayUiState.Streaming

/** It does not come to an answer that it was not there for, such as one of an older conversation. */
internal fun OverlayUiState.hasMascot(before: OverlayUiState?): Boolean =
    this !is OverlayUiState.Completed || errorDetail != null || before is OverlayUiState.Streaming

/** How it takes the news that [now] is, or null if it just goes on. */
internal fun reactionTo(now: OverlayUiState, before: OverlayUiState?): MascotReaction? = when {
    before == null -> null

    now is OverlayUiState.Streaming ->
        MascotReaction.NUDGED.takeIf { before is OverlayUiState.Streaming && now.nudges(before) }

    now is OverlayUiState.Completed && now.errorDetail == null && before is OverlayUiState.Streaming ->
        MascotReaction.NOD

    now is OverlayUiState.LocalActionConfirmed && !now.isError && before !is OverlayUiState.LocalActionConfirmed ->
        MascotReaction.CHEER

    else -> null
}

/** Another request in the middle of one. It has no turn of its own yet, unless that came within the same frame. */
private fun OverlayUiState.Streaming.nudges(running: OverlayUiState.Streaming): Boolean =
    running.turnId != null && turnId != running.turnId && promptText != running.promptText &&
        (turnId == null || conversationId == running.conversationId)

internal enum class MascotReaction(val beats: List<Beat>, val isBig: Boolean) {
    NOD(Reactions.Nod, isBig = false),
    NUDGED(Reactions.Nudged, isBig = false),
    CHEER(Reactions.Cheer, isBig = true),
}
