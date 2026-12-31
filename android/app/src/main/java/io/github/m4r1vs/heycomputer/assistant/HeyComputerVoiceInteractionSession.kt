package io.github.m4r1vs.heycomputer.assistant

import android.app.ActivityOptions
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
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.setValue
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
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.ui.overlay.AssistantOverlayRoot
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme

object AssistantIntents {
    const val EXTRA_CONVERSATION_ID = "io.github.m4r1vs.heycomputer.extra.CONVERSATION_ID"
    const val EXTRA_REQUEST_MIC = "io.github.m4r1vs.heycomputer.extra.REQUEST_MIC"
    const val EXTRA_SHOW_ACTIVE_TURN = "io.github.m4r1vs.heycomputer.extra.SHOW_ACTIVE_TURN"
    const val EXTRA_SHOW_COMPLETED_TURN = "io.github.m4r1vs.heycomputer.extra.SHOW_COMPLETED_TURN"
    const val EXTRA_OPEN_CONVERSATIONS = "io.github.m4r1vs.heycomputer.extra.OPEN_CONVERSATIONS"
    const val EXTRA_FOCUS_SEARCH = "io.github.m4r1vs.heycomputer.extra.FOCUS_SEARCH"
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
    private var pendingSeamlessHide: Runnable? = null
    private var contentView: ComposeView? = null
    private var expectedSessionEpoch by mutableLongStateOf(0L)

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
            contentView = this
            setViewCompositionStrategy(ViewCompositionStrategy.DisposeOnViewTreeLifecycleDestroyed)
            setContent {
                val state by overlayController.uiState.collectAsStateWithLifecycle()
                val connection by overlayController.connectionState.collectAsStateWithLifecycle()
                val sessionEpoch by overlayController.sessionEpoch.collectAsStateWithLifecycle()
                val pickerConversations by overlayController.pickerConversations.collectAsStateWithLifecycle()
                val isPickerLoading by overlayController.isPickerLoading.collectAsStateWithLifecycle()
                LaunchedEffect(overlayController) {
                    overlayController.autoDismissEvents.collect {
                        hide()
                    }
                }
                if (sessionEpoch < expectedSessionEpoch) return@setContent
                HeyComputerTheme {
                    AssistantOverlayRoot(
                        state = state,
                        sessionEpoch = sessionEpoch,
                        isConnected = connection is WsConnectionState.Connected,
                        onDismiss = { hide() },
                        onTapToEdit = { overlayController.onTapToEdit() },
                        onStopListening = { overlayController.onStopListening() },
                        onDraftChanged = { overlayController.onDraftChanged(it) },
                        onSubmitTyped = { overlayController.onSubmitTyped(it) },
                        onCardPrompt = { overlayController.onCardPrompt(it) },
                        answerWithCards = overlayController.answerWithCards(state),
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
                        pickerConversations = pickerConversations,
                        isPickerLoading = isPickerLoading,
                        onPushedBack = { overlayController.onPushedBack() },
                        onPickerEngaged = { overlayController.onPickerEngaged() },
                        onPickerHover = { conversationId -> overlayController.onPickerHover(conversationId) },
                        onPickerHoverSearchConversations = { overlayController.onPickerHoverSearchConversations() },
                        onPickerCancelled = { overlayController.onPickerCancelled() },
                        onSelectPickedConversation = { item ->
                            overlayController.onSelectPickedConversation(item)
                        },
                        onOpenConversationsSeamless = {
                            overlayController.onQuickOpenConversations()
                            openMainActivity(openConversations = true, seamlessTransition = true)
                        },
                        onOpenSearchConversationsSeamless = {
                            overlayController.onQuickOpenConversations()
                            openMainActivity(
                                openConversations = true,
                                focusSearch = true,
                                seamlessTransition = true,
                            )
                        },
                        haptics = (context.applicationContext as HeyComputerApp).container.hapticController,
                        cardInputs = (context.applicationContext as HeyComputerApp).container.cardInputs,
                        cardActions = (context.applicationContext as HeyComputerApp).container.cardActions,
                        cardPhotos = (context.applicationContext as HeyComputerApp).container.cardPhotos,
                        onCardStartsTurn = { overlayController.onCardStartsTurn() },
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
        cancelPendingSeamlessHide()
        applyWindowSoftInputMode()
        val showActive = args?.getBoolean(AssistantIntents.EXTRA_SHOW_ACTIVE_TURN, false) == true
        val showCompleted = args?.getBoolean(AssistantIntents.EXTRA_SHOW_COMPLETED_TURN, false) == true
        overlayController.prepareForShow(
            showActiveTurn = showActive,
            showCompletedTurn = showCompleted,
        )
        expectedSessionEpoch = overlayController.sessionEpoch.value
        // Drop any retained composition from a previous show so the reused window composes
        // synchronously with the new sessionEpoch and uiState before its first draw.
        contentView?.disposeComposition()
        moveToState(Lifecycle.State.STARTED)
    }

    override fun onShow(args: Bundle?, showFlags: Int) {
        super.onShow(args, showFlags)
        val container = (context.applicationContext as? HeyComputerApp)?.container
        container?.setActiveOverlayContext(context)
        applyWindowSoftInputMode()
        moveToState(Lifecycle.State.RESUMED)
        val showActive = args?.getBoolean(AssistantIntents.EXTRA_SHOW_ACTIVE_TURN, false) == true
        val showCompleted = args?.getBoolean(AssistantIntents.EXTRA_SHOW_COMPLETED_TURN, false) == true
        overlayController.onSessionShown(
            showActiveTurn = showActive,
            showCompletedTurn = showCompleted,
        )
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
        cancelPendingSeamlessHide()
        val container = (context.applicationContext as? HeyComputerApp)?.container
        container?.clearActiveOverlayContext(context)
        overlayController.onSessionHidden()
        moveToState(Lifecycle.State.CREATED)
        contentView?.disposeComposition()
        super.onHide()
    }

    override fun onBackPressed() {
        onBackPressedDispatcher.onBackPressed()
    }

    override fun onDestroy() {
        cancelPendingSeamlessHide()
        val container = (context.applicationContext as? HeyComputerApp)?.container
        container?.clearActiveOverlayContext(context)
        overlayController.onSessionHidden()
        moveToState(Lifecycle.State.DESTROYED)
        contentView?.disposeComposition()
        contentView = null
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

    private fun cancelPendingSeamlessHide() {
        val runnable = pendingSeamlessHide ?: return
        pendingSeamlessHide = null
        window?.window?.decorView?.removeCallbacks(runnable)
    }

    private fun openMainActivity(
        conversationId: Long? = null,
        requestMic: Boolean = false,
        openConversations: Boolean = false,
        focusSearch: Boolean = false,
        seamlessTransition: Boolean = false,
    ) {
        val intent = Intent(context, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            if (conversationId != null) {
                putExtra(AssistantIntents.EXTRA_CONVERSATION_ID, conversationId)
            }
            if (requestMic) {
                putExtra(AssistantIntents.EXTRA_REQUEST_MIC, true)
            }
            if (openConversations) {
                putExtra(AssistantIntents.EXTRA_OPEN_CONVERSATIONS, true)
            }
            if (focusSearch) {
                putExtra(AssistantIntents.EXTRA_FOCUS_SEARCH, true)
            }
        }
        if (seamlessTransition) {
            val options: Bundle? = ActivityOptions.makeCustomAnimation(context, android.R.anim.fade_in, 0).toBundle()
            try {
                if (options != null) {
                    startAssistantActivity(intent, options)
                } else {
                    startAssistantActivity(intent)
                }
            } catch (_: Throwable) {
                try {
                    startAssistantActivity(intent)
                } catch (_: Throwable) {
                    context.startActivity(intent, options)
                }
            }
            cancelPendingSeamlessHide()
            val decorView = window?.window?.decorView
            if (decorView != null) {
                val hideTask = Runnable {
                    pendingSeamlessHide = null
                    if (lifecycleRegistry.currentState.isAtLeast(Lifecycle.State.STARTED)) {
                        hide()
                    }
                }
                pendingSeamlessHide = hideTask
                decorView.postDelayed(hideTask, SEAMLESS_HIDE_DELAY_MS)
            } else {
                hide()
            }
        } else {
            try {
                startAssistantActivity(intent)
            } catch (_: Throwable) {
                context.startActivity(intent)
            }
            hide()
        }
    }

    private companion object {
        const val SEAMLESS_HIDE_DELAY_MS = 210L
    }
}
