package io.github.m4r1vs.heycomputer.ui.overlay

import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.ui.components.Beat
import io.github.m4r1vs.heycomputer.ui.components.Mood
import io.github.m4r1vs.heycomputer.ui.components.Reactions

/** What the mascot is about in a state of the overlay. */
internal data class MascotCue(val mood: Mood, val looksAt: LooksAt, val stance: Stance)

internal enum class LooksAt {
    YOU,

    /** Where the writing goes on in the input bar. */
    CARET,

    /** The shape that rolls along the thinking wave. */
    WAVE,

    /** The text of the card below it. */
    TEXT,
}

internal enum class Stance {
    /** The whole face is above the edge. */
    UP,

    /** Only as much as it needs to look over it. */
    LOW,

    /** One glance, and then it leaves the stage to the answer. */
    LEAVING,
}

internal val OverlayUiState.mascotCue: MascotCue
    get() = when (this) {
        OverlayUiState.NotEnrolled -> MascotCue(Mood.CALM, LooksAt.YOU, Stance.UP)

        OverlayUiState.PermissionNeeded -> MascotCue(Mood.ASKING, LooksAt.YOU, Stance.UP)

        is OverlayUiState.ModelDownloading -> MascotCue(Mood.CALM, LooksAt.YOU, Stance.UP)

        is OverlayUiState.Listening -> MascotCue(Mood.LISTENING, LooksAt.YOU, Stance.UP)

        is OverlayUiState.Editing -> MascotCue(Mood.READING, LooksAt.CARET, Stance.UP)

        is OverlayUiState.Streaming -> when {
            isAsking -> MascotCue(Mood.ASKING, LooksAt.YOU, Stance.UP)
            isCancelling -> MascotCue(Mood.CALM, LooksAt.YOU, Stance.UP)
            streamedMarkdown.isNotEmpty() -> MascotCue(Mood.READING, LooksAt.TEXT, Stance.LOW)
            else -> MascotCue(Mood.CALM, LooksAt.WAVE, Stance.UP)
        }

        is OverlayUiState.Completed -> if (errorDetail != null) {
            MascotCue(Mood.RUEFUL, LooksAt.YOU, Stance.UP)
        } else {
            MascotCue(Mood.READING, LooksAt.TEXT, Stance.LEAVING)
        }

        is OverlayUiState.LocalActionConfirmed ->
            MascotCue(if (isError) Mood.RUEFUL else Mood.HAPPY, LooksAt.YOU, Stance.UP)

        is OverlayUiState.Error -> MascotCue(Mood.RUEFUL, LooksAt.YOU, Stance.UP)
    }

/** The same, but while Computer works and someone [isWriting] in the input bar, its eyes are on that. */
internal fun OverlayUiState.mascotCue(isWriting: Boolean): MascotCue {
    val isNudging = isWriting && this is OverlayUiState.Streaming && !isAsking && !isCancelling
    return if (isNudging) MascotCue(Mood.READING, LooksAt.CARET, Stance.UP) else mascotCue
}

/** It does not come to an answer that it was not there for, such as one of an older conversation. */
internal fun staysFor(cue: MascotCue, before: OverlayUiState?): Boolean =
    cue.stance != Stance.LEAVING || before is OverlayUiState.Streaming

/** How it takes the news that [now] is, or null if it just goes on. */
internal fun reactionTo(now: OverlayUiState, before: OverlayUiState?): MascotReaction? = when {
    before == null -> null

    before is OverlayUiState.Streaming && now is OverlayUiState.Streaming && now.nudges(before) -> MascotReaction.NUDGED

    // The question is still there, but the answer got lost.
    now is OverlayUiState.Streaming && now.isAsking && now.answerError != null && !before.isAsking ->
        MascotReaction.SORRY

    now is OverlayUiState.Streaming && now.isAsking && !before.isAsking -> MascotReaction.PERK_UP

    // It got what it was waiting for.
    before.isAsking && now is OverlayUiState.Streaming && !now.isAsking && !now.isCancelling -> MascotReaction.NOD
    now is OverlayUiState.Streaming && before.isInput -> MascotReaction.NOD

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
    SORRY(Reactions.Sorry, isBig = false),
    PERK_UP(Reactions.PerkUp, isBig = true),
    CHEER(Reactions.Cheer, isBig = true),
}

private val OverlayUiState.isAsking: Boolean
    get() = this is OverlayUiState.Streaming && pendingQuestion != null && !isSubmittingAnswer && !isCancelling

private val OverlayUiState.isInput: Boolean
    get() = this is OverlayUiState.Listening || this is OverlayUiState.Editing || this is OverlayUiState.Completed
