package io.github.m4r1vs.heycomputer.wear.service

import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import io.github.m4r1vs.heycomputer.wear.WearApp
import io.github.m4r1vs.heycomputer.wear.notify.WearNotificationManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * Keeps the direct `/v1/ws` connection alive in the background so scheduled briefs and live
 * updates arrive automatically on the watch, and attaches a Wear `OngoingActivity` chip while a
 * turn is running or waiting for input.
 */
class WearConnectionService : Service() {
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var observerJob: Job? = null
    private var tickerJob: Job? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val app = applicationContext as? WearApp
        if (app == null) {
            stopSelf()
            return START_NOT_STICKY
        }
        val container = app.container
        val initialNotification = container.notificationManager.buildForegroundNotification(
            snapshot = container.repository.activeTurn.value,
            connectionState = container.repository.connectionState.value,
        )
        try {
            ServiceCompat.startForeground(
                this,
                WearNotificationManager.SERVICE_NOTIFICATION_ID,
                initialNotification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
            )
        } catch (_: Throwable) {
            stopSelf()
            return START_NOT_STICKY
        }

        if (observerJob == null) {
            observerJob = serviceScope.launch {
                combine(
                    container.repository.enrollmentState,
                    container.wearPrefs.prefs,
                    container.repository.activeTurn,
                    container.repository.connectionState,
                ) { enrollment, prefs, turn, conn ->
                    ServiceSnapshot(
                        shouldRun = shouldKeepRunning(
                            isEnrolled = enrollment.isEnrolled,
                            backgroundEnabled = prefs.backgroundConnectionEnabled,
                            isTurnLive = turn?.isLive == true,
                        ),
                        turn = turn,
                        conn = conn,
                    )
                }.collect { state ->
                    if (!state.shouldRun) {
                        stopTicker()
                        stopForeground(STOP_FOREGROUND_REMOVE)
                        stopSelf()
                        return@collect
                    }
                    updateNotification(container, state)
                    if (state.turn?.isLive == true) {
                        startTickerIfNeeded(container)
                    } else {
                        stopTicker()
                    }
                }
            }
        }
        return START_STICKY
    }

    override fun onDestroy() {
        stopTicker()
        observerJob?.cancel()
        observerJob = null
        serviceScope.cancel()
        super.onDestroy()
    }

    private fun updateNotification(
        container: io.github.m4r1vs.heycomputer.wear.WearContainer,
        state: ServiceSnapshot,
    ) {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        val notification = container.notificationManager.buildForegroundNotification(
            snapshot = state.turn,
            connectionState = state.conn,
        )
        nm.notify(WearNotificationManager.SERVICE_NOTIFICATION_ID, notification)
    }

    private fun startTickerIfNeeded(container: io.github.m4r1vs.heycomputer.wear.WearContainer) {
        if (tickerJob?.isActive == true) return
        tickerJob = serviceScope.launch {
            while (isActive) {
                delay(TICK_INTERVAL_MS)
                val turn = container.repository.activeTurn.value
                if (turn?.isLive != true) {
                    tickerJob = null
                    break
                }
                val nm = getSystemService(NotificationManager::class.java) ?: break
                val notification = container.notificationManager.buildForegroundNotification(
                    snapshot = turn,
                    connectionState = container.repository.connectionState.value,
                )
                nm.notify(WearNotificationManager.SERVICE_NOTIFICATION_ID, notification)
            }
        }
    }

    private fun stopTicker() {
        tickerJob?.cancel()
        tickerJob = null
    }

    private data class ServiceSnapshot(
        val shouldRun: Boolean,
        val turn: io.github.m4r1vs.heycomputer.wear.data.WearTurnSnapshot?,
        val conn: io.github.m4r1vs.heycomputer.net.WsConnectionState,
    )

    companion object {
        private const val TICK_INTERVAL_MS = 1_000L

        fun shouldKeepRunning(
            isEnrolled: Boolean,
            backgroundEnabled: Boolean,
            isTurnLive: Boolean,
        ): Boolean = isEnrolled && (backgroundEnabled || isTurnLive)

        fun sync(context: Context, shouldRun: Boolean) {
            val intent = Intent(context, WearConnectionService::class.java)
            if (shouldRun) {
                runCatching { ContextCompat.startForegroundService(context, intent) }
            } else {
                runCatching { context.stopService(intent) }
            }
        }
    }
}
