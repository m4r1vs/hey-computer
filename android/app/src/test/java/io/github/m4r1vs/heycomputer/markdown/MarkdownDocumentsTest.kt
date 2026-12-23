package io.github.m4r1vs.heycomputer.markdown

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class MarkdownDocumentsTest {
    private val document = MarkdownDocument(emptyList())

    private fun keep(source: String, streaming: Boolean) = MarkdownDocuments.keep(source, document, streaming)

    private fun known(source: String) = MarkdownDocuments.known(source)?.source

    @Test
    fun aStreamedAnswerStandsInForItsNextVersion() {
        keep("The first words", streaming = true)
        assertEquals("The first words", known("The first words and more"))
        assertNull(known("Other words"))
    }

    @Test
    fun aShortAnswerDoesNotStandInForALongOne() {
        keep("Yes", streaming = true)
        assertNull(known("Yes, and here is why it is so"))
    }

    @Test
    fun aFinishedAnswerIsKeptAndItsStreamedVersionsAreNot() {
        keep("Streamed and finished", streaming = true)
        keep("Streamed and finished", streaming = false)
        assertEquals("Streamed and finished", known("Streamed and finished"))
        assertNull(known("Streamed and finished, but another"))
    }

    @Test
    fun aFinishedAnswerLeavesTheStreamOfAnotherAlone() {
        keep("Still streaming", streaming = true)
        keep("From an older turn", streaming = false)
        assertEquals("Still streaming", known("Still streaming on"))
    }
}
