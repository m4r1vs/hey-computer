package io.github.m4r1vs.heycomputer

import android.Manifest
import android.app.Application
import android.content.Context
import android.content.res.Configuration
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import androidx.core.content.ContextCompat
import io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService
import io.github.m4r1vs.heycomputer.assistant.AssistantOverlayController
import io.github.m4r1vs.heycomputer.control.AndroidPhoneActionHandler
import io.github.m4r1vs.heycomputer.control.ClockController
import io.github.m4r1vs.heycomputer.control.DeviceControlExecutor
import io.github.m4r1vs.heycomputer.control.HeyComputerNotificationListenerService
import io.github.m4r1vs.heycomputer.control.LocalAction
import io.github.m4r1vs.heycomputer.control.LocalPhraseRouter
import io.github.m4r1vs.heycomputer.control.PhoneControlMonitor
import io.github.m4r1vs.heycomputer.control.PhoneRpcDispatcher
import io.github.m4r1vs.heycomputer.control.StopwatchController
import io.github.m4r1vs.heycomputer.crypto.AndroidKeystoreMtlsManager
import io.github.m4r1vs.heycomputer.data.DataStoreEnrollmentSettingsStore
import io.github.m4r1vs.heycomputer.data.HeyComputerRepository
import io.github.m4r1vs.heycomputer.net.EnrollmentApi
import io.github.m4r1vs.heycomputer.net.HeyComputerWsClient
import io.github.m4r1vs.heycomputer.net.MtlsHttpClientProvider
import io.github.m4r1vs.heycomputer.notify.TurnNotificationManager
import io.github.m4r1vs.heycomputer.stt.OnDeviceSpeechController
import io.github.m4r1vs.heycomputer.ui.haptics.AndroidHapticController
import io.github.m4r1vs.heycomputer.update.AndroidUpdatePlatform
import io.github.m4r1vs.heycomputer.update.AppUpdater
import io.github.m4r1vs.heycomputer.update.UpdateJobService
import io.github.m4r1vs.heycomputer.update.UpdateServer
import io.github.m4r1vs.heycomputer.wear.PhoneThemeSyncPublisher
import io.github.m4r1vs.heycomputer.widget.CardActions
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardPhotos
import io.github.m4r1vs.heycomputer.wire.PushEvent
import java.io.File
import java.lang.ref.WeakReference
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

class AppContainer(context: Context) {
    private val appContext = context.applicationContext

    val applicationScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val enrollmentStore = DataStoreEnrollmentSettingsStore(appContext, applicationScope)
    val keyProvider = AndroidKeystoreMtlsManager()
    val httpClientProvider = MtlsHttpClientProvider(keyProvider)
    val enrollmentApi = EnrollmentApi(httpClientProvider.plainClient)

    private var activeOverlayContextRef: WeakReference<Context>? = null

    @Volatile
    private var voiceInteractionShowOverlay: ((Boolean, Boolean) -> Boolean)? = null

    @Synchronized
    fun setVoiceInteractionShowOverlay(
        callback: (showActiveTurn: Boolean, showCompletedTurn: Boolean) -> Boolean,
    ) {
        voiceInteractionShowOverlay = callback
    }

    @Synchronized
    fun clearVoiceInteractionShowOverlay(
        callback: (showActiveTurn: Boolean, showCompletedTurn: Boolean) -> Boolean,
    ) {
        if (voiceInteractionShowOverlay === callback) {
            voiceInteractionShowOverlay = null
        }
    }

    fun requestShowAssistantOverlay(
        showActiveTurn: Boolean = false,
        showCompletedTurn: Boolean = false,
    ): Boolean {
        if (overlayController.isVisible) return true
        if (deviceControlExecutor.permissionsStatus().isKeyguardLocked) return false
        return voiceInteractionShowOverlay?.invoke(showActiveTurn, showCompletedTurn) == true
    }

    @Synchronized
    fun setActiveOverlayContext(ctx: Context?) {
        activeOverlayContextRef = ctx?.let { WeakReference(it) }
    }

    @Synchronized
    fun clearActiveOverlayContext(ctx: Context) {
        if (activeOverlayContextRef?.get() === ctx) {
            activeOverlayContextRef = null
        }
    }

    @Synchronized
    fun currentActiveOverlayContext(): Context? = activeOverlayContextRef?.get()

    // Late-bound references break wsClient <-> repository / phoneRpcDispatcher cycles.
    @Volatile
    private var repositoryRef: HeyComputerRepository? = null

    @Volatile
    private var phoneRpcDispatcherRef: PhoneRpcDispatcher? = null

    @Volatile
    private var turnNotificationManagerRef: TurnNotificationManager? = null

    // A debug build is somebody's work in progress, which the server's build must not replace.
    private val canUpdateItself =
        appContext.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE == 0

    val wsClient = HeyComputerWsClient(
        scope = applicationScope,
        onRevoked = {
            applicationScope.launch {
                enrollmentStore.markRevoked()
            }
        },
        onConnected = {
            applicationScope.launch {
                repositoryRef?.renewCertificateIfNeeded(force = false)
            }
            applicationScope.launch {
                repositoryRef?.fetchHistoryFeed(limit = 20)
            }
            if (canUpdateItself) UpdateJobService.scheduleAfterConnect(appContext)
        },
        onNodeRpcRequest = { rpcId, rpc ->
            phoneRpcDispatcherRef?.handleRpc(rpcId, rpc)
        },
        onPushEvent = { event ->
            when (event) {
                is PushEvent.Present -> turnNotificationManagerRef?.onServerPushPresent(
                    eventId = event.eventId,
                    conversationId = event.conversationId ?: event.item.conversationId,
                    turnId = event.turnId ?: event.item.turnId,
                    item = event.item,
                )

                is PushEvent.Dismiss -> turnNotificationManagerRef?.onServerPushDismiss(
                    conversationId = event.conversationId,
                    turnId = event.turnId,
                )

                is PushEvent.Unknown -> Unit
            }
        },
    )

    val cardInputs = CardInputs()

    val repository = HeyComputerRepository(
        applicationScope = applicationScope,
        store = enrollmentStore,
        keyProvider = keyProvider,
        httpClientProvider = httpClientProvider,
        enrollmentApi = enrollmentApi,
        wsClient = wsClient,
        deviceModel = "${Build.MANUFACTURER} ${Build.MODEL}".trim(),
        onForgetServer = ::forgetCards,
    ).also { repositoryRef = it }

    val cardActions = CardActions(
        applicationScope,
        cardInputs,
        refresh = repository::refreshCards,
        send = repository::runCardAction,
    )

    val cardPhotos = CardPhotos(ask = repository::cardPicture)

    private fun forgetCards() {
        cardInputs.clear()
        cardPhotos.clear()
        cardActions.clear()
    }

    val localPhraseRouter = LocalPhraseRouter()

    val clockController = ClockController(
        appContext = appContext,
        activeOverlayContextProvider = ::currentActiveOverlayContext,
    )

    val stopwatchController = StopwatchController(appContext = appContext)

    val deviceControlExecutor = DeviceControlExecutor(
        appContext = appContext,
        activeOverlayContextProvider = ::currentActiveOverlayContext,
    )

    private val phoneActionHandler = AndroidPhoneActionHandler(
        clockController = clockController,
        stopwatchController = stopwatchController,
        deviceControlExecutor = deviceControlExecutor,
    )

    val speechController = OnDeviceSpeechController(appContext)

    val hapticController = AndroidHapticController(
        context = appContext,
        isEnabled = { enrollmentStore.state.value.hapticsEnabled },
    )

    val overlayController = AssistantOverlayController(
        scope = applicationScope,
        backend = repository,
        speechController = speechController,
        cardInputs = cardInputs,
        isCardStarting = cardActions::isStarting,
        hasRecordAudioPermission = {
            ContextCompat.checkSelfPermission(
                appContext,
                Manifest.permission.RECORD_AUDIO,
            ) == PackageManager.PERMISSION_GRANTED
        },
        localPhraseRouter = localPhraseRouter,
        executeLocalAction = { action ->
            when (action) {
                is LocalAction.SetTimer -> clockController.setTimer(
                    lengthSeconds = action.lengthSeconds,
                    skipUi = true,
                ).map { action.confirmationHeadline }
            }
        },
        haptics = hapticController,
    )

    val turnNotificationManager = TurnNotificationManager(
        context = appContext,
        scope = applicationScope,
        activeTurn = repository.activeTurn,
        overlayViewingActiveTurn = overlayController.isViewingActiveTurn,
    ).also { turnNotificationManagerRef = it }

    /** `null` in a debug build. */
    val appUpdater: AppUpdater? = if (canUpdateItself) {
        AppUpdater(
            enrollment = enrollmentStore.state,
            server = UpdateServer(httpClientProvider.plainClient),
            platform = AndroidUpdatePlatform(appContext, repository.activeTurn),
            downloads = File(appContext.cacheDir, "update"),
        )
    } else {
        null
    }

    init {
        if (canUpdateItself) UpdateJobService.scheduleDaily(appContext)
        try {
            val connectivityManager = appContext.getSystemService(ConnectivityManager::class.java)
            connectivityManager?.registerDefaultNetworkCallback(
                object : ConnectivityManager.NetworkCallback() {
                    override fun onAvailable(network: Network) {
                        wsClient.nudgeReconnect()
                    }
                },
            )
        } catch (_: Throwable) {
            // Best-effort network callback registration.
        }
    }

    val phoneControlMonitor = PhoneControlMonitor(
        scope = applicationScope,
        follow = repository::followConversation,
        cancelTurn = repository::cancelTurn,
        centerOfNode = { HarnessAccessibilityService.instance?.centerOfNode(it) },
        onQuestionAsked = { conversationId, _ ->
            val current = repository.activeTurn.value
            if (current?.conversationId != conversationId || !current.isLive) {
                repository.attachToConversation(conversationId)
            }
            requestShowAssistantOverlay(showActiveTurn = true, showCompletedTurn = false)
        },
        onControlFinished = { summary ->
            repository.showCompletedTurn(summary)
            requestShowAssistantOverlay(showActiveTurn = false, showCompletedTurn = true)
        },
    )

    val phoneRpcDispatcher = PhoneRpcDispatcher(
        scope = applicationScope,
        wsClient = wsClient,
        enrollmentState = enrollmentStore.state,
        isAccessibilityConnected = HarnessAccessibilityService.isConnected,
        isNotificationListenerConnected = HeyComputerNotificationListenerService.isConnected,
        isKeyguardLocked = { deviceControlExecutor.permissionsStatus().isKeyguardLocked },
        hasNotificationPermission = { turnNotificationManager.hasNotificationPermission() },
        actionHandler = phoneActionHandler,
        monitor = phoneControlMonitor,
        onOpeningExternalUi = { overlayController.dismissForPhoneControl() },
    ).also { dispatcher ->
        phoneRpcDispatcherRef = dispatcher
        HarnessAccessibilityService.onConnectionChanged = {
            dispatcher.publishPresenceNow()
        }
        HeyComputerNotificationListenerService.onConnectionChanged = {
            dispatcher.publishPresenceNow()
        }
    }

    init {
        applicationScope.launch {
            phoneControlMonitor.control.collect { ctrl ->
                if (
                    ctrl != null &&
                    ctrl.deed != io.github.m4r1vs.heycomputer.control.PhoneDeed.STOPPED
                ) {
                    overlayController.dismissForPhoneControl()
                }
            }
        }
    }
}

class HeyComputerApp : Application() {
    val container: AppContainer by lazy { AppContainer(this) }

    override fun onCreate() {
        super.onCreate()
        PhoneThemeSyncPublisher.publishCurrentDarkTheme(this)
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= TRIM_MEMORY_BACKGROUND) container.cardPhotos.trim()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        PhoneThemeSyncPublisher.publishCurrentDarkTheme(this)
    }
}
