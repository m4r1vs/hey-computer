package io.github.m4r1vs.heycomputer.wear.notify

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.core.app.RemoteInput
import io.github.m4r1vs.heycomputer.wear.WearApp
import io.github.m4r1vs.heycomputer.wire.InputSource
import kotlinx.coroutines.launch

class WearNotificationActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        val action = intent?.action ?: return
        val notificationId = intent.getIntExtra(WearNotificationManager.EXTRA_NOTIFICATION_ID, -1)
        val spoken = RemoteInput.getResultsFromIntent(intent)
            ?.getCharSequence(WearNotificationManager.EXTRA_ANSWER)
            ?.toString()
            ?.trim()
        val app = context.applicationContext as? WearApp ?: return
        val container = app.container
        val pendingResult = goAsync()
        container.applicationScope.launch {
            try {
                when (action) {
                    WearNotificationManager.ACTION_CANCEL_TURN -> {
                        val turnId = intent.getLongExtra(WearNotificationManager.EXTRA_TURN_ID, -1L)
                        if (turnId > 0L) {
                            container.repository.cancelTurn(turnId)
                        }
                    }

                    WearNotificationManager.ACTION_ANSWER_QUESTION -> {
                        val conversationId = intent.getLongExtra(
                            WearNotificationManager.EXTRA_CONVERSATION_ID,
                            -1L,
                        )
                        val answer = intent.getStringExtra(WearNotificationManager.EXTRA_ANSWER)
                        if (conversationId >= 0L && !answer.isNullOrBlank()) {
                            val result = container.repository.answerQuestion(conversationId, answer)
                            if (result.isSuccess) {
                                container.notificationManager.cancelMessage(notificationId)
                            }
                        }
                    }

                    WearNotificationManager.ACTION_REPLY -> {
                        val conversationId = intent.getLongExtra(
                            WearNotificationManager.EXTRA_CONVERSATION_ID,
                            -1L,
                        )
                        val turnId = intent.getLongExtra(WearNotificationManager.EXTRA_TURN_ID, -1L)
                        if (!spoken.isNullOrEmpty()) {
                            if (intent.getBooleanExtra(WearNotificationManager.EXTRA_IS_QUESTION, false)) {
                                if (conversationId >= 0L) {
                                    container.repository.answerQuestion(conversationId, spoken)
                                }
                            } else {
                                container.repository.startAsk(
                                    text = spoken,
                                    source = InputSource.VOICE,
                                    replyToTurnId = turnId.takeIf { it > 0L },
                                    forceNew = turnId <= 0L,
                                )
                            }
                        }
                        container.notificationManager.cancelMessage(notificationId)
                    }
                }
            } finally {
                pendingResult.finish()
            }
        }
    }
}
