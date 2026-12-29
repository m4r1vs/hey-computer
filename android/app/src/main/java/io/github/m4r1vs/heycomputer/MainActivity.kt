package io.github.m4r1vs.heycomputer

import android.Manifest
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.service.voice.VoiceInteractionService
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import io.github.m4r1vs.heycomputer.assistant.HeyComputerVoiceInteractionService
import io.github.m4r1vs.heycomputer.data.ConversationDeepLink
import io.github.m4r1vs.heycomputer.notify.TurnNotificationManager
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import io.github.m4r1vs.heycomputer.ui.components.LateLoadingIndicator
import io.github.m4r1vs.heycomputer.ui.main.MainScreens
import io.github.m4r1vs.heycomputer.ui.main.PairingDialog
import io.github.m4r1vs.heycomputer.ui.main.PairingState
import io.github.m4r1vs.heycomputer.ui.main.ListAnswers
import io.github.m4r1vs.heycomputer.ui.main.PairingViewModel
import io.github.m4r1vs.heycomputer.ui.main.SetupScreen
import io.github.m4r1vs.heycomputer.ui.main.WatchPairingDialog
import io.github.m4r1vs.heycomputer.ui.main.WatchPairingViewModel
import io.github.m4r1vs.heycomputer.ui.main.scanQrCode
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme
import io.github.m4r1vs.heycomputer.update.UpdateTrigger
import io.github.m4r1vs.heycomputer.wear.WearPairingSender
import io.github.m4r1vs.heycomputer.widget.CardInputs
import kotlinx.coroutines.launch

sealed interface MainRoute {
    data object Setup : MainRoute
    data object Conversations : MainRoute

    /** [startedAtMs] is that of a thread whose first turn was started for it, and tells two such apart. */
    data class ThreadDetail(
        val conversationId: Long?,
        val title: String? = null,
        val startedAtMs: Long? = null,
    ) : MainRoute

    companion object {
        val Saver = listSaver<MainRoute?, Any?>(
            save = { route ->
                when (route) {
                    null -> emptyList()
                    Setup -> listOf("setup")
                    Conversations -> listOf("conversations")
                    is ThreadDetail -> listOf("thread", route.conversationId, route.title, route.startedAtMs)
                }
            },
            restore = { saved ->
                when (saved.firstOrNull()) {
                    "setup" -> Setup
                    "conversations" -> Conversations
                    "thread" -> ThreadDetail(saved[1] as Long?, saved[2] as String?, saved.getOrNull(3) as Long?)
                    else -> null
                }
            },
        )
    }
}

class MainActivity : ComponentActivity() {
    companion object {
        const val EXTRA_CONVERSATION_ID = "io.github.m4r1vs.heycomputer.extra.CONVERSATION_ID"
        const val EXTRA_REQUEST_MIC = "io.github.m4r1vs.heycomputer.extra.REQUEST_MIC"
        const val EXTRA_OPEN_ACTIVE_TURN = TurnNotificationManager.EXTRA_OPEN_ACTIVE_TURN
        const val EXTRA_OPEN_CONVERSATIONS = "io.github.m4r1vs.heycomputer.extra.OPEN_CONVERSATIONS"
        const val EXTRA_FOCUS_SEARCH = "io.github.m4r1vs.heycomputer.extra.FOCUS_SEARCH"
        private const val CARD_INPUTS = "card_inputs"
    }

    private val pairing by viewModels<PairingViewModel> {
        viewModelFactory {
            initializer {
                val container = (application as HeyComputerApp).container
                PairingViewModel(container.repository, container.applicationScope)
            }
        }
    }

    private val listAnswers by viewModels<ListAnswers> {
        viewModelFactory {
            initializer {
                val container = (application as HeyComputerApp).container
                ListAnswers(container.repository, container.applicationScope)
            }
        }
    }

    private val watchPairing by viewModels<WatchPairingViewModel> {
        viewModelFactory {
            initializer {
                val container = (application as HeyComputerApp).container
                WatchPairingViewModel(
                    transport = WearPairingSender(application),
                    applicationScope = container.applicationScope,
                )
            }
        }
    }

    private var pendingConversationId by mutableLongStateOf(-1L)
    private var pendingRequestMic by mutableStateOf(false)
    private var pendingOpenActiveTurn by mutableStateOf(false)
    private var pendingOpenConversations by mutableStateOf(false)
    private var pendingFocusSearch by mutableStateOf(false)
    private var pendingPairWatch by mutableStateOf(false)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        consumeIntentExtras(intent)
        // A recreated activity and one opened from the recent apps get their first intent again.
        val isFirstDelivery = savedInstanceState == null &&
            intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0
        consumeViewIntent(intent, open = isFirstDelivery)

        val container = (application as HeyComputerApp).container
        keepCardInputs(container.cardInputs)
        setContent {
            HeyComputerTheme {
                HeyComputerRoot(
                    container = container,
                    pairing = pairing,
                    listAnswers = listAnswers,
                    watchPairing = watchPairing,
                    pendingConversationId = pendingConversationId,
                    onConsumeConversationId = { pendingConversationId = -1L },
                    pendingRequestMic = pendingRequestMic,
                    onConsumeRequestMic = { pendingRequestMic = false },
                    pendingOpenActiveTurn = pendingOpenActiveTurn,
                    onConsumeOpenActiveTurn = { pendingOpenActiveTurn = false },
                    pendingOpenConversations = pendingOpenConversations,
                    onConsumeOpenConversations = { pendingOpenConversations = false },
                    pendingFocusSearch = pendingFocusSearch,
                    onConsumeFocusSearch = { pendingFocusSearch = false },
                    pendingPairWatch = pendingPairWatch,
                    onConsumePairWatch = { pendingPairWatch = false },
                )
            }
        }
    }

    private fun keepCardInputs(inputs: CardInputs) {
        savedStateRegistry.consumeRestoredStateForKey(CARD_INPUTS)?.getString(CARD_INPUTS)?.let(inputs::restore)
        savedStateRegistry.registerSavedStateProvider(CARD_INPUTS) {
            Bundle().apply { inputs.save()?.let { putString(CARD_INPUTS, it) } }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        consumeIntentExtras(intent)
        consumeViewIntent(intent, open = true)
    }

    /** The link can carry a pairing token: it leaves the intent in any case, and is never logged. */
    private fun consumeViewIntent(intent: Intent, open: Boolean) {
        if (intent.action != Intent.ACTION_VIEW) return
        val link = intent.dataString
        intent.data = null
        if (!open || link == null) return
        when (val deepLink = ConversationDeepLink.parse(link)) {
            is ConversationDeepLink.Conversation -> pendingConversationId = deepLink.conversationId
            ConversationDeepLink.Conversations -> pendingOpenConversations = true
            ConversationDeepLink.PairWatch -> pendingPairWatch = true
            null -> pairing.open(link)
        }
    }

    private fun consumeIntentExtras(intent: Intent?) {
        if (intent == null) return
        if (intent.hasExtra(EXTRA_CONVERSATION_ID)) {
            val conversationId = intent.getLongExtra(EXTRA_CONVERSATION_ID, -1L)
            if (conversationId >= 0L) {
                pendingConversationId = conversationId
            }
            intent.removeExtra(EXTRA_CONVERSATION_ID)
        }
        if (intent.getBooleanExtra(EXTRA_REQUEST_MIC, false)) {
            pendingRequestMic = true
            intent.removeExtra(EXTRA_REQUEST_MIC)
        }
        if (intent.getBooleanExtra(EXTRA_OPEN_ACTIVE_TURN, false)) {
            pendingOpenActiveTurn = true
            intent.removeExtra(EXTRA_OPEN_ACTIVE_TURN)
        }
        if (intent.getBooleanExtra(EXTRA_OPEN_CONVERSATIONS, false)) {
            pendingOpenConversations = true
            intent.removeExtra(EXTRA_OPEN_CONVERSATIONS)
        }
        if (intent.getBooleanExtra(EXTRA_FOCUS_SEARCH, false)) {
            pendingFocusSearch = true
            intent.removeExtra(EXTRA_FOCUS_SEARCH)
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun HeyComputerRoot(
    container: AppContainer,
    pairing: PairingViewModel,
    listAnswers: ListAnswers,
    watchPairing: WatchPairingViewModel,
    pendingConversationId: Long,
    onConsumeConversationId: () -> Unit,
    pendingRequestMic: Boolean,
    onConsumeRequestMic: () -> Unit,
    pendingOpenActiveTurn: Boolean,
    onConsumeOpenActiveTurn: () -> Unit,
    pendingOpenConversations: Boolean,
    onConsumeOpenConversations: () -> Unit,
    pendingFocusSearch: Boolean,
    onConsumeFocusSearch: () -> Unit,
    pendingPairWatch: Boolean,
    onConsumePairWatch: () -> Unit,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current

    val isLoaded by container.enrollmentStore.isLoaded.collectAsStateWithLifecycle()
    val enrollmentState by container.repository.enrollmentState.collectAsStateWithLifecycle()
    val connectionState by container.repository.connectionState.collectAsStateWithLifecycle()
    val pairingState by pairing.state.collectAsStateWithLifecycle()
    val watchPairingState by watchPairing.state.collectAsStateWithLifecycle()

    var hasMicPermission by remember { mutableStateOf(hasRecordAudioPermission(context)) }
    var isDefaultAssistant by remember { mutableStateOf(isHeyComputerDefaultAssistant(context)) }
    var permissionsStatus by remember { mutableStateOf(container.deviceControlExecutor.permissionsStatus()) }
    var speechSupport by remember { mutableStateOf<SpeechSupportStatus?>(null) }
    var isCheckingSpeech by remember { mutableStateOf(false) }
    var resumeTick by remember { mutableStateOf(0) }
    var isResumed by remember {
        mutableStateOf(lifecycleOwner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED))
    }

    val micPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        hasMicPermission = granted || hasRecordAudioPermission(context)
    }

    val notificationPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        permissionsStatus = container.deviceControlExecutor.permissionsStatus()
        if (granted) {
            container.phoneRpcDispatcher.publishPresenceNow()
        }
    }

    LaunchedEffect(pendingRequestMic) {
        if (pendingRequestMic) {
            onConsumeRequestMic()
            if (!hasRecordAudioPermission(context)) {
                micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
            } else {
                hasMicPermission = true
            }
        }
    }

    DisposableEffect(lifecycleOwner, context) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_RESUME -> {
                    isResumed = true
                    hasMicPermission = hasRecordAudioPermission(context)
                    isDefaultAssistant = isHeyComputerDefaultAssistant(context)
                    val updatedPermissions = container.deviceControlExecutor.permissionsStatus()
                    val notifyChanged =
                        updatedPermissions.notificationsGranted != permissionsStatus.notificationsGranted
                    permissionsStatus = updatedPermissions
                    if (notifyChanged) {
                        container.phoneRpcDispatcher.publishPresenceNow()
                    }
                    resumeTick++
                }

                Lifecycle.Event.ON_PAUSE -> {
                    isResumed = false
                }

                else -> Unit
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
            container.turnNotificationManager.setMainActivityState(resumed = false, conversationId = null)
        }
    }

    LaunchedEffect(isLoaded, enrollmentState.preferredLanguageTag, resumeTick) {
        if (!isLoaded) return@LaunchedEffect
        isCheckingSpeech = true
        speechSupport = container.speechController.checkSupport(
            preferredLanguageTag = enrollmentState.preferredLanguageTag.ifBlank { null },
        )
        isCheckingSpeech = false
    }

    var route by rememberSaveable(stateSaver = MainRoute.Saver) { mutableStateOf(null) }
    var searchRequestToken by rememberSaveable { mutableIntStateOf(0) }

    LaunchedEffect(
        isLoaded,
        pendingConversationId,
        pendingOpenActiveTurn,
        pendingOpenConversations,
        pendingFocusSearch,
        pendingPairWatch,
    ) {
        if (!isLoaded) return@LaunchedEffect
        if (pendingPairWatch) {
            route = MainRoute.Setup
            onConsumePairWatch()
            scanQrCode(
                context = context,
                onText = watchPairing::open,
                onUnavailable = {},
            )
        } else if (pendingOpenActiveTurn) {
            val targetConversationId = if (pendingConversationId >= 0L) {
                pendingConversationId
            } else {
                container.repository.activeTurn.value?.conversationId
            }
            route = MainRoute.ThreadDetail(conversationId = targetConversationId)
            onConsumeOpenActiveTurn()
            if (pendingConversationId >= 0L) {
                onConsumeConversationId()
            }
        } else if (pendingFocusSearch || pendingOpenConversations) {
            if (enrollmentState.isEnrolled) {
                route = MainRoute.Conversations
                if (pendingFocusSearch) {
                    searchRequestToken++
                }
            } else {
                route = MainRoute.Setup
            }
            if (pendingOpenConversations) {
                onConsumeOpenConversations()
            }
            if (pendingFocusSearch) {
                onConsumeFocusSearch()
            }
        } else if (pendingConversationId >= 0L) {
            route = MainRoute.ThreadDetail(pendingConversationId)
            onConsumeConversationId()
        } else if (route == null) {
            route = if (enrollmentState.isEnrolled) {
                MainRoute.Conversations
            } else {
                MainRoute.Setup
            }
        }
    }

    LaunchedEffect(pairingState) {
        if (pairingState == PairingState.Enrolled) {
            // Setup shows the new server and what is left to do. An open conversation may belong to
            // the previous server.
            route = MainRoute.Setup
            pairing.dismiss()
        }
    }

    LaunchedEffect(isResumed, route) {
        container.turnNotificationManager.setMainActivityState(
            resumed = isResumed,
            conversationId = (route as? MainRoute.ThreadDetail)?.conversationId,
        )
    }

    Surface(modifier = Modifier.fillMaxSize()) {
        val currentRoute = route
        if (!isLoaded || currentRoute == null) {
            Box(
                modifier = Modifier.fillMaxSize(),
                contentAlignment = Alignment.Center,
            ) {
                LateLoadingIndicator()
            }
            return@Surface
        }

        val refreshReadiness: () -> Unit = {
            hasMicPermission = hasRecordAudioPermission(context)
            isDefaultAssistant = isHeyComputerDefaultAssistant(context)
            permissionsStatus = container.deviceControlExecutor.permissionsStatus()
            container.applicationScope.launch {
                isCheckingSpeech = true
                speechSupport = container.speechController.checkSupport(
                    preferredLanguageTag = enrollmentState.preferredLanguageTag.ifBlank { null },
                )
                isCheckingSpeech = false
            }
        }

        val requestMicPermission = { micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO) }
        MainScreens(
            route = currentRoute,
            onRoute = { route = it },
            repository = container.repository,
            speechController = container.speechController,
            enrollmentState = enrollmentState,
            connectionState = connectionState,
            isResumed = isResumed,
            hasMicPermission = hasMicPermission,
            onRequestMicPermission = requestMicPermission,
            haptics = container.hapticController,
            searchRequestToken = searchRequestToken,
            answers = listAnswers,
            cardInputs = container.cardInputs,
            cardActions = container.cardActions,
            cardPhotos = container.cardPhotos,
        ) {
            SetupScreen(
                repository = container.repository,
                speechController = container.speechController,
                enrollmentState = enrollmentState,
                connectionState = connectionState,
                hasMicPermission = hasMicPermission,
                isDefaultAssistant = isDefaultAssistant,
                permissionsStatus = permissionsStatus,
                speechSupport = speechSupport,
                isCheckingSpeech = isCheckingSpeech,
                canNavigateBack = enrollmentState.isEnrolled,
                onNavigateBack = { route = MainRoute.Conversations },
                onOpenConversations = { route = MainRoute.Conversations },
                onRequestMicPermission = requestMicPermission,
                onRequestNotificationPermission = {
                    notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                },
                onRefreshReadiness = refreshReadiness,
                onPairingCode = pairing::open,
                onWatchPairingCode = watchPairing::open,
                updateStatus = container.appUpdater?.status?.collectAsStateWithLifecycle()?.value,
                onUpdateNow = {
                    // Outlives this screen: Android may ask the user on top of it.
                    container.applicationScope.launch { container.appUpdater?.run(UpdateTrigger.USER) }
                },
            )
        }
    }

    // Not before the enrollment is loaded: the question depends on it.
    if (isLoaded) {
        PairingDialog(
            state = pairingState,
            enrollmentState = enrollmentState,
            onConfirm = pairing::enroll,
            onDismiss = pairing::dismiss,
        )
        WatchPairingDialog(
            state = watchPairingState,
            onSend = watchPairing::sendTo,
            onRefresh = watchPairing::refreshWatches,
            onDismiss = watchPairing::dismiss,
        )
    }
}

private fun hasRecordAudioPermission(context: Context): Boolean =
    ContextCompat.checkSelfPermission(
        context,
        Manifest.permission.RECORD_AUDIO,
    ) == PackageManager.PERMISSION_GRANTED

private fun isHeyComputerDefaultAssistant(context: Context): Boolean =
    VoiceInteractionService.isActiveService(
        context,
        ComponentName(context, HeyComputerVoiceInteractionService::class.java),
    )
