package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechEvent
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** @property percent null while Android does not say. */
internal data class SpeechDownload(
    val isRunning: Boolean = false,
    val text: String? = null,
    val percent: Int? = null,
    val isError: Boolean = false,
)

/**
 * Downloads speech models one after the other: Android takes one request at a time.
 *
 * Android does not always say how a download ends. A new [start] therefore takes the place of one that
 * still runs, [onRecheck] makes room for one, and [onReady] ends it once the models turn out to be there.
 */
internal class SpeechDownloads(
    private val speechController: SpeechController,
    private val onFinished: () -> Unit,
) {
    private val _state = MutableStateFlow(SpeechDownload())
    val state: StateFlow<SpeechDownload> = _state.asStateFlow()

    /** Counts the starts, so that a late event of an earlier one is ignored. */
    private var run = 0

    fun start(languages: List<String>) {
        if (languages.isEmpty()) return
        download(languages, 0, ++run)
    }

    /**
     * The user looks again: shows what is known now. Whatever Android still reports of a running download is
     * shown again.
     */
    fun onRecheck() {
        _state.value = SpeechDownload()
    }

    fun onReady() {
        run++
        _state.value = SpeechDownload()
    }

    private fun download(languages: List<String>, index: Int, ofRun: Int) {
        if (index == languages.size) {
            _state.value = SpeechDownload(text = "Downloaded ${languages.joinToString(", ")}.")
            onFinished()
            return
        }
        val step = if (languages.size == 1) "" else " (${index + 1}/${languages.size})"
        _state.value = SpeechDownload(isRunning = true, text = "Requesting ${languages[index]}$step…")
        speechController.downloadModel(languages[index]) { event ->
            if (ofRun != run) return@downloadModel
            when (event) {
                is SpeechEvent.ModelDownloading -> _state.value = SpeechDownload(
                    isRunning = true,
                    percent = event.progressPercent,
                    text = when {
                        event.progressPercent != null ->
                            "Downloading ${event.languageTag}$step: ${event.progressPercent}%"
                        event.isScheduled -> "Download scheduled for ${event.languageTag}$step"
                        else -> "Downloading ${event.languageTag}$step…"
                    },
                )
                is SpeechEvent.ModelDownloadComplete -> download(languages, index + 1, ofRun)
                is SpeechEvent.ModelDownloadFailed -> fail("${event.languageTag}: ${event.message}")
                is SpeechEvent.Unavailable -> fail(event.reason)
                else -> Unit
            }
        }
    }

    private fun fail(reason: String) {
        run++
        _state.value = SpeechDownload(text = reason, isError = true)
    }
}
