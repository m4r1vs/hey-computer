package io.github.m4r1vs.heycomputer.assistant

import android.os.Bundle
import android.service.voice.VoiceInteractionService
import android.service.voice.VoiceInteractionSession
import io.github.m4r1vs.heycomputer.HeyComputerApp

class HeyComputerVoiceInteractionService : VoiceInteractionService() {
    override fun onReady() {
        super.onReady()
        setDisabledShowContext(
            VoiceInteractionSession.SHOW_WITH_ASSIST or
                VoiceInteractionSession.SHOW_WITH_SCREENSHOT,
        )
        // Touching container keeps mTLS WebSocket and PhoneRpcDispatcher warm when set as default assistant.
        (application as? HeyComputerApp)?.container
    }

    override fun onLaunchVoiceAssistFromKeyguard() {
        showSession(Bundle(), 0)
    }
}
