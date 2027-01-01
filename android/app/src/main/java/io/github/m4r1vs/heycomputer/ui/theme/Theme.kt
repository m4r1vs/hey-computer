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
 * The color of what waits for a person, and nothing else. It is a name of its own, so that it can get a value of its
 * own: today that is Material's `tertiary`.
 */
val ColorScheme.needsYou: Color get() = tertiary
val ColorScheme.onNeedsYou: Color get() = onTertiary
val ColorScheme.needsYouContainer: Color get() = tertiaryContainer
val ColorScheme.onNeedsYouContainer: Color get() = onTertiaryContainer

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
