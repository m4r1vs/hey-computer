package io.github.m4r1vs.heycomputer.assistant

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.os.Bundle
import android.service.voice.VoiceInteractionSession
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import androidx.activity.OnBackPressedDispatcher
import androidx.activity.OnBackPressedDispatcherOwner
import androidx.activity.setViewTreeOnBackPressedDispatcherOwner
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.platform.ComposeView
import androidx.compose.ui.platform.ViewCompositionStrategy
import androidx.core.net.toUri
import androidx.core.view.WindowCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.setViewTreeLifecycleOwner
import androidx.lifecycle.setViewTreeViewModelStoreOwner
import androidx.navigationevent.NavigationEventDispatcher
import androidx.navigationevent.NavigationEventDispatcherOwner
import androidx.navigationevent.OnBackCompletedFallback
import androidx.navigationevent.OnBackInvokedDefaultInput
import androidx.navigationevent.setViewTreeNavigationEventDispatcherOwner
import androidx.savedstate.SavedStateRegistry
import androidx.savedstate.SavedStateRegistryController
import androidx.savedstate.SavedStateRegistryOwner
import androidx.savedstate.setViewTreeSavedStateRegistryOwner
import io.github.m4r1vs.heycomputer.HeyComputerApp
import io.github.m4r1vs.heycomputer.MainActivity
import io.github.m4r1vs.heycomputer.R
import io.github.m4r1vs.heycomputer.ui.overlay.AssistantOverlayRoot
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme

object AssistantIntents {
    const val EXTRA_CONVERSATION_ID = "io.github.m4r1vs.heycomputer.extra.CONVERSATION_ID"
    const val EXTRA_REQUEST_MIC = "io.github.m4r1vs.heycomputer.extra.REQUEST_MIC"
    const val EXTRA_SHOW_COMPLETED_TURN = "io.github.m4r1vs.heycomputer.extra.SHOW_COMPLETED_TURN"
}

class HeyComputerVoiceInteractionSession(context: Context) :
    VoiceInteractionSession(context),
    LifecycleOwner,
    ViewModelStoreOwner,
    SavedStateRegistryOwner,
    OnBackPressedDispatcherOwner,
    NavigationEventDispatcherOwner {

    private val lifecycleRegistry = LifecycleRegistry(this)
    private val savedStateRegistryController = SavedStateRegistryController.create(this)
    private val sessionViewModelStore = ViewModelStore()
    private var backInvokedInputRegistered = false

    override val lifecycle: Lifecycle
        get() = lifecycleRegistry

    override val viewModelStore: ViewModelStore
        get() = sessionViewModelStore

    override val savedStateRegistry: SavedStateRegistry
        get() = savedStateRegistryController.savedStateRegistry

    override val onBackPressedDispatcher = OnBackPressedDispatcher { hide() }

    override val navigationEventDispatcher = NavigationEventDispatcher(
        object : OnBackCompletedFallback {
            override fun onBackCompletedFallback() {
                hide()
            }
        },
    )

    private val overlayController: AssistantOverlayController
        get() = (context.applicationContext as HeyComputerApp).container.overlayController

    override fun onCreate() {
        setTheme(R.style.Theme_HeyComputer_Assistant)
        super.onCreate()
        savedStateRegistryController.performAttach()
        savedStateRegistryController.performRestore(null)
        lifecycleRegistry.handleLifecycleEvent(Lifecycle.Event.ON_CREATE)
    }

    @Suppress("DEPRECATION")
    override fun onCreateContentView(): View {
        val dialog = window
        val sessionWindow = dialog?.window
        if (sessionWindow != null) {
            val decorView = sessionWindow.decorView
            decorView.setViewTreeLifecycleOwner(this)
            decorView.setViewTreeViewModelStoreOwner(this)
            decorView.setViewTreeSavedStateRegistryOwner(this)
            decorView.setViewTreeOnBackPressedDispatcherOwner(this)
            decorView.setViewTreeNavigationEventDispatcherOwner(this)

            if (!backInvokedInputRegistered) {
                val invoker = sessionWindow.onBackInvokedDispatcher
                onBackPressedDispatcher.setOnBackInvokedDispatcher(invoker)
                navigationEventDispatcher.addInput(OnBackInvokedDefaultInput(invoker))
                backInvokedInputRegistered = true
            }

            sessionWindow.setLayout(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
            sessionWindow.setBackgroundDrawable(ColorDrawable(Color.TRANSPARENT))
            WindowCompat.setDecorFitsSystemWindows(sessionWindow, false)
            applyWindowSoftInputMode()
        }

        val viewContext = dialog?.context ?: context
        return ComposeView(viewContext).apply {
            setViewCompositionStrategy(ViewCompositionStrategy.DisposeOnViewTreeLifecycleDestroyed)
            setContent {
                val state by overlayController.uiState.collectAsStateWithLifecycle()
                val sessionEpoch by overlayController.sessionEpoch.collectAsStateWithLifecycle()
                LaunchedEffect(overlayController) {
                    overlayController.autoDismissEvents.collect {
                        hide()
                    }
                }
                HeyComputerTheme {
                    AssistantOverlayRoot(
                        state = state,
                        sessionEpoch = sessionEpoch,
                        onDismiss = { hide() },
                        onTapToEdit = { overlayController.onTapToEdit() },
                        onStopListening = { overlayController.onStopListening() },
                        onDraftChanged = { overlayController.onDraftChanged(it) },
                        onSubmitTyped = { overlayController.onSubmitTyped(it) },
                        onStartFollowUpVoice = { turnId, conversationId ->
                            overlayController.onStartFollowUpVoice(turnId, conversationId)
                        },
                        onSwitchToTyping = { overlayController.onSwitchToTyping() },
                        onStartVoiceFromEditing = { overlayController.onStartVoiceFromEditing() },
                        onAnswerQuestion = { overlayController.onAnswerQuestion(it) },
                        onCancelTurn = { overlayController.onCancelTurn() },
                        onRetry = { overlayController.onRetry() },
                        onDownloadModelRetry = { overlayController.onDownloadModelRetry() },
                        onOpenSetup = { openMainActivity() },
                        onGrantMicrophone = { openMainActivity(requestMic = true) },
                        onOpenInApp = { conversationId -> openMainActivity(conversationId = conversationId) },
                        onOpenLink = { url -> openLink(url) },
                        onSendLocalPromptToAssistant = { overlayController.onSendLocalPromptToAssistant() },
                        onCancelAutoDismiss = { overlayController.cancelAutoDismiss() },
                        haptics = (context.applicationContext as HeyComputerApp).container.hapticController,
                    )
                }
            }
        }
    }

    override fun onComputeInsets(outInsets: Insets) {
        super.onComputeInsets(outInsets)
        outInsets.contentInsets.set(0, 0, 0, 0)
        outInsets.touchableInsets = Insets.TOUCHABLE_INSETS_FRAME
    }

    override fun onPrepareShow(args: Bundle?, showFlags: Int) {
        super.onPrepareShow(args, showFlags)
        applyWindowSoftInputMode()
        moveToState(Lifecycle.State.STARTED)
        val showCompleted = args?.getBoolean(AssistantIntents.EXTRA_SHOW_COMPLETED_TURN, false) == true
        overlayController.prepareForShow(showCompletedTurn = showCompleted)
    }

    override fun onShow(args: Bundle?, showFlags: Int) {
        super.onShow(args, showFlags)
        val container = (context.applicationContext as? HeyComputerApp)?.container
        container?.setActiveOverlayContext(context)
        container?.turnNotificationManager?.setOverlayVisible(true)
        applyWindowSoftInputMode()
        moveToState(Lifecycle.State.RESUMED)
        val showCompleted = args?.getBoolean(AssistantIntents.EXTRA_SHOW_COMPLETED_TURN, false) == true
        overlayController.onSessionShown(showCompletedTurn = showCompleted)
    }

    private fun applyWindowSoftInputMode() {
        // Let Compose own keyboard positioning via WindowInsets.ime.union(WindowInsets.navigationBars)
        // so Android's SoftInputWindow does not also pan/resize the overlay window and double-offset it.
        window?.window?.setSoftInputMode(
            WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING or
                WindowManager.LayoutParams.SOFT_INPUT_STATE_HIDDEN,
        )
    }

    override fun onHide() {
        val container = (context.applicationContext as? HeyComputerApp)?.container
        container?.clearActiveOverlayContext(context)
        container?.turnNotificationManager?.setOverlayVisible(false)
        overlayController.onSessionHidden()
        moveToState(Lifecycle.State.CREATED)
        super.onHide()
    }

    override fun onBackPressed() {
        onBackPressedDispatcher.onBackPressed()
    }

    override fun onDestroy() {
        val container = (context.applicationContext as? HeyComputerApp)?.container
        container?.clearActiveOverlayContext(context)
        container?.turnNotificationManager?.setOverlayVisible(false)
        overlayController.onSessionHidden()
        moveToState(Lifecycle.State.DESTROYED)
        sessionViewModelStore.clear()
        navigationEventDispatcher.dispose()
        backInvokedInputRegistered = false
        super.onDestroy()
    }

    private fun moveToState(target: Lifecycle.State) {
        if (lifecycleRegistry.currentState == Lifecycle.State.DESTROYED) return
        if (lifecycleRegistry.currentState == target) return
        lifecycleRegistry.currentState = target
    }

    private fun openLink(url: String) {
        val intent = Intent(Intent.ACTION_VIEW, url.toUri()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        try {
            startAssistantActivity(intent)
        } catch (_: ActivityNotFoundException) {
            // Nothing to open it with, so the answer stays.
            return
        }
        hide()
    }

    private fun openMainActivity(
        conversationId: Long? = null,
        requestMic: Boolean = false,
    ) {
        val intent = Intent(context, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            if (conversationId != null) {
                putExtra(AssistantIntents.EXTRA_CONVERSATION_ID, conversationId)
            }
            if (requestMic) {
                putExtra(AssistantIntents.EXTRA_REQUEST_MIC, true)
            }
        }
        try {
            startAssistantActivity(intent)
        } catch (_: Throwable) {
            context.startActivity(intent)
        }
        hide()
    }
}
