package io.github.m4r1vs.heycomputer.ui.reference

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import io.github.m4r1vs.heycomputer.MainRoute
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.notify.TurnNotificationManager
import io.github.m4r1vs.heycomputer.ui.main.CardStack
import io.github.m4r1vs.heycomputer.ui.main.ConversationsScreen
import io.github.m4r1vs.heycomputer.ui.main.PairingDialog
import io.github.m4r1vs.heycomputer.ui.main.SetupScreen
import io.github.m4r1vs.heycomputer.ui.main.ThreadDetailScreen
import io.github.m4r1vs.heycomputer.ui.overlay.AssistantOverlayRoot
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.flow.MutableStateFlow

/**
 * One view of the app in one state, on made-up content, for `android/design-reference/capture.py`.
 * The names are the keys of [mainViews] and [NOTIFICATIONS]; for the other extras see [prepare].
 *
 *     adb root
 *     adb shell am start -S -n io.github.m4r1vs.heycomputer/.ui.reference.ReferenceActivity \
 *         --es view thread-running
 */
class ReferenceActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val name = intent.getStringExtra("view").orEmpty()
        NOTIFICATIONS[name]?.let { post ->
            post(TurnNotificationManager(applicationContext, MainScope(), notifiedTurn))
            finish()
            return
        }
        val view = requireNotNull(mainViews()[name]) { "No view \"$name\"" }
        setContent {
            HeyComputerTheme {
                Surface(Modifier.fillMaxSize()) { MainView(view) }
            }
        }
        prepare()
    }
}

/** The assistant's card over whatever is on the screen. The names are the keys of [OVERLAYS]. */
class OverlayReferenceActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val name = intent.getStringExtra("view").orEmpty()
        val state = requireNotNull(OVERLAYS[name]) { "No overlay \"$name\"" }
        setContent {
            HeyComputerTheme {
                AssistantOverlayRoot(
                    state = state,
                    sessionEpoch = 1L,
                    onDismiss = ::finish,
                    onTapToEdit = {},
                    onStopListening = {},
                    onDraftChanged = {},
                    onSubmitTyped = {},
                    onStartFollowUpVoice = { _, _ -> },
                    onSwitchToTyping = {},
                    onStartVoiceFromEditing = {},
                    onAnswerQuestion = {},
                    onCancelTurn = {},
                    onRetry = {},
                    onDownloadModelRetry = {},
                    onOpenSetup = {},
                    onGrantMicrophone = {},
                    onOpenInApp = {},
                    onOpenLink = {},
                )
            }
        }
        prepare()
    }
}

internal val notifiedTurn = MutableStateFlow<ActiveTurnSnapshot?>(null)

@Composable
private fun MainView(view: MainReference) {
    val backend = view.backend
    val enrollment by backend.enrollmentState.collectAsState()
    val connection by backend.connectionState.collectAsState()
    var route by remember { mutableStateOf(view.route) }

    CardStack(
        card = route.takeIf { it != MainRoute.Conversations },
        canGoBack = true,
        onBack = { route = MainRoute.Conversations },
        base = {
            ConversationsScreen(
                repository = backend,
                enrollmentState = enrollment,
                connectionState = connection,
                isVisible = route == MainRoute.Conversations,
                onOpenConversation = { id, title -> route = MainRoute.ThreadDetail(id, title) },
                onNewConversation = { route = MainRoute.ThreadDetail(null) },
                onOpenSetup = { route = MainRoute.Setup },
            )
        },
    ) { card ->
        when (card) {
            MainRoute.Conversations -> Unit

            MainRoute.Setup -> SetupScreen(
                repository = backend,
                speechController = view.speech,
                enrollmentState = enrollment,
                connectionState = connection,
                hasMicPermission = view.isReady,
                isDefaultAssistant = view.isReady,
                permissionsStatus = view.permissions,
                speechSupport = view.speechSupport,
                isCheckingSpeech = false,
                canNavigateBack = enrollment.isEnrolled,
                onNavigateBack = { route = MainRoute.Conversations },
                onOpenConversations = { route = MainRoute.Conversations },
                onRequestMicPermission = {},
                onRequestNotificationPermission = {},
                onRefreshReadiness = {},
                onPairingCode = {},
            )

            is MainRoute.ThreadDetail -> ThreadDetailScreen(
                conversationId = card.conversationId,
                initialTitle = card.title,
                repository = backend,
                speechController = view.speech,
                enrollmentState = enrollment,
                connectionState = connection,
                hasMicPermission = true,
                onRequestMicPermission = {},
                onNavigateBack = { route = MainRoute.Conversations },
                onOpenSetup = { route = MainRoute.Setup },
            )
        }
    }
    PairingDialog(state = view.pairing, enrollmentState = enrollment, onConfirm = {}, onDismiss = {})
}
