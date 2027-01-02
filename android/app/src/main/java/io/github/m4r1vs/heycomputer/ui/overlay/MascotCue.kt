package io.github.m4r1vs.heycomputer.ui.overlay

import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.ui.components.Mood
import io.github.m4r1vs.heycomputer.ui.components.WaveBar
import io.github.m4r1vs.heycomputer.ui.composer.composerState
import io.github.m4r1vs.heycomputer.ui.composer.hasAnswer
import io.github.m4r1vs.heycomputer.ui.composer.turnState

/** What the bar and its face are at. */
internal fun OverlayUiState.waveState(isWriting: Boolean): WaveBar.State {
    val turn = when (this) {
        is OverlayUiState.Streaming ->
            turnState(isRunning = true, isAsked = pendingQuestion != null, hasAnswer = hasAnswer(streamedMarkdown, widgets))
        is OverlayUiState.Completed -> WaveBar.State.ANSWER
        else -> null
    }
    return composerState(
        turn = turn,
        isListening = this is OverlayUiState.Listening,
        text = (this as? OverlayUiState.Editing)?.draftText.orEmpty(),
        isWriting = isWriting || this is OverlayUiState.Editing,
    )
}

/** The face for a turn that did not go well, or null. */
internal val OverlayUiState.ownMood: Mood?
    get() = Mood.RUEFUL.takeIf { (this as? OverlayUiState.Completed)?.errorDetail != null }
