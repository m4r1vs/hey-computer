package io.github.m4r1vs.heycomputer.ui.theme

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.expressiveLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import io.github.m4r1vs.heycomputer.R
import io.github.m4r1vs.heycomputer.ui.components.TurnLook
import io.github.m4r1vs.heycomputer.ui.components.argb
import io.github.m4r1vs.heycomputer.wear.PhoneThemeSyncPublisher

val Reforma1969FontFamily =
    FontFamily(
        Font(R.font.reforma_1969_blanca, FontWeight.Normal, FontStyle.Normal),
        Font(R.font.reforma_1969_blanca_italica, FontWeight.Normal, FontStyle.Italic),
        Font(R.font.reforma_1969_gris, FontWeight.Medium, FontStyle.Normal),
        Font(R.font.reforma_1969_gris_italica, FontWeight.Medium, FontStyle.Italic),
        Font(R.font.reforma_1969_gris, FontWeight.SemiBold, FontStyle.Normal),
        Font(R.font.reforma_1969_gris_italica, FontWeight.SemiBold, FontStyle.Italic),
        Font(R.font.reforma_1969_negra, FontWeight.Bold, FontStyle.Normal),
        Font(R.font.reforma_1969_negra_italica, FontWeight.Bold, FontStyle.Italic),
    )

/** Material has no color for "all is well". */
val successColor: Color
    @Composable get() =
        if (MaterialTheme.colorScheme.surface.luminance() < 0.5f) Color(0xFF81C784) else Color(0xFF2E7D32)

/**
 * The color of what waits for the user, and nothing else. It is violet on every wallpaper, so it is not one of the roles.
 * `needsYou` stands on any surface, `needsYouContainer` is a card, and `needsYouMark` stands out on that card.
 */
val ColorScheme.needsYou: Color get() = violet.sign
val ColorScheme.onNeedsYou: Color get() = violet.signInk
val ColorScheme.needsYouContainer: Color get() = violet.fill
val ColorScheme.onNeedsYouContainer: Color get() = violet.ink
val ColorScheme.needsYouMark: Color get() = violet.mark
val ColorScheme.onNeedsYouMark: Color get() = violet.markInk

private val ColorScheme.violet: Violet get() = if (surface.luminance() < 0.5f) DarkViolet else LightViolet

private class Violet(look: TurnLook.Violet) {
    val fill = Color(argb(look.fill))
    val ink = Color(argb(look.ink))
    val mark = Color(argb(look.mark))
    val markInk = Color(argb(look.markInk))
    val sign = Color(argb(look.sign))
    val signInk = Color(argb(look.signInk))
}

private val LightViolet = Violet(TurnLook.shared.needsYou.light)
private val DarkViolet = Violet(TurnLook.shared.needsYou.dark)

@Composable
fun HeyComputerTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    dynamicColor: Boolean = true,
    content: @Composable () -> Unit,
) {
    // Reads the colors of the system again after each change of the configuration. New colors are one too, by its
    // `assetsSeq`, and the windows of the services hear of it like an activity: one that is hidden, when it is shown.
    val configuration = LocalConfiguration.current
    val context = LocalContext.current
    LaunchedEffect(configuration, dynamicColor) {
        if (dynamicColor) {
            PhoneThemeSyncPublisher.publishCurrentDarkTheme(context)
        }
    }
    val colorScheme =
        when {
            dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S -> {
                if (darkTheme) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
            }
            darkTheme -> darkColorScheme()
            else -> expressiveLightColorScheme()
        }

    MaterialExpressiveTheme(
        colorScheme = colorScheme,
        motionScheme = MotionScheme.expressive(),
        typography = HeyComputerTypography,
        content = content,
    )
}
