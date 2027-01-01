package io.github.m4r1vs.heycomputer.wear.ui.theme

import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material3.ColorScheme
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.MotionScheme
import androidx.wear.compose.material3.Typography
import androidx.wear.compose.material3.dynamicColorScheme
import io.github.m4r1vs.heycomputer.data.SyncedPhonePalette
import io.github.m4r1vs.heycomputer.data.WearThemeSyncProtocol
import io.github.m4r1vs.heycomputer.ui.components.TurnLook
import io.github.m4r1vs.heycomputer.ui.components.argb
import io.github.m4r1vs.heycomputer.wear.R

/** Semantic dark-mode green matching `:app`'s `successColor` (Material has no success role). */
internal val wearSuccessColor = Color(0xFF81C784)

/** What waits for the user, as on the phone in the dark: violet with any wallpaper. */
internal val needsYou = Color(argb(TurnLook.shared.needsYou.dark.sign))
internal val onNeedsYou = Color(argb(TurnLook.shared.needsYou.dark.signInk))
internal val needsYouContainer = Color(argb(TurnLook.shared.needsYou.dark.fill))
internal val onNeedsYouContainer = Color(argb(TurnLook.shared.needsYou.dark.ink))

private val Reforma1969 = FontFamily(
    Font(R.font.reforma_1969_gris, FontWeight.Medium),
    Font(R.font.reforma_1969_negra, FontWeight.Bold),
)

/** What Computer says. Its letters are smaller than Roboto's of the same size, and the light face is too thin here. */
internal val Typography.answer: TextStyle
    get() = bodyMedium.copy(Reforma1969, FontWeight.Medium, 17.sp, 21.sp)

/** What Computer asks, heavier than an answer. */
internal val Typography.question: TextStyle
    get() = bodyMedium.copy(Reforma1969, FontWeight.Bold, 18.sp, 22.sp)

private fun TextStyle.copy(family: FontFamily, weight: FontWeight, size: TextUnit, line: TextUnit) =
    copy(fontFamily = family, fontWeight = weight, fontSize = size, lineHeight = line, letterSpacing = 0.sp)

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
