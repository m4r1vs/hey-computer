package io.github.m4r1vs.heycomputer.wear.ui.theme

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import io.github.m4r1vs.heycomputer.data.SyncedPhonePalette
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test

class WearThemeTest {
    @Test
    fun mapsSyncedPhonePaletteToWearColorSchemeWithPureBlackBackground() {
        val palette = SyncedPhonePalette(
            primary = 0xFF9ECAFF.toInt(),
            onPrimary = 0xFF003258.toInt(),
            primaryContainer = 0xFF00497D.toInt(),
            onPrimaryContainer = 0xFFD1E4FF.toInt(),
            secondary = 0xFFBBC7DB.toInt(),
            onSecondary = 0xFF253140.toInt(),
            secondaryContainer = 0xFF3B4858.toInt(),
            onSecondaryContainer = 0xFFD7E3F7.toInt(),
            tertiary = 0xFFD6BEE4.toInt(),
            onTertiary = 0xFF3B2948.toInt(),
            tertiaryContainer = 0xFF523F5F.toInt(),
            onTertiaryContainer = 0xFFF2DAFF.toInt(),
            surfaceContainerLow = 0xFF191C20.toInt(),
            surfaceContainer = 0xFF1D2024.toInt(),
            surfaceContainerHigh = 0xFF282A2F.toInt(),
            onSurface = 0xFFE2E2E9.toInt(),
            onSurfaceVariant = 0xFFC3C7CF.toInt(),
            outline = 0xFF8D9199.toInt(),
            outlineVariant = 0xFF43474E.toInt(),
            error = 0xFFFFB4AB.toInt(),
            onError = 0xFF690005.toInt(),
            errorContainer = 0xFF93000A.toInt(),
            onErrorContainer = 0xFFFFDAD6.toInt(),
            inversePrimary = 0xFF0061A4.toInt(),
        )

        val scheme = palette.toWearColorScheme()

        assertEquals(Color.Black, scheme.background)
        assertEquals(palette.onSurface, scheme.onBackground.toArgb())
        assertEquals(palette.primary, scheme.primary.toArgb())
        assertEquals(palette.tertiaryContainer, scheme.tertiaryContainer.toArgb())
        assertEquals(palette.surfaceContainerLow, scheme.surfaceContainerLow.toArgb())
        assertNotEquals(scheme.primary, scheme.primaryDim)
        assertNotEquals(scheme.secondary, scheme.secondaryDim)
        assertNotEquals(scheme.tertiary, scheme.tertiaryDim)
        assertNotEquals(scheme.error, scheme.errorDim)
    }
}
