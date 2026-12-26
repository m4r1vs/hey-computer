package io.github.m4r1vs.heycomputer.wear.stt

import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import java.util.Locale
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

private const val COMPLETE_SILENCE_MS = 2_200L
private const val POSSIBLY_COMPLETE_SILENCE_MS = 1_600L

sealed interface WearSpeechEvent {
    data object Ready : WearSpeechEvent
    data class RmsChanged(val rmsDb: Float) : WearSpeechEvent
    data class Partial(val text: String) : WearSpeechEvent
    data class Final(val text: String) : WearSpeechEvent
    data object NoMatch : WearSpeechEvent
    data object FallbackToSystemIntent : WearSpeechEvent
    data class Error(val message: String) : WearSpeechEvent
}

fun defaultWearSpeechLanguages(systemLocale: Locale = Locale.getDefault()): List<String> {
    val clean = stripExtensions(systemLocale.toLanguageTag()).ifBlank { "en-US" }
    val result = mutableListOf(clean)
    val primaries = mutableSetOf(clean.substringBefore('-').lowercase(Locale.ROOT))
    if ("en" !in primaries) {
        result += "en-US"
        primaries += "en"
    }
    if ("de" !in primaries) {
        result += "de-DE"
        primaries += "de"
    }
    return result.distinctBy { it.lowercase(Locale.ROOT) }
}

private fun stripExtensions(tag: String): String {
    val normalized = tag.trim().replace('_', '-')
    if (normalized.isEmpty()) return ""
    return try {
        val locale = Locale.forLanguageTag(normalized)
        Locale.Builder().setLocale(locale).clearExtensions().build().toLanguageTag()
    } catch (_: RuntimeException) {
        normalized
    }
}

fun buildWearRecognizerIntent(
    languages: List<String> = defaultWearSpeechLanguages(),
    preferOffline: Boolean = false,
): Intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
    val primary = languages.firstOrNull()?.ifBlank { "en-US" } ?: "en-US"
    putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
    putExtra(RecognizerIntent.EXTRA_LANGUAGE, primary)
    putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
    putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
    putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, preferOffline)
    putExtra(RecognizerIntent.EXTRA_SPEECH_INPUT_COMPLETE_SILENCE_LENGTH_MILLIS, COMPLETE_SILENCE_MS)
    putExtra(RecognizerIntent.EXTRA_SPEECH_INPUT_POSSIBLY_COMPLETE_SILENCE_LENGTH_MILLIS, POSSIBLY_COMPLETE_SILENCE_MS)
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE && languages.size > 1) {
        val allowed = ArrayList(languages)
        putExtra(RecognizerIntent.EXTRA_ENABLE_LANGUAGE_DETECTION, true)
        putExtra(RecognizerIntent.EXTRA_LANGUAGE_DETECTION_ALLOWED_LANGUAGES, allowed)
        putExtra(RecognizerIntent.EXTRA_ENABLE_LANGUAGE_SWITCH, RecognizerIntent.LANGUAGE_SWITCH_BALANCED)
        putExtra(RecognizerIntent.EXTRA_LANGUAGE_SWITCH_ALLOWED_LANGUAGES, allowed)
    }
}

/**
 * Headless speech recognizer for Wear OS. Tries on-device recognition first, then the platform
 * `SpeechRecognizer`, and signals [WearSpeechEvent.FallbackToSystemIntent] if neither service is
 * available so the UI can fall back to `RecognizerIntent.ACTION_RECOGNIZE_SPEECH`.
 */
class WearSpeechController(context: Context) {
    private val appContext = context.applicationContext ?: context
    private val mainHandler = Handler(Looper.getMainLooper())
    private val sessionCounter = AtomicLong(0L)
    private val currentListener = AtomicReference<((WearSpeechEvent) -> Unit)?>(null)
    private var recognizer: SpeechRecognizer? = null
    private var usingOnDevice: Boolean = false

    fun startListening(onEvent: (WearSpeechEvent) -> Unit) {
        val sessionId = sessionCounter.incrementAndGet()
        currentListener.set(onEvent)
        runOnMain {
            if (sessionId != sessionCounter.get()) return@runOnMain

            val onDeviceAvailable = SpeechRecognizer.isOnDeviceRecognitionAvailable(appContext)
            val standardAvailable = SpeechRecognizer.isRecognitionAvailable(appContext)
            if (!onDeviceAvailable && !standardAvailable) {
                emit(sessionId, WearSpeechEvent.FallbackToSystemIntent)
                return@runOnMain
            }

            val instance = runCatching {
                getOrCreateRecognizer(preferOnDevice = onDeviceAvailable)
            }.getOrElse {
                emit(sessionId, WearSpeechEvent.FallbackToSystemIntent)
                return@runOnMain
            }

            instance.setRecognitionListener(
                object : RecognitionListener {
                    override fun onReadyForSpeech(params: Bundle?) =
                        emit(sessionId, WearSpeechEvent.Ready)

                    override fun onBeginningOfSpeech() = Unit

                    override fun onRmsChanged(rmsdB: Float) =
                        emit(sessionId, WearSpeechEvent.RmsChanged(rmsdB))

                    override fun onBufferReceived(buffer: ByteArray?) = Unit

                    override fun onEndOfSpeech() = Unit

                    override fun onError(error: Int) {
                        when (error) {
                            SpeechRecognizer.ERROR_NO_MATCH,
                            SpeechRecognizer.ERROR_SPEECH_TIMEOUT,
                            -> emit(sessionId, WearSpeechEvent.NoMatch)

                            SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE,
                            SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED,
                            SpeechRecognizer.ERROR_CLIENT,
                            SpeechRecognizer.ERROR_RECOGNIZER_BUSY,
                            SpeechRecognizer.ERROR_SERVER_DISCONNECTED,
                            -> {
                                destroyRecognizerOnMain()
                                emit(sessionId, WearSpeechEvent.FallbackToSystemIntent)
                            }

                            else -> {
                                destroyRecognizerOnMain()
                                emit(sessionId, WearSpeechEvent.Error("Speech error ($error)"))
                            }
                        }
                    }

                    override fun onResults(results: Bundle?) {
                        val best = results
                            ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                            ?.firstOrNull()
                            ?.trim()
                        if (!best.isNullOrEmpty()) {
                            emit(sessionId, WearSpeechEvent.Final(best))
                        } else {
                            emit(sessionId, WearSpeechEvent.NoMatch)
                        }
                    }

                    override fun onPartialResults(partialResults: Bundle?) {
                        val best = partialResults
                            ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                            ?.firstOrNull()
                            ?.trim()
                        if (!best.isNullOrEmpty()) {
                            emit(sessionId, WearSpeechEvent.Partial(best))
                        }
                    }

                    override fun onEvent(eventType: Int, params: Bundle?) = Unit
                },
            )

            runCatching {
                instance.startListening(
                    buildWearRecognizerIntent(
                        languages = defaultWearSpeechLanguages(),
                        preferOffline = usingOnDevice,
                    ),
                )
            }.onFailure {
                destroyRecognizerOnMain()
                emit(sessionId, WearSpeechEvent.FallbackToSystemIntent)
            }
        }
    }

    fun stopListening() {
        runOnMain {
            runCatching { recognizer?.stopListening() }
        }
    }

    fun cancelListening() {
        sessionCounter.incrementAndGet()
        currentListener.set(null)
        runOnMain {
            runCatching { recognizer?.cancel() }
        }
    }

    private fun emit(sessionId: Long, event: WearSpeechEvent) {
        if (sessionId != sessionCounter.get()) return
        currentListener.get()?.invoke(event)
    }

    private fun getOrCreateRecognizer(preferOnDevice: Boolean): SpeechRecognizer {
        recognizer?.let { return it }
        val created = if (preferOnDevice) {
            usingOnDevice = true
            SpeechRecognizer.createOnDeviceSpeechRecognizer(appContext)
        } else {
            usingOnDevice = false
            SpeechRecognizer.createSpeechRecognizer(appContext)
        }
        recognizer = created
        return created
    }

    private fun destroyRecognizerOnMain() {
        runCatching { recognizer?.destroy() }
        recognizer = null
    }

    private fun runOnMain(block: () -> Unit) {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            block()
        } else {
            mainHandler.post(block)
        }
    }
}
