package io.github.m4r1vs.heycomputer.notify

import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.RemoteInput
import io.github.m4r1vs.heycomputer.HeyComputerApp
import io.github.m4r1vs.heycomputer.wire.InputSource
import kotlinx.coroutines.launch

class TurnNotificationActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        val action = intent?.action ?: return
        val notificationId = intent.getIntExtra(TurnNotificationManager.EXTRA_NOTIFICATION_ID, -1)
        val typed = RemoteInput.getResultsFromIntent(intent)
            ?.getCharSequence(TurnNotificationManager.EXTRA_ANSWER)
            ?.toString()
            ?.trim()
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
                            val answered = container.repository.answerQuestion(conversationId, answer)
                            if (answered.isSuccess) cancel(context, notificationId)
                        }
                    }

                    TurnNotificationManager.ACTION_REPLY -> {
                        val conversationId = intent.getLongExtra(
                            TurnNotificationManager.EXTRA_CONVERSATION_ID,
                            -1L,
                        )
                        val turnId = intent.getLongExtra(TurnNotificationManager.EXTRA_TURN_ID, -1L)
                        if (!typed.isNullOrEmpty()) {
                            if (intent.getBooleanExtra(TurnNotificationManager.EXTRA_IS_QUESTION, false)) {
                                container.repository.answerQuestion(conversationId, typed)
                            } else {
                                container.repository.startAsk(
                                    text = typed,
                                    source = InputSource.TYPED,
                                    replyToTurnId = turnId,
                                )
                            }
                        }
                        // It shows the text as being sent until it is replaced or gone.
                        cancel(context, notificationId)
                    }

                    TurnNotificationManager.ACTION_COPY -> {
                        val text = intent.getStringExtra(TurnNotificationManager.EXTRA_TEXT).orEmpty()
                        context.getSystemService(ClipboardManager::class.java)
                            ?.setPrimaryClip(ClipData.newPlainText("Hey Computer", text))
                    }
                }
            } finally {
                pendingResult.finish()
            }
        }
    }

    private fun cancel(context: Context, notificationId: Int) {
        // The live one goes on until its turn ends.
        if (notificationId >= 0 && notificationId != LIVE_NOTIFICATION_ID) {
            NotificationManagerCompat.from(context.applicationContext).cancel(notificationId)
        }
    }
}
