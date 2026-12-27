package io.github.m4r1vs.heycomputer.ui.theme

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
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

/** Nor one for "look at this". Fixed, so that it stays amber beside every wallpaper. */
val warningColor: Color
    @Composable get() =
        if (MaterialTheme.colorScheme.surface.luminance() < 0.5f) Color(0xFFFFB74D) else Color(0xFF8A5000)

@Composable
fun HeyComputerTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    dynamicColor: Boolean = true,
    content: @Composable () -> Unit,
) {
    // Re-read the system dynamic palette whenever Android pushes a configuration or theme overlay change.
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
