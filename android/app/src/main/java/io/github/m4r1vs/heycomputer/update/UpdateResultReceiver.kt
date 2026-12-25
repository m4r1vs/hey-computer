package io.github.m4r1vs.heycomputer.update

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.util.Log
import androidx.core.app.NotificationCompat
import io.github.m4r1vs.heycomputer.HeyComputerApp
import io.github.m4r1vs.heycomputer.R

/** What Android says about an installation. After a successful one, a new process gets it. */
class UpdateResultReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
        Log.i("AppUpdate", "installation status $status")
        // Also connects the new process to the server, if nothing else has started it.
        val updater = (context.applicationContext as HeyComputerApp).container.appUpdater
        if (status == PackageInstaller.STATUS_SUCCESS) {
            cancelQuestion(context)
            return
        }
        if (updater == null) return
        val sessionId = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1)
        if (status != PackageInstaller.STATUS_PENDING_USER_ACTION) {
            val message = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)
            updater.onNotInstalled(sessionId, message ?: "Android refused the installation ($status)")
            return
        }
        val question = intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java) ?: return
        if (!updater.onNotInstalled(sessionId, message = null)) return
        if (updater.isUserWaiting) {
            context.startActivity(question.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        } else {
            context.getSystemService(NotificationManager::class.java).askLater(context, question)
        }
    }

    // An app in the background may not open the question itself.
    private fun NotificationManager.askLater(context: Context, question: Intent) {
        createNotificationChannel(
            NotificationChannel(
                CHANNEL_ID,
                context.getString(R.string.notification_channel_updates_name),
                NotificationManager.IMPORTANCE_LOW,
            ).apply { description = context.getString(R.string.notification_channel_updates_desc) },
        )
        val open = PendingIntent.getActivity(
            context,
            0,
            question,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_CANCEL_CURRENT,
        )
        notify(
            NOTIFICATION_TAG,
            0,
            NotificationCompat.Builder(context, CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_stat_hey_computer)
                .setContentTitle(context.getString(R.string.notification_update_title))
                .setContentText(context.getString(R.string.notification_update_text))
                .setContentIntent(open)
                .setAutoCancel(true)
                .build(),
        )
    }

    companion object {
        private const val CHANNEL_ID = "app_updates"
        private const val NOTIFICATION_TAG = "app_update"

        fun cancelQuestion(context: Context) =
            context.getSystemService(NotificationManager::class.java).cancel(NOTIFICATION_TAG, 0)
    }
}
