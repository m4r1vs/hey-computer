package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class UnsavedAnswerTest {
    private val widgets = listOf(WidgetSpec(id = "trains", kind = "transit_board", title = "Trains"))

    private fun live(text: String, widgets: List<WidgetSpec> = emptyList()) =
        ActiveTurnSnapshot(turnId = 9L, promptText = "trains", streamedMarkdown = text, widgets = widgets)

    private fun stored(
        text: String,
        widgets: List<WidgetSpec> = emptyList(),
        status: TurnStatus = TurnStatus.COMPLETED,
        id: Long = 9L,
    ) = TurnRecord(
        id = id,
        lane = Lane.THREAD,
        status = status,
        conversationId = 7L,
        createdAtMs = 0L,
        request = "trains",
        answer = text,
        widgets = widgets,
    )

    @Test
    fun theLiveAnswerIsShownUntilTheStoredOneIsLoaded() {
        assertTrue(hasUnsavedAnswer(live("Leave by 08:55."), emptyList()))
        assertTrue(hasUnsavedAnswer(live("Leave by 08:55."), listOf(stored("Leave by 08:55.", id = 8L))))
        assertFalse(hasUnsavedAnswer(live("Leave by 08:55."), listOf(stored("Leave by 08:55."))))
    }

    @Test
    fun widgetsAloneAreAnAnswer() {
        assertFalse(hasUnsavedAnswer(live(""), emptyList()))
        assertTrue(hasUnsavedAnswer(live("", widgets), emptyList()))
        assertTrue(hasUnsavedAnswer(live("", widgets), listOf(stored("", status = TurnStatus.QUEUED))))
        assertFalse(hasUnsavedAnswer(live("", widgets), listOf(stored("", widgets))))
    }
}
