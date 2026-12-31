package io.github.m4r1vs.heycomputer.assistant

import android.os.Bundle
import android.service.voice.VoiceInteractionService
import android.service.voice.VoiceInteractionSession
import io.github.m4r1vs.heycomputer.HeyComputerApp

class HeyComputerVoiceInteractionService : VoiceInteractionService() {
    private val showOverlayCallback: (Boolean, Boolean) -> Boolean =
        { showActiveTurn, showCompletedTurn ->
            val args = Bundle().apply {
                if (showActiveTurn) {
                    putBoolean(AssistantIntents.EXTRA_SHOW_ACTIVE_TURN, true)
                }
                if (showCompletedTurn) {
                    putBoolean(AssistantIntents.EXTRA_SHOW_COMPLETED_TURN, true)
                }
            }
            runCatching {
                showSession(args, 0)
                true
            }.getOrDefault(false)
        }

    override fun onReady() {
        super.onReady()
        setDisabledShowContext(
            VoiceInteractionSession.SHOW_WITH_ASSIST or
                VoiceInteractionSession.SHOW_WITH_SCREENSHOT,
        )
        // Touching container keeps mTLS WebSocket and PhoneRpcDispatcher warm when set as default assistant,
        // and registers the callback used to auto-open the overlay on runtime questions or phone-control completion.
        (application as? HeyComputerApp)?.container?.setVoiceInteractionShowOverlay(showOverlayCallback)
    }

    override fun onShutdown() {
        (application as? HeyComputerApp)?.container?.clearVoiceInteractionShowOverlay(showOverlayCallback)
        super.onShutdown()
    }

    override fun onLaunchVoiceAssistFromKeyguard() {
        showSession(Bundle(), 0)
    }
}
