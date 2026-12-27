package io.github.m4r1vs.heycomputer.wear.ui.theme

import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.wear.compose.material3.ColorScheme
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.MotionScheme
import androidx.wear.compose.material3.dynamicColorScheme
import io.github.m4r1vs.heycomputer.data.SyncedPhonePalette
import io.github.m4r1vs.heycomputer.data.WearThemeSyncProtocol

/** Semantic dark-mode green matching `:app`'s `successColor` (Material has no success role). */
internal val wearSuccessColor = Color(0xFF81C784)

internal fun SyncedPhonePalette.toWearColorScheme(): ColorScheme = ColorScheme(
    primary = Color(primary),
    primaryDim = Color(WearThemeSyncProtocol.blendArgb(primary, primaryContainer, 0.22f)),
    primaryContainer = Color(primaryContainer),
    onPrimary = Color(onPrimary),
    onPrimaryContainer = Color(onPrimaryContainer),
    secondary = Color(secondary),
    secondaryDim = Color(WearThemeSyncProtocol.blendArgb(secondary, secondaryContainer, 0.22f)),
    secondaryContainer = Color(secondaryContainer),
    onSecondary = Color(onSecondary),
    onSecondaryContainer = Color(onSecondaryContainer),
    tertiary = Color(tertiary),
    tertiaryDim = Color(WearThemeSyncProtocol.blendArgb(tertiary, tertiaryContainer, 0.22f)),
    tertiaryContainer = Color(tertiaryContainer),
    onTertiary = Color(onTertiary),
    onTertiaryContainer = Color(onTertiaryContainer),
    surfaceContainerLow = Color(surfaceContainerLow),
    surfaceContainer = Color(surfaceContainer),
    surfaceContainerHigh = Color(surfaceContainerHigh),
    onSurface = Color(onSurface),
    onSurfaceVariant = Color(onSurfaceVariant),
    outline = Color(outline),
    outlineVariant = Color(outlineVariant),
    // Wear OS displays are OLED; keep the screen canvas pure black while preserving phone surface tones.
    background = Color.Black,
    onBackground = Color(onSurface),
    error = Color(error),
    errorDim = Color(WearThemeSyncProtocol.blendArgb(error, errorContainer, 0.22f)),
    errorContainer = Color(errorContainer),
    onError = Color(onError),
    onErrorContainer = Color(onErrorContainer),
)

@Composable
internal fun HeyComputerWearTheme(
    matchPhoneTheme: Boolean,
    syncedPhonePalette: SyncedPhonePalette?,
    content: @Composable () -> Unit,
) {
    // Re-read watch-face dynamic colors whenever Android pushes a configuration/theme change.
    LocalConfiguration.current
    val context = LocalContext.current
    val colorScheme = when {
        matchPhoneTheme && syncedPhonePalette != null -> syncedPhonePalette.toWearColorScheme()
        else -> runCatching { dynamicColorScheme(context) }.getOrNull() ?: ColorScheme()
    }

    MaterialTheme(
        colorScheme = colorScheme,
        motionScheme = MotionScheme.expressive(),
        content = content,
    )
}
