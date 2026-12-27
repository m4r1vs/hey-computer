package io.github.m4r1vs.heycomputer.ui.reference

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechEvent
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import io.github.m4r1vs.heycomputer.stt.parseConfiguredLanguages
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** What Android says about the phone. If it [isChanging], it grants what it is asked for, after a moment. */
internal class ReferencePhone(private val view: MainReference, private val isChanging: Boolean) {
    private val scope = MainScope()
    private val initial = if (isChanging) view.permissions.copy(notificationsGranted = false) else view.permissions

    var hasMicrophone by mutableStateOf(view.isReady && !isChanging)
        private set
    var permissions by mutableStateOf(initial)
        private set
    var speechSupport by mutableStateOf(view.speechSupport)
        private set

    fun grantMicrophone() = change { hasMicrophone = true }

    fun grantNotifications() = change { permissions = permissions.copy(notificationsGranted = true) }

    fun refresh(languages: String) {
        if (isChanging) scope.launch { speechSupport = view.speech.checkSupport(languages.ifBlank { null }) }
    }

    private fun change(grant: () -> Unit) {
        if (!isChanging) return
        scope.launch {
            delay(400)
            grant()
        }
    }
}

/** Has [installed] and downloads what else it is asked for. */
internal class ChangingSpeech(private val scope: CoroutineScope = MainScope()) : SpeechController {
    private val installed = mutableSetOf("en-US")

    fun support(languages: List<String>) = SpeechSupportStatus(
        available = true,
        installedLanguages = installed.toList(),
        supportedLanguages = listOf("en-US", "en-GB", "de-DE"),
        pendingLanguages = emptyList(),
        resolvedLanguageTag = "en-US",
        needsDownload = false,
        configuredLanguages = languages,
        readyLanguages = languages.filter { it in installed },
        missingLanguages = languages.filter { it !in installed },
    )

    override suspend fun checkSupport(preferredLanguageTag: String?) =
        support(parseConfiguredLanguages(preferredLanguageTag ?: "en-US, de-DE"))

    override fun downloadModel(languageTag: String, onEvent: (SpeechEvent) -> Unit) {
        scope.launch {
            for (percent in 0..100 step 5) {
                onEvent(SpeechEvent.ModelDownloading(languageTag, percent))
                delay(90)
            }
            installed += languageTag
            onEvent(SpeechEvent.ModelDownloadComplete(languageTag))
        }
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
