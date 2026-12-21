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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import io.github.m4r1vs.heycomputer.R

private const val REFORMA_FONT_FEATURES = "\"liga\" 1, \"dlig\" 1, \"clig\" 1, \"kern\" 1"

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

@Composable
fun assistantAnswerTextStyle(): TextStyle =
    MaterialTheme.typography.bodyLarge.copy(
        fontFamily = Reforma1969FontFamily,
        fontFeatureSettings = REFORMA_FONT_FEATURES,
    )

@Composable
fun HeyComputerTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    dynamicColor: Boolean = true,
    content: @Composable () -> Unit,
) {
    val colorScheme =
        when {
            dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S -> {
                val context = LocalContext.current
                if (darkTheme) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
            }
            darkTheme -> darkColorScheme()
            else -> expressiveLightColorScheme()
        }

    MaterialExpressiveTheme(
        colorScheme = colorScheme,
        motionScheme = MotionScheme.expressive(),
        content = content,
    )
}
