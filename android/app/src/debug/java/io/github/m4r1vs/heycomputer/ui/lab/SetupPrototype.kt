package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.ExperimentalSharedTransitionApi
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.animateBounds
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.AnimationVector
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.TwoWayConverter
import androidx.compose.animation.core.VectorizedFiniteAnimationSpec
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.HourglassEmpty
import androidx.compose.material.icons.rounded.MobileOff
import androidx.compose.material.icons.rounded.PhonelinkRing
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SystemUpdate
import androidx.compose.material.icons.rounded.Translate
import androidx.compose.material.icons.rounded.Vibration
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.ToggleButton
import androidx.compose.material3.ToggleButtonDefaults
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.LookaheadScope
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Setup as a status page: what is missing first, what is done folded away, then the settings.
 *
 * States: `new` (no server yet), `open` (three checks left, the default), `ready`, and `refused` (Android
 * has restricted the one check that is left).
 *
 * The page is one column in a [LookaheadScope]. Every [Segment] stays in it, with no height while it is not
 * shown, so a check that passes travels to the finished ones as the same element and everything below
 * follows on the same spring.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun SetupPrototype(state: String) {
    val model = remember { SetupModel(state) }
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    val snackbar = remember { SnackbarHostState() }
    val scroll = rememberScrollState()
    val density = LocalDensity.current
    val topInset = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
    val collapseRange = with(density) { SETUP_HERO_HEIGHT.toPx() }
    val collapse = {
        val range = minOf(collapseRange, scroll.maxValue.coerceAtLeast(1).toFloat())
        (scroll.value / range).coerceIn(0f, 1f)
    }

    var isRemoteAllowed by remember { mutableStateOf(true) }
    var isGroupExpanded by remember { mutableStateOf(false) }
    val open = model.openChecks

    SettleCollapse(scroll, collapseRange)

    Box(Modifier.fillMaxSize()) {
        LookaheadScope {
            val page = remember(this) { SetupPage(this) }
            Column(
                Modifier
                    .fillMaxSize()
                    .verticalScroll(scroll)
                    .padding(horizontal = 16.dp),
            ) {
                Spacer(Modifier.height(topInset + SETUP_BAR_HEIGHT + SETUP_HERO_HEIGHT))
                page.Pairing(model, isShown = !model.isPaired) { scope.launch { model.pair() } }
                page.OpenConversations(isShown = model.isPaired && open.isEmpty())
                page.Title("Needs you", isShown = model.isPaired && open.isNotEmpty())
                page.Checks(
                    model = model,
                    isExpanded = isGroupExpanded,
                    onToggleExpanded = { isGroupExpanded = !isGroupExpanded },
                    onFix = { check ->
                        scope.launch {
                            model.fix(check) { haptics.performHapticFeedback(HapticFeedbackType.Confirm) }
                        }
                    },
                    onOpenSettings = { check ->
                        scope.launch { snackbar.showSnackbar("Opens Android's page for “${check.title}”") }
                    },
                )
                page.RemoteControl(isRemoteAllowed, isShown = model.isPaired) {
                    isRemoteAllowed = it
                    haptics.performHapticFeedback(
                        if (it) HapticFeedbackType.ToggleOn else HapticFeedbackType.ToggleOff,
                    )
                }
                page.Title("Settings", isShown = model.isPaired)
                page.Preferences(isShown = model.isPaired)
                page.Title("Server", isShown = model.isPaired)
                page.Server(
                    isShown = model.isPaired,
                    // It is the last group, so what it opens would lie below the screen.
                    onExpand = { scope.launch { scroll.followEnd() } },
                    onUnenroll = model::unenroll,
                )
                Spacer(Modifier.height(24.dp).navigationBarsPadding())
            }
        }

        SetupBar(topInset, collapse, isLifted = { scroll.value > collapseRange })
        SetupHero(
            openChecks = open.size,
            isPaired = model.isPaired,
            supporting = when {
                !model.isPaired -> "Computer needs your server for everything"
                open.isNotEmpty() -> "Computer works, but not with everything here"
                !isRemoteAllowed -> "Remote phone control is off"
                else -> "Computer can use everything it needs"
            },
            collapse = collapse,
            topInset = topInset,
        )
        SnackbarHost(snackbar, Modifier.align(Alignment.BottomCenter).navigationBarsPadding())
    }
}

/** Scrolls to the end for as long as that moves away, which it does while a group opens. */
private suspend fun ScrollState.followEnd() {
    withTimeoutOrNull(2 * TRAVEL_MS) {
        snapshotFlow { maxValue }.collectLatest { animateScrollTo(it) }
    }
}

/** A half collapsed hero is neither of the two, so a scroll that ends there goes on to the nearer one. */
@Composable
private fun SettleCollapse(scroll: ScrollState, range: Float) {
    val spec = motion.defaultSpatialSpec<Float>()
    LaunchedEffect(scroll, range) {
        snapshotFlow { scroll.isScrollInProgress }.collect { isScrolling ->
            val end = minOf(range.toInt(), scroll.maxValue)
            if (!isScrolling && scroll.value in 1 until end) {
                launch { scroll.animateScrollTo(if (scroll.value * 2 > end) end else 0, spec) }
            }
        }
    }
}

@Composable
private fun SetupBar(topInset: Dp, collapse: () -> Float, isLifted: () -> Boolean) {
    val lifted by remember { derivedStateOf(isLifted) }
    val color by animateColorAsState(
        if (lifted) MaterialTheme.colorScheme.surfaceContainer else MaterialTheme.colorScheme.surface,
        motion.defaultEffectsSpec(),
        label = "bar",
    )
    var turns by remember { mutableIntStateOf(0) }
    val turn by animateFloatAsState(turns * 360f, motion.slowSpatialSpec(), label = "refresh")
    Row(
        Modifier
            .fillMaxWidth()
            .drawBehind { drawRect(color) }
            .padding(top = topInset)
            .height(SETUP_BAR_HEIGHT)
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconButton(onClick = {}) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, "Back") }
        Text(
            text = "Setup",
            style = MaterialTheme.typography.titleLarge,
            modifier = Modifier
                .weight(1f)
                .padding(start = 4.dp)
                .graphicsLayer { alpha = (1f - collapse() * 2.5f).coerceIn(0f, 1f) },
        )
        IconButton(onClick = { turns++ }) {
            Icon(
                Icons.Rounded.Refresh,
                "Refresh readiness checks",
                Modifier.graphicsLayer { rotationZ = turn },
            )
        }
    }
}

/** The parts of the page, which share one [LookaheadScope]. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class, ExperimentalSharedTransitionApi::class)
@Stable
private class SetupPage(private val lookahead: LookaheadScope) {

    /**
     * One element of the page. Its content keeps its own height while the element grows, shrinks or travels,
     * so that text is uncovered and never squeezed. While it is not shown, it waits [tuck] further up, behind
     * the element before it.
     */
    @Composable
    fun Segment(
        gap: Dp,
        modifier: Modifier = Modifier,
        isShown: Boolean = true,
        fades: Boolean = true,
        layer: Float = 0f,
        tuck: Dp = 0.dp,
        top: Dp = OUTER_CORNER,
        bottom: Dp = OUTER_CORNER,
        color: Color = Color.Transparent,
        onClick: (() -> Unit)? = null,
        content: @Composable ColumnScope.() -> Unit,
    ) {
        val default = motion.defaultSpatialSpec<Rect>()
        val spatial = remember(default) { NeverInsideOut(default) }
        val alpha by animateFloatAsState(
            if (isShown || !fades) 1f else 0f,
            motion.defaultEffectsSpec(),
            label = "alpha",
        )
        val interactions = remember { MutableInteractionSource() }
        val isPressed by interactions.collectIsPressedAsState()
        val topCorner by animateDpAsState(if (isPressed) OUTER_CORNER else top, motion.fastSpatialSpec(), label = "top")
        val bottomCorner by
            animateDpAsState(if (isPressed) OUTER_CORNER else bottom, motion.fastSpatialSpec(), label = "bottom")
        val shape = RoundedCornerShape(
            topStart = topCorner.coerceAtLeast(0.dp),
            topEnd = topCorner.coerceAtLeast(0.dp),
            bottomStart = bottomCorner.coerceAtLeast(0.dp),
            bottomEnd = bottomCorner.coerceAtLeast(0.dp),
        )
        val container by animateColorAsState(color, motion.defaultEffectsSpec(), label = "container")
        Column(
            Modifier
                .zIndex(layer)
                .fillMaxWidth()
                .then(if (isShown) Modifier else Modifier.offset(y = -tuck))
                .animateBounds(lookahead, boundsTransform = { _, _ -> spatial })
                .then(if (isShown) Modifier else Modifier.height(0.dp).clearAndSetSemantics { })
                .graphicsLayer { this.alpha = alpha }
                .padding(top = gap)
                .clip(shape)
                .drawBehind { drawRect(container) }
                .then(
                    if (onClick != null) {
                        Modifier.clickable(interactions, ripple(), onClick = onClick)
                    } else {
                        Modifier
                    },
                )
                .then(modifier)
                .wrapContentHeight(Alignment.Top, unbounded = true),
            content = content,
        )
    }

    @Composable
    fun Title(text: String, isShown: Boolean) {
        Segment(gap = 0.dp, isShown = isShown, top = 0.dp, bottom = 0.dp) {
            Text(
                text = text,
                style = MaterialTheme.typography.titleSmallEmphasized,
                color = MaterialTheme.colorScheme.primary,
                modifier = Modifier
                    .padding(start = 16.dp, top = 24.dp, bottom = 8.dp)
                    .semantics { heading() },
            )
        }
    }

    @Composable
    fun Pairing(model: SetupModel, isShown: Boolean, onScan: () -> Unit) {
        var isManual by remember { mutableStateOf(false) }
        Segment(gap = 24.dp, isShown = isShown, top = 0.dp, bottom = 0.dp) {
            Text(
                text = "Create an enrollment for this phone in the server's dashboard and scan its QR code.",
                style = MaterialTheme.typography.bodyLarge,
                modifier = Modifier.padding(horizontal = 16.dp),
            )
            Spacer(Modifier.height(20.dp))
            val height = ButtonDefaults.LargeContainerHeight
            Button(
                onClick = onScan,
                shapes = ButtonDefaults.shapesFor(height),
                contentPadding = ButtonDefaults.contentPaddingFor(height),
                modifier = Modifier.fillMaxWidth().height(height),
            ) {
                AnimatedContent(model.isPairing, contentAlignment = Alignment.Center, label = "scan") { isPairing ->
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        if (isPairing) {
                            LoadingIndicator(Modifier.size(40.dp), color = MaterialTheme.colorScheme.onPrimary)
                        } else {
                            Icon(Icons.Rounded.QrCodeScanner, null, Modifier.size(ButtonDefaults.LargeIconSize))
                        }
                        Spacer(Modifier.width(ButtonDefaults.LargeIconSpacing))
                        Text(
                            if (isPairing) "Enrolling…" else "Scan QR code",
                            style = ButtonDefaults.textStyleFor(height),
                        )
                    }
                }
            }
            Spacer(Modifier.height(8.dp))
            TextButton(
                onClick = { isManual = !isManual },
                shapes = ButtonDefaults.shapes(),
                modifier = Modifier.align(Alignment.CenterHorizontally),
            ) {
                Text("Enter manually")
                Chevron(isManual, Modifier.padding(start = 4.dp))
            }
            if (isManual) ManualEntry(onScan)
        }
        Segment(gap = 16.dp, isShown = isShown, color = MaterialTheme.colorScheme.surfaceContainerLow) {
            CheckRow(
                icon = Icons.Rounded.HourglassEmpty,
                title = "Everything else comes after",
                line = "${model.checkCount} checks, phone control and speech languages",
                titleColor = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }

    /** The way on, once there is nothing left to do here. */
    @Composable
    fun OpenConversations(isShown: Boolean) {
        Segment(gap = 0.dp, isShown = isShown, top = 0.dp, bottom = 0.dp) {
            val height = ButtonDefaults.MediumContainerHeight
            FilledTonalButton(
                onClick = {},
                shapes = ButtonDefaults.shapesFor(height),
                enabled = isShown,
                contentPadding = ButtonDefaults.contentPaddingFor(height),
                modifier = Modifier.align(Alignment.CenterHorizontally).padding(vertical = 8.dp).height(height),
            ) { Text("Open Conversations", style = ButtonDefaults.textStyleFor(height)) }
        }
    }

    @Composable
    private fun ManualEntry(onEnroll: () -> Unit) {
        var dashboard by remember { mutableStateOf("") }
        var api by remember { mutableStateOf("") }
        var token by remember { mutableStateOf("") }
        Column(Modifier.padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                "Mint a single-use mobile token on your server with:\n" +
                    "hey-computer server enroll-token --name \"My Phone\" --role mobile",
                style = MaterialTheme.typography.bodySmall,
                fontFamily = FontFamily.Monospace,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            val wide = Modifier.fillMaxWidth()
            OutlinedTextField(
                dashboard, { dashboard = it }, wide,
                label = { Text("Dashboard URL") }, placeholder = { Text("https://hc.example.com") }, singleLine = true,
            )
            OutlinedTextField(
                api, { api = it }, wide,
                label = { Text("API URL (optional)") },
                supportingText = { Text("Leave empty to use api.<dashboard host>.") }, singleLine = true,
            )
            OutlinedTextField(
                token, { token = it }, wide,
                label = { Text("Enrollment Token (single-use)") }, singleLine = true,
            )
            FilledTonalButton(
                onClick = onEnroll,
                shapes = ButtonDefaults.shapes(),
                enabled = dashboard.isNotBlank() && token.isNotBlank(),
                modifier = wide,
            ) { Text("Enroll Device") }
        }
    }

    /** The open checks, the header of the finished ones, and those. One loop, so that a check can move over. */
    @Composable
    fun Checks(
        model: SetupModel,
        isExpanded: Boolean,
        onToggleExpanded: () -> Unit,
        onFix: (SetupCheck) -> Unit,
        onOpenSettings: (SetupCheck) -> Unit,
    ) {
        val open = model.openChecks
        val passed = model.passedChecks
        (open + null + passed).forEach { check ->
            key(check?.title ?: "header") {
                if (check == null) {
                    FinishedHeader(model, isExpanded, onToggleExpanded)
                } else {
                    // One call for both groups: with two, a check would start anew in the other one.
                    val isPassed = check.phase == CheckPhase.PASSED
                    val isFirst = check === open.firstOrNull()
                    val isShown = model.isPaired && (!isPassed || isExpanded)
                    Check(
                        check = check,
                        gap = if (isFirst) 0.dp else SEGMENT_GAP,
                        top = if (isFirst) OUTER_CORNER else INNER_CORNER,
                        bottom = if (check === open.lastOrNull() || check === passed.lastOrNull()) {
                            OUTER_CORNER
                        } else {
                            INNER_CORNER
                        },
                        isShown = isShown,
                        onClick = { onOpenSettings(check) }.takeIf { isPassed && isShown && check.hasSettings },
                        onFix = { onFix(check) },
                    )
                }
            }
        }
    }

    @Composable
    private fun FinishedHeader(model: SetupModel, isExpanded: Boolean, onToggle: () -> Unit) {
        val passed = model.passedChecks.size
        Segment(
            gap = 12.dp,
            isShown = model.isPaired,
            // Over the checks, which slide in behind it.
            layer = 2f,
            bottom = if (isExpanded) INNER_CORNER else OUTER_CORNER,
            color = MaterialTheme.colorScheme.surfaceContainer,
            onClick = onToggle,
            modifier = Modifier.semantics {
                role = Role.Button
                stateDescription = if (isExpanded) "Expanded" else "Collapsed"
            },
        ) {
            Row(
                Modifier.fillMaxWidth().defaultMinSize(minHeight = 56.dp).padding(horizontal = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Icon(Icons.Rounded.CheckCircle, null, tint = MaterialTheme.colorScheme.primary)
                Box(Modifier.weight(1f)) {
                    RollingCount(passed, " checks passed", MaterialTheme.typography.bodyLarge)
                }
                Chevron(isExpanded)
            }
        }
    }

    @Composable
    private fun Check(
        check: SetupCheck,
        gap: Dp,
        top: Dp,
        bottom: Dp,
        isShown: Boolean,
        onClick: (() -> Unit)?,
        onFix: () -> Unit,
    ) {
        val isPassed = check.phase == CheckPhase.PASSED
        val colors = MaterialTheme.colorScheme
        // It stays above its neighbours for as long as it may be on its way.
        var isTravelling by remember { mutableStateOf(false) }
        LaunchedEffect(check.phase) {
            if (check.phase == CheckPhase.CONFIRMED) isTravelling = true
            if (isPassed && isTravelling) {
                delay(TRAVEL_MS)
                isTravelling = false
            }
        }
        // The result is shorter than the request. The row keeps its height until it leaves, so that the
        // others move once and not twice.
        val density = LocalDensity.current
        var openHeight by remember { mutableStateOf(0.dp) }
        val padding by animateDpAsState(if (isPassed) 8.dp else 14.dp, motion.defaultSpatialSpec(), label = "padding")
        Segment(
            gap = gap,
            isShown = isShown,
            fades = !isPassed,
            layer = if (isTravelling) 1f else 0f,
            tuck = if (isPassed) TUCK else 0.dp,
            top = top,
            bottom = bottom,
            color = when {
                check.phase == CheckPhase.CONFIRMED || isTravelling -> colors.primaryContainer
                isPassed -> colors.surfaceContainer
                else -> colors.surfaceContainerHigh
            },
            onClick = onClick,
        ) {
            CheckRow(
                icon = check.icon,
                title = check.title,
                line = when {
                    isPassed || check.phase == CheckPhase.CONFIRMED -> check.passed
                    check.isRefused -> RESTRICTED_HELP
                    else -> check.open
                },
                isEmphasized = !isPassed || isTravelling,
                modifier = Modifier
                    .onSizeChanged {
                        if (check.phase == CheckPhase.OPEN) openHeight = with(density) { it.height.toDp() }
                    }
                    .heightIn(min = if (check.phase == CheckPhase.CONFIRMED) openHeight else 0.dp),
                verticalPadding = padding.coerceAtLeast(0.dp),
            ) {
                CheckAction(check, hasSettings = onClick != null || (isPassed && check.hasSettings), onFix)
            }
        }
    }

    /** The button of an open check. It is the same container that shrinks around the progress and the result. */
    @Composable
    private fun CheckAction(check: SetupCheck, hasSettings: Boolean, onFix: () -> Unit) {
        val colors = MaterialTheme.colorScheme
        val isPassed = check.phase == CheckPhase.PASSED
        val container by animateColorAsState(
            if (isPassed) colors.primary.copy(alpha = 0f) else colors.primary,
            motion.fastEffectsSpec(),
            label = "action",
        )
        val interactions = remember { MutableInteractionSource() }
        val isPressed by interactions.collectIsPressedAsState()
        val corner by animateDpAsState(if (isPressed) 10.dp else 20.dp, motion.fastSpatialSpec(), label = "press")
        val size = motion.fastSpatialSpec<IntSize>()
        val appear = fadeIn(motion.defaultEffectsSpec())
        val vanish = fadeOut(motion.fastEffectsSpec())
        val label = if (check.isRefused) "App info" else check.action
        // The text beside it must not wrap anew when the button shrinks.
        val density = LocalDensity.current
        var openWidth by remember { mutableStateOf(0.dp) }
        Box(
            Modifier
                .onSizeChanged {
                    if (check.phase == CheckPhase.OPEN) openWidth = maxOf(openWidth, with(density) { it.width.toDp() })
                }
                .widthIn(min = if (isPassed) 0.dp else openWidth),
            contentAlignment = Alignment.CenterEnd,
        ) {
            Surface(
                onClick = onFix,
                enabled = check.phase == CheckPhase.OPEN,
                shape = RoundedCornerShape(corner.coerceAtLeast(0.dp)),
                color = container,
                contentColor = colors.onPrimary,
                interactionSource = interactions,
                modifier = Modifier.semantics {
                    if (check.phase == CheckPhase.OPEN) contentDescription = "$label: ${check.title}"
                },
            ) {
                AnimatedContent(
                    targetState = check.phase,
                    transitionSpec = {
                        (appear togetherWith vanish).using(SizeTransform { _, _ -> size })
                    },
                    contentAlignment = Alignment.Center,
                    label = "phase",
                ) { phase ->
                    Box(Modifier.height(if (phase == CheckPhase.PASSED) 24.dp else 40.dp), Alignment.Center) {
                        when (phase) {
                            CheckPhase.OPEN -> Text(
                                label,
                                style = MaterialTheme.typography.labelLargeEmphasized,
                                modifier = Modifier.padding(horizontal = 16.dp),
                            )
                            CheckPhase.WORKING -> LoadingIndicator(
                                Modifier.width(40.dp).padding(6.dp),
                                color = colors.onPrimary,
                            )
                            CheckPhase.CONFIRMED -> Icon(
                                Icons.Rounded.Check,
                                null,
                                Modifier.width(40.dp).padding(8.dp),
                            )
                            CheckPhase.PASSED -> if (hasSettings) {
                                Icon(
                                    Icons.AutoMirrored.Rounded.KeyboardArrowRight,
                                    null,
                                    tint = colors.onSurfaceVariant,
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    /** The kill switch. Off, it is the one inverted block of the page: a decision, not an error. */
    @Composable
    fun RemoteControl(isAllowed: Boolean, isShown: Boolean, onChange: (Boolean) -> Unit) {
        val colors = MaterialTheme.colorScheme
        val content by animateColorAsState(
            if (isAllowed) colors.onSurface else colors.inverseOnSurface,
            motion.defaultEffectsSpec(),
            label = "content",
        )
        Segment(
            gap = 24.dp,
            isShown = isShown,
            top = LARGE_CORNER,
            bottom = LARGE_CORNER,
            color = if (isAllowed) colors.surfaceContainerHigh else colors.inverseSurface,
            modifier = Modifier.toggleable(isAllowed, enabled = isShown, role = Role.Switch, onValueChange = onChange),
        ) {
            Row(
                Modifier.fillMaxWidth().padding(20.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Icon(
                    if (isAllowed) Icons.Rounded.PhonelinkRing else Icons.Rounded.MobileOff,
                    null,
                    Modifier.size(32.dp),
                    tint = content,
                )
                Column(Modifier.weight(1f)) {
                    Text(
                        if (isAllowed) "Remote phone control" else "Remote phone control is off",
                        style = MaterialTheme.typography.titleMediumEmphasized,
                        color = content,
                    )
                    Text(
                        if (isAllowed) {
                            "Server may invoke enabled phone capabilities during human turns"
                        } else {
                            "Kill-switch active — all remote phone capabilities disabled"
                        },
                        style = MaterialTheme.typography.bodyMedium,
                        color = content.copy(alpha = 0.8f),
                    )
                }
                Switch(
                    checked = isAllowed,
                    onCheckedChange = null,
                    colors = SwitchDefaults.colors(
                        uncheckedTrackColor = Color.Transparent,
                        uncheckedBorderColor = colors.inverseOnSurface,
                        uncheckedThumbColor = colors.inverseOnSurface,
                    ),
                )
            }
        }
    }

    @Composable
    fun Preferences(isShown: Boolean) {
        var updates by remember { mutableStateOf(true) }
        var haptics by remember { mutableStateOf(true) }
        var isChecking by remember { mutableStateOf(false) }
        val color = MaterialTheme.colorScheme.surfaceContainer
        LaunchedEffect(isChecking) {
            if (isChecking) {
                delay(900)
                isChecking = false
            }
        }
        SpeechLanguages(isShown, color)
        SwitchSegment(
            icon = Icons.Rounded.SystemUpdate,
            title = "Update automatically",
            line = "Installs what your server publishes, on Wi-Fi and while the screen is off",
            isOn = updates,
            isShown = isShown,
            color = color,
        ) { updates = it }
        Segment(SEGMENT_GAP, isShown = isShown, top = INNER_CORNER, bottom = INNER_CORNER, color = color) {
            CheckRow(
                icon = null,
                title = if (isChecking) "Checking…" else "Up to date",
                line = "Installed 2026-12-27 00:13",
            ) {
                FilledTonalButton(
                    onClick = { isChecking = true },
                    shapes = ButtonDefaults.shapes(),
                    enabled = !isChecking,
                ) { Text("Update now") }
            }
        }
        SwitchSegment(
            icon = Icons.Rounded.Vibration,
            title = "Haptic feedback",
            line = "Uses Touch Haptics so cues stay active while silent",
            isOn = haptics,
            isShown = isShown,
            color = color,
            bottom = OUTER_CORNER,
        ) { haptics = it }
    }

    @Composable
    private fun SwitchSegment(
        icon: ImageVector,
        title: String,
        line: String,
        isOn: Boolean,
        isShown: Boolean,
        color: Color,
        bottom: Dp = INNER_CORNER,
        onChange: (Boolean) -> Unit,
    ) {
        Segment(
            SEGMENT_GAP,
            isShown = isShown,
            top = INNER_CORNER,
            bottom = bottom,
            color = color,
            modifier = Modifier.toggleable(isOn, enabled = isShown, role = Role.Switch, onValueChange = onChange),
        ) {
            CheckRow(icon, title, line) { Switch(isOn, onCheckedChange = null) }
        }
    }

    /** Two presets and, behind the third button, any other list. A new choice downloads what it needs. */
    @Composable
    private fun SpeechLanguages(isShown: Boolean, color: Color) {
        val presets = listOf("en-US, de-DE", "en-GB, de-DE")
        var chosen by remember { mutableStateOf(presets[0]) }
        var isOther by remember { mutableStateOf(false) }
        var typed by remember { mutableStateOf("") }
        var progress by remember { mutableFloatStateOf(1f) }
        val installed = remember { mutableSetOf(presets[0]) }
        // The default for a button that is not chosen is the color of the row it lies on.
        val buttonColors = ToggleButtonDefaults.colors(
            containerColor = MaterialTheme.colorScheme.secondaryContainer,
            contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
        )
        LaunchedEffect(chosen) {
            if (installed.add(chosen)) {
                progress = 0f
                while (progress < 1f) {
                    delay(120)
                    progress = (progress + 0.07f).coerceAtMost(1f)
                }
            }
        }
        val isLoading = progress < 1f
        Segment(gap = 0.dp, isShown = isShown, bottom = INNER_CORNER, color = color) {
            CheckRow(
                icon = Icons.Rounded.Translate,
                title = "Speech languages",
                line = if (isLoading) {
                    "Downloading ${chosen.substringBefore(',')}: ${(progress * 100).toInt()}%"
                } else {
                    "Ready ($chosen)"
                },
            )
            Row(
                Modifier.padding(start = 16.dp, end = 16.dp, bottom = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(ButtonGroupDefaults.ConnectedSpaceBetween),
            ) {
                presets.forEachIndexed { index, preset ->
                    ToggleButton(
                        checked = !isOther && chosen == preset,
                        onCheckedChange = {
                            isOther = false
                            chosen = preset
                        },
                        shapes = if (index == 0) {
                            ButtonGroupDefaults.connectedLeadingButtonShapes()
                        } else {
                            ButtonGroupDefaults.connectedMiddleButtonShapes()
                        },
                        colors = buttonColors,
                        modifier = Modifier.weight(1f).semantics { role = Role.RadioButton },
                    ) { Text(preset.uppercase().replace(", ", " + "), maxLines = 1) }
                }
                ToggleButton(
                    checked = isOther,
                    onCheckedChange = { isOther = it },
                    shapes = ButtonGroupDefaults.connectedTrailingButtonShapes(),
                    colors = buttonColors,
                    modifier = Modifier.width(56.dp),
                    contentPadding = PaddingValues(0.dp),
                ) { Icon(Icons.Rounded.Edit, "Other speech languages", Modifier.size(20.dp)) }
            }
            if (isLoading) {
                LinearWavyProgressIndicator(
                    progress = { progress },
                    modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
                )
            }
            if (isOther) {
                Column(Modifier.padding(start = 16.dp, end = 16.dp, bottom = 16.dp)) {
                    OutlinedTextField(
                        typed,
                        { typed = it },
                        Modifier.fillMaxWidth(),
                        label = { Text("Speech languages (comma-separated)") },
                        placeholder = { Text(chosen) },
                        supportingText = { Text("Regional units (Celsius/metric) stay preserved.") },
                        singleLine = true,
                        trailingIcon = {
                            TextButton(
                                onClick = {
                                    chosen = typed.trim()
                                    isOther = false
                                },
                                enabled = typed.isNotBlank(),
                                modifier = Modifier.padding(end = 4.dp),
                            ) { Text("Save") }
                        },
                    )
                }
            }
        }
    }

    @Composable
    fun Server(isShown: Boolean, onExpand: () -> Unit, onUnenroll: () -> Unit) {
        val scope = rememberCoroutineScope()
        val colors = MaterialTheme.colorScheme
        var isExpanded by remember { mutableStateOf(false) }
        var isBusy by remember { mutableStateOf(false) }
        var result by remember { mutableStateOf<String?>(null) }
        var asksToUnenroll by remember { mutableStateOf(false) }
        val run: (String) -> Unit = {
            scope.launch {
                result = null
                isBusy = true
                delay(800)
                isBusy = false
                result = it
            }
        }
        Segment(
            gap = 0.dp,
            isShown = isShown,
            layer = 2f,
            bottom = if (isExpanded) INNER_CORNER else OUTER_CORNER,
            color = colors.surfaceContainer,
            onClick = {
                isExpanded = !isExpanded
                if (isExpanded) onExpand()
            },
            modifier = Modifier.semantics { stateDescription = if (isExpanded) "Expanded" else "Collapsed" },
        ) {
            CheckRow(Icons.Rounded.Dns, "hc.example.com", "Enrolled as My phone") { Chevron(isExpanded) }
        }
        Segment(
            gap = SEGMENT_GAP,
            isShown = isShown && isExpanded,
            fades = false,
            top = INNER_CORNER,
            bottom = INNER_CORNER,
            color = colors.surfaceContainer,
        ) {
            Column(
                Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Fact("Device ID", "dev_0123456789abcdef", isCode = true)
                Fact("Dashboard", "https://hc.example.com")
                Fact("API", "https://api.hc.example.com")
                Fact("Cert Expires", "2030-01-01 13:00")
                FlowRow(
                    Modifier.padding(top = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    val shapes = ButtonDefaults.shapes()
                    FilledTonalButton(
                        { run("Connected as My phone (mobile) · Computer ready, 1 active, 0 queued") },
                        shapes,
                        enabled = !isBusy,
                    ) { Text("Test Connection") }
                    FilledTonalButton({ run("Client certificate renewed.") }, shapes, enabled = !isBusy) {
                        Text("Renew Cert Now")
                    }
                    FilledTonalButton({}, shapes) { Text("Scan QR code") }
                }
                result?.let {
                    Text(it, style = MaterialTheme.typography.bodyMedium, color = colors.onSurfaceVariant)
                }
            }
        }
        Segment(
            gap = SEGMENT_GAP,
            isShown = isShown && isExpanded,
            fades = false,
            top = INNER_CORNER,
            color = colors.errorContainer,
            onClick = { asksToUnenroll = true }.takeIf { isExpanded },
        ) {
            Box(Modifier.fillMaxWidth().height(56.dp), Alignment.Center) {
                Text(
                    "Unenroll",
                    style = MaterialTheme.typography.labelLargeEmphasized,
                    color = colors.onErrorContainer,
                )
            }
        }
        if (asksToUnenroll) {
            AlertDialog(
                onDismissRequest = { asksToUnenroll = false },
                title = { Text("Unenroll this device?") },
                text = {
                    Text(
                        "This removes this device's credentials and disconnects from the server. " +
                            "You will need a new enrollment token to reconnect.",
                    )
                },
                confirmButton = {
                    Button(
                        onClick = {
                            asksToUnenroll = false
                            isExpanded = false
                            onUnenroll()
                        },
                        colors = ButtonDefaults.buttonColors(colors.error, colors.onError),
                    ) { Text("Unenroll") }
                },
                dismissButton = { TextButton({ asksToUnenroll = false }) { Text("Cancel") } },
            )
        }
    }
}

/** [spec] with bounds that end at no height. It overshoots, and `animateBounds` cannot measure less than nothing. */
private class NeverInsideOut(private val spec: FiniteAnimationSpec<Rect>) : FiniteAnimationSpec<Rect> {
    override fun <V : AnimationVector> vectorize(
        converter: TwoWayConverter<Rect, V>,
    ): VectorizedFiniteAnimationSpec<V> {
        val inner = spec.vectorize(converter)
        return object : VectorizedFiniteAnimationSpec<V> by inner {
            override fun getValueFromNanos(
                playTimeNanos: Long,
                initialValue: V,
                targetValue: V,
                initialVelocity: V,
            ): V {
                val bounds = converter.convertFromVector(
                    inner.getValueFromNanos(playTimeNanos, initialValue, targetValue, initialVelocity),
                )
                return converter.convertToVector(bounds.copy(bottom = maxOf(bounds.top, bounds.bottom)))
            }
        }
    }
}

@Composable
private fun Fact(label: String, value: String, isCode: Boolean = false) {
    Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
        Text(
            label,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        SelectionContainer {
            Text(
                value,
                style = MaterialTheme.typography.bodyMedium,
                fontFamily = if (isCode) FontFamily.Monospace else null,
            )
        }
    }
}

/** Icon, two lines and one control: the anatomy of every row on the page. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun CheckRow(
    icon: ImageVector?,
    title: String,
    line: String,
    titleColor: Color = MaterialTheme.colorScheme.onSurface,
    modifier: Modifier = Modifier,
    isEmphasized: Boolean = false,
    verticalPadding: Dp = 12.dp,
    trailing: @Composable () -> Unit = {},
) {
    val type = MaterialTheme.typography
    Row(
        modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = verticalPadding),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Box(Modifier.size(24.dp)) {
            if (icon != null) Icon(icon, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Column(Modifier.weight(1f)) {
            Text(title, style = if (isEmphasized) type.titleMediumEmphasized else type.bodyLarge, color = titleColor)
            Text(line, style = type.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        trailing()
    }
}

@Composable
private fun Chevron(isExpanded: Boolean, modifier: Modifier = Modifier) {
    val turn by animateFloatAsState(if (isExpanded) 180f else 0f, motion.fastSpatialSpec(), label = "chevron")
    Icon(
        Icons.Rounded.ExpandMore,
        null,
        modifier.graphicsLayer { rotationZ = turn },
        tint = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

internal val motion: MotionScheme
    @OptIn(ExperimentalMaterial3ExpressiveApi::class)
    @Composable get() = MaterialTheme.motionScheme

private val OUTER_CORNER = 20.dp
private val INNER_CORNER = 4.dp
private val LARGE_CORNER = 28.dp
private val SEGMENT_GAP = 2.dp

/** Far enough behind the header that its round corners show nothing of what is behind it. */
private val TUCK = 28.dp

/** Roughly how long the default spatial spring takes to come to rest. */
private const val TRAVEL_MS = 600L

private const val RESTRICTED_HELP =
    "Android refused the switch, as the app was installed from a file. Go to App info → ⋮ → " +
        "Allow restricted settings, then try again."
