package io.github.m4r1vs.heycomputer.ui.reference

import android.app.ActivityOptions
import android.content.Intent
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
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.platform.compositionContext
import androidx.compose.ui.platform.createLifecycleAwareWindowRecomposer
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.lifecycleScope
import io.github.m4r1vs.heycomputer.MainRoute
import io.github.m4r1vs.heycomputer.assistant.AssistantOverlayController
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.assistant.answerWithCards
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.notify.TurnNotificationManager
import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.ui.haptics.AndroidHapticController
import io.github.m4r1vs.heycomputer.ui.haptics.NoOpHapticsPlayer
import io.github.m4r1vs.heycomputer.ui.main.MainScreens
import io.github.m4r1vs.heycomputer.ui.main.PairingDialog
import io.github.m4r1vs.heycomputer.ui.main.SetupScreen
import io.github.m4r1vs.heycomputer.ui.overlay.AssistantOverlayRoot
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardPhotos
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.flow.MutableStateFlow

/**
 * One view of the app in one state, on made-up content, for `android/design-reference/capture.py`.
 * The names are the keys of [mainViews] and [NOTIFICATIONS]; for the other extras see [prepare]. In the views of the
 * morning brief, here and in the assistant, `--ei ticks 9` changes so many ticks of its plan.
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
        questionScript = intent.getStringExtra("script") ?: "yes".takeIf { name.endsWith("-question-demo") }.orEmpty()
        setMotion()
        val view = requireNotNull(briefView(assets, name) ?: designedView(assets, name) ?: mainViews()[name]) { "No view \"$name\"" }
        val inputs = tickedBrief(assets, intent.getIntExtra("ticks", 0))
        val photos = referencePhotos(intent)
        val focusSearch = intent.getBooleanExtra("focusSearch", false)
        setContent {
            HeyComputerTheme {
                Surface(Modifier.fillMaxSize()) {
                    MainView(
                        view = view,
                        initialSearchToken = if (focusSearch) 1 else 0,
                        cardInputs = inputs,
                        cardPhotos = photos,
                    )
                }
            }
        }
        prepare()
    }
}

/** 0 is a system without animations, and 5 shows each step of one on an emulator that is short of frames. */
private fun ComponentActivity.setMotion() {
    val factor = intent.getFloatExtra("motion", -1f).takeIf { it >= 0f } ?: return
    val scale = object : MotionDurationScale {
        override val scaleFactor = factor
    }
    window.decorView.compositionContext = window.decorView.createLifecycleAwareWindowRecomposer(scale, lifecycle)
}

/**
 * The assistant over whatever is on the screen. The names are the keys of [OVERLAYS], plus
 * `"overlay-orb-demo"` for interactive emulator testing of directional orb gestures and the
 * floating conversation picker, and `"overlay-question-demo"` for a turn that asks (see [QuestionScript]).
 * With the extra `say`, that sentence is spoken whenever it listens; `--ei think 2500` is how long an answer takes.
 */
class OverlayReferenceActivity : ComponentActivity() {
    private var demoController: AssistantOverlayController? = null
    private var demoSpeech: SpeechController? = null
    private var pendingFinish: Runnable? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val name = intent.getStringExtra("view").orEmpty()
        setMotion()
        if (name == ORB_DEMO_VIEW || name == QUESTION_DEMO_VIEW) {
            setupOrbDemo(script = intent.getStringExtra("script"), isAsking = name == QUESTION_DEMO_VIEW)
            prepare()
            return
        }

        val inputs = tickedBrief(assets, intent.getIntExtra("ticks", 0))
        val photos = referencePhotos(intent)
        var kept: Pair<Long, List<WidgetSpec>>? = null
        var state by mutableStateOf(requireNotNull(OVERLAYS[name] ?: briefOverlay(assets, name) ?: designedOverlay(assets, name)) { "No overlay \"$name\"" })
        setContent {
            HeyComputerTheme {
                AssistantOverlayRoot(
                    state = state,
                    sessionEpoch = 1L,
                    isConnected = !intent.getBooleanExtra("offline", false),
                    onDismiss = ::finish,
                    onTapToEdit = { state = OverlayUiState.Editing() },
                    onStopListening = {},
                    onDraftChanged = { state = OverlayUiState.Editing(it) },
                    onSubmitTyped = { state = OVERLAYS.getValue("overlay-streaming") },
                    onCardPrompt = { state = OVERLAYS.getValue("overlay-streaming") },
                    onStartFollowUpVoice = { turnId, _ ->
                        kept = state.answerWithCards(kept)
                        state = (OVERLAYS.getValue("overlay-hearing") as OverlayUiState.Listening).copy(replyToTurnId = turnId)
                    },
                    onSwitchToTyping = { state = OverlayUiState.Editing() },
                    onStartVoiceFromEditing = { state = OverlayUiState.Listening() },
                    onAnswerQuestion = {},
                    onCancelTurn = { state = OVERLAYS.getValue("overlay-answer") },
                    onRetry = {},
                    onDownloadModelRetry = {},
                    onOpenSetup = {},
                    onGrantMicrophone = {},
                    onOpenInApp = {},
                    onOpenLink = {},
                    cardInputs = inputs,
                    cardActions = referenceActions(),
                    cardPhotos = photos,
                    answerWithCards = state.answerWithCards(kept),
                )
            }
        }
        prepare()
    }

    override fun onDestroy() {
        pendingFinish?.let { window.decorView.removeCallbacks(it) }
        pendingFinish = null
        demoController?.onSessionHidden()
        demoController = null
        demoSpeech?.release()
        demoSpeech = null
        super.onDestroy()
    }

    /** With a [script], a request asks back; see [QuestionScript]. When it [isAsking], one runs already. */
    private fun setupOrbDemo(script: String?, isAsking: Boolean) {
        val backend = OrbDemoBackend(lifecycleScope, thinkMs = intent.getIntExtra("think", 220).toLong())
        backend.script = script
        if (isAsking) backend.ask("And if I take the bike instead, when do I have to leave?", script.orEmpty())
        val speech = intent.getStringExtra("say")?.let { SpokenSpeech(lifecycleScope, it) }
            ?: CalmDemoSpeech(lifecycleScope)
        val haptics = AndroidHapticController(applicationContext) { true }
        val controller = AssistantOverlayController(
            scope = lifecycleScope,
            backend = backend,
            speechController = speech,
            hasRecordAudioPermission = { true },
            haptics = haptics,
        )
        demoSpeech = speech
        demoController = controller
        controller.prepareForShow(showActiveTurn = isAsking)
        controller.onSessionShown(showActiveTurn = isAsking)

        setContent {
            val state by controller.uiState.collectAsStateWithLifecycle()
            val sessionEpoch by controller.sessionEpoch.collectAsStateWithLifecycle()
            val pickerConversations by controller.pickerConversations.collectAsStateWithLifecycle()
            val isPickerLoading by controller.isPickerLoading.collectAsStateWithLifecycle()
            HeyComputerTheme {
                AssistantOverlayRoot(
                    state = state,
                    sessionEpoch = sessionEpoch,
                    onDismiss = ::finish,
                    onTapToEdit = { controller.onTapToEdit() },
                    onStopListening = { controller.onStopListening() },
                    onDraftChanged = { controller.onDraftChanged(it) },
                    onSubmitTyped = { controller.onSubmitTyped(it) },
                    onCardPrompt = { controller.onCardPrompt(it) },
                    answerWithCards = controller.answerWithCards(state),
                    onStartFollowUpVoice = { turnId, conversationId ->
                        controller.onStartFollowUpVoice(turnId, conversationId)
                    },
                    onSwitchToTyping = { controller.onSwitchToTyping() },
                    onStartVoiceFromEditing = { controller.onStartVoiceFromEditing() },
                    onAnswerQuestion = { controller.onAnswerQuestion(it) },
                    onCancelTurn = { controller.onCancelTurn() },
                    onRetry = { controller.onRetry() },
                    onDownloadModelRetry = { controller.onDownloadModelRetry() },
                    onOpenSetup = { openReferenceView("setup") },
                    onGrantMicrophone = {},
                    onOpenInApp = { openReferenceView("thread") },
                    onOpenLink = {},
                    onSendLocalPromptToAssistant = { controller.onSendLocalPromptToAssistant() },
                    onCancelAutoDismiss = { controller.cancelAutoDismiss() },
                    pickerConversations = pickerConversations,
                    isPickerLoading = isPickerLoading,
                    onPushedBack = { controller.onPushedBack() },
                    onPickerEngaged = { controller.onPickerEngaged() },
                    onPickerHover = { id -> controller.onPickerHover(id) },
                    onPickerHoverSearchConversations = { controller.onPickerHoverSearchConversations() },
                    onPickerCancelled = { controller.onPickerCancelled() },
                    onSelectPickedConversation = { item -> controller.onSelectPickedConversation(item) },
                    onOpenConversationsSeamless = {
                        controller.onQuickOpenConversations()
                        openReferenceView("conversations", seamless = true)
                    },
                    onOpenSearchConversationsSeamless = {
                        controller.onQuickOpenConversations()
                        openReferenceView("conversations", seamless = true, focusSearch = true)
                    },
                    haptics = haptics,
                )
            }
        }
    }

    private fun openReferenceView(
        view: String,
        seamless: Boolean = false,
        focusSearch: Boolean = false,
    ) {
        val intent = Intent(this, ReferenceActivity::class.java)
            .putExtra("view", view)
            .apply {
                if (focusSearch) {
                    putExtra("focusSearch", true)
                }
            }
        if (seamless) {
            val options = ActivityOptions.makeCustomAnimation(this, android.R.anim.fade_in, 0).toBundle()
            startActivity(intent, options)
            pendingFinish?.let { window.decorView.removeCallbacks(it) }
            val task = Runnable {
                pendingFinish = null
                if (!isFinishing) finish()
            }
            pendingFinish = task
            window.decorView.postDelayed(task, SEAMLESS_FINISH_DELAY_MS)
        } else {
            startActivity(intent)
            finish()
        }
    }

    private companion object {
        const val ORB_DEMO_VIEW = "overlay-orb-demo"
        const val QUESTION_DEMO_VIEW = "overlay-question-demo"
        const val SEAMLESS_FINISH_DELAY_MS = 210L
    }
}

internal val notifiedTurn = MutableStateFlow<ActiveTurnSnapshot?>(null)

@Composable
private fun MainView(
    view: MainReference,
    initialSearchToken: Int = 0,
    cardInputs: CardInputs = remember { CardInputs() },
    cardPhotos: CardPhotos? = null,
) {
    val backend = view.backend
    val enrollment by backend.enrollmentState.collectAsState()
    val connection by backend.connectionState.collectAsState()
    var route by remember { mutableStateOf(view.route) }
    val phone = remember { view.phone() }

    MainScreens(
        route = route,
        onRoute = { route = it },
        repository = backend,
        speechController = view.speech,
        enrollmentState = enrollment,
        connectionState = connection,
        isResumed = true,
        hasMicPermission = true,
        onRequestMicPermission = {},
        haptics = NoOpHapticsPlayer,
        searchRequestToken = initialSearchToken,
        cardInputs = cardInputs,
        cardActions = referenceActions(),
        cardPhotos = cardPhotos,
    ) {
        SetupScreen(
            repository = backend,
            speechController = view.speech,
            enrollmentState = enrollment,
            connectionState = connection,
            hasMicPermission = phone.hasMicrophone,
            isDefaultAssistant = view.isReady,
            permissionsStatus = phone.permissions,
            speechSupport = phone.speechSupport,
            isCheckingSpeech = false,
            canNavigateBack = enrollment.isEnrolled,
            onNavigateBack = { route = MainRoute.Conversations },
            onOpenConversations = { route = MainRoute.Conversations },
            onRequestMicPermission = phone::grantMicrophone,
            onRequestNotificationPermission = phone::grantNotifications,
            onRefreshReadiness = { phone.refresh(backend.enrollmentState.value.preferredLanguageTag) },
            onPairingCode = {},
            updateStatus = view.update,
            onUpdateNow = {},
        )
    }
    PairingDialog(state = view.pairing, enrollmentState = enrollment, onConfirm = {}, onDismiss = {})
}
