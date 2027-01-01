package io.github.m4r1vs.heycomputer.wear

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.speech.RecognizerIntent
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.togetherWith
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.withStateAtLeast
import androidx.wear.compose.material3.AppScaffold
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.TimeText
import io.github.m4r1vs.heycomputer.data.PairingLink
import io.github.m4r1vs.heycomputer.wear.notify.WearNotificationManager
import io.github.m4r1vs.heycomputer.wear.service.WearConnectionService
import io.github.m4r1vs.heycomputer.wear.stt.WearSpeechEvent
import io.github.m4r1vs.heycomputer.wear.stt.buildWearRecognizerIntent
import io.github.m4r1vs.heycomputer.wear.ui.ActiveTurnScreen
import io.github.m4r1vs.heycomputer.wear.ui.ConfirmPairingScreen
import io.github.m4r1vs.heycomputer.wear.ui.HomeScreen
import io.github.m4r1vs.heycomputer.wear.ui.ListeningScreen
import io.github.m4r1vs.heycomputer.wear.ui.SetupScreen
import io.github.m4r1vs.heycomputer.wear.ui.theme.HeyComputerWearTheme
import io.github.m4r1vs.heycomputer.wire.InputSource
import kotlinx.coroutines.launch

private sealed interface WearScreenRoute {
    data object Home : WearScreenRoute
    data object Setup : WearScreenRoute
    data object Listening : WearScreenRoute
    data object ActiveTurn : WearScreenRoute
    data class ConfirmPairing(val link: PairingLink) : WearScreenRoute
}

private enum class VoicePurpose {
    NEW_ASK,
    FOLLOW_UP,
    ANSWER_QUESTION,
}

class MainActivity : ComponentActivity() {
    companion object {
        const val EXTRA_PAIRING_LINK = "pairing_link"
    }

    private var pendingPairingLink by mutableStateOf<PairingLink?>(null)
    private var pendingOpenNotification by mutableStateOf<NotificationLaunch?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val isFirstDelivery = savedInstanceState == null &&
            intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0
        consumeLaunchIntent(intent, allowPairing = isFirstDelivery)

        val container = (application as WearApp).container
        setContent {
            val wearPrefs by container.wearPrefs.prefs.collectAsStateWithLifecycle()
            HeyComputerWearTheme(
                matchPhoneTheme = wearPrefs.matchPhoneTheme,
                syncedPhonePalette = wearPrefs.syncedPhonePalette,
            ) {
                WearRoot(
                    activity = this,
                    container = container,
                    pendingPairingLink = pendingPairingLink,
                    onConsumePairingLink = { pendingPairingLink = null },
                    pendingNotification = pendingOpenNotification,
                    onConsumeNotification = { pendingOpenNotification = null },
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        consumeLaunchIntent(intent, allowPairing = true)
    }

    private fun consumeLaunchIntent(intent: Intent?, allowPairing: Boolean) {
        if (intent == null) return
        // Pairing links carry a single-use token: strip immediately and never log.
        val rawLink = intent.getStringExtra(EXTRA_PAIRING_LINK)
            ?: if (intent.action == Intent.ACTION_VIEW) intent.dataString else null
        if (intent.hasExtra(EXTRA_PAIRING_LINK)) {
            intent.removeExtra(EXTRA_PAIRING_LINK)
        }
        if (intent.action == Intent.ACTION_VIEW) {
            intent.data = null
        }
        if (allowPairing && !rawLink.isNullOrBlank()) {
            PairingLink.parse(rawLink)?.let { pendingPairingLink = it }
        }

        val openActive = intent.getBooleanExtra(WearNotificationManager.EXTRA_OPEN_ACTIVE_TURN, false)
        val hasBody = intent.hasExtra(WearNotificationManager.EXTRA_BODY)
        val convId = if (intent.hasExtra(WearNotificationManager.EXTRA_CONVERSATION_ID)) {
            intent.getLongExtra(WearNotificationManager.EXTRA_CONVERSATION_ID, -1L).takeIf { it >= 0L }
        } else {
            null
        }
        val turnId = if (intent.hasExtra(WearNotificationManager.EXTRA_TURN_ID)) {
            intent.getLongExtra(WearNotificationManager.EXTRA_TURN_ID, -1L).takeIf { it > 0L }
        } else {
            null
        }
        val title = intent.getStringExtra(WearNotificationManager.EXTRA_TITLE).orEmpty()
        val body = intent.getStringExtra(WearNotificationManager.EXTRA_BODY)
        val isQuestion = intent.getBooleanExtra(WearNotificationManager.EXTRA_IS_QUESTION, false)

        if (openActive || hasBody || convId != null) {
            intent.removeExtra(WearNotificationManager.EXTRA_OPEN_ACTIVE_TURN)
            intent.removeExtra(WearNotificationManager.EXTRA_CONVERSATION_ID)
            intent.removeExtra(WearNotificationManager.EXTRA_TURN_ID)
            intent.removeExtra(WearNotificationManager.EXTRA_TITLE)
            intent.removeExtra(WearNotificationManager.EXTRA_BODY)
            intent.removeExtra(WearNotificationManager.EXTRA_IS_QUESTION)
            pendingOpenNotification = NotificationLaunch(
                openActiveTurn = openActive,
                conversationId = convId,
                turnId = turnId,
                title = title,
                body = body,
                isQuestion = isQuestion,
            )
        }
    }
}

private data class NotificationLaunch(
    val openActiveTurn: Boolean,
    val conversationId: Long?,
    val turnId: Long?,
    val title: String,
    val body: String?,
    val isQuestion: Boolean,
)

@Composable
private fun WearRoot(
    activity: Activity,
    container: WearContainer,
    pendingPairingLink: PairingLink?,
    onConsumePairingLink: () -> Unit,
    pendingNotification: NotificationLaunch?,
    onConsumeNotification: () -> Unit,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()

    val isLoaded by container.enrollmentStore.isLoaded.collectAsStateWithLifecycle()
    val enrollmentState by container.repository.enrollmentState.collectAsStateWithLifecycle()
    val connectionState by container.repository.connectionState.collectAsStateWithLifecycle()
    val wearPrefs by container.wearPrefs.prefs.collectAsStateWithLifecycle()
    val activeTurn by container.repository.activeTurn.collectAsStateWithLifecycle()

    var route by remember { mutableStateOf<WearScreenRoute?>(null) }
    var partialText by remember { mutableStateOf("") }
    var rmsDb by remember { mutableFloatStateOf(0f) }
    var voicePurpose by remember { mutableStateOf(VoicePurpose.NEW_ASK) }
    var pendingVoiceAfterMicGrant by remember { mutableStateOf(false) }
    var hasNotificationPermission by remember {
        mutableStateOf(container.notificationManager.hasNotificationPermission())
    }
    var pairingInProgress by remember { mutableStateOf(false) }
    var pairingError by remember { mutableStateOf<String?>(null) }

    fun submitSpokenText(text: String) {
        val clean = text.trim()
        if (clean.isEmpty()) {
            route = if (activeTurn != null) WearScreenRoute.ActiveTurn else WearScreenRoute.Home
            return
        }
        container.haptics.tick()
        val current = activeTurn
        when (voicePurpose) {
            VoicePurpose.ANSWER_QUESTION -> {
                val convId = current?.conversationId
                if (convId != null) {
                    route = WearScreenRoute.ActiveTurn
                    scope.launch { container.repository.answerQuestion(convId, clean) }
                } else {
                    container.repository.startAsk(clean, InputSource.VOICE)
                    route = WearScreenRoute.ActiveTurn
                }
            }

            VoicePurpose.FOLLOW_UP -> {
                container.repository.startAsk(
                    text = clean,
                    source = InputSource.VOICE,
                    replyToTurnId = current?.turnId,
                    forceNew = current?.turnId == null,
                )
                route = WearScreenRoute.ActiveTurn
            }

            VoicePurpose.NEW_ASK -> {
                container.repository.startAsk(
                    text = clean,
                    source = InputSource.VOICE,
                    replyToTurnId = null,
                    forceNew = true,
                )
                route = WearScreenRoute.ActiveTurn
            }
        }
    }

    val systemSpeechLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.StartActivityForResult(),
    ) { result ->
        val spoken = if (result.resultCode == Activity.RESULT_OK) {
            result.data
                ?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)
                ?.firstOrNull()
                ?.trim()
        } else {
            null
        }
        if (!spoken.isNullOrEmpty()) {
            submitSpokenText(spoken)
        } else {
            route = if (activeTurn != null) WearScreenRoute.ActiveTurn else WearScreenRoute.Home
        }
    }

    fun startVoiceCapture(purpose: VoicePurpose) {
        voicePurpose = purpose
        partialText = ""
        rmsDb = 0f
        route = WearScreenRoute.Listening
        container.haptics.click()
        container.speechController.startListening { event ->
            when (event) {
                WearSpeechEvent.Ready -> Unit
                is WearSpeechEvent.RmsChanged -> rmsDb = event.rmsDb
                is WearSpeechEvent.Partial -> partialText = event.text
                is WearSpeechEvent.Final -> submitSpokenText(event.text)
                WearSpeechEvent.NoMatch -> {
                    val fallback = partialText.trim()
                    if (fallback.isNotEmpty()) {
                        submitSpokenText(fallback)
                    } else {
                        route = if (activeTurn != null) WearScreenRoute.ActiveTurn else WearScreenRoute.Home
                    }
                }

                WearSpeechEvent.FallbackToSystemIntent -> {
                    runCatching {
                        systemSpeechLauncher.launch(buildWearRecognizerIntent())
                    }.onFailure {
                        route = if (activeTurn != null) WearScreenRoute.ActiveTurn else WearScreenRoute.Home
                    }
                }

                is WearSpeechEvent.Error -> {
                    route = if (activeTurn != null) WearScreenRoute.ActiveTurn else WearScreenRoute.Home
                }
            }
        }
    }

    val micPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted && pendingVoiceAfterMicGrant) {
            pendingVoiceAfterMicGrant = false
            startVoiceCapture(voicePurpose)
        } else {
            pendingVoiceAfterMicGrant = false
        }
    }

    val notificationPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) {
        hasNotificationPermission = container.notificationManager.hasNotificationPermission()
        container.repository.publishPresenceNow()
    }

    fun beginVoice(purpose: VoicePurpose) {
        if (hasRecordAudioPermission(context)) {
            startVoiceCapture(purpose)
        } else {
            voicePurpose = purpose
            pendingVoiceAfterMicGrant = true
            micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
        }
    }

    // Keep screen awake during voice dictation so watch display timeout doesn't cut off mid-sentence.
    val isListening = route == WearScreenRoute.Listening
    DisposableEffect(isListening) {
        if (isListening) {
            activity.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
        onDispose {
            activity.window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }

    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_RESUME -> {
                    hasNotificationPermission = container.notificationManager.hasNotificationPermission()
                    container.notificationManager.setMainActivityState(
                        resumed = true,
                        conversationId = activeTurn?.conversationId,
                    )
                    container.repository.publishPresenceNow()
                    container.pullSyncedPhoneTheme()
                    WearConnectionService.sync(
                        context,
                        WearConnectionService.shouldKeepRunning(
                            isEnrolled = enrollmentState.isEnrolled,
                            backgroundEnabled = wearPrefs.backgroundConnectionEnabled,
                            isTurnLive = activeTurn?.isLive == true,
                        ),
                    )
                }

                Lifecycle.Event.ON_PAUSE -> {
                    container.speechController.cancelListening()
                    container.notificationManager.setMainActivityState(
                        resumed = false,
                        conversationId = null,
                    )
                }

                else -> Unit
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
            container.speechController.cancelListening()
            container.notificationManager.setMainActivityState(resumed = false, conversationId = null)
        }
    }

    LaunchedEffect(activeTurn?.conversationId, route) {
        if (lifecycleOwner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) {
            container.notificationManager.setMainActivityState(
                resumed = true,
                conversationId = if (route == WearScreenRoute.ActiveTurn) activeTurn?.conversationId else null,
            )
        }
    }

    LaunchedEffect(isLoaded) {
        if (!isLoaded) return@LaunchedEffect
        container.incomingPairingLinks.collect { link ->
            pairingInProgress = false
            pairingError = null
            container.notificationManager.cancelPairingNotification()
            container.consumeIncomingPairingLink()
            container.haptics.click()
            route = WearScreenRoute.ConfirmPairing(link)
        }
    }

    LaunchedEffect(isLoaded, pendingPairingLink, pendingNotification) {
        if (!isLoaded) return@LaunchedEffect
        if (pendingPairingLink != null) {
            pairingInProgress = false
            pairingError = null
            container.notificationManager.cancelPairingNotification()
            container.consumeIncomingPairingLink()
            route = WearScreenRoute.ConfirmPairing(pendingPairingLink)
            onConsumePairingLink()
            return@LaunchedEffect
        }
        if (pendingNotification != null && enrollmentState.isEnrolled) {
            val notif = pendingNotification
            onConsumeNotification()
            when {
                notif.openActiveTurn -> {
                    if (activeTurn == null && notif.conversationId != null) {
                        container.repository.attachToConversation(notif.conversationId, notif.title)
                    }
                    route = WearScreenRoute.ActiveTurn
                }

                notif.isQuestion && notif.conversationId != null -> {
                    container.repository.attachToConversation(notif.conversationId, notif.title)
                    route = WearScreenRoute.ActiveTurn
                }

                notif.body != null -> {
                    container.repository.showNotificationResult(
                        conversationId = notif.conversationId,
                        turnId = notif.turnId,
                        title = notif.title,
                        body = notif.body,
                    )
                    route = WearScreenRoute.ActiveTurn
                }

                else -> route = WearScreenRoute.Home
            }
            return@LaunchedEffect
        }
        if (route == null) {
            route = when {
                !enrollmentState.isEnrolled -> WearScreenRoute.Setup
                activeTurn != null -> WearScreenRoute.ActiveTurn
                else -> WearScreenRoute.Home
            }
        }
    }

    val motion = MaterialTheme.motionScheme
    AppScaffold(timeText = { TimeText() }) {
        AnimatedContent(
            targetState = route,
            transitionSpec = {
                (fadeIn(motion.defaultEffectsSpec()) + scaleIn(motion.defaultSpatialSpec(), initialScale = 0.94f))
                    .togetherWith(
                        fadeOut(motion.fastEffectsSpec()) + scaleOut(motion.fastSpatialSpec(), targetScale = 1.04f),
                    )
            },
            contentKey = { it?.let { current -> current::class } },
            label = "wearRouteTransition",
        ) { current ->
            when (current) {
                null -> Unit

                is WearScreenRoute.ConfirmPairing -> ConfirmPairingScreen(
                    dashboardUrl = current.link.dashboardUrl,
                    isEnrolling = pairingInProgress,
                    errorMessage = pairingError,
                    onConfirm = {
                        pairingInProgress = true
                        pairingError = null
                        scope.launch {
                            val result = container.repository.enroll(
                                dashboardUrl = current.link.dashboardUrl,
                                apiUrl = "",
                                token = current.link.token,
                            )
                            pairingInProgress = false
                            result.onSuccess {
                                container.haptics.doubleClick()
                                route = WearScreenRoute.Home
                            }.onFailure { err ->
                                pairingError = err.message ?: "Enrollment failed"
                            }
                        }
                    },
                    onCancel = {
                        route = if (enrollmentState.isEnrolled) WearScreenRoute.Home else WearScreenRoute.Setup
                    },
                )

                WearScreenRoute.Setup -> SetupScreen(
                    enrollmentState = enrollmentState,
                    connectionState = connectionState,
                    backgroundConnectionEnabled = wearPrefs.backgroundConnectionEnabled,
                    matchPhoneTheme = wearPrefs.matchPhoneTheme,
                    hasSyncedPhoneTheme = wearPrefs.syncedPhonePalette != null,
                    hasNotificationPermission = hasNotificationPermission,
                    onEnroll = { dashboardUrl, token ->
                        container.repository.enroll(dashboardUrl, "", token).map {
                            container.haptics.doubleClick()
                        }
                    },
                    onPairViaPhone = {
                        container.haptics.click()
                        container.phoneHandoff.openWatchPairingOnPhone()
                    },
                    onToggleBackgroundConnection = { enabled ->
                        scope.launch { container.wearPrefs.setBackgroundConnectionEnabled(enabled) }
                    },
                    onToggleMatchPhoneTheme = { enabled ->
                        scope.launch { container.wearPrefs.setMatchPhoneTheme(enabled) }
                    },
                    onRequestNotifications = {
                        notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                    },
                    onUnenroll = {
                        scope.launch {
                            container.repository.unenroll()
                            route = WearScreenRoute.Setup
                        }
                    },
                    onDone = {
                        route = if (enrollmentState.isEnrolled) WearScreenRoute.Home else WearScreenRoute.Setup
                    },
                )

                WearScreenRoute.Home -> HomeScreen(
                    connectionState = connectionState,
                    hasNotificationPermission = hasNotificationPermission,
                    onAskVoice = { beginVoice(VoicePurpose.NEW_ASK) },
                    onRequestNotifications = {
                        notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                    },
                    onOpenSettings = { route = WearScreenRoute.Setup },
                )

                WearScreenRoute.Listening -> ListeningScreen(
                    partialText = partialText,
                    rmsDb = rmsDb,
                    onBeat = { container.haptics.tick() },
                    onSendNow = {
                        val captured = partialText.trim()
                        container.speechController.cancelListening()
                        if (captured.isNotEmpty()) {
                            submitSpokenText(captured)
                        } else {
                            route = if (activeTurn != null) WearScreenRoute.ActiveTurn else WearScreenRoute.Home
                        }
                    },
                    onCancel = {
                        container.speechController.cancelListening()
                        route = if (activeTurn != null) WearScreenRoute.ActiveTurn else WearScreenRoute.Home
                    },
                )

                WearScreenRoute.ActiveTurn -> {
                    val snapshot = activeTurn
                    if (snapshot == null) {
                        LaunchedEffect(Unit) { route = WearScreenRoute.Home }
                    } else {
                        val seen = snapshot.seenTurnId
                        // Not while the watch is turned away: nobody has read it then.
                        LaunchedEffect(seen, lifecycleOwner) {
                            if (seen == null) return@LaunchedEffect
                            lifecycleOwner.lifecycle.withStateAtLeast(Lifecycle.State.RESUMED) {
                                container.repository.markSeen(seen)
                            }
                        }
                        ActiveTurnScreen(
                            snapshot = snapshot,
                            onThinkingBeat = { container.haptics.tick() },
                            onThinkingStepJump = { container.haptics.click() },
                            onCancelTurn = {
                                val tid = snapshot.turnId
                                if (tid != null) {
                                    scope.launch { container.repository.cancelTurn(tid) }
                                } else {
                                    container.repository.clearActiveTurn()
                                }
                                route = WearScreenRoute.Home
                            },
                            onAnswerYesNo = { answer ->
                                val convId = snapshot.conversationId ?: return@ActiveTurnScreen
                                container.haptics.tick()
                                scope.launch { container.repository.answerQuestion(convId, answer) }
                            },
                            onAnswerByVoice = { beginVoice(VoicePurpose.ANSWER_QUESTION) },
                            onFollowUpVoice = { beginVoice(VoicePurpose.FOLLOW_UP) },
                            onOpenOnPhone = {
                                container.haptics.click()
                                container.phoneHandoff.openConversationOnPhone(snapshot.conversationId)
                            },
                            onNewAsk = {
                                container.repository.clearActiveTurn()
                                route = WearScreenRoute.Home
                            },
                            onOpenSettings = { route = WearScreenRoute.Setup },
                        )
                    }
                }
            }
        }
    }
}

private fun hasRecordAudioPermission(context: Context): Boolean =
    ContextCompat.checkSelfPermission(
        context,
        Manifest.permission.RECORD_AUDIO,
    ) == PackageManager.PERMISSION_GRANTED
