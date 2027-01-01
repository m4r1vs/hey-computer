package io.github.m4r1vs.heycomputer.wear.notify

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
import androidx.core.app.RemoteInput
import androidx.core.content.ContextCompat
import androidx.wear.ongoing.OngoingActivity
import androidx.wear.ongoing.Status
import io.github.m4r1vs.heycomputer.data.UrlNormalizer
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.notify.TurnNotificationDeduplicator
import io.github.m4r1vs.heycomputer.notify.buildLiveContent
import io.github.m4r1vs.heycomputer.notify.compactNotificationText
import io.github.m4r1vs.heycomputer.notify.failReasonTitle
import io.github.m4r1vs.heycomputer.notify.notificationIdFor
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.wear.MainActivity
import io.github.m4r1vs.heycomputer.wear.R
import io.github.m4r1vs.heycomputer.wear.data.WearTurnSnapshot
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.NodePresentation
import io.github.m4r1vs.heycomputer.wire.NodePresentationKind
import io.github.m4r1vs.heycomputer.wire.NotificationAction
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

class WearNotificationManager(
    context: Context,
    scope: CoroutineScope,
    private val activeTurn: StateFlow<WearTurnSnapshot?>,
) {
    companion object {
        const val SERVICE_NOTIFICATION_ID = 1001
        const val PAIRING_NOTIFICATION_ID = 1002
        const val CONNECTION_CHANNEL_ID = "hey_computer_wear_connection"
        const val LIVE_CHANNEL_ID = "hey_computer_wear_live_turn"
        const val COMPLETED_CHANNEL_ID = "hey_computer_wear_completed"

        const val ACTION_CANCEL_TURN = "io.github.m4r1vs.heycomputer.wear.action.CANCEL_TURN"
        const val ACTION_ANSWER_QUESTION = "io.github.m4r1vs.heycomputer.wear.action.ANSWER_QUESTION"
        const val ACTION_REPLY = "io.github.m4r1vs.heycomputer.wear.action.REPLY"

        const val EXTRA_CONVERSATION_ID = "io.github.m4r1vs.heycomputer.wear.extra.CONVERSATION_ID"
        const val EXTRA_TURN_ID = "io.github.m4r1vs.heycomputer.wear.extra.TURN_ID"
        const val EXTRA_ANSWER = "io.github.m4r1vs.heycomputer.wear.extra.ANSWER"
        const val EXTRA_TITLE = "io.github.m4r1vs.heycomputer.wear.extra.TITLE"
        const val EXTRA_BODY = "io.github.m4r1vs.heycomputer.wear.extra.BODY"
        const val EXTRA_IS_QUESTION = "io.github.m4r1vs.heycomputer.wear.extra.IS_QUESTION"
        const val EXTRA_OPEN_ACTIVE_TURN = "io.github.m4r1vs.heycomputer.wear.extra.OPEN_ACTIVE_TURN"
        const val EXTRA_NOTIFICATION_ID = "io.github.m4r1vs.heycomputer.wear.extra.NOTIFICATION_ID"

        private const val REQUEST_CODE_OPEN_LIVE = 1001
        private const val REQUEST_CODE_CANCEL = 1002
        private const val MAX_TITLE_CHARS = 50
        private const val MAX_PREVIEW_CHARS = 100
        private const val PENDING_INTENT_FLAGS =
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
    }

    private val appContext = context.applicationContext
    private val notificationManagerCompat = NotificationManagerCompat.from(appContext)
    private val deduplicator = TurnNotificationDeduplicator()

    private val activityResumed = MutableStateFlow(false)
    private val viewingConversationId = MutableStateFlow<Long?>(null)
    val isActivityResumed: Boolean get() = activityResumed.value

    init {
        ensureChannels()
        scope.launch {
            activeTurn.collect { snapshot ->
                handleActiveTurnTerminal(snapshot)
            }
        }
    }

    fun setMainActivityState(resumed: Boolean, conversationId: Long?) {
        activityResumed.value = resumed
        viewingConversationId.value = conversationId
        if (resumed && conversationId != null) {
            cancel(notificationIdFor(conversationId, null, null))
            val currentTurn = activeTurn.value
            if (currentTurn != null && currentTurn.conversationId == conversationId) {
                val turnId = currentTurn.turnId
                if (turnId != null && turnId > 0L) {
                    deduplicator.markViewed(turnId)
                }
            }
        }
    }

    fun hasNotificationPermission(): Boolean =
        ContextCompat.checkSelfPermission(
            appContext,
            Manifest.permission.POST_NOTIFICATIONS,
        ) == PackageManager.PERMISSION_GRANTED &&
            notificationManagerCompat.areNotificationsEnabled()

    fun onServerPushPresent(
        eventId: String,
        conversationId: Long?,
        turnId: Long?,
        item: NodePresentation,
    ) {
        val viewing = isUserViewing(conversationId, turnId)
        if (!deduplicator.shouldNotifyServerPush(eventId, turnId, viewing)) {
            return
        }
        if (!hasNotificationPermission()) {
            return
        }
        val isQuestion = item.kind == NodePresentationKind.QUESTION
        deduplicator.recordNotified(eventId, turnId, turnGoesOn = isQuestion)
        val rawBody = item.text.ifEmpty { item.body }
        showMessageNotification(
            notificationId = notificationIdFor(conversationId, turnId, eventId),
            title = item.title,
            rawBody = rawBody,
            actions = item.actions,
            conversationId = conversationId,
            turnId = turnId,
            isQuestion = isQuestion,
        )
    }

    fun onServerPushDismiss(conversationId: Long, turnId: Long?) {
        if (turnId != null && turnId > 0L) {
            deduplicator.markViewed(turnId)
        }
        cancel(notificationIdFor(conversationId, null, null))
    }

    fun cancelMessage(notificationId: Int) {
        if (notificationId >= 0 && notificationId != SERVICE_NOTIFICATION_ID) {
            cancel(notificationId)
        }
    }

    fun showPairingReadyNotification(dashboardUrl: String, rawPairingLink: String) {
        if (!hasNotificationPermission()) return
        val host = UrlNormalizer.serverName(dashboardUrl)
        val intent = Intent(appContext, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
            putExtra(MainActivity.EXTRA_PAIRING_LINK, rawPairingLink)
        }
        val pendingIntent = PendingIntent.getActivity(
            appContext,
            PAIRING_NOTIFICATION_ID,
            intent,
            PENDING_INTENT_FLAGS,
        )
        val notification = NotificationCompat.Builder(appContext, COMPLETED_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_hey_computer)
            .setContentTitle("Enroll watch?")
            .setContentText("Tap to confirm $host")
            .setAutoCancel(true)
            .setContentIntent(pendingIntent)
            .build()
        notify(PAIRING_NOTIFICATION_ID, notification)
    }

    fun cancelPairingNotification() {
        cancel(PAIRING_NOTIFICATION_ID)
    }

    /**
     * Builds the foreground service notification. When a turn is active/waiting, attaches a Wear
     * [OngoingActivity] so the watch face displays a live status chip.
     */
    fun buildForegroundNotification(
        snapshot: WearTurnSnapshot?,
        connectionState: WsConnectionState,
    ): Notification {
        if (snapshot != null && snapshot.isLive) {
            val elapsedMs = (System.currentTimeMillis() - snapshot.startedAtMs).coerceAtLeast(0L)
            val content = buildLiveContent(
                hasTurnId = snapshot.turnId != null,
                progressStatus = snapshot.progressStatus,
                latestStatusNote = snapshot.statusNotes.lastOrNull()?.text,
                streamedText = WearNotificationPolicy.formatWatchNotificationBody(snapshot.streamedText),
                pendingQuestionText = snapshot.pendingQuestion?.question,
                elapsedMs = elapsedMs,
            )
            val openIntent = buildOpenAppPendingIntent(
                requestCode = REQUEST_CODE_OPEN_LIVE,
                conversationId = snapshot.conversationId,
                turnId = snapshot.turnId,
                title = snapshot.promptText,
                body = null,
                isQuestion = snapshot.pendingQuestion != null,
                openActiveTurn = true,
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
                .setCategory(NotificationCompat.CATEGORY_PROGRESS)
                .setContentIntent(openIntent)

            val conversationId = snapshot.conversationId
            if (snapshot.pendingQuestion?.kind == QuestionKind.YES_NO && conversationId != null) {
                for (answer in listOf(SharedCopy.shared.turn.yes, SharedCopy.shared.turn.no)) {
                    builder.addAction(
                        0,
                        answer,
                        buildAnswerPendingIntent(SERVICE_NOTIFICATION_ID, conversationId, answer),
                    )
                }
            }
            val turnId = snapshot.turnId
            if (turnId != null && turnId > 0L) {
                builder.addAction(0, SharedCopy.shared.composer.stop, buildCancelPendingIntent(turnId))
            }

            val statusText = if (content.isQuestion) {
                SharedCopy.shared.turn.needsInputShort
            } else {
                content.shortCriticalText
            }
            val ongoingStatus = Status.Builder()
                .addTemplate(statusText)
                .build()
            OngoingActivity.Builder(appContext, SERVICE_NOTIFICATION_ID, builder)
                .setStaticIcon(R.drawable.ic_stat_hey_computer)
                .setTouchIntent(openIntent)
                .setStatus(ongoingStatus)
                .build()
                .apply(appContext)

            return builder.build()
        }

        val statusLabel = when (connectionState) {
            is WsConnectionState.Connected -> SharedCopy.shared.status.connected
            WsConnectionState.Connecting -> SharedCopy.shared.status.connecting
            WsConnectionState.Revoked -> SharedCopy.shared.status.revoked
            is WsConnectionState.Error -> SharedCopy.shared.status.error
            WsConnectionState.Disconnected -> SharedCopy.shared.status.offline
        }
        val openHomeIntent = buildOpenAppPendingIntent(
            requestCode = REQUEST_CODE_OPEN_LIVE,
            conversationId = null,
            turnId = null,
            title = null,
            body = null,
            isQuestion = false,
            openActiveTurn = false,
        )
        return NotificationCompat.Builder(appContext, CONNECTION_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_hey_computer)
            .setContentTitle(SharedCopy.shared.brand.app)
            .setContentText(statusLabel)
            .setOngoing(true)
            .setSilent(true)
            .setOnlyAlertOnce(true)
            .setPriority(NotificationCompat.PRIORITY_MIN)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setContentIntent(openHomeIntent)
            .build()
    }

    private fun handleActiveTurnTerminal(snapshot: WearTurnSnapshot?) {
        if (snapshot == null || snapshot.isLive) return
        val viewing = isUserViewing(snapshot.conversationId, snapshot.turnId)
        if (snapshot.isCompleted) {
            if (deduplicator.shouldNotifyLocalCompletion(snapshot.turnId, viewing) &&
                hasNotificationPermission()
            ) {
                deduplicator.recordNotified(eventId = null, turnId = snapshot.turnId)
                showMessageNotification(
                    notificationId = notificationIdFor(snapshot.conversationId, snapshot.turnId, null),
                    title = snapshot.promptText,
                    rawBody = snapshot.streamedText,
                    actions = WearNotificationPolicy.WATCH_ANSWER_ACTIONS,
                    conversationId = snapshot.conversationId,
                    turnId = snapshot.turnId,
                    isQuestion = false,
                )
            }
            return
        }
        if (snapshot.failReason == FailReason.CANCELLED) return
        if ((snapshot.failReason != null || snapshot.errorMessage != null) &&
            deduplicator.shouldNotifyLocalCompletion(snapshot.turnId, viewing) &&
            hasNotificationPermission()
        ) {
            deduplicator.recordNotified(eventId = null, turnId = snapshot.turnId)
            showMessageNotification(
                notificationId = notificationIdFor(snapshot.conversationId, snapshot.turnId, null),
                title = failReasonTitle(snapshot.failReason),
                rawBody = snapshot.errorMessage.orEmpty(),
                actions = emptyList(),
                conversationId = snapshot.conversationId,
                turnId = snapshot.turnId,
                isQuestion = false,
            )
        }
    }

    private fun isUserViewing(conversationId: Long?, turnId: Long?): Boolean {
        if (!activityResumed.value) return false
        val viewingConv = viewingConversationId.value
        if (conversationId != null && viewingConv == conversationId) return true
        val active = activeTurn.value
        if (active != null) {
            if (conversationId != null && active.conversationId == conversationId) return true
            if (turnId != null && turnId > 0L && active.turnId == turnId) return true
        }
        return false
    }

    private fun showMessageNotification(
        notificationId: Int,
        title: String,
        rawBody: String,
        actions: List<NotificationAction>,
        conversationId: Long?,
        turnId: Long?,
        isQuestion: Boolean,
    ) {
        val displayBody = WearNotificationPolicy.formatWatchNotificationBody(rawBody)
        val preview = compactNotificationText(displayBody, MAX_PREVIEW_CHARS, displayBody)
        val openIntent = buildOpenAppPendingIntent(
            requestCode = notificationId,
            conversationId = conversationId,
            turnId = turnId,
            title = title,
            body = rawBody,
            isQuestion = isQuestion,
            openActiveTurn = false,
        )
        val builder = NotificationCompat.Builder(appContext, COMPLETED_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_hey_computer)
            .setContentTitle(compactNotificationText(title, MAX_TITLE_CHARS, SharedCopy.shared.brand.app))
            .setContentText(preview)
            .setStyle(NotificationCompat.BigTextStyle().bigText(displayBody))
            .setAutoCancel(true)
            .setContentIntent(openIntent)

        for (action in WearNotificationPolicy.offeredWatchActions(actions, conversationId, turnId, isQuestion)) {
            when (action.id) {
                "yes", "no" -> if (conversationId != null) {
                    val answer = if (action.id == "yes") SharedCopy.shared.turn.yes else SharedCopy.shared.turn.no
                    builder.addAction(
                        0,
                        action.label,
                        buildAnswerPendingIntent(notificationId, conversationId, answer),
                    )
                }

                "reply" -> builder.addAction(
                    NotificationCompat.Action.Builder(
                        0,
                        action.label,
                        buildReplyPendingIntent(notificationId, conversationId, turnId, isQuestion),
                    )
                        .addRemoteInput(RemoteInput.Builder(EXTRA_ANSWER).setLabel(action.label).build())
                        .setAllowGeneratedReplies(isQuestion)
                        .build(),
                )
            }
        }
        notify(notificationId, builder.build())
    }

    private fun ensureChannels() {
        val manager = appContext.getSystemService(NotificationManager::class.java) ?: return
        val connectionChannel = NotificationChannel(
            CONNECTION_CHANNEL_ID,
            appContext.getString(R.string.notification_channel_connection_name),
            NotificationManager.IMPORTANCE_MIN,
        ).apply {
            description = appContext.getString(R.string.notification_channel_connection_desc)
            setSound(null, null)
            enableVibration(false)
            setShowBadge(false)
        }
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
            NotificationManager.IMPORTANCE_HIGH,
        ).apply {
            description = appContext.getString(R.string.notification_channel_completed_desc)
        }
        manager.createNotificationChannel(connectionChannel)
        manager.createNotificationChannel(liveChannel)
        manager.createNotificationChannel(completedChannel)
    }

    private fun buildOpenAppPendingIntent(
        requestCode: Int,
        conversationId: Long?,
        turnId: Long?,
        title: String?,
        body: String?,
        isQuestion: Boolean,
        openActiveTurn: Boolean,
    ): PendingIntent {
        val intent = Intent(appContext, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
            conversationId?.let { putExtra(EXTRA_CONVERSATION_ID, it) }
            turnId?.let { putExtra(EXTRA_TURN_ID, it) }
            title?.let { putExtra(EXTRA_TITLE, it) }
            body?.let { putExtra(EXTRA_BODY, it) }
            putExtra(EXTRA_IS_QUESTION, isQuestion)
            putExtra(EXTRA_OPEN_ACTIVE_TURN, openActiveTurn)
        }
        return PendingIntent.getActivity(appContext, requestCode, intent, PENDING_INTENT_FLAGS)
    }

    private fun buildCancelPendingIntent(turnId: Long): PendingIntent {
        val intent = Intent(appContext, WearNotificationActionReceiver::class.java).apply {
            action = ACTION_CANCEL_TURN
            putExtra(EXTRA_TURN_ID, turnId)
        }
        return PendingIntent.getBroadcast(appContext, REQUEST_CODE_CANCEL, intent, PENDING_INTENT_FLAGS)
    }

    private fun buildAnswerPendingIntent(
        notificationId: Int,
        conversationId: Long,
        answer: String,
    ): PendingIntent = buildButtonPendingIntent(
        ACTION_ANSWER_QUESTION,
        notificationId,
        button = answer,
        PENDING_INTENT_FLAGS,
    ) {
        putExtra(EXTRA_CONVERSATION_ID, conversationId)
        putExtra(EXTRA_ANSWER, answer)
    }

    private fun buildReplyPendingIntent(
        notificationId: Int,
        conversationId: Long?,
        turnId: Long?,
        isQuestion: Boolean,
    ): PendingIntent = buildButtonPendingIntent(
        ACTION_REPLY,
        notificationId,
        button = "reply",
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
    ) {
        putExtra(EXTRA_IS_QUESTION, isQuestion)
        conversationId?.let { putExtra(EXTRA_CONVERSATION_ID, it) }
        turnId?.let { putExtra(EXTRA_TURN_ID, it) }
    }

    private fun buildButtonPendingIntent(
        action: String,
        notificationId: Int,
        button: String,
        flags: Int,
        extras: Intent.() -> Unit,
    ): PendingIntent {
        val intent = Intent(appContext, WearNotificationActionReceiver::class.java).apply {
            this.action = action
            identifier = "$notificationId:$button"
            putExtra(EXTRA_NOTIFICATION_ID, notificationId)
            extras()
        }
        return PendingIntent.getBroadcast(appContext, notificationId, intent, flags)
    }

    @SuppressLint("MissingPermission")
    private fun notify(id: Int, notification: Notification) {
        if (hasNotificationPermission()) {
            notificationManagerCompat.notify(id, notification)
        }
    }

    private fun cancel(id: Int) {
        notificationManagerCompat.cancel(id)
    }
}
