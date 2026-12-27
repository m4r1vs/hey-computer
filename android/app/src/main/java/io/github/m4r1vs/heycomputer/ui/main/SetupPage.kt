package io.github.m4r1vs.heycomputer.ui.main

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
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.AccessibilityNew
import androidx.compose.material.icons.rounded.Alarm
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.DoNotDisturbOn
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.InstallMobile
import androidx.compose.material.icons.rounded.MarkChatUnread
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material.icons.rounded.SettingsVoice
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.LoadingIndicatorDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.LookaheadScope
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import kotlinx.coroutines.delay

/**
 * One element of the setup page, which is a single column in a [LookaheadScope]. An element that is not
 * [isShown] keeps its place in the column without any height, so a check that passes travels to the
 * finished ones as the same element, and everything below follows on the same spring.
 *
 * Its content keeps its own height while the element grows, shrinks or travels, so that text is uncovered
 * and never squeezed. While it is not shown, it waits [tuck] further up, behind the element before it.
 */
@OptIn(ExperimentalSharedTransitionApi::class)
@Composable
internal fun LookaheadScope.SetupSegment(
    gap: Dp,
    modifier: Modifier = Modifier,
    isShown: Boolean = true,
    fades: Boolean = true,
    layer: Float = 0f,
    tuck: Dp = 0.dp,
    top: Dp = SetupCorner.OUTER,
    bottom: Dp = SetupCorner.OUTER,
    color: Color = Color.Transparent,
    onClick: (() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val default = setupMotion.defaultSpatialSpec<Rect>()
    val spatial = remember(default) { NeverInsideOut(default) }
    val alpha by animateFloatAsState(
        if (isShown || !fades) 1f else 0f,
        setupMotion.defaultEffectsSpec(),
        label = "alpha",
    )
    val interactions = remember { MutableInteractionSource() }
    val isPressed by interactions.collectIsPressedAsState()
    val topCorner by animateDpAsState(
        if (isPressed) maxOf(top, SetupCorner.OUTER) else top,
        setupMotion.fastSpatialSpec(),
        label = "top",
    )
    val bottomCorner by animateDpAsState(
        if (isPressed) maxOf(bottom, SetupCorner.OUTER) else bottom,
        setupMotion.fastSpatialSpec(),
        label = "bottom",
    )
    val container by animateColorAsState(color, setupMotion.defaultEffectsSpec(), label = "container")
    // What is not shown is not composed either, once it is out of sight.
    var isComposed by remember { mutableStateOf(isShown) }
    LaunchedEffect(isShown) {
        if (!isShown) delay(SETUP_TRAVEL_MS)
        isComposed = isShown
    }
    Column(
        Modifier
            .zIndex(layer)
            .fillMaxWidth()
            .then(if (isShown) Modifier else Modifier.offset(y = -tuck))
            .animateBounds(this, boundsTransform = { _, _ -> spatial })
            .then(if (isShown) Modifier else Modifier.height(0.dp).clearAndSetSemantics { })
            .graphicsLayer { this.alpha = alpha }
            .padding(top = gap)
            .clip(
                RoundedCornerShape(
                    topStart = topCorner.coerceAtLeast(0.dp),
                    topEnd = topCorner.coerceAtLeast(0.dp),
                    bottomStart = bottomCorner.coerceAtLeast(0.dp),
                    bottomEnd = bottomCorner.coerceAtLeast(0.dp),
                ),
            )
            .drawBehind { drawRect(container) }
            .then(
                if (onClick != null) Modifier.clickable(interactions, ripple(), onClick = onClick) else Modifier,
            )
            .then(modifier)
            .wrapContentHeight(Alignment.Top, unbounded = true),
    ) {
        if (isShown || isComposed) content()
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun LookaheadScope.SetupTitle(text: String, isShown: Boolean, needsYou: Boolean = false) {
    val type = MaterialTheme.typography
    SetupSegment(gap = 0.dp, isShown = isShown, top = 0.dp, bottom = 0.dp) {
        Text(
            text = text,
            style = if (needsYou) type.titleSmallEmphasized else type.titleSmall,
            color = MaterialTheme.colorScheme.primary,
            modifier = Modifier
                .padding(start = 16.dp, top = 24.dp, bottom = 8.dp)
                .semantics { heading() },
        )
    }
}

/** How the action of a check goes, or how it ended. */
internal data class CheckProgress(val text: String, val isError: Boolean = false)

/** What the rows of the checks need besides the board. */
internal class CheckActions(
    val isWorking: (SetupCheckId) -> Boolean,
    /** Whether the user has been to the setting and came back without it. */
    val isRefused: (SetupCheckId) -> Boolean,
    /** Instead of the status of a check: how its action goes. */
    val progress: (SetupCheckId) -> CheckProgress?,
    val onAct: (SetupCheck) -> Unit,
    val onOpenSettings: (SettingsPage) -> Unit,
)

/** The open checks, the header of the finished ones, and those. One loop, so that a check can move over. */
@Composable
internal fun LookaheadScope.SetupChecks(
    board: SetupBoard,
    actions: CheckActions,
    isExpanded: Boolean,
    onToggleExpanded: () -> Unit,
) {
    val open = board.open
    val passed = board.passed
    (open + null + passed).forEachIndexed { index, check ->
        key(check?.id) {
            if (check == null) {
                FinishedHeader(passed.size, isShown = passed.isNotEmpty(), isExpanded, onToggleExpanded)
            } else {
                // One call for both groups: with two, a check would start anew in the other one.
                val isPassed = index > open.size
                CheckRow(
                    check = check,
                    phase = when {
                        isPassed -> CheckPhase.PASSED
                        check.id in board.confirmed -> CheckPhase.CONFIRMED
                        actions.isWorking(check.id) -> CheckPhase.WORKING
                        else -> CheckPhase.OPEN
                    },
                    actions = actions,
                    gap = if (index == 0) 0.dp else SetupSpace.SEGMENT,
                    top = if (index == 0) SetupCorner.OUTER else SetupCorner.INNER,
                    bottom = if (index == open.lastIndex || index == open.size + passed.size) {
                        SetupCorner.OUTER
                    } else {
                        SetupCorner.INNER
                    },
                    isShown = !isPassed || isExpanded,
                )
            }
        }
    }
}

@Composable
private fun LookaheadScope.FinishedHeader(count: Int, isShown: Boolean, isExpanded: Boolean, onToggle: () -> Unit) {
    SetupSegment(
        gap = 12.dp,
        isShown = isShown,
        // Over the checks, which slide in behind it.
        layer = 2f,
        bottom = if (isExpanded) SetupCorner.INNER else SetupCorner.OUTER,
        color = MaterialTheme.colorScheme.surfaceContainer,
        onClick = onToggle,
        modifier = Modifier.expands(isExpanded),
    ) {
        Row(
            Modifier.fillMaxWidth().defaultMinSize(minHeight = 56.dp).padding(horizontal = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Icon(Icons.Rounded.CheckCircle, null, tint = MaterialTheme.colorScheme.primary)
            Box(Modifier.weight(1f)) {
                RollingCount(
                    count,
                    if (count == 1) " check passed" else " checks passed",
                    MaterialTheme.typography.bodyLarge,
                )
            }
            SetupChevron(isExpanded)
        }
    }
}

private enum class CheckPhase { OPEN, WORKING, CONFIRMED, PASSED }

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun LookaheadScope.CheckRow(
    check: SetupCheck,
    phase: CheckPhase,
    actions: CheckActions,
    gap: Dp,
    top: Dp,
    bottom: Dp,
    isShown: Boolean,
) {
    val isPassed = phase == CheckPhase.PASSED
    val colors = MaterialTheme.colorScheme
    // It stays above its neighbours for as long as it may be on its way.
    var isTravelling by remember { mutableStateOf(false) }
    LaunchedEffect(phase) {
        if (phase == CheckPhase.CONFIRMED) isTravelling = true
        if (phase == CheckPhase.OPEN) isTravelling = false
        if (isPassed && isTravelling) {
            delay(SETUP_TRAVEL_MS)
            isTravelling = false
        }
    }
    // The result is shorter than the request. The row keeps its height until it leaves, so that the others
    // move once and not twice.
    val density = LocalDensity.current
    var openHeight by remember { mutableStateOf(0.dp) }
    val padding by animateDpAsState(if (isPassed) 8.dp else 14.dp, setupMotion.defaultSpatialSpec(), label = "padding")
    val settings = check.settings?.takeIf { isPassed && isShown }
    val needsHelp = check.isRestricted && actions.isRefused(check.id) && phase == CheckPhase.OPEN
    val progress = actions.progress(check.id)?.takeIf { phase == CheckPhase.OPEN || phase == CheckPhase.WORKING }
    SetupSegment(
        gap = gap,
        isShown = isShown,
        fades = !isPassed,
        layer = if (isTravelling) 1f else 0f,
        tuck = if (isPassed) TUCK else 0.dp,
        top = top,
        bottom = bottom,
        color = when {
            phase == CheckPhase.CONFIRMED || isTravelling -> colors.primaryContainer
            isPassed -> colors.surfaceContainer
            else -> colors.surfaceContainerHigh
        },
        onClick = settings?.let { page -> { actions.onOpenSettings(page) } },
    ) {
        SetupRow(
            icon = check.id.icon,
            title = check.id.title,
            line = when {
                needsHelp -> RESTRICTED_SETTINGS_HELP
                else -> progress?.text ?: check.status
            },
            isError = progress?.isError == true && !needsHelp,
            isEmphasized = !isPassed || isTravelling,
            isOnAccent = phase == CheckPhase.CONFIRMED || isTravelling,
            modifier = Modifier
                .onSizeChanged {
                    if (phase == CheckPhase.OPEN) openHeight = with(density) { it.height.toDp() }
                }
                .heightIn(min = if (phase == CheckPhase.CONFIRMED) openHeight else 0.dp),
            verticalPadding = padding.coerceAtLeast(0.dp),
            below = if (needsHelp) {
                {
                    TextButton(
                        onClick = { actions.onOpenSettings(SettingsPage.APP_INFO) },
                        shapes = ButtonDefaults.shapes(),
                        // In line with the text above it.
                        modifier = Modifier.offset(x = (-16).dp),
                    ) { Text("App info") }
                }
            } else {
                null
            },
        ) {
            if (check.action != null) {
                CheckAction(
                    label = check.action,
                    title = check.id.title,
                    phase = phase,
                    leadsOn = check.settings != null,
                    onAct = { actions.onAct(check) },
                )
            }
        }
    }
}

/** The button of an open check. It is the same container that shrinks around the progress and the result. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun CheckAction(label: String, title: String, phase: CheckPhase, leadsOn: Boolean, onAct: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val isPassed = phase == CheckPhase.PASSED
    val container by animateColorAsState(
        if (isPassed) colors.primary.copy(alpha = 0f) else colors.primary,
        setupMotion.fastEffectsSpec(),
        label = "action",
    )
    val interactions = remember { MutableInteractionSource() }
    val isPressed by interactions.collectIsPressedAsState()
    val corner by animateDpAsState(if (isPressed) 10.dp else 20.dp, setupMotion.fastSpatialSpec(), label = "press")
    val size = setupMotion.fastSpatialSpec<IntSize>()
    val appear = fadeIn(setupMotion.defaultEffectsSpec())
    val vanish = fadeOut(setupMotion.fastEffectsSpec())
    // The text beside it must not wrap anew when the button shrinks.
    val density = LocalDensity.current
    var openWidth by remember { mutableStateOf(0.dp) }
    Box(
        Modifier
            .onSizeChanged {
                if (phase == CheckPhase.OPEN) openWidth = maxOf(openWidth, with(density) { it.width.toDp() })
            }
            .widthIn(min = if (isPassed) 0.dp else openWidth),
        contentAlignment = Alignment.CenterEnd,
    ) {
        Surface(
            onClick = onAct,
            enabled = phase == CheckPhase.OPEN,
            shape = RoundedCornerShape(corner.coerceAtLeast(0.dp)),
            color = container,
            contentColor = colors.onPrimary,
            interactionSource = interactions,
            modifier = when (phase) {
                CheckPhase.OPEN -> Modifier.semantics {
                    role = Role.Button
                    contentDescription = "$label: $title"
                }
                CheckPhase.WORKING -> Modifier.semantics { contentDescription = "In progress" }
                CheckPhase.CONFIRMED, CheckPhase.PASSED -> Modifier.clearAndSetSemantics { }
            },
        ) {
            AnimatedContent(
                targetState = phase,
                transitionSpec = { (appear togetherWith vanish).using(SizeTransform { _, _ -> size }) },
                contentAlignment = Alignment.Center,
                label = "phase",
            ) { shown ->
                Box(
                    Modifier.heightIn(min = if (shown == CheckPhase.PASSED) 24.dp else 40.dp),
                    Alignment.Center,
                ) {
                    when (shown) {
                        CheckPhase.OPEN -> Text(
                            label,
                            style = MaterialTheme.typography.labelLargeEmphasized,
                            modifier = Modifier.padding(horizontal = 16.dp).clearAndSetSemantics { },
                        )
                        CheckPhase.WORKING -> SetupLoadingIndicator(
                            Modifier.size(40.dp).padding(6.dp),
                            color = colors.onPrimary,
                        )
                        CheckPhase.CONFIRMED -> Icon(Icons.Rounded.Check, null, Modifier.size(40.dp).padding(8.dp))
                        CheckPhase.PASSED -> if (leadsOn) {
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

/** Icon, two lines and one control: the anatomy of every row on the page. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun SetupRow(
    icon: ImageVector?,
    title: String,
    line: String?,
    modifier: Modifier = Modifier,
    titleColor: Color = MaterialTheme.colorScheme.onSurface,
    isEmphasized: Boolean = false,
    isError: Boolean = false,
    isOnAccent: Boolean = false,
    verticalPadding: Dp = 12.dp,
    below: (@Composable () -> Unit)? = null,
    trailing: @Composable () -> Unit = {},
) {
    val type = MaterialTheme.typography
    val colors = MaterialTheme.colorScheme
    val quiet = if (isOnAccent) colors.onPrimaryContainer else colors.onSurfaceVariant
    Row(
        modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = verticalPadding),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Box(Modifier.size(24.dp)) {
            if (icon != null) Icon(icon, null, tint = quiet)
        }
        Column(Modifier.weight(1f)) {
            Text(
                title,
                style = if (isEmphasized) type.titleMediumEmphasized else type.bodyLarge,
                color = if (isOnAccent) colors.onPrimaryContainer else titleColor,
            )
            if (line != null) Text(line, style = type.bodyMedium, color = if (isError) colors.error else quiet)
            below?.invoke()
        }
        trailing()
    }
}

/** Whether the user has turned animations off. */
@Composable
internal fun isMotionOff(): Boolean =
    rememberCoroutineScope().coroutineContext[MotionDurationScale]?.scaleFactor == 0f

/** Stands still when the user has turned animations off; the component itself would go on. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun SetupLoadingIndicator(
    modifier: Modifier = Modifier,
    color: Color = LoadingIndicatorDefaults.indicatorColor,
) {
    if (isMotionOff()) {
        LoadingIndicator(progress = { 1f }, modifier = modifier, color = color)
    } else {
        LoadingIndicator(modifier, color)
    }
}

@Composable
internal fun SetupChevron(isExpanded: Boolean, modifier: Modifier = Modifier) {
    val turn by animateFloatAsState(if (isExpanded) 180f else 0f, setupMotion.fastSpatialSpec(), label = "chevron")
    Icon(
        Icons.Rounded.ExpandMore,
        null,
        modifier.graphicsLayer { rotationZ = turn },
        tint = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

/** For what opens and closes something below it. */
internal fun Modifier.expands(isExpanded: Boolean): Modifier = semantics {
    role = Role.Button
    stateDescription = if (isExpanded) "Expanded" else "Collapsed"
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

private val SetupCheckId.icon: ImageVector
    get() = when (this) {
        SetupCheckId.SERVER -> Icons.Rounded.Security
        SetupCheckId.MICROPHONE -> Icons.Rounded.Mic
        SetupCheckId.ASSISTANT -> Icons.Rounded.SettingsVoice
        SetupCheckId.NOTIFICATIONS -> Icons.Rounded.Notifications
        SetupCheckId.ACCESSIBILITY -> Icons.Rounded.AccessibilityNew
        SetupCheckId.LIVE_UPDATES -> Icons.Rounded.NotificationsActive
        SetupCheckId.SPEECH_MODEL -> Icons.Rounded.Download
        SetupCheckId.CLOCK -> Icons.Rounded.Alarm
        SetupCheckId.NOTIFICATION_ACCESS -> Icons.Rounded.MarkChatUnread
        SetupCheckId.DO_NOT_DISTURB -> Icons.Rounded.DoNotDisturbOn
        SetupCheckId.SYSTEM_SETTINGS -> Icons.Rounded.Tune
        SetupCheckId.APP_INSTALLS -> Icons.Rounded.InstallMobile
    }

internal object SetupCorner {
    val OUTER = 20.dp
    val INNER = 4.dp
    val LARGE = 28.dp
}

internal object SetupSpace {
    /** Between the elements of one group. */
    val SEGMENT = 2.dp
    val GROUP = 24.dp
}

/** Far enough behind the header that its round corners show nothing of what is behind it. */
private val TUCK = 28.dp

/** Roughly how long the default spatial spring takes to come to rest. */
internal const val SETUP_TRAVEL_MS = 600L

// Android offers "Allow restricted settings" only after it has refused the switch once.
private const val RESTRICTED_SETTINGS_HELP =
    "Installed from a file, so Android restricts this setting. If the switch is refused, go to " +
        "Settings → Apps → Hey Computer → ⋮ → Allow restricted settings, then try again."
