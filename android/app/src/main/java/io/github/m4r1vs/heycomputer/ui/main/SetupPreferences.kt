package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.MobileOff
import androidx.compose.material.icons.rounded.PhonelinkRing
import androidx.compose.material.icons.rounded.SystemUpdate
import androidx.compose.material.icons.rounded.Translate
import androidx.compose.material.icons.rounded.Vibration
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.ToggleButton
import androidx.compose.material3.ToggleButtonDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.LookaheadScope
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import io.github.m4r1vs.heycomputer.stt.defaultSpeechLanguages
import io.github.m4r1vs.heycomputer.stt.parseConfiguredLanguages
import io.github.m4r1vs.heycomputer.update.UpdateStatus

/** The kill switch, also before there is a server: it holds from the first moment of the next one. Off, it is the one inverted block of the page: a decision, not an error. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun LookaheadScope.SetupRemoteControl(isAllowed: Boolean, onChange: (Boolean) -> Unit) {
    val colors = MaterialTheme.colorScheme
    val type = MaterialTheme.typography
    val content by animateColorAsState(
        if (isAllowed) colors.onSurface else colors.inverseOnSurface,
        setupMotion.defaultEffectsSpec(),
        label = "content",
    )
    SetupSegment(
        gap = SetupSpace.GROUP,
        isShown = true,
        top = SetupCorner.LARGE,
        bottom = SetupCorner.LARGE,
        color = if (isAllowed) colors.surfaceContainerHigh else colors.inverseSurface,
        modifier = Modifier.toggleable(isAllowed, role = Role.Switch, onValueChange = onChange),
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
                    "Allow remote phone control",
                    style = if (isAllowed) type.titleMedium else type.titleMediumEmphasized,
                    color = content,
                )
                Text(
                    if (isAllowed) {
                        "Server may invoke enabled phone capabilities during human turns"
                    } else {
                        "Kill-switch active — all remote phone capabilities disabled"
                    },
                    style = type.bodyMedium,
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

/** App updates. A build without an updater has none. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun LookaheadScope.SetupUpdates(
    isShown: Boolean,
    status: UpdateStatus,
    isAutomatic: Boolean,
    onAutomatic: (Boolean) -> Unit,
    onUpdateNow: () -> Unit,
) {
    val context = LocalContext.current
    // An installation ends this process, so the time cannot change while this is shown.
    val installedAt = remember(context) {
        formatDateTime(context.packageManager.getPackageInfo(context.packageName, 0).lastUpdateTime)
    }
    SetupSwitch(
        icon = Icons.Rounded.SystemUpdate,
        title = "Update automatically",
        line = "Installs what your server publishes, on Wi-Fi and while the screen is off",
        isOn = isAutomatic,
        isShown = isShown,
        onChange = onAutomatic,
    )
    val update = updateLine(status)
    SetupSegment(
        gap = SetupSpace.SEGMENT,
        isShown = isShown,
        top = SetupCorner.INNER,
        bottom = SetupCorner.INNER,
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        SetupRow(
            icon = null,
            title = update.title,
            line = update.detail ?: "Installed $installedAt",
            isError = update.isError,
            below = update.detail?.let {
                {
                    Text(
                        "Installed $installedAt",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            },
        ) {
            FilledTonalButton(onClick = onUpdateNow, shapes = ButtonDefaults.shapes(), enabled = update.canUpdate) {
                Text("Update Now")
            }
        }
        if (update.percent != null) SetupProgress(update.percent)
    }
}

@Composable
internal fun LookaheadScope.SetupHaptics(isShown: Boolean, isOn: Boolean, onChange: (Boolean) -> Unit) = SetupSwitch(
    icon = Icons.Rounded.Vibration,
    title = "Haptic feedback",
    line = "Uses Touch Haptics so cues stay active while silent",
    isOn = isOn,
    isShown = isShown,
    bottom = SetupCorner.OUTER,
    onChange = onChange,
)

@Composable
private fun LookaheadScope.SetupSwitch(
    icon: ImageVector,
    title: String,
    line: String,
    isOn: Boolean,
    isShown: Boolean,
    bottom: Dp = SetupCorner.INNER,
    onChange: (Boolean) -> Unit,
) {
    SetupSegment(
        SetupSpace.SEGMENT,
        isShown = isShown,
        top = SetupCorner.INNER,
        bottom = bottom,
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.toggleable(isOn, enabled = isShown, role = Role.Switch, onValueChange = onChange),
    ) {
        SetupRow(icon, title, line) { Switch(isOn, onCheckedChange = null) }
    }
}

/**
 * Two presets and, behind the third button, any other list with what the recognizer reports. [chosen] is
 * the setting as it is stored: empty for the languages of the system. [onDownload] is null when nothing is missing.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun LookaheadScope.SetupSpeechLanguages(
    isShown: Boolean,
    chosen: String,
    support: SpeechSupportStatus?,
    isChecking: Boolean,
    download: SpeechDownload,
    onDownload: (() -> Unit)?,
    onChoose: (String) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    var isOther by remember { mutableStateOf(false) }
    var typed by remember { mutableStateOf(chosen) }
    LaunchedEffect(chosen) { typed = chosen }
    // The default for a button that is not chosen is the color of the row it lies on.
    val buttonColors = ToggleButtonDefaults.colors(
        containerColor = colors.secondaryContainer,
        contentColor = colors.onSecondaryContainer,
    )
    val current = parseConfiguredLanguages(chosen.ifBlank { null })
    SetupSegment(
        gap = 0.dp,
        isShown = isShown,
        bottom = SetupCorner.INNER,
        color = colors.surfaceContainer,
    ) {
        SetupRow(
            icon = Icons.Rounded.Translate,
            title = "Speech languages",
            line = when {
                download.text != null -> download.text
                isChecking -> "Checking on-device support…"
                else -> speechStatus(support, current)
            },
            isError = download.isError,
            below = support?.errorMessage?.let {
                { Text(it, style = MaterialTheme.typography.bodyMedium, color = colors.error) }
            },
        ) {
            if (onDownload != null) {
                FilledTonalButton(onClick = onDownload, shapes = ButtonDefaults.shapes()) { Text("Download") }
            }
        }
        if (download.isRunning) SetupProgress(download.percent)
        Row(
            Modifier.padding(start = 16.dp, end = 16.dp, bottom = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(ButtonGroupDefaults.ConnectedSpaceBetween),
        ) {
            SPEECH_PRESETS.forEachIndexed { index, preset ->
                ToggleButton(
                    checked = !isOther && current.isSameAs(preset),
                    onCheckedChange = {
                        isOther = false
                        onChoose(preset.joinToString(", "))
                    },
                    shapes = if (index == 0) {
                        ButtonGroupDefaults.connectedLeadingButtonShapes()
                    } else {
                        ButtonGroupDefaults.connectedMiddleButtonShapes()
                    },
                    colors = buttonColors,
                    contentPadding = PaddingValues(horizontal = 8.dp),
                    modifier = Modifier.weight(1f).semantics { role = Role.RadioButton },
                ) { Text(preset.joinToString(" + ").uppercase(), maxLines = 1) }
            }
            ToggleButton(
                checked = isOther || SPEECH_PRESETS.none { current.isSameAs(it) },
                onCheckedChange = { isOther = !isOther },
                shapes = ButtonGroupDefaults.connectedTrailingButtonShapes(),
                colors = buttonColors,
                modifier = Modifier.width(56.dp),
                contentPadding = PaddingValues(0.dp),
            ) { Icon(Icons.Rounded.Edit, "Other speech languages", Modifier.size(20.dp)) }
        }
        if (isOther) {
            Column(
                Modifier.padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                OutlinedTextField(
                    value = typed,
                    onValueChange = { typed = it },
                    label = { Text("Speech languages (comma-separated)") },
                    placeholder = { Text(remember { defaultSpeechLanguages() }.joinToString(", ")) },
                    supportingText = { Text("Regional units (Celsius/metric) stay preserved.") },
                    singleLine = true,
                    trailingIcon = {
                        TextButton(
                            onClick = {
                                // An empty field stands for the languages of the system.
                                typed = parseConfiguredLanguages(typed).joinToString(", ")
                                isOther = false
                                onChoose(typed)
                            },
                            shapes = ButtonDefaults.shapes(),
                            modifier = Modifier.padding(end = 4.dp),
                        ) { Text("Save") }
                    },
                    modifier = Modifier.fillMaxWidth(),
                )
                speechDetail(support)?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
                }
            }
        }
    }
}

/** [percent] is null while nobody knows. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun SetupProgress(percent: Int?) {
    val modifier = Modifier.fillMaxWidth().padding(start = 56.dp, end = 16.dp, bottom = 16.dp)
    when {
        percent == null -> LinearWavyProgressIndicator(modifier)
        // Its waves would go on.
        isMotionOff() -> LinearWavyProgressIndicator({ percent / 100f }, modifier, amplitude = { 0f }, waveSpeed = 0.dp)
        else -> LinearWavyProgressIndicator(progress = { percent / 100f }, modifier = modifier)
    }
}

private fun List<String>.isSameAs(other: List<String>): Boolean =
    size == other.size && zip(other).all { (one, two) -> one.equals(two, ignoreCase = true) }

private val SPEECH_PRESETS = listOf(listOf("en-US", "de-DE"), listOf("en-GB", "de-DE"))
