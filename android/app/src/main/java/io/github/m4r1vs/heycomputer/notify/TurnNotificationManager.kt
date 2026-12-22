package io.github.m4r1vs.heycomputer.notify

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import io.github.m4r1vs.heycomputer.MainActivity
import io.github.m4r1vs.heycomputer.R
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

class TurnNotificationManager(
    private val context: Context,
    private val scope: CoroutineScope,
    private val activeTurn: StateFlow<ActiveTurnSnapshot?>,
) {
    companion object {
        const val EXTRA_CONVERSATION_ID = "io.github.m4r1vs.heycomputer.extra.CONVERSATION_ID"
        const val EXTRA_OPEN_ACTIVE_TURN = "io.github.m4r1vs.heycomputer.extra.OPEN_ACTIVE_TURN"
        const val ACTION_CANCEL_TURN = "io.github.m4r1vs.heycomputer.action.CANCEL_TURN"
        const val ACTION_ANSWER_QUESTION = "io.github.m4r1vs.heycomputer.action.ANSWER_QUESTION"
        const val EXTRA_TURN_ID = "io.github.m4r1vs.heycomputer.extra.TURN_ID"
        const val EXTRA_ANSWER = "io.github.m4r1vs.heycomputer.extra.ANSWER"

        private const val REQUEST_CODE_OPEN_LIVE = 1001
        private const val REQUEST_CODE_CANCEL = 1002
        private const val REQUEST_CODE_ANSWER_YES = 1003
        private const val REQUEST_CODE_ANSWER_NO = 1004
        private const val TICK_INTERVAL_MS = 1_000L
        private const val MAX_COMPLETED_TITLE_CHARS = 60
        private const val MAX_COMPLETED_PREVIEW_CHARS = 120
        private const val PENDING_INTENT_FLAGS =
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
    }

    private val appContext = context.applicationContext
    private val notificationManagerCompat = NotificationManagerCompat.from(appContext)
    private val deduplicator = TurnNotificationDeduplicator()

    private val overlayVisible = MutableStateFlow(false)
    private val mainActivityResumed = MutableStateFlow(false)
    private val mainActivityConversationId = MutableStateFlow<Long?>(null)

    private var trackedTurnKey: Any? = null
    private var trackedTurnStartMs: Long = 0L
    private var tickerJob: Job? = null

    init {
        ensureChannels()
        scope.launch {
            combine(
                activeTurn,
                overlayVisible,
                mainActivityResumed,
                mainActivityConversationId,
            ) { snapshot, _, _, _ -> snapshot }
                .collect { snapshot -> handleActiveTurnUpdate(snapshot) }
        }
    }

    fun setOverlayVisible(visible: Boolean) {
        overlayVisible.value = visible
    }

    fun setMainActivityState(resumed: Boolean, conversationId: Long?) {
        mainActivityResumed.value = resumed
        mainActivityConversationId.value = conversationId
        if (resumed && conversationId != null) {
            cancelSafely(notificationIdFor(conversationId, null, null))
            val currentTurn = activeTurn.value
            if (currentTurn != null && currentTurn.conversationId == conversationId) {
                val turnId = currentTurn.turnId
                if (turnId != null && turnId > 0L) {
                    deduplicator.markViewed(turnId)
                }
            }
        }
    }

    fun isUserViewing(conversationId: Long?, turnId: Long?): Boolean {
        if (mainActivityResumed.value &&
            conversationId != null &&
            mainActivityConversationId.value == conversationId
        ) {
            return true
        }
        val active = activeTurn.value
        if (overlayVisible.value && active != null) {
            val matchesConversation = conversationId != null && active.conversationId == conversationId
            val matchesTurn = turnId != null && turnId > 0L && active.turnId == turnId
            if (matchesConversation || matchesTurn) {
                return true
            }
        }
        return false
    }

    fun hasNotificationPermission(): Boolean =
        ContextCompat.checkSelfPermission(
            appContext,
            Manifest.permission.POST_NOTIFICATIONS,
        ) == PackageManager.PERMISSION_GRANTED &&
            notificationManagerCompat.areNotificationsEnabled()

    fun canPostPromotedNotifications(): Boolean =
        try {
            notificationManagerCompat.canPostPromotedNotifications()
        } catch (_: Throwable) {
            false
        }

    fun onServerPushPresent(
        eventId: String,
        conversationId: Long?,
        turnId: Long?,
        title: String,
        body: String,
        kind: String,
    ) {
        val viewing = isUserViewing(conversationId, turnId)
        if (!deduplicator.shouldNotifyServerPush(eventId, turnId, viewing)) {
            return
        }
        if (!hasNotificationPermission()) {
            return
        }
        deduplicator.recordNotified(eventId, turnId)
        val notificationId = notificationIdFor(conversationId, turnId, eventId)
        val cleanTitle = compactNotificationText(title, MAX_COMPLETED_TITLE_CHARS, "Hey Computer")
        val fullBody = body.trim().ifEmpty { "Tap to open" }
        val preview = compactNotificationText(fullBody, MAX_COMPLETED_PREVIEW_CHARS, "Tap to open")
        val notification = NotificationCompat.Builder(appContext, COMPLETED_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_hey_computer)
            .setContentTitle(cleanTitle)
            .setContentText(preview)
            .setStyle(NotificationCompat.BigTextStyle().bigText(fullBody))
            .setAutoCancel(true)
            .setContentIntent(
                buildOpenAppPendingIntent(
                    requestCode = notificationId,
                    conversationId = conversationId,
                    openActiveTurn = false,
                ),
            )
            .build()
        notifySafely(notificationId, notification)
    }

    fun onServerPushDismiss(conversationId: Long, turnId: Long?) {
        if (turnId != null && turnId > 0L) {
            deduplicator.markViewed(turnId)
        }
        cancelSafely(notificationIdFor(conversationId, null, null))
    }

    private fun ensureChannels() {
        val manager = appContext.getSystemService(NotificationManager::class.java) ?: return
        val liveChannel = NotificationChannel(
            LIVE_CHANNEL_ID,
            appContext.getString(R.string.notification_channel_live_name),
            NotificationManager.IMPORTANCE_DEFAULT,
        ).apply {
            description = appContext.getString(R.string.notification_channel_live_desc)
            setSound(null, null)
            enableVibration(false)
            setShowBadge(false)
        }
        val completedChannel = NotificationChannel(
            COMPLETED_CHANNEL_ID,
            appContext.getString(R.string.notification_channel_completed_name),
            NotificationManager.IMPORTANCE_DEFAULT,
        ).apply {
            description = appContext.getString(R.string.notification_channel_completed_desc)
        }
        manager.createNotificationChannel(liveChannel)
        manager.createNotificationChannel(completedChannel)
    }

    private fun handleActiveTurnUpdate(snapshot: ActiveTurnSnapshot?) {
        if (snapshot == null) {
            stopTicker()
            cancelSafely(LIVE_NOTIFICATION_ID)
            resetTrackedTurn()
            return
        }

        val isLive = snapshot.isStreaming || snapshot.pendingQuestion != null
        if (isLive) {
            updateTrackedTurnStart(snapshot)
            if (isUserViewingActiveTurn(snapshot)) {
                stopTicker()
                cancelSafely(LIVE_NOTIFICATION_ID)
            } else if (hasNotificationPermission()) {
                postLiveNotification(snapshot)
                startTickerIfNeeded()
            } else {
                stopTicker()
                cancelSafely(LIVE_NOTIFICATION_ID)
            }
            return
        }

        stopTicker()
        cancelSafely(LIVE_NOTIFICATION_ID)
        resetTrackedTurn()

        val viewing = isUserViewingActiveTurn(snapshot)
        if (snapshot.isCompleted) {
            if (deduplicator.shouldNotifyLocalCompletion(snapshot.turnId, viewing) &&
                hasNotificationPermission()
            ) {
                deduplicator.recordNotified(eventId = null, turnId = snapshot.turnId)
                postCompletedNotification(snapshot)
            }
            return
        }

        if (snapshot.failReason == FailReason.CANCELLED) {
            return
        }

        if ((snapshot.failReason != null || snapshot.errorMessage != null) &&
            deduplicator.shouldNotifyLocalCompletion(snapshot.turnId, viewing) &&
            hasNotificationPermission()
        ) {
            deduplicator.recordNotified(eventId = null, turnId = snapshot.turnId)
            postFailedNotification(snapshot)
        }
    }

    private fun isUserViewingActiveTurn(snapshot: ActiveTurnSnapshot): Boolean =
        overlayVisible.value || (
            mainActivityResumed.value &&
                snapshot.conversationId != null &&
                mainActivityConversationId.value == snapshot.conversationId
            )

    private fun updateTrackedTurnStart(snapshot: ActiveTurnSnapshot) {
        val promptKey = "prompt:${snapshot.promptText}"
        val convKey = snapshot.conversationId?.let { "conv:$it" }
        val newKey: Any = snapshot.turnId ?: convKey ?: promptKey

        val isUpgradeFromPreAccepted =
            (trackedTurnKey == promptKey || (convKey != null && trackedTurnKey == convKey)) &&
                snapshot.turnId != null

        if (trackedTurnKey == null) {
            trackedTurnKey = newKey
            trackedTurnStartMs = System.currentTimeMillis()
        } else if (isUpgradeFromPreAccepted) {
            trackedTurnKey = newKey
        } else if (trackedTurnKey != newKey) {
            trackedTurnKey = newKey
            trackedTurnStartMs = System.currentTimeMillis()
        }
    }

    private fun resetTrackedTurn() {
        trackedTurnKey = null
        trackedTurnStartMs = 0L
    }

    private fun startTickerIfNeeded() {
        if (tickerJob?.isActive == true) return
        tickerJob = scope.launch {
            while (isActive) {
                delay(TICK_INTERVAL_MS)
                val current = activeTurn.value
                val isLive = current != null && (current.isStreaming || current.pendingQuestion != null)
                if (!isLive || isUserViewingActiveTurn(current) || !hasNotificationPermission()) {
                    tickerJob = null
                    break
                }
                postLiveNotification(current)
            }
        }
    }

    private fun stopTicker() {
        tickerJob?.cancel()
        tickerJob = null
    }

    private fun postLiveNotification(snapshot: ActiveTurnSnapshot) {
        val elapsedMs = (System.currentTimeMillis() - trackedTurnStartMs).coerceAtLeast(0L)
        val content = buildLiveContent(
            promptText = snapshot.promptText,
            hasTurnId = snapshot.turnId != null,
            progressStatus = snapshot.progressStatus,
            latestStatusNote = snapshot.statusNotes.lastOrNull()?.text,
            streamedMarkdown = snapshot.streamedMarkdown,
            pendingQuestionText = snapshot.pendingQuestion?.question,
            elapsedMs = elapsedMs,
        )

        val builder = NotificationCompat.Builder(appContext, LIVE_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_hey_computer)
            .setContentTitle(content.title)
            .setContentText(content.text)
            .setOngoing(true)
            .setRequestPromotedOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setShowWhen(false)
            .setShortCriticalText(content.shortCriticalText)
            .setStyle(
                NotificationCompat.ProgressStyle()
                    .setProgress(content.progressPercent)
                    .setStyledByProgress(true),
            )
            .setContentIntent(
                buildOpenAppPendingIntent(
                    requestCode = REQUEST_CODE_OPEN_LIVE,
                    conversationId = snapshot.conversationId,
                    openActiveTurn = true,
                ),
            )

        val question = snapshot.pendingQuestion
        val conversationId = snapshot.conversationId
        if (question?.kind == QuestionKind.YES_NO && conversationId != null) {
            builder.addAction(
                0,
                "Yes",
                buildAnswerPendingIntent(
                    requestCode = REQUEST_CODE_ANSWER_YES,
                    conversationId = conversationId,
                    answer = "yes",
                ),
            )
            builder.addAction(
                0,
                "No",
                buildAnswerPendingIntent(
                    requestCode = REQUEST_CODE_ANSWER_NO,
                    conversationId = conversationId,
                    answer = "no",
                ),
            )
        }

        val turnId = snapshot.turnId
        if (turnId != null && turnId > 0L) {
            builder.addAction(
                0,
                "Cancel",
                buildCancelPendingIntent(turnId),
            )
        }

        notifySafely(LIVE_NOTIFICATION_ID, builder.build())
    }

    private fun postCompletedNotification(snapshot: ActiveTurnSnapshot) {
        val notificationId = notificationIdFor(snapshot.conversationId, snapshot.turnId, null)
        val title = compactNotificationText(snapshot.promptText, MAX_COMPLETED_TITLE_CHARS, "Reply ready")
        val fullBody = snapshot.streamedMarkdown.trim().ifEmpty { "Tap to view reply." }
        val preview = compactNotificationText(fullBody, MAX_COMPLETED_PREVIEW_CHARS, "Tap to view reply.")
        val notification = NotificationCompat.Builder(appContext, COMPLETED_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_hey_computer)
            .setContentTitle(title)
            .setContentText(preview)
            .setStyle(NotificationCompat.BigTextStyle().bigText(fullBody))
            .setAutoCancel(true)
            .setContentIntent(
                buildOpenAppPendingIntent(
                    requestCode = notificationId,
                    conversationId = snapshot.conversationId,
                    openActiveTurn = snapshot.conversationId == null,
                ),
            )
            .build()
        notifySafely(notificationId, notification)
    }

    private fun postFailedNotification(snapshot: ActiveTurnSnapshot) {
        val notificationId = notificationIdFor(snapshot.conversationId, snapshot.turnId, null)
        val title = compactNotificationText(snapshot.promptText, MAX_COMPLETED_TITLE_CHARS, "Request failed")
        val fullBody = snapshot.errorMessage?.trim()?.takeIf { it.isNotEmpty() }
            ?: "Assistant request could not complete."
        val preview = compactNotificationText(fullBody, MAX_COMPLETED_PREVIEW_CHARS, fullBody)
        val notification = NotificationCompat.Builder(appContext, COMPLETED_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_hey_computer)
            .setContentTitle(title)
            .setContentText(preview)
            .setStyle(NotificationCompat.BigTextStyle().bigText(fullBody))
            .setAutoCancel(true)
            .setContentIntent(
                buildOpenAppPendingIntent(
                    requestCode = notificationId,
                    conversationId = snapshot.conversationId,
                    openActiveTurn = snapshot.conversationId == null,
                ),
            )
            .build()
        notifySafely(notificationId, notification)
    }

    private fun buildOpenAppPendingIntent(
        requestCode: Int,
        conversationId: Long?,
        openActiveTurn: Boolean,
    ): PendingIntent {
        val intent = Intent(appContext, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
            if (conversationId != null) {
                putExtra(EXTRA_CONVERSATION_ID, conversationId)
            }
            if (openActiveTurn) {
                putExtra(EXTRA_OPEN_ACTIVE_TURN, true)
            }
        }
        return PendingIntent.getActivity(appContext, requestCode, intent, PENDING_INTENT_FLAGS)
    }

    private fun buildCancelPendingIntent(turnId: Long): PendingIntent {
        val intent = Intent(appContext, TurnNotificationActionReceiver::class.java).apply {
            action = ACTION_CANCEL_TURN
            putExtra(EXTRA_TURN_ID, turnId)
        }
        return PendingIntent.getBroadcast(appContext, REQUEST_CODE_CANCEL, intent, PENDING_INTENT_FLAGS)
    }

    private fun buildAnswerPendingIntent(
        requestCode: Int,
        conversationId: Long,
        answer: String,
    ): PendingIntent {
        val intent = Intent(appContext, TurnNotificationActionReceiver::class.java).apply {
            action = ACTION_ANSWER_QUESTION
            putExtra(EXTRA_CONVERSATION_ID, conversationId)
            putExtra(EXTRA_ANSWER, answer)
        }
        return PendingIntent.getBroadcast(appContext, requestCode, intent, PENDING_INTENT_FLAGS)
    }

    @SuppressLint("MissingPermission")
    private fun notifySafely(id: Int, notification: Notification) {
        if (!hasNotificationPermission()) return
        try {
            notificationManagerCompat.notify(id, notification)
        } catch (_: SecurityException) {
            // Permission may have been revoked between check and notify.
        }
    }

    private fun cancelSafely(id: Int) {
        try {
            notificationManagerCompat.cancel(id)
        } catch (_: Throwable) {
            // Best-effort cancellation.
        }
    }
}
