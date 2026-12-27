package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SetupSpeechDownloadsTest {
    private val speech = FakeSpeech()
    private var finished = 0
    private val downloads = SpeechDownloads(speech) { finished++ }
    private val state get() = downloads.state.value

    @Test
    fun modelsAreDownloadedOneAfterTheOther() {
        downloads.start(listOf("en-US", "de-DE"))
        assertEquals(listOf("en-US"), speech.requested)
        assertEquals(SpeechDownload(isRunning = true, text = "Requesting en-US (1/2)…"), state)

        speech.send(SpeechEvent.ModelDownloading("en-US", 42))
        assertEquals(SpeechDownload(isRunning = true, text = "Downloading en-US (1/2): 42%", percent = 42), state)

        speech.send(SpeechEvent.ModelDownloadComplete("en-US"))
        assertEquals(listOf("en-US", "de-DE"), speech.requested)
        assertEquals(0, finished)

        speech.send(SpeechEvent.ModelDownloadComplete("de-DE"))
        assertEquals(SpeechDownload(text = "Downloaded en-US, de-DE."), state)
        assertEquals(1, finished)
    }

    @Test
    fun aFailureEndsTheQueueAndSaysWhy() {
        downloads.start(listOf("en-US", "de-DE"))
        speech.send(SpeechEvent.ModelDownloadFailed("en-US", errorCode = 2, message = "Network error"))

        assertEquals(SpeechDownload(text = "en-US: Network error", isError = true), state)
        assertEquals(listOf("en-US"), speech.requested)
        assertEquals(0, finished)

        downloads.start(listOf("en-US"))
        assertTrue(state.isRunning)
        assertFalse(state.isError)
    }

    @Test
    fun speechThatIsUnavailableIsAFailure() {
        downloads.start(listOf("en-US"))
        speech.send(SpeechEvent.Unavailable("Not on this device"))
        assertEquals(SpeechDownload(text = "Not on this device", isError = true), state)
    }

    @Test
    fun aScheduledDownloadHasNoProgress() {
        downloads.start(listOf("en-US"))
        speech.send(SpeechEvent.ModelDownloading("en-US", progressPercent = null, isScheduled = true))
        assertEquals(SpeechDownload(isRunning = true, text = "Download scheduled for en-US"), state)

        downloads.onReady()
        assertEquals(SpeechDownload(), state)
    }

    @Test
    fun aNewStartIgnoresTheOneBefore() {
        downloads.start(listOf("en-US"))
        val before = speech.listeners.single()
        downloads.start(listOf("en-GB"))
        before(SpeechEvent.ModelDownloadFailed("en-US", errorCode = 2, message = "Network error"))
        assertEquals(SpeechDownload(isRunning = true, text = "Requesting en-GB…"), state)
    }

    @Test
    fun aDownloadThatGoesOnAfterARecheckIsShownAgain() {
        downloads.start(listOf("en-US"))
        downloads.onRecheck()
        assertFalse(state.isRunning)

        speech.send(SpeechEvent.ModelDownloading("en-US", 60))
        assertEquals(60, state.percent)
        speech.send(SpeechEvent.ModelDownloadComplete("en-US"))
        assertEquals(1, finished)
    }

    private class FakeSpeech : SpeechController {
        val requested = mutableListOf<String>()
        val listeners = mutableListOf<(SpeechEvent) -> Unit>()

        fun send(event: SpeechEvent) = listeners.last()(event)

        override suspend fun checkSupport(preferredLanguageTag: String?) = SPEECH

        override fun downloadModel(languageTag: String, onEvent: (SpeechEvent) -> Unit) {
            requested += languageTag
            listeners += onEvent
        }

        override fun startListening(
            languageTag: String,
            switchLanguages: List<String>,
            onEvent: (SpeechEvent) -> Unit,
        ) = Unit

        override fun stopListening() = Unit
        override fun cancelListening() = Unit
        override fun release() = Unit
    }
}
