package io.github.m4r1vs.heycomputer

import android.Manifest
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.service.voice.VoiceInteractionService
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.m4r1vs.heycomputer.assistant.HeyComputerVoiceInteractionService
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import io.github.m4r1vs.heycomputer.ui.main.ConversationsScreen
import io.github.m4r1vs.heycomputer.ui.main.SetupScreen
import io.github.m4r1vs.heycomputer.ui.main.ThreadDetailScreen
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme
import kotlinx.coroutines.launch

sealed interface MainRoute {
    data object Setup : MainRoute
    data object Conversations : MainRoute
    data class ThreadDetail(val conversationId: Long?) : MainRoute
}

class MainActivity : ComponentActivity() {
    companion object {
        const val EXTRA_CONVERSATION_ID = "io.github.m4r1vs.heycomputer.extra.CONVERSATION_ID"
        const val EXTRA_REQUEST_MIC = "io.github.m4r1vs.heycomputer.extra.REQUEST_MIC"
    }

    private var pendingConversationId by mutableLongStateOf(-1L)
    private var pendingRequestMic by mutableStateOf(false)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        consumeIntentExtras(intent)

        val container = (application as HeyComputerApp).container
        setContent {
            HeyComputerTheme {
                HeyComputerRoot(
                    container = container,
                    pendingConversationId = pendingConversationId,
                    onConsumeConversationId = { pendingConversationId = -1L },
                    pendingRequestMic = pendingRequestMic,
                    onConsumeRequestMic = { pendingRequestMic = false },
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        consumeIntentExtras(intent)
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
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun HeyComputerRoot(
    container: AppContainer,
    pendingConversationId: Long,
    onConsumeConversationId: () -> Unit,
    pendingRequestMic: Boolean,
    onConsumeRequestMic: () -> Unit,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current

    val isLoaded by container.enrollmentStore.isLoaded.collectAsStateWithLifecycle()
    val enrollmentState by container.repository.enrollmentState.collectAsStateWithLifecycle()
    val connectionState by container.repository.connectionState.collectAsStateWithLifecycle()

    var hasMicPermission by remember { mutableStateOf(hasRecordAudioPermission(context)) }
    var isDefaultAssistant by remember { mutableStateOf(isHeyComputerDefaultAssistant(context)) }
    var permissionsStatus by remember { mutableStateOf(container.deviceControlExecutor.permissionsStatus()) }
    var speechSupport by remember { mutableStateOf<SpeechSupportStatus?>(null) }
    var isCheckingSpeech by remember { mutableStateOf(false) }
    var resumeTick by remember { mutableStateOf(0) }

    val micPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        hasMicPermission = granted || hasRecordAudioPermission(context)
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
            if (event == Lifecycle.Event.ON_RESUME) {
                hasMicPermission = hasRecordAudioPermission(context)
                isDefaultAssistant = isHeyComputerDefaultAssistant(context)
                permissionsStatus = container.deviceControlExecutor.permissionsStatus()
                resumeTick++
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    LaunchedEffect(isLoaded, enrollmentState.preferredLanguageTag, resumeTick) {
        if (!isLoaded) return@LaunchedEffect
        isCheckingSpeech = true
        speechSupport = container.speechController.checkSupport(
            preferredLanguageTag = enrollmentState.preferredLanguageTag.ifBlank { null },
        )
        isCheckingSpeech = false
    }

    var route by remember { mutableStateOf<MainRoute?>(null) }

    LaunchedEffect(isLoaded, pendingConversationId) {
        if (!isLoaded) return@LaunchedEffect
        if (pendingConversationId >= 0L) {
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

    Surface(modifier = Modifier.fillMaxSize()) {
        val currentRoute = route
        if (!isLoaded || currentRoute == null) {
            Box(
                modifier = Modifier.fillMaxSize(),
                contentAlignment = Alignment.Center,
            ) {
                LoadingIndicator()
            }
            return@Surface
        }

        val canBackFromSetup = enrollmentState.isEnrolled
        BackHandler(
            enabled = currentRoute is MainRoute.ThreadDetail ||
                (currentRoute is MainRoute.Setup && canBackFromSetup),
        ) {
            route = MainRoute.Conversations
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

        when (currentRoute) {
            MainRoute.Setup -> SetupScreen(
                repository = container.repository,
                speechController = container.speechController,
                enrollmentState = enrollmentState,
                connectionState = connectionState,
                hasMicPermission = hasMicPermission,
                isDefaultAssistant = isDefaultAssistant,
                permissionsStatus = permissionsStatus,
                speechSupport = speechSupport,
                isCheckingSpeech = isCheckingSpeech,
                canNavigateBack = canBackFromSetup,
                onNavigateBack = { route = MainRoute.Conversations },
                onOpenConversations = { route = MainRoute.Conversations },
                onRequestMicPermission = {
                    micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                },
                onRefreshReadiness = refreshReadiness,
            )

            MainRoute.Conversations -> ConversationsScreen(
                repository = container.repository,
                enrollmentState = enrollmentState,
                connectionState = connectionState,
                onOpenConversation = { conversationId ->
                    route = MainRoute.ThreadDetail(conversationId)
                },
                onNewConversation = {
                    route = MainRoute.ThreadDetail(conversationId = null)
                },
                onOpenSetup = {
                    route = MainRoute.Setup
                },
            )

            is MainRoute.ThreadDetail -> ThreadDetailScreen(
                conversationId = currentRoute.conversationId,
                repository = container.repository,
                speechController = container.speechController,
                enrollmentState = enrollmentState,
                connectionState = connectionState,
                hasMicPermission = hasMicPermission,
                onRequestMicPermission = {
                    micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                },
                onNavigateBack = { route = MainRoute.Conversations },
                onOpenSetup = { route = MainRoute.Setup },
            )
        }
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
