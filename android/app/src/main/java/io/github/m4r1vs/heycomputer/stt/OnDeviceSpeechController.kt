package io.github.m4r1vs.heycomputer.stt

import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.speech.ModelDownloadListener
import android.speech.RecognitionListener
import android.speech.RecognitionSupport
import android.speech.RecognitionSupportCallback
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import androidx.core.content.ContextCompat
import java.util.Locale
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference
import kotlin.coroutines.resume
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

private const val SUPPORT_CHECK_TIMEOUT_MS = 10_000L
private const val COMPLETE_SILENCE_LENGTH_MS = 2_000L
private const val POSSIBLY_COMPLETE_SILENCE_LENGTH_MS = 1_500L

sealed interface SpeechEvent {
    data object Ready : SpeechEvent

    data class RmsChanged(val rmsDb: Float) : SpeechEvent

    data class LanguageDetected(val languageTag: String) : SpeechEvent

    data class PartialResult(val text: String) : SpeechEvent

    data class FinalResult(val text: String) : SpeechEvent

    data class ModelDownloading(
        val languageTag: String,
        val progressPercent: Int?,
        val isScheduled: Boolean = false,
    ) : SpeechEvent

    data class ModelDownloadComplete(val languageTag: String) : SpeechEvent

    data class ModelDownloadFailed(
        val languageTag: String,
        val errorCode: Int,
        val message: String,
    ) : SpeechEvent

    data object NoMatch : SpeechEvent

    /** Another one listens now, such as the assistant over the app, or nobody does any more. */
    data object Interrupted : SpeechEvent

    data class Unavailable(val reason: String) : SpeechEvent

    data class Error(val code: Int, val message: String) : SpeechEvent
}

data class SpeechSupportStatus(
    val available: Boolean,
    val installedLanguages: List<String>,
    val supportedLanguages: List<String>,
    val pendingLanguages: List<String>,
    val resolvedLanguageTag: String?,
    val needsDownload: Boolean,
    val canCheckSupport: Boolean = true,
    val errorMessage: String? = null,
    val configuredLanguages: List<String> = emptyList(),
    val readyLanguages: List<String> = emptyList(),
    val missingLanguages: List<String> = emptyList(),
) {
    val hasMissingLanguages: Boolean
        get() = missingLanguages.isNotEmpty()
}

data class LanguageMatch(
    val resolvedLanguageTag: String?,
    val needsDownload: Boolean,
)

interface SpeechController {
    suspend fun checkSupport(preferredLanguageTag: String? = null): SpeechSupportStatus

    fun downloadModel(languageTag: String, onEvent: (SpeechEvent) -> Unit)

    fun startListening(
        languageTag: String,
        switchLanguages: List<String> = emptyList(),
        onEvent: (SpeechEvent) -> Unit,
    )

    fun stopListening()

    fun cancelListening()

    fun release()
}

fun resolveLanguageMatch(
    requestedTag: String,
    installed: List<String>,
    supported: List<String>,
    pending: List<String>,
): LanguageMatch {
    val normalizedRequested = normalizeLanguageTag(requestedTag)
    if (normalizedRequested.isEmpty()) {
        return LanguageMatch(resolvedLanguageTag = null, needsDownload = false)
    }
    val requestedPrimary = primaryLanguageSubtag(normalizedRequested)

    findLanguageMatch(normalizedRequested, requestedPrimary, installed)?.let { match ->
        return LanguageMatch(resolvedLanguageTag = match, needsDownload = false)
    }
    findLanguageMatch(normalizedRequested, requestedPrimary, pending)?.let { match ->
        return LanguageMatch(resolvedLanguageTag = match, needsDownload = true)
    }
    findLanguageMatch(normalizedRequested, requestedPrimary, supported)?.let { match ->
        return LanguageMatch(resolvedLanguageTag = match, needsDownload = true)
    }
    return LanguageMatch(resolvedLanguageTag = null, needsDownload = false)
}

private val EXTENSION_SUFFIX_REGEX = Regex("""-[uxt]-.*$""", RegexOption.IGNORE_CASE)

/**
 * Strips Unicode/private-use BCP-47 extensions (e.g. `en-US-u-mu-celsius` -> `en-US`)
 * so Android's speech recognizer receives a plain language-region tag without changing
 * the device's regional unit preferences (Celsius / metric).
 */
fun stripLocaleExtensions(tag: String): String {
    val normalized = tag.trim().replace('_', '-')
    if (normalized.isEmpty()) return ""
    val stripped = try {
        val locale = Locale.forLanguageTag(normalized)
        Locale.Builder().setLocale(locale).clearExtensions().build().toLanguageTag()
    } catch (_: RuntimeException) {
        normalized.replace(EXTENSION_SUFFIX_REGEX, "")
    }
    return if (stripped.isBlank() || stripped.equals("und", ignoreCase = true)) {
        normalized.replace(EXTENSION_SUFFIX_REGEX, "").trimEnd('-')
    } else {
        stripped
    }
}

/**
 * Default bilingual speech language list: keeps the device's cleaned primary locale
 * and ensures both English and German are included.
 */
fun defaultSpeechLanguages(systemLocale: Locale = Locale.getDefault()): List<String> {
    val cleanedSystem = stripLocaleExtensions(systemLocale.toLanguageTag()).ifBlank { "en-US" }
    val result = mutableListOf(cleanedSystem)
    val primaries = mutableSetOf(primaryLanguageSubtag(cleanedSystem))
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

/**
 * Parses comma/semicolon-separated language tags, strips `-u-*`/`-x-*`/`-t-*` extensions,
 * deduplicates case-insensitively, and falls back to [defaultSpeechLanguages] when blank.
 */
fun parseConfiguredLanguages(
    raw: String?,
    systemLocale: Locale = Locale.getDefault(),
): List<String> {
    val parsed =
        raw
            ?.split(',', ';')
            ?.map(::stripLocaleExtensions)
            ?.filter { it.isNotBlank() }
            ?.distinctBy { it.lowercase(Locale.ROOT) }
            .orEmpty()
    return parsed.ifEmpty { defaultSpeechLanguages(systemLocale) }
}

fun buildOnDeviceRecognizerIntent(
    languageTag: String,
    switchLanguages: List<String> = emptyList(),
): Intent =
    Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
        val cleanPrimary = stripLocaleExtensions(languageTag).ifBlank { "en-US" }
        val allowed =
            (listOf(cleanPrimary) + switchLanguages.map(::stripLocaleExtensions))
                .filter { it.isNotBlank() }
                .distinctBy { it.lowercase(Locale.ROOT) }

        putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
        putExtra(RecognizerIntent.EXTRA_LANGUAGE, cleanPrimary)
        putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
        putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)
        putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
        putExtra(RecognizerIntent.EXTRA_ENABLE_FORMATTING, RecognizerIntent.FORMATTING_OPTIMIZE_QUALITY)
        putExtra(RecognizerIntent.EXTRA_HIDE_PARTIAL_TRAILING_PUNCTUATION, true)
        putExtra(
            RecognizerIntent.EXTRA_SPEECH_INPUT_COMPLETE_SILENCE_LENGTH_MILLIS,
            COMPLETE_SILENCE_LENGTH_MS,
        )
        putExtra(
            RecognizerIntent.EXTRA_SPEECH_INPUT_POSSIBLY_COMPLETE_SILENCE_LENGTH_MILLIS,
            POSSIBLY_COMPLETE_SILENCE_LENGTH_MS,
        )
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE && allowed.size > 1) {
            val allowedList = ArrayList(allowed)
            putExtra(RecognizerIntent.EXTRA_ENABLE_LANGUAGE_DETECTION, true)
            putExtra(RecognizerIntent.EXTRA_LANGUAGE_DETECTION_ALLOWED_LANGUAGES, allowedList)
            putExtra(
                RecognizerIntent.EXTRA_ENABLE_LANGUAGE_SWITCH,
                RecognizerIntent.LANGUAGE_SWITCH_BALANCED,
            )
            putExtra(RecognizerIntent.EXTRA_LANGUAGE_SWITCH_ALLOWED_LANGUAGES, allowedList)
        }
    }

class OnDeviceSpeechController(context: Context) : SpeechController {
    private val appContext = context.applicationContext ?: context
    private val mainHandler = Handler(Looper.getMainLooper())
    private val mainExecutor = ContextCompat.getMainExecutor(appContext)
    private val sessionCounter = AtomicLong(0L)
    private val currentListener = AtomicReference<((SpeechEvent) -> Unit)?>(null)

    // Only accessed on the main thread.
    private var recognizer: SpeechRecognizer? = null

    override suspend fun checkSupport(preferredLanguageTag: String?): SpeechSupportStatus {
        val configured = parseConfiguredLanguages(preferredLanguageTag)
        val requestedTag = configured.first()

        return withContext(Dispatchers.Main.immediate) {
            if (!isOnDeviceAvailable()) {
                return@withContext SpeechSupportStatus(
                    available = false,
                    installedLanguages = emptyList(),
                    supportedLanguages = emptyList(),
                    pendingLanguages = emptyList(),
                    resolvedLanguageTag = null,
                    needsDownload = false,
                    canCheckSupport = false,
                    errorMessage = "On-device speech recognition is not available on this device.",
                    configuredLanguages = configured,
                )
            }

            val instance =
                runCatching { getOrCreateRecognizer() }.getOrElse { error ->
                    return@withContext SpeechSupportStatus(
                        available = true,
                        installedLanguages = emptyList(),
                        supportedLanguages = emptyList(),
                        pendingLanguages = emptyList(),
                        resolvedLanguageTag = requestedTag,
                        needsDownload = false,
                        canCheckSupport = false,
                        errorMessage = error.message ?: "Unable to initialize speech recognizer.",
                        configuredLanguages = configured,
                    )
                }

            val intent = buildOnDeviceRecognizerIntent(requestedTag)
            val result =
                withTimeoutOrNull(SUPPORT_CHECK_TIMEOUT_MS) {
                    suspendCancellableCoroutine { continuation ->
                        val callback =
                            object : RecognitionSupportCallback {
                                override fun onSupportResult(recognitionSupport: RecognitionSupport) {
                                    if (!continuation.isActive) return
                                    val installed = recognitionSupport.installedOnDeviceLanguages.orEmpty()
                                    val supported = recognitionSupport.supportedOnDeviceLanguages.orEmpty()
                                    val pending = recognitionSupport.pendingOnDeviceLanguages.orEmpty()
                                    val readyList = mutableListOf<String>()
                                    val missingList = mutableListOf<String>()
                                    for (tag in configured) {
                                        val match =
                                            resolveLanguageMatch(
                                                requestedTag = tag,
                                                installed = installed,
                                                supported = supported,
                                                pending = pending,
                                            )
                                        when {
                                            match.resolvedLanguageTag != null && !match.needsDownload -> {
                                                readyList += match.resolvedLanguageTag
                                            }
                                            match.resolvedLanguageTag != null -> {
                                                missingList += match.resolvedLanguageTag
                                            }
                                            else -> {
                                                missingList += tag
                                            }
                                        }
                                    }
                                    val readyLanguages = readyList.distinctBy { it.lowercase(Locale.ROOT) }
                                    val missingLanguages = missingList.distinctBy { it.lowercase(Locale.ROOT) }
                                    val resolvedPrimary = readyLanguages.firstOrNull() ?: missingLanguages.firstOrNull()
                                    continuation.resume(
                                        SpeechSupportStatus(
                                            available = true,
                                            installedLanguages = installed,
                                            supportedLanguages = supported,
                                            pendingLanguages = pending,
                                            resolvedLanguageTag = resolvedPrimary,
                                            needsDownload = readyLanguages.isEmpty() && missingLanguages.isNotEmpty(),
                                            canCheckSupport = true,
                                            configuredLanguages = configured,
                                            readyLanguages = readyLanguages,
                                            missingLanguages = missingLanguages,
                                        ),
                                    )
                                }

                                override fun onError(error: Int) {
                                    if (!continuation.isActive) return
                                    if (error == SpeechRecognizer.ERROR_CANNOT_CHECK_SUPPORT) {
                                        continuation.resume(
                                            SpeechSupportStatus(
                                                available = true,
                                                installedLanguages = emptyList(),
                                                supportedLanguages = emptyList(),
                                                pendingLanguages = emptyList(),
                                                resolvedLanguageTag = requestedTag,
                                                needsDownload = false,
                                                canCheckSupport = false,
                                                configuredLanguages = configured,
                                            ),
                                        )
                                    } else {
                                        if (shouldDestroyRecognizer(error)) {
                                            destroyRecognizerOnMain()
                                        }
                                        val languageSpecific =
                                            error == SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED ||
                                                error == SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE
                                        continuation.resume(
                                            SpeechSupportStatus(
                                                available = true,
                                                installedLanguages = emptyList(),
                                                supportedLanguages = emptyList(),
                                                pendingLanguages = emptyList(),
                                                resolvedLanguageTag = if (languageSpecific) null else requestedTag,
                                                needsDownload = error == SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE,
                                                canCheckSupport = languageSpecific,
                                                errorMessage = errorMessageForCode(error),
                                                configuredLanguages = configured,
                                                missingLanguages = if (error == SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE) configured else emptyList(),
                                            ),
                                        )
                                    }
                                }
                            }

                        try {
                            instance.checkRecognitionSupport(intent, mainExecutor, callback)
                        } catch (error: RuntimeException) {
                            if (continuation.isActive) {
                                continuation.resume(
                                    SpeechSupportStatus(
                                        available = true,
                                        installedLanguages = emptyList(),
                                        supportedLanguages = emptyList(),
                                        pendingLanguages = emptyList(),
                                        resolvedLanguageTag = requestedTag,
                                        needsDownload = false,
                                        canCheckSupport = false,
                                        errorMessage = error.message ?: "Failed to check speech support.",
                                        configuredLanguages = configured,
                                    ),
                                )
                            }
                        }
                    }
                }

            result ?: SpeechSupportStatus(
                available = true,
                installedLanguages = emptyList(),
                supportedLanguages = emptyList(),
                pendingLanguages = emptyList(),
                resolvedLanguageTag = requestedTag,
                needsDownload = false,
                canCheckSupport = false,
                errorMessage = "Timed out checking on-device speech support.",
                configuredLanguages = configured,
            )
        }
    }

    override fun downloadModel(
        languageTag: String,
        onEvent: (SpeechEvent) -> Unit,
    ) {
        val cleanTag = stripLocaleExtensions(languageTag).ifBlank { "en-US" }
        runOnMain {
            if (!isOnDeviceAvailable()) {
                onEvent(SpeechEvent.Unavailable("On-device speech recognition is not available on this device."))
                return@runOnMain
            }

            val instance =
                runCatching { getOrCreateRecognizer() }.getOrElse { error ->
                    onEvent(
                        SpeechEvent.ModelDownloadFailed(
                            languageTag = cleanTag,
                            errorCode = SpeechRecognizer.ERROR_CLIENT,
                            message = error.message ?: "Unable to initialize speech recognizer.",
                        ),
                    )
                    return@runOnMain
                }

            val intent = buildOnDeviceRecognizerIntent(cleanTag)
            runCatching {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                    instance.triggerModelDownload(
                        intent,
                        mainExecutor,
                        object : ModelDownloadListener {
                            override fun onProgress(completedPercent: Int) {
                                onEvent(
                                    SpeechEvent.ModelDownloading(
                                        languageTag = cleanTag,
                                        progressPercent = completedPercent.coerceIn(0, 100),
                                        isScheduled = false,
                                    ),
                                )
                            }

                            override fun onScheduled() {
                                onEvent(
                                    SpeechEvent.ModelDownloading(
                                        languageTag = cleanTag,
                                        progressPercent = null,
                                        isScheduled = true,
                                    ),
                                )
                            }

                            override fun onSuccess() {
                                onEvent(SpeechEvent.ModelDownloadComplete(cleanTag))
                            }

                            override fun onError(error: Int) {
                                if (error == SpeechRecognizer.ERROR_CANNOT_LISTEN_TO_DOWNLOAD_EVENTS) {
                                    onEvent(
                                        SpeechEvent.ModelDownloading(
                                            languageTag = cleanTag,
                                            progressPercent = null,
                                            isScheduled = false,
                                        ),
                                    )
                                } else {
                                    if (shouldDestroyRecognizer(error)) {
                                        destroyRecognizerOnMain()
                                    }
                                    onEvent(
                                        SpeechEvent.ModelDownloadFailed(
                                            languageTag = cleanTag,
                                            errorCode = error,
                                            message = errorMessageForCode(error),
                                        ),
                                    )
                                }
                            }
                        },
                    )
                } else {
                    instance.triggerModelDownload(intent)
                    onEvent(
                        SpeechEvent.ModelDownloading(
                            languageTag = cleanTag,
                            progressPercent = null,
                            isScheduled = false,
                        ),
                    )
                }
            }.onFailure { error ->
                onEvent(
                    SpeechEvent.ModelDownloadFailed(
                        languageTag = cleanTag,
                        errorCode = SpeechRecognizer.ERROR_CLIENT,
                        message = error.message ?: "Failed to start language model download.",
                    ),
                )
            }
        }
    }

    override fun startListening(
        languageTag: String,
        switchLanguages: List<String>,
        onEvent: (SpeechEvent) -> Unit,
    ) {
        val sessionId = sessionCounter.incrementAndGet()
        replaceListener(onEvent)
        runOnMain {
            if (sessionId != sessionCounter.get()) return@runOnMain

            if (!isOnDeviceAvailable()) {
                onEvent(SpeechEvent.Unavailable("On-device speech recognition is not available on this device."))
                return@runOnMain
            }

            val instance =
                runCatching { getOrCreateRecognizer() }.getOrElse { error ->
                    onEvent(
                        SpeechEvent.Error(
                            code = SpeechRecognizer.ERROR_CLIENT,
                            message = error.message ?: "Unable to initialize speech recognizer.",
                        ),
                    )
                    return@runOnMain
                }

            instance.setRecognitionListener(
                object : RecognitionListener {
                    override fun onReadyForSpeech(params: Bundle?) {
                        if (sessionId != sessionCounter.get()) return
                        onEvent(SpeechEvent.Ready)
                    }

                    override fun onBeginningOfSpeech() = Unit

                    override fun onRmsChanged(rmsdB: Float) {
                        if (sessionId != sessionCounter.get()) return
                        onEvent(SpeechEvent.RmsChanged(rmsdB))
                    }

                    override fun onBufferReceived(buffer: ByteArray?) = Unit

                    override fun onEndOfSpeech() = Unit

                    override fun onError(error: Int) {
                        if (sessionId != sessionCounter.get()) return
                        when (error) {
                            SpeechRecognizer.ERROR_NO_MATCH,
                            SpeechRecognizer.ERROR_SPEECH_TIMEOUT,
                            -> onEvent(SpeechEvent.NoMatch)

                            else -> {
                                if (shouldDestroyRecognizer(error)) {
                                    destroyRecognizerOnMain()
                                }
                                onEvent(SpeechEvent.Error(error, errorMessageForCode(error)))
                            }
                        }
                    }

                    override fun onResults(results: Bundle?) {
                        if (sessionId != sessionCounter.get()) return
                        val text = extractBestTranscript(results)
                        if (text != null) {
                            onEvent(SpeechEvent.FinalResult(text))
                        } else {
                            onEvent(SpeechEvent.NoMatch)
                        }
                    }

                    override fun onPartialResults(partialResults: Bundle?) {
                        if (sessionId != sessionCounter.get()) return
                        val text = extractBestTranscript(partialResults) ?: return
                        onEvent(SpeechEvent.PartialResult(text))
                    }

                    override fun onLanguageDetection(results: Bundle) {
                        if (sessionId != sessionCounter.get()) return
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                            val detected = results.getString(SpeechRecognizer.DETECTED_LANGUAGE)?.trim()
                            if (!detected.isNullOrEmpty()) {
                                onEvent(SpeechEvent.LanguageDetected(stripLocaleExtensions(detected)))
                            }
                        }
                    }

                    override fun onEvent(
                        eventType: Int,
                        params: Bundle?,
                    ) = Unit
                },
            )

            runCatching {
                instance.startListening(buildOnDeviceRecognizerIntent(languageTag, switchLanguages))
            }.onFailure { error ->
                if (sessionId != sessionCounter.get()) return@onFailure
                destroyRecognizerOnMain()
                onEvent(
                    SpeechEvent.Error(
                        code = SpeechRecognizer.ERROR_CLIENT,
                        message = error.message ?: "Failed to start listening.",
                    ),
                )
            }
        }
    }

    override fun stopListening() {
        runOnMain {
            try {
                recognizer?.stopListening()
            } catch (_: Throwable) {
            }
        }
    }

    override fun cancelListening() {
        sessionCounter.incrementAndGet()
        replaceListener(null)
        runOnMain {
            try {
                recognizer?.cancel()
            } catch (_: Throwable) {
            }
        }
    }

    private fun replaceListener(next: ((SpeechEvent) -> Unit)?) {
        val interrupted = currentListener.getAndSet(next) ?: return
        runOnMain { interrupted(SpeechEvent.Interrupted) }
    }

    override fun release() {
        sessionCounter.incrementAndGet()
        runOnMain {
            destroyRecognizerOnMain()
        }
    }

    private fun isOnDeviceAvailable(): Boolean =
        runCatching { SpeechRecognizer.isOnDeviceRecognitionAvailable(appContext) }.getOrDefault(false)

    private fun getOrCreateRecognizer(): SpeechRecognizer {
        recognizer?.let { return it }
        return SpeechRecognizer.createOnDeviceSpeechRecognizer(appContext).also { recognizer = it }
    }

    private fun destroyRecognizerOnMain() {
        val current = recognizer
        recognizer = null
        if (current != null) {
            try {
                current.destroy()
            } catch (_: Throwable) {
            }
        }
    }

    private fun runOnMain(block: () -> Unit) {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            block()
        } else {
            mainHandler.post(block)
        }
    }
}

private fun normalizeLanguageTag(tag: String): String = tag.trim().replace('_', '-')

private fun primaryLanguageSubtag(normalizedTag: String): String = normalizedTag.substringBefore('-').lowercase(Locale.ROOT)

private fun findLanguageMatch(
    normalizedRequested: String,
    requestedPrimary: String,
    candidates: List<String>,
): String? {
    val nonBlank = candidates.filter { it.isNotBlank() }
    nonBlank.firstOrNull { normalizeLanguageTag(it).equals(normalizedRequested, ignoreCase = true) }?.let { return it }
    return nonBlank.firstOrNull {
        primaryLanguageSubtag(normalizeLanguageTag(it)) == requestedPrimary
    }
}

private fun extractBestTranscript(bundle: Bundle?): String? =
    bundle
        ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
        ?.firstOrNull { it.isNotBlank() }
        ?.trim()

private fun shouldDestroyRecognizer(errorCode: Int): Boolean =
    errorCode == SpeechRecognizer.ERROR_RECOGNIZER_BUSY ||
        errorCode == SpeechRecognizer.ERROR_SERVER_DISCONNECTED

private fun errorMessageForCode(code: Int): String =
    when (code) {
        SpeechRecognizer.ERROR_NETWORK_TIMEOUT -> "Network operation timed out."
        SpeechRecognizer.ERROR_NETWORK -> "Network error during speech recognition."
        SpeechRecognizer.ERROR_AUDIO -> "Audio recording error."
        SpeechRecognizer.ERROR_SERVER -> "Speech recognition service error."
        SpeechRecognizer.ERROR_CLIENT -> "Speech recognition client error."
        SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> "No speech input detected."
        SpeechRecognizer.ERROR_NO_MATCH -> "No speech match found."
        SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> "Speech recognizer is busy."
        SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> "Microphone permission is required."
        SpeechRecognizer.ERROR_TOO_MANY_REQUESTS -> "Too many speech recognition requests."
        SpeechRecognizer.ERROR_SERVER_DISCONNECTED -> "Speech recognition service disconnected."
        SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED -> "Selected language is not supported on-device."
        SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE -> "Selected language model is not downloaded yet."
        SpeechRecognizer.ERROR_CANNOT_CHECK_SUPPORT -> "Unable to check on-device language support."
        else ->
            if (
                Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE &&
                code == SpeechRecognizer.ERROR_CANNOT_LISTEN_TO_DOWNLOAD_EVENTS
            ) {
                "Cannot observe model download progress."
            } else {
                "Speech recognition error ($code)."
            }
    }
