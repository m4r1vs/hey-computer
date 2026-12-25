package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechEvent
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** Speech that is written into the input bar of the app, where it can be edited before it is sent. */
@Stable
class Dictation(
    private val scope: CoroutineScope,
    private val speech: SpeechController,
) {
    var isListening by mutableStateOf(false)
        private set
    var transcript by mutableStateOf("")
        private set
    var level by mutableFloatStateOf(0f)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    private var starting: Job? = null
    private var session = 0

    fun start(languageTag: String, onResult: (String) -> Unit) {
        error = null
        transcript = ""
        level = 0f
        isListening = true
        val current = ++session
        starting = scope.launch {
            val support = speech.checkSupport(languageTag.ifBlank { null })
            val primary = support.resolvedLanguageTag ?: support.configuredLanguages.firstOrNull() ?: "en-US"
            speech.startListening(primary, support.readyLanguages.ifEmpty { listOf(primary) }) { event ->
                // Those of an earlier one come late.
                if (current != session || !isListening) return@startListening
                when (event) {
                    is SpeechEvent.PartialResult -> transcript = event.text
                    is SpeechEvent.RmsChanged -> level = speechLevel(event.rmsDb)
                    is SpeechEvent.FinalResult -> {
                        end()
                        onResult(event.text)
                    }
                    SpeechEvent.Interrupted -> {
                        val heard = transcript
                        end()
                        if (heard.isNotBlank()) onResult(heard)
                    }
                    SpeechEvent.NoMatch -> end("No speech detected.")
                    is SpeechEvent.Unavailable -> end(event.reason)
                    is SpeechEvent.Error -> end(event.message)
                    else -> Unit
                }
            }
        }
    }

    /** What was heard until now still comes as a result. */
    fun stop() {
        // Nothing was heard yet while it is still starting.
        if (starting?.isActive == true) cancel() else speech.stopListening()
    }

    fun cancel() {
        starting?.cancel()
        val wasListening = isListening
        end()
        if (wasListening) speech.cancelListening()
    }

    fun dismissError() {
        error = null
    }

    private fun end(problem: String? = null) {
        isListening = false
        transcript = ""
        error = problem
    }
}

@Composable
fun rememberDictation(speech: SpeechController): Dictation {
    val scope = rememberCoroutineScope()
    val dictation = remember(speech) { Dictation(scope, speech) }
    DisposableEffect(dictation) { onDispose { dictation.cancel() } }
    return dictation
}

/** Android reports about -2 dB for silence and 10 dB for loud speech. */
internal fun speechLevel(rmsDb: Float): Float = ((rmsDb + 2f) / 12f).coerceIn(0f, 1f)
