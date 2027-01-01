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
import androidx.core.app.RemoteInput
import androidx.core.content.ContextCompat
import io.github.m4r1vs.heycomputer.MainActivity
import io.github.m4r1vs.heycomputer.R
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.markdown.MarkdownNative
import io.github.m4r1vs.heycomputer.markdown.plainTextOrSource
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.NodePresentation
import io.github.m4r1vs.heycomputer.wire.NodePresentationKind
import io.github.m4r1vs.heycomputer.wire.NotificationAction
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
    private val overlayViewingActiveTurn: StateFlow<Boolean> = MutableStateFlow(false),
) {
    companion object {
        const val EXTRA_CONVERSATION_ID = "io.github.m4r1vs.heycomputer.extra.CONVERSATION_ID"
        const val EXTRA_OPEN_ACTIVE_TURN = "io.github.m4r1vs.heycomputer.extra.OPEN_ACTIVE_TURN"
        const val ACTION_CANCEL_TURN = "io.github.m4r1vs.heycomputer.action.CANCEL_TURN"
        const val ACTION_ANSWER_QUESTION = "io.github.m4r1vs.heycomputer.action.ANSWER_QUESTION"
        const val ACTION_REPLY = "io.github.m4r1vs.heycomputer.action.REPLY"
        const val ACTION_COPY = "io.github.m4r1vs.heycomputer.action.COPY"
        const val EXTRA_TURN_ID = "io.github.m4r1vs.heycomputer.extra.TURN_ID"
        const val EXTRA_ANSWER = "io.github.m4r1vs.heycomputer.extra.ANSWER"
        const val EXTRA_TEXT = "io.github.m4r1vs.heycomputer.extra.TEXT"
        const val EXTRA_IS_QUESTION = "io.github.m4r1vs.heycomputer.extra.IS_QUESTION"
        const val EXTRA_NOTIFICATION_ID = "io.github.m4r1vs.heycomputer.extra.NOTIFICATION_ID"

        private const val REQUEST_CODE_OPEN_LIVE = 1001
        private const val REQUEST_CODE_CANCEL = 1002
        private const val TICK_INTERVAL_MS = 1_000L
        private const val MAX_COMPLETED_TITLE_CHARS = 60
        private const val MAX_COMPLETED_PREVIEW_CHARS = 120
        private const val PENDING_INTENT_FLAGS =
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
    }

    private val appContext = context.applicationContext
    private val notificationManagerCompat = NotificationManagerCompat.from(appContext)
    private val deduplicator = TurnNotificationDeduplicator()

    private val mainActivityResumed = MutableStateFlow(false)
    private val mainActivityConversationId = MutableStateFlow<Long?>(null)

    /**
     * What to show and what to take away, in the order it was decided. Markdown takes too long to
     * read for the main thread, and a dismissal must not overtake the text it is about.
     */
    private val changes = ChangeQueue(scope)

    /** The live update worth showing. Those that a newer one or the end of the turn overtook are not. */
    @Volatile
    private var latestLive: Any? = null

    private var trackedTurnKey: Any? = null
    private var trackedTurnStartMs: Long = 0L
    private var tickerJob: Job? = null

    init {
        ensureChannels()
        scope.launch {
            combine(
                activeTurn,
                overlayViewingActiveTurn,
                mainActivityResumed,
                mainActivityConversationId,
            ) { snapshot, _, _, _ -> snapshot }
                .collect { snapshot -> handleActiveTurnUpdate(snapshot) }
        }
    }

    fun setMainActivityState(resumed: Boolean, conversationId: Long?) {
        mainActivityResumed.value = resumed
        mainActivityConversationId.value = conversationId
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

    fun isUserViewing(conversationId: Long?, turnId: Long?): Boolean =
        isViewingTurn(
            conversationId = conversationId,
            turnId = turnId,
            overlayViewingActiveTurn = overlayViewingActiveTurn.value,
            activeTurn = activeTurn.value,
            mainActivityResumed = mainActivityResumed.value,
            mainActivityConversationId = mainActivityConversationId.value,
        )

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
        postMessage(
            notificationId = notificationIdFor(conversationId, turnId, eventId),
            title = item.title,
            body = { plainTextOrSource(item.body) },
            text = item.text.ifEmpty { item.body },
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
            cancelLiveNotification()
            resetTrackedTurn()
            return
        }

        val isLive = snapshot.isStreaming || snapshot.pendingQuestion != null
        if (isLive) {
            updateTrackedTurnStart(snapshot)
            if (isUserViewingActiveTurn(snapshot)) {
                stopTicker()
                cancelLiveNotification()
            } else if (hasNotificationPermission()) {
                postLiveNotification(snapshot)
                startTickerIfNeeded()
            } else {
                stopTicker()
                cancelLiveNotification()
            }
            return
        }

        stopTicker()
        cancelLiveNotification()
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
        isViewingActiveTurn(
            snapshot = snapshot,
            overlayViewingActiveTurn = overlayViewingActiveTurn.value,
            mainActivityResumed = mainActivityResumed.value,
            mainActivityConversationId = mainActivityConversationId.value,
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
        val update = Any()
        latestLive = update
        changes.add {
            if (latestLive === update) showLiveNotification(snapshot, elapsedMs)
        }
    }

    fun cancelLiveNotification() {
        latestLive = null
        cancel(LIVE_NOTIFICATION_ID)
    }

    /** The one that a button belongs to. The live one goes on until its turn ends. */
    fun cancelMessage(notificationId: Int) {
        if (notificationId >= 0 && notificationId != LIVE_NOTIFICATION_ID) cancel(notificationId)
    }

    private fun showLiveNotification(snapshot: ActiveTurnSnapshot, elapsedMs: Long) {
        val content = buildLiveContent(
            hasTurnId = snapshot.turnId != null,
            progressStatus = snapshot.progressStatus,
            latestStatusNote = snapshot.statusNotes.lastOrNull()?.text,
            streamedText = plainTextOrSource(snapshot.streamedMarkdown),
            pendingQuestionText = snapshot.pendingQuestion?.question?.let { plainTextOrSource(it) },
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

        val conversationId = snapshot.conversationId
        if (snapshot.pendingQuestion?.kind == QuestionKind.YES_NO && conversationId != null) {
            for (answer in listOf(SharedCopy.shared.turn.yes, SharedCopy.shared.turn.no)) {
                val intent = buildAnswerPendingIntent(LIVE_NOTIFICATION_ID, conversationId, answer)
                builder.addAction(0, answer, intent)
            }
        }

        val turnId = snapshot.turnId
        if (turnId != null && turnId > 0L) {
            builder.addAction(
                0,
                SharedCopy.shared.composer.stop,
                buildCancelPendingIntent(turnId),
            )
        }

        notify(LIVE_NOTIFICATION_ID, builder.build())
    }

    private fun postCompletedNotification(snapshot: ActiveTurnSnapshot) {
        val answer = snapshot.streamedMarkdown.trim()
        postMessage(
            notificationId = notificationIdFor(snapshot.conversationId, snapshot.turnId, null),
            title = snapshot.promptText,
            // An answer that is only a card says what it is.
            body = { plainTextOrSource(answer).ifEmpty { snapshot.widgets.joinToString { it.title } } },
            text = MarkdownNative.sourceWithoutSlots(answer) ?: answer,
            actions = ANSWER_ACTIONS,
            conversationId = snapshot.conversationId,
            turnId = snapshot.turnId,
            isQuestion = false,
        )
    }

    private fun postFailedNotification(snapshot: ActiveTurnSnapshot) {
        postMessage(
            notificationId = notificationIdFor(snapshot.conversationId, snapshot.turnId, null),
            title = failReasonTitle(snapshot.failReason),
            body = { snapshot.errorMessage.orEmpty() },
            text = "",
            actions = emptyList(),
            conversationId = snapshot.conversationId,
            turnId = snapshot.turnId,
            isQuestion = false,
        )
    }

    /**
     * The [title] can be the request, which is no Markdown. The [body] is asked for in the background,
     * and the [text] is what the copy button gives.
     */
    private fun postMessage(
        notificationId: Int,
        title: String,
        body: () -> String,
        text: String,
        actions: List<NotificationAction>,
        conversationId: Long?,
        turnId: Long?,
        isQuestion: Boolean,
    ) {
        changes.add {
            val shown = body().trim().ifEmpty { "Tap to open" }
            showMessage(notificationId, title, shown, text, actions, conversationId, turnId, isQuestion)
        }
    }

    private fun showMessage(
        notificationId: Int,
        title: String,
        body: String,
        text: String,
        actions: List<NotificationAction>,
        conversationId: Long?,
        turnId: Long?,
        isQuestion: Boolean,
    ) {
        val preview = compactNotificationText(body, MAX_COMPLETED_PREVIEW_CHARS, body)
        val builder = NotificationCompat.Builder(appContext, COMPLETED_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_hey_computer)
            .setContentTitle(compactNotificationText(title, MAX_COMPLETED_TITLE_CHARS, SharedCopy.shared.brand.app))
            .setContentText(preview)
            .setStyle(NotificationCompat.BigTextStyle().bigText(body))
            .setAutoCancel(true)
            .setContentIntent(
                buildOpenAppPendingIntent(
                    requestCode = notificationId,
                    conversationId = conversationId,
                    openActiveTurn = conversationId == null && turnId != null,
                ),
            )
        for (action in offeredActions(actions, conversationId, turnId, isQuestion, text)) {
            when (action.id) {
                "yes", "no" -> if (conversationId != null) {
                    val answer = if (action.id == "yes") SharedCopy.shared.turn.yes else SharedCopy.shared.turn.no
                    val intent = buildAnswerPendingIntent(notificationId, conversationId, answer)
                    builder.addAction(0, action.label, intent)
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

                "copy" -> builder.addAction(0, action.label, buildCopyPendingIntent(notificationId, text))
            }
        }
        notify(notificationId, builder.build())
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
        // The system puts the typed text into it.
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
    ) {
        putExtra(EXTRA_IS_QUESTION, isQuestion)
        conversationId?.let { putExtra(EXTRA_CONVERSATION_ID, it) }
        turnId?.let { putExtra(EXTRA_TURN_ID, it) }
    }

    private fun buildCopyPendingIntent(notificationId: Int, text: String): PendingIntent =
        buildButtonPendingIntent(ACTION_COPY, notificationId, button = "copy", PENDING_INTENT_FLAGS) {
            putExtra(EXTRA_TEXT, text)
        }

    private fun buildButtonPendingIntent(
        action: String,
        notificationId: Int,
        button: String,
        flags: Int,
        extras: Intent.() -> Unit,
    ): PendingIntent {
        val intent = Intent(appContext, TurnNotificationActionReceiver::class.java).apply {
            this.action = action
            // Extras do not tell two pending intents apart, but this does.
            identifier = "$notificationId:$button"
            putExtra(EXTRA_NOTIFICATION_ID, notificationId)
            extras()
        }
        return PendingIntent.getBroadcast(appContext, notificationId, intent, flags)
    }

    @SuppressLint("MissingPermission")
    private fun notify(id: Int, notification: Notification) {
        if (hasNotificationPermission()) notificationManagerCompat.notify(id, notification)
    }

    private fun cancel(id: Int) = changes.add { notificationManagerCompat.cancel(id) }
}

internal fun isViewingActiveTurn(
    snapshot: ActiveTurnSnapshot,
    overlayViewingActiveTurn: Boolean,
    mainActivityResumed: Boolean,
    mainActivityConversationId: Long?,
): Boolean =
    overlayViewingActiveTurn || (
        mainActivityResumed &&
            snapshot.conversationId != null &&
            mainActivityConversationId == snapshot.conversationId
        )

internal fun isViewingTurn(
    conversationId: Long?,
    turnId: Long?,
    overlayViewingActiveTurn: Boolean,
    activeTurn: ActiveTurnSnapshot?,
    mainActivityResumed: Boolean,
    mainActivityConversationId: Long?,
): Boolean {
    if (mainActivityResumed &&
        conversationId != null &&
        mainActivityConversationId == conversationId
    ) {
        return true
    }
    if (overlayViewingActiveTurn && activeTurn != null) {
        val matchesConversation = conversationId != null && activeTurn.conversationId == conversationId
        val matchesTurn = turnId != null && turnId > 0L && activeTurn.turnId == turnId
        if (matchesConversation || matchesTurn) {
            return true
        }
    }
    return false
}
