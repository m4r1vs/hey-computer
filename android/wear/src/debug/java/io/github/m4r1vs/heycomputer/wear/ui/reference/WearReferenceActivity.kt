package io.github.m4r1vs.heycomputer.wear.ui.reference

import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.wear.compose.material3.AppScaffold
import androidx.wear.compose.material3.TimeText
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.wear.data.WearTurnSnapshot
import io.github.m4r1vs.heycomputer.wear.ui.ActiveTurnScreen
import io.github.m4r1vs.heycomputer.wear.ui.ConfirmPairingScreen
import io.github.m4r1vs.heycomputer.wear.ui.HomeScreen
import io.github.m4r1vs.heycomputer.wear.ui.ListeningScreen
import io.github.m4r1vs.heycomputer.wear.ui.SetupScreen
import io.github.m4r1vs.heycomputer.wear.ui.theme.HeyComputerWearTheme
import io.github.m4r1vs.heycomputer.wire.DeviceRole
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind

/** One screen of the watch with made-up content, for `design-reference/capture-wear.sh`. */
class WearReferenceActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        val view = WEAR_VIEWS[intent.getStringExtra("view")]
        if (view == null) {
            finish()
            return
        }
        setContent {
            HeyComputerWearTheme(matchPhoneTheme = false, syncedPhonePalette = null) {
                AppScaffold(timeText = { TimeText() }) { view() }
            }
        }
    }
}

private const val PROMPT = "When does the next train to the office leave?"
private const val ANSWER = "The next one leaves at 09:12 from platform 4 and is there at 09:41. " +
    "After that there is one every twenty minutes."

private val CONNECTED = WsConnectionState.Connected("reference", DeviceRole.MOBILE)
private val ENROLLED = EnrollmentState(
    dashboardBaseUrl = "https://hc.example.com",
    apiBaseUrl = "https://api.hc.example.com",
    deviceId = "reference",
    deviceName = "Watch",
    activeKeyAlias = "reference",
)

private val RUNNING = WearTurnSnapshot(
    turnId = 1L,
    conversationId = 1L,
    promptText = PROMPT,
    progressStatus = "Checking the timetable",
)

private val WEAR_VIEWS: Map<String, @Composable () -> Unit> = mapOf(
    "home" to { Home(CONNECTED) },
    "home-offline" to { Home(WsConnectionState.Connecting, hasNotificationPermission = false) },
    "listening" to { Listening("") },
    "listening-reply" to { Listening("", isFollowUp = true) },
    "hearing" to { Listening("When does the next train to the office") },
    "thinking" to { Turn(RUNNING.copy(progressStatus = null)) },
    "running" to { Turn(RUNNING) },
    "writing" to { Turn(RUNNING.copy(streamedText = ANSWER.take(60))) },
    "question" to { Turn(asking("Move the meeting at 10:00 to 10:30?", QuestionKind.YES_NO)) },
    "question-open" to { Turn(asking("Which of the two addresses shall I send it to?", QuestionKind.OPEN)) },
    "answer" to { Turn(RUNNING.copy(streamedText = ANSWER, isStreaming = false, isCompleted = true)) },
    "answer-phone" to {
        Turn(
            RUNNING.copy(
                streamedText = "| Train | Leaves |\n| --- | --- |\n| RE 1 | 09:12 |\n| RB 2 | 09:32 |",
                isStreaming = false,
                isCompleted = true,
            ),
        )
    },
    "stopped" to { Turn(RUNNING.copy(isStreaming = false, failReason = FailReason.CANCELLED)) },
    "failed" to {
        Turn(
            RUNNING.copy(
                isStreaming = false,
                failReason = FailReason.TIMEOUT,
                errorMessage = "Computer did not answer within 10 minutes.",
            ),
        )
    },
    "revoked" to { Turn(RUNNING.copy(isStreaming = false, isRevoked = true)) },
    "setup" to { Setup(ENROLLED, CONNECTED) },
    "setup-new" to { Setup(EnrollmentState(), WsConnectionState.Disconnected) },
    "pairing" to { Pairing(error = null) },
    "pairing-failed" to { Pairing(error = "The token was already used.") },
)

private fun asking(question: String, kind: QuestionKind) =
    RUNNING.copy(progressStatus = null, pendingQuestion = PendingQuestion(question, kind, askedAtMs = 0L))

@Composable
private fun Home(connection: WsConnectionState, hasNotificationPermission: Boolean = true) = HomeScreen(
    connectionState = connection,
    hasNotificationPermission = hasNotificationPermission,
    onAskVoice = {},
    onRequestNotifications = {},
    onOpenSettings = {},
)

@Composable
private fun Listening(heard: String, isFollowUp: Boolean = false) = ListeningScreen(
    partialText = heard,
    rmsDb = 4f,
    isFollowUp = isFollowUp,
    onBeat = {},
    onSendNow = {},
    onCancel = {},
)

@Composable
private fun Turn(snapshot: WearTurnSnapshot) = ActiveTurnScreen(
    snapshot = snapshot,
    onThinkingBeat = {},
    onThinkingStepJump = {},
    onCancelTurn = {},
    onAnswerYesNo = {},
    onAnswerByVoice = {},
    onFollowUpVoice = {},
    onOpenOnPhone = { Result.success(Unit) },
    onNewAsk = {},
    onOpenSettings = {},
)

@Composable
private fun Setup(enrollment: EnrollmentState, connection: WsConnectionState) = SetupScreen(
    enrollmentState = enrollment,
    connectionState = connection,
    backgroundConnectionEnabled = true,
    matchPhoneTheme = true,
    hasSyncedPhoneTheme = true,
    hasNotificationPermission = true,
    onEnroll = { _, _ -> Result.success(Unit) },
    onPairViaPhone = { Result.success(Unit) },
    onToggleBackgroundConnection = {},
    onToggleMatchPhoneTheme = {},
    onRequestNotifications = {},
    onUnenroll = {},
    onDone = {},
)

@Composable
private fun Pairing(error: String?) = ConfirmPairingScreen(
    dashboardUrl = "https://hc.example.com",
    isEnrolling = false,
    errorMessage = error,
    onConfirm = {},
    onCancel = {},
)
