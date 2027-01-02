package io.github.m4r1vs.heycomputer.ui.reference

import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechEvent
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Says [sentence] whenever it listens, word by word, and is done with it a
 * moment later or when it is stopped.
 */
internal class SpokenSpeech(
    private val scope: CoroutineScope,
    private val sentence: String,
) : SpeechController {
    private var speaking: Job? = null
    private var finish: (() -> Unit)? = null

    override suspend fun checkSupport(preferredLanguageTag: String?) = SpeechSupportStatus(
        available = true,
        installedLanguages = listOf("en-US"),
        supportedLanguages = listOf("en-US"),
        pendingLanguages = emptyList(),
        resolvedLanguageTag = "en-US",
        needsDownload = false,
        configuredLanguages = listOf("en-US"),
        readyLanguages = listOf("en-US"),
    )

    override fun startListening(
        languageTag: String,
        switchLanguages: List<String>,
        onEvent: (SpeechEvent) -> Unit,
    ) {
        cancelListening()
        val words = sentence.split(' ')
        var said = 0
        val done = {
            cancelListening()
            onEvent(SpeechEvent.FinalResult(words.take(said).joinToString(" ")))
        }
        finish = done
        onEvent(SpeechEvent.Ready)
        speaking = scope.launch {
            delay(QUIET_BEFORE_MS)
            for ((index, word) in words.withIndex()) {
                delay((word.length / 4 + 1) * SYLLABLE_MS)
                said = index + 1
                // Two of them come together now and then.
                if (index % 4 != 2 || said == words.size) {
                    onEvent(SpeechEvent.PartialResult(words.take(said).joinToString(" ")))
                }
                delay(if (word.endsWith(',')) 260L else 60L)
            }
            delay(QUIET_AFTER_MS)
            done()
        }
    }

    override fun stopListening() {
        finish?.invoke()
    }

    override fun cancelListening() {
        speaking?.cancel()
        speaking = null
        finish = null
    }

    override fun downloadModel(languageTag: String, onEvent: (SpeechEvent) -> Unit) = Unit

    override fun release() = cancelListening()

    private companion object {
        const val SYLLABLE_MS = 200L
        const val QUIET_BEFORE_MS = 700L
        const val QUIET_AFTER_MS = 900L
    }
}
