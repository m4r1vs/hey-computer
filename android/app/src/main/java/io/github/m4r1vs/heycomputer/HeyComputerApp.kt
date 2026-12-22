package io.github.m4r1vs.heycomputer

import android.Manifest
import android.app.Application
import android.content.Context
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
import io.github.m4r1vs.heycomputer.ui.haptics.HapticStyle
import io.github.m4r1vs.heycomputer.wire.PushEvent
import java.lang.ref.WeakReference
import java.util.Locale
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
                    title = event.item.title,
                    body = event.item.body,
                    kind = event.item.kind.name.lowercase(Locale.ROOT),
                )

                is PushEvent.Dismiss -> turnNotificationManagerRef?.onServerPushDismiss(
                    conversationId = event.conversationId,
                    turnId = event.turnId,
                )

                is PushEvent.Unknown -> Unit
            }
        },
    )

    val repository = HeyComputerRepository(
        applicationScope = applicationScope,
        store = enrollmentStore,
        keyProvider = keyProvider,
        httpClientProvider = httpClientProvider,
        enrollmentApi = enrollmentApi,
        wsClient = wsClient,
        deviceModel = "${Build.MANUFACTURER} ${Build.MODEL}".trim(),
    ).also { repositoryRef = it }

    val turnNotificationManager = TurnNotificationManager(
        context = appContext,
        scope = applicationScope,
        activeTurn = repository.activeTurn,
    ).also { turnNotificationManagerRef = it }

    init {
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

    val phoneRpcDispatcher = PhoneRpcDispatcher(
        scope = applicationScope,
        wsClient = wsClient,
        enrollmentState = enrollmentStore.state,
        isAccessibilityConnected = HarnessAccessibilityService.isConnected,
        isNotificationListenerConnected = HeyComputerNotificationListenerService.isConnected,
        isKeyguardLocked = { deviceControlExecutor.permissionsStatus().isKeyguardLocked },
        hasNotificationPermission = { turnNotificationManager.hasNotificationPermission() },
        actionHandler = phoneActionHandler,
    ).also { dispatcher ->
        phoneRpcDispatcherRef = dispatcher
        HarnessAccessibilityService.onConnectionChanged = {
            dispatcher.publishPresenceNow()
        }
        HeyComputerNotificationListenerService.onConnectionChanged = {
            dispatcher.publishPresenceNow()
        }
    }

    val speechController = OnDeviceSpeechController(appContext)

    val hapticController = AndroidHapticController(
        context = appContext,
        isEnabled = { enrollmentStore.state.value.hapticsEnabled },
        currentStyle = { HapticStyle.fromId(enrollmentStore.state.value.hapticStyle) },
    )

    val overlayController = AssistantOverlayController(
        scope = applicationScope,
        backend = repository,
        speechController = speechController,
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
}

class HeyComputerApp : Application() {
    val container: AppContainer by lazy { AppContainer(this) }
}
