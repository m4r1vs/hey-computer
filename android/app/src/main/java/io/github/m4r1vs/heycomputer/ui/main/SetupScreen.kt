package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LookaheadScope
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService
import io.github.m4r1vs.heycomputer.control.HeyComputerNotificationListenerService
import io.github.m4r1vs.heycomputer.control.PhonePermissionsStatus
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import io.github.m4r1vs.heycomputer.stt.parseConfiguredLanguages
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.update.UpdateStatus
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Whether this phone is ready, as one shape and one page: what needs the user first, what is done folded
 * away, then the settings and the server. [SetupBoard] decides what is where.
 */
@Composable
fun SetupScreen(
    repository: HeyComputerBackend,
    speechController: SpeechController,
    enrollmentState: EnrollmentState,
    connectionState: WsConnectionState,
    hasMicPermission: Boolean,
    isDefaultAssistant: Boolean,
    permissionsStatus: PhonePermissionsStatus,
    speechSupport: SpeechSupportStatus?,
    isCheckingSpeech: Boolean,
    canNavigateBack: Boolean,
    onNavigateBack: () -> Unit,
    onOpenConversations: () -> Unit,
    onRequestMicPermission: () -> Unit,
    onRequestNotificationPermission: () -> Unit,
    onRefreshReadiness: () -> Unit,
    onPairingCode: (String) -> Unit,
    onWatchPairingCode: (String) -> Unit = {},
    updateStatus: UpdateStatus?,
    onUpdateNow: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val snackbar = remember { SnackbarHostState() }
    val refresh by rememberUpdatedState(onRefreshReadiness)

    val form = remember { EnrollmentForm(repository, scope, enrollmentState) }
    LaunchedEffect(enrollmentState.dashboardBaseUrl, enrollmentState.apiBaseUrl) { form.follow(enrollmentState) }
    val server = remember { ServerActions(repository, scope) }
    // Not while it tries again and again: that is no news.
    if (connectionState != WsConnectionState.Connecting) {
        LaunchedEffect(connectionState) { server.outdateTest(connectionState) }
    }
    val downloads = remember { SpeechDownloads(speechController) { refresh() } }
    val download by downloads.state.collectAsStateWithLifecycle()

    val languages = remember(enrollmentState.preferredLanguageTag) {
        parseConfiguredLanguages(enrollmentState.preferredLanguageTag.ifBlank { null })
    }
    val hasAppUpdates = updateStatus != null && enrollmentState.isEnrolled
    val checks = setupChecks(
        SetupFacts(
            connection = connectionState,
            isConnectionOverdue = rememberConnectionOverdue(connectionState),
            hasMicrophone = hasMicPermission,
            isDefaultAssistant = isDefaultAssistant,
            permissions = permissionsStatus,
            startingServices = rememberStartingServices(permissionsStatus) { refresh() },
            speech = speechSupport,
            speechLanguages = languages,
            hasAppUpdates = hasAppUpdates,
            isInstalledFromFile = remember(context) { isInstalledFromFile(context) },
        ),
    )
    // At once and not in an effect: a ready phone must not begin as one that is not paired.
    var board by remember { mutableStateOf(SetupBoard().update(enrollmentState.isEnrolled, checks)) }
    LaunchedEffect(enrollmentState.isEnrolled, checks) { board = board.update(enrollmentState.isEnrolled, checks) }

    val haptics = LocalHapticFeedback.current
    val touch: (HapticFeedbackType) -> Unit = {
        if (enrollmentState.hapticsEnabled) haptics.performHapticFeedback(it)
    }
    var asked by remember { mutableStateOf(emptySet<SetupCheckId>()) }
    var refused by rememberSaveable { mutableStateOf(emptyList<String>()) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        // Whoever comes back with the switch still off was refused, or changed their mind.
        refused = (refused + asked.map { it.name }).distinct()
    }
    for (id in board.confirmed) {
        key(id) {
            LaunchedEffect(Unit) {
                if (id in asked) touch(HapticFeedbackType.Confirm)
                if (id == SetupCheckId.SPEECH_MODEL) downloads.onReady()
                delay(CONFIRMED_MS)
                board = board.settle(id)
                asked = asked - id
                refused = refused - id.name
            }
        }
    }

    var isScannerUnavailable by remember { mutableStateOf(false) }
    var isManual by rememberSaveable { mutableStateOf(false) }
    val scan: () -> Unit = {
        isScannerUnavailable = false
        scanQrCode(
            context = context,
            onText = onPairingCode,
            onUnavailable = {
                isScannerUnavailable = true
                isManual = true
            },
        )
    }

    val scanForWatch: () -> Unit = {
        isScannerUnavailable = false
        scanQrCode(context, onText = onWatchPairingCode, onUnavailable = { isScannerUnavailable = true })
    }

    val actions = CheckActions(
        isWorking = {
            when (it) {
                SetupCheckId.SERVER -> server.running == ServerActions.Action.TEST
                SetupCheckId.SPEECH_MODEL -> download.isRunning
                else -> false
            }
        },
        // By what is known now: the board keeps a check that has just passed among the open ones for a moment.
        isRefused = { id -> id.name in refused && checks.any { it.id == id && it.result == CheckResult.OPEN } },
        progress = { id ->
            when (id) {
                SetupCheckId.SERVER -> server.result.takeIf { server.isTestResult }
                SetupCheckId.SPEECH_MODEL -> download.text?.let { CheckProgress(it, download.isError) }
                else -> null
            }
        },
        onAct = { check ->
            val isAsking = check.id.name !in refused
            asked = asked + check.id
            when {
                check.id == SetupCheckId.SERVER -> server.test()
                check.id == SetupCheckId.SPEECH_MODEL -> downloads.start(speechDownloads(speechSupport, languages))
                // Android asks only so often. After that, the settings are the only way.
                check.id == SetupCheckId.MICROPHONE && isAsking -> onRequestMicPermission()
                check.id == SetupCheckId.NOTIFICATIONS && isAsking -> onRequestNotificationPermission()
                else -> check.settings?.let { openSettings(context, it) }
            }
        },
        onOpenSettings = { openSettings(context, it) },
    )

    val headline = board.headline(enrollmentState.revoked, enrollmentState.remoteControlEnabled)
    val scroll = rememberScrollState()
    val heroHeight = setupHeroHeight(headline)
    val topInset = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
    val range = with(LocalDensity.current) { heroHeight.toPx() }
    val collapse = { (scroll.value / range).coerceIn(0f, 1f) }
    SettleCollapse(scroll, range)

    var isGroupExpanded by rememberSaveable { mutableStateOf(false) }
    var isServerExpanded by rememberSaveable { mutableStateOf(false) }
    val wasEnrolled = remember { mutableStateOf(board.isEnrolled) }
    LaunchedEffect(board.isEnrolled) {
        if (!board.isEnrolled) isServerExpanded = false
        // Another page: it begins at its hero, which is also where the news is.
        if (wasEnrolled.value != board.isEnrolled) scroll.animateScrollTo(0)
        wasEnrolled.value = board.isEnrolled
    }
    // What leaves the page keeps its content until it is gone.
    val lastEnrollment = remember { arrayOf(enrollmentState) }
    if (enrollmentState.isEnrolled) lastEnrollment[0] = enrollmentState

    Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)) {
        LookaheadScope {
            Column(
                Modifier
                    .fillMaxSize()
                    .imePadding()
                    .verticalScroll(scroll)
                    .layout { measurable, constraints ->
                        // A short page scrolls as well, by just enough for the hero to get into its bar. Its range
                        // would otherwise change with every line that comes and goes.
                        val height = constraints.minHeight + range.roundToInt()
                        val page = measurable.measure(constraints.copy(minHeight = height))
                        layout(page.width, page.height) { page.place(0, 0) }
                    }
                    .semantics { isTraversalGroup = true }
                    .padding(horizontal = 16.dp),
            ) {
                val isPaired = board.isEnrolled
                Spacer(Modifier.height(topInset + SETUP_BAR_HEIGHT + heroHeight))
                SetupPairing(
                    isShown = !isPaired,
                    form = form,
                    isRevoked = enrollmentState.revoked,
                    isScannerUnavailable = isScannerUnavailable,
                    isManual = isManual,
                    onManual = { isManual = it },
                    onScan = scan,
                    onEnrolled = {
                        refresh()
                        scope.launch { snackbar.showSnackbar(it) }
                    },
                )
                OpenConversations(isShown = isPaired, onOpenConversations)
                SetupTitle("Needs you", isShown = isPaired && board.open.isNotEmpty(), needsYou = true)
                SetupChecks(board, actions, isGroupExpanded) { isGroupExpanded = !isGroupExpanded }
                SetupRemoteControl(enrollmentState.remoteControlEnabled) {
                    touch(if (it) HapticFeedbackType.ToggleOn else HapticFeedbackType.ToggleOff)
                    scope.launch { repository.setRemoteControlEnabled(it) }
                }
                SetupTitle("Settings", isShown = isPaired)
                SetupSpeechLanguages(
                    isShown = isPaired,
                    chosen = enrollmentState.preferredLanguageTag,
                    support = speechSupport,
                    isChecking = isCheckingSpeech,
                    download = download,
                    onDownload = { downloads.start(speechDownloads(speechSupport, languages)) }
                        .takeIf { board.needsSpeechDownload && !download.isRunning },
                    onChoose = {
                        downloads.onReady()
                        scope.launch {
                            repository.setPreferredLanguageTag(it)
                            refresh()
                        }
                    },
                )
                if (updateStatus != null) {
                    SetupUpdates(
                        isShown = isPaired,
                        status = updateStatus,
                        isAutomatic = enrollmentState.autoUpdateEnabled,
                        onAutomatic = { scope.launch { repository.setAutoUpdateEnabled(it) } },
                        onUpdateNow = onUpdateNow,
                    )
                }
                SetupHaptics(isShown = isPaired, isOn = enrollmentState.hapticsEnabled) {
                    scope.launch { repository.setHapticsEnabled(it) }
                }
                SetupTitle("Server", isShown = isPaired)
                SetupServer(
                    isShown = isPaired,
                    enrollmentState = lastEnrollment[0],
                    connectionState = connectionState,
                    actions = server,
                    isScannerUnavailable = isScannerUnavailable,
                    isExpanded = isServerExpanded,
                    onExpanded = {
                        isServerExpanded = it
                        // It is the last group, so what it opens would lie below the screen.
                        if (it) scope.launch { scroll.followEnd() }
                    },
                    onScan = scan,
                    onScanForWatch = scanForWatch,
                )
                Spacer(Modifier.height(24.dp).navigationBarsPadding())
            }
        }

        // Drawn over the page, and yet read before it.
        SetupBar(
            topInset = topInset,
            collapse = collapse,
            isLifted = { scroll.value > range },
            onNavigateBack = onNavigateBack.takeIf { canNavigateBack },
            onRefresh = {
                downloads.onRecheck()
                refresh()
            },
            modifier = Modifier.semantics {
                isTraversalGroup = true
                traversalIndex = -2f
            },
        )
        SetupHero(
            board = board,
            headline = headline,
            collapse = collapse,
            topInset = topInset,
            height = heroHeight,
            barStart = if (canNavigateBack) 56.dp else 16.dp,
            barEnd = 56.dp,
            modifier = Modifier.semantics {
                isTraversalGroup = true
                traversalIndex = -1f
            },
        )
        SnackbarHost(snackbar, Modifier.align(Alignment.BottomCenter).navigationBarsPadding())
    }
}

/** The way on. It is there as soon as there is a server: nothing that is left to do here is in its way. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun LookaheadScope.OpenConversations(isShown: Boolean, onOpen: () -> Unit) {
    SetupSegment(gap = 0.dp, isShown = isShown, top = 0.dp, bottom = 0.dp) {
        val height = ButtonDefaults.MediumContainerHeight
        FilledTonalButton(
            onClick = onOpen,
            shapes = ButtonDefaults.shapesFor(height),
            enabled = isShown,
            contentPadding = ButtonDefaults.contentPaddingFor(height),
            modifier = Modifier.align(Alignment.CenterHorizontally).padding(vertical = 8.dp).heightIn(min = height),
        ) { Text("Open Conversations", style = ButtonDefaults.textStyleFor(height)) }
    }
}

/**
 * The services that are switched on but not running. Android starts them on its own after this app, so for
 * a moment that is no news; after it, they are as good as off, and turning them off and on helps.
 */
@Composable
private fun rememberStartingServices(permissions: PhonePermissionsStatus, onChanged: () -> Unit): Set<SetupCheckId> {
    val context = LocalContext.current
    val starting = remember(permissions) { startingServices(context, permissions) }
    var isOverdue by remember { mutableStateOf(false) }
    LaunchedEffect(starting.isEmpty()) {
        isOverdue = false
        if (starting.isNotEmpty()) {
            delay(SERVICE_GRACE_MS)
            isOverdue = true
        }
    }
    LaunchedEffect(Unit) {
        merge(
            HarnessAccessibilityService.isConnected.drop(1),
            HeyComputerNotificationListenerService.isConnected.drop(1),
        ).collect { onChanged() }
    }
    return if (isOverdue) emptySet() else starting
}

/** Scrolls to the end for as long as that moves away, which it does while a group opens. */
private suspend fun ScrollState.followEnd() {
    withTimeoutOrNull(2 * SETUP_TRAVEL_MS) {
        snapshotFlow { maxValue }.collectLatest { animateScrollTo(it) }
    }
}

/** A half collapsed hero is neither of the two, so a scroll that ends there goes on to the nearer one. */
@Composable
private fun SettleCollapse(scroll: ScrollState, range: Float) {
    val spec = setupMotion.defaultSpatialSpec<Float>()
    LaunchedEffect(scroll, range) {
        snapshotFlow { scroll.isScrollInProgress }.collect { isScrolling ->
            val end = range.roundToInt()
            if (!isScrolling && scroll.value in 1 until end) {
                launch { scroll.animateScrollTo(if (scroll.value * 2 > end) end else 0, spec) }
            }
        }
    }
}

@Composable
private fun SetupBar(
    topInset: Dp,
    collapse: () -> Float,
    isLifted: () -> Boolean,
    onNavigateBack: (() -> Unit)?,
    onRefresh: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val lifted by remember(isLifted) { derivedStateOf(isLifted) }
    val color by animateColorAsState(
        if (lifted) MaterialTheme.colorScheme.surfaceContainer else MaterialTheme.colorScheme.surface,
        setupMotion.defaultEffectsSpec(),
        label = "bar",
    )
    var turns by remember { mutableIntStateOf(0) }
    val turn by animateFloatAsState(turns * 360f, setupMotion.slowSpatialSpec(), label = "refresh")
    Row(
        modifier
            .fillMaxWidth()
            .drawBehind { drawRect(color) }
            // Takes the touches that are not for its buttons: the page goes on beneath it.
            .pointerInput(Unit) {}
            .padding(top = topInset)
            .height(SETUP_BAR_HEIGHT)
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (onNavigateBack != null) {
            IconButton(onClick = onNavigateBack) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, SharedCopy.shared.action.back) }
        }
        Text(
            text = "Setup",
            style = MaterialTheme.typography.titleLarge,
            modifier = Modifier
                .weight(1f)
                .padding(start = if (onNavigateBack != null) 4.dp else 12.dp)
                .graphicsLayer { alpha = (1f - collapse() * 2.5f).coerceIn(0f, 1f) },
        )
        IconButton(
            onClick = {
                turns++
                onRefresh()
            },
        ) {
            Icon(Icons.Rounded.Refresh, "Refresh readiness checks", Modifier.graphicsLayer { rotationZ = turn })
        }
    }
}

/** How long a check says that it has passed before it moves to the finished ones. */
private const val CONFIRMED_MS = 550L
private const val SERVICE_GRACE_MS = 1_500L
