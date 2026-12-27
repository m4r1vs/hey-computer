package io.github.m4r1vs.heycomputer.wear

import android.app.Application
import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import android.os.Build
import com.google.android.gms.wearable.DataMapItem
import com.google.android.gms.wearable.Wearable
import io.github.m4r1vs.heycomputer.crypto.AndroidKeystoreMtlsManager
import io.github.m4r1vs.heycomputer.data.DataStoreEnrollmentSettingsStore
import io.github.m4r1vs.heycomputer.data.PairingLink
import io.github.m4r1vs.heycomputer.data.WearThemeSyncProtocol
import io.github.m4r1vs.heycomputer.net.EnrollmentApi
import io.github.m4r1vs.heycomputer.net.HeyComputerWsClient
import io.github.m4r1vs.heycomputer.net.MtlsHttpClientProvider
import io.github.m4r1vs.heycomputer.wear.data.DataStoreWearPrefsStore
import io.github.m4r1vs.heycomputer.wear.data.WearRepository
import io.github.m4r1vs.heycomputer.wear.handoff.PhoneHandoff
import io.github.m4r1vs.heycomputer.wear.notify.WearNotificationManager
import io.github.m4r1vs.heycomputer.wear.service.WearConnectionService
import io.github.m4r1vs.heycomputer.wear.stt.WearSpeechController
import io.github.m4r1vs.heycomputer.wear.ui.WearHaptics
import io.github.m4r1vs.heycomputer.wire.PushEvent
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch

class WearContainer(context: Context) {
    private val appContext = context.applicationContext

    val applicationScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val enrollmentStore = DataStoreEnrollmentSettingsStore(appContext, applicationScope)
    val wearPrefs = DataStoreWearPrefsStore(appContext, applicationScope)
    val keyProvider = AndroidKeystoreMtlsManager()
    val httpClientProvider = MtlsHttpClientProvider(keyProvider)
    val enrollmentApi = EnrollmentApi(httpClientProvider.plainClient)

    @Volatile
    private var repositoryRef: WearRepository? = null

    @Volatile
    private var notificationManagerRef: WearNotificationManager? = null

    val wsClient = HeyComputerWsClient(
        scope = applicationScope,
        onRevoked = {
            applicationScope.launch { enrollmentStore.markRevoked() }
        },
        onConnected = {
            repositoryRef?.publishPresenceNow()
            applicationScope.launch {
                repositoryRef?.renewCertificateIfNeeded(force = false)
            }
        },
        onPushEvent = { event ->
            when (event) {
                is PushEvent.Present -> notificationManagerRef?.onServerPushPresent(
                    eventId = event.eventId,
                    conversationId = event.conversationId ?: event.item.conversationId,
                    turnId = event.turnId ?: event.item.turnId,
                    item = event.item,
                )

                is PushEvent.Dismiss -> notificationManagerRef?.onServerPushDismiss(
                    conversationId = event.conversationId,
                    turnId = event.turnId,
                )

                is PushEvent.Unknown -> Unit
            }
        },
    )

    val repository = WearRepository(
        applicationScope = applicationScope,
        store = enrollmentStore,
        keyProvider = keyProvider,
        httpClientProvider = httpClientProvider,
        enrollmentApi = enrollmentApi,
        wsClient = wsClient,
        hasNotificationPermission = { notificationManagerRef?.hasNotificationPermission() == true },
        deviceModel = "${Build.MANUFACTURER} ${Build.MODEL}".trim(),
    ).also { repositoryRef = it }

    val notificationManager = WearNotificationManager(
        context = appContext,
        scope = applicationScope,
        activeTurn = repository.activeTurn,
    ).also { notificationManagerRef = it }

    val speechController = WearSpeechController(appContext)
    val phoneHandoff = PhoneHandoff(appContext)
    val haptics = WearHaptics(appContext)

    private val _incomingPairingLinks = MutableSharedFlow<PairingLink>(replay = 1, extraBufferCapacity = 4)
    val incomingPairingLinks: SharedFlow<PairingLink> = _incomingPairingLinks.asSharedFlow()

    fun emitIncomingPairingLink(link: PairingLink) {
        _incomingPairingLinks.tryEmit(link)
    }

    fun consumeIncomingPairingLink() {
        _incomingPairingLinks.resetReplayCache()
    }

    init {
        try {
            val cm = appContext.getSystemService(ConnectivityManager::class.java)
            cm?.registerDefaultNetworkCallback(
                object : ConnectivityManager.NetworkCallback() {
                    override fun onAvailable(network: Network) {
                        wsClient.nudgeReconnect()
                    }
                },
            )
        } catch (_: Throwable) {
        }

        applicationScope.launch {
            combine(
                repository.enrollmentState,
                wearPrefs.prefs,
                repository.activeTurn,
            ) { enrollment, prefs, turn ->
                WearConnectionService.shouldKeepRunning(
                    isEnrolled = enrollment.isEnrolled,
                    backgroundEnabled = prefs.backgroundConnectionEnabled,
                    isTurnLive = turn?.isLive == true,
                )
            }.collect { shouldRun ->
                WearConnectionService.sync(appContext, shouldRun)
            }
        }

        pullSyncedPhoneTheme()
    }

    fun pullSyncedPhoneTheme() {
        runCatching {
            val uri = Uri.parse("wear://*${WearThemeSyncProtocol.PATH_PHONE_THEME}")
            Wearable.getDataClient(appContext)
                .getDataItems(uri)
                .addOnSuccessListener { buffer ->
                    try {
                        for (item in buffer) {
                            val raw = runCatching {
                                DataMapItem.fromDataItem(item).dataMap.getString(WearThemeSyncProtocol.KEY_PAYLOAD)
                            }.getOrNull()
                            val palette = WearThemeSyncProtocol.decode(raw) ?: continue
                            applicationScope.launch {
                                wearPrefs.saveSyncedPhonePalette(palette)
                            }
                            break
                        }
                    } finally {
                        buffer.release()
                    }
                }
        }
    }
}

class WearApp : Application() {
    val container: WearContainer by lazy { WearContainer(this) }
}
