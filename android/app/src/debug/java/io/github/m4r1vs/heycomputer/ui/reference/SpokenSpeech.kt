package io.github.m4r1vs.heycomputer.ui.reference

import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechEvent
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import kotlin.math.PI
import kotlin.math.sin
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Says [sentence] whenever it listens, word by word and as loud as a voice is, and is done with it a
 * moment later or when it is stopped.
 */
internal class SpokenSpeech(
    private val scope: CoroutineScope,
    private val sentence: String,
    /** What goes wrong at its end. */
    private val error: String? = null,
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
            onEvent(error?.let(SpeechEvent::Unavailable) ?: SpeechEvent.FinalResult(words.take(said).joinToString(" ")))
        }
        finish = done
        onEvent(SpeechEvent.Ready)
        speaking = scope.launch {
            quiet(QUIET_BEFORE_MS, onEvent)
            for ((index, word) in words.withIndex()) {
                repeat(word.length / 4 + 1) { syllable ->
                    val peak = 6f + (index * 5 + syllable * 3) % 5
                    for (step in 1..SYLLABLE_STEPS) {
                        onEvent(SpeechEvent.RmsChanged(-1f + (peak + 1f) * sin(PI.toFloat() * step / SYLLABLE_STEPS)))
                        delay(STEP_MS)
                    }
                }
                said = index + 1
                // Two of them come together now and then.
                if (index % 4 != 2 || said == words.size) {
                    onEvent(SpeechEvent.PartialResult(words.take(said).joinToString(" ")))
                }
                quiet(if (word.endsWith(',')) 260L else 60L, onEvent)
            }
            quiet(QUIET_AFTER_MS, onEvent)
            done()
        }
    }

    private suspend fun quiet(ms: Long, onEvent: (SpeechEvent) -> Unit) {
        onEvent(SpeechEvent.RmsChanged(-1.6f))
        delay(ms)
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
        const val STEP_MS = 40L
        const val SYLLABLE_STEPS = 5
        const val QUIET_BEFORE_MS = 700L
        const val QUIET_AFTER_MS = 900L
    }
}
