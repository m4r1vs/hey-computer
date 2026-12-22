package io.github.m4r1vs.heycomputer.notify

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationManagerCompat
import io.github.m4r1vs.heycomputer.HeyComputerApp
import kotlinx.coroutines.launch

class TurnNotificationActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        val action = intent?.action ?: return
        val app = context.applicationContext as? HeyComputerApp ?: return
        val container = app.container
        val pendingResult = goAsync()
        container.applicationScope.launch {
            try {
                when (action) {
                    TurnNotificationManager.ACTION_CANCEL_TURN -> {
                        val turnId = intent.getLongExtra(TurnNotificationManager.EXTRA_TURN_ID, -1L)
                        if (turnId > 0L) {
                            container.repository.cancelTurn(turnId)
                            NotificationManagerCompat.from(context.applicationContext)
                                .cancel(LIVE_NOTIFICATION_ID)
                        }
                    }

                    TurnNotificationManager.ACTION_ANSWER_QUESTION -> {
                        val conversationId = intent.getLongExtra(
                            TurnNotificationManager.EXTRA_CONVERSATION_ID,
                            -1L,
                        )
                        val answer = intent.getStringExtra(TurnNotificationManager.EXTRA_ANSWER)
                        if (conversationId >= 0L && !answer.isNullOrBlank()) {
                            container.repository.answerQuestion(conversationId, answer)
                        }
                    }
                }
            } finally {
                pendingResult.finish()
            }
        }
    }
}
