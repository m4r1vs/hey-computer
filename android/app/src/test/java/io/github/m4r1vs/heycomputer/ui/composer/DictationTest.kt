package io.github.m4r1vs.heycomputer.ui.composer

import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechEvent
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class DictationTest {
    private val speech = FakeSpeech()
    private val results = mutableListOf<String>()

    private fun TestScope.started() = Dictation(this, speech).also {
        it.start("en-US", results::add)
        advanceUntilIdle()
    }

    @Test
    fun showsWhatIsHeardAndDeliversTheResult() = runTest {
        val dictation = started()
        speech.emit(SpeechEvent.PartialResult("when does"))
        assertEquals("when does", dictation.transcript)

        speech.emit(SpeechEvent.FinalResult("when does it leave"))
        assertEquals(listOf("when does it leave"), results)
        assertFalse(dictation.isListening)
        assertEquals("", dictation.transcript)
    }

    @Test
    fun stoppingStillDeliversTheResult() = runTest {
        val dictation = started()
        dictation.stop()
        assertEquals(1, speech.stops)
        assertTrue(dictation.isListening)
        speech.emit(SpeechEvent.FinalResult("until here"))
        assertEquals(listOf("until here"), results)
    }

    @Test
    fun stoppingBeforeTheMicrophoneIsOpenNeverOpensIt() = runTest {
        val dictation = Dictation(this, speech)
        dictation.start("en-US", results::add)
        dictation.stop()
        advanceUntilIdle()
        assertFalse(dictation.isListening)
        assertEquals(0, speech.starts)
    }

    @Test
    fun aCancelledOneDeliversNothing() = runTest {
        val dictation = started()
        dictation.cancel()
        speech.emit(SpeechEvent.FinalResult("too late"))
        assertEquals(1, speech.cancels)
        assertEquals(emptyList<String>(), results)
        assertNull(dictation.error)
    }

    @Test
    fun anInterruptedOneKeepsWhatWasHeard() = runTest {
        val dictation = started()
        speech.emit(SpeechEvent.PartialResult("what if it"))
        speech.emit(SpeechEvent.Interrupted)
        assertFalse(dictation.isListening)
        assertEquals(listOf("what if it"), results)
        assertNull(dictation.error)
    }

    @Test
    fun lateEventsOfAnEarlierOneDoNotEndTheNext() = runTest {
        val dictation = started()
        val earlier = speech.callback!!
        speech.emit(SpeechEvent.NoMatch)
        dictation.start("en-US", results::add)
        advanceUntilIdle()
        earlier(SpeechEvent.Interrupted)
        assertTrue(dictation.isListening)
        dictation.cancel()
    }

    @Test
    fun anErrorEndsItAndIsGoneWithTheNextStart() = runTest {
        val dictation = started()
        speech.emit(SpeechEvent.NoMatch)
        assertFalse(dictation.isListening)
        assertEquals("No speech detected.", dictation.error)

        dictation.start("en-US", results::add)
        assertNull(dictation.error)
        dictation.cancel()
    }

    private class FakeSpeech : SpeechController {
        var starts = 0
        var stops = 0
        var cancels = 0
        var callback: ((SpeechEvent) -> Unit)? = null

        fun emit(event: SpeechEvent) = callback!!.invoke(event)

        override suspend fun checkSupport(preferredLanguageTag: String?) = SpeechSupportStatus(
            available = true,
            installedLanguages = listOf("en-US"),
            supportedLanguages = listOf("en-US"),
            pendingLanguages = emptyList(),
            resolvedLanguageTag = "en-US",
            needsDownload = false,
        )

        override fun startListening(
            languageTag: String,
            switchLanguages: List<String>,
            onEvent: (SpeechEvent) -> Unit,
        ) {
            starts++
            callback = onEvent
        }

        override fun stopListening() {
            stops++
        }

        override fun cancelListening() {
            cancels++
        }

        override fun downloadModel(languageTag: String, onEvent: (SpeechEvent) -> Unit) = Unit
        override fun release() = Unit
    }
}
