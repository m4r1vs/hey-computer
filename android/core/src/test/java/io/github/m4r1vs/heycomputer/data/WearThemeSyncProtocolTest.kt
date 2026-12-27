package io.github.m4r1vs.heycomputer.data

import io.github.m4r1vs.heycomputer.ui.components.TurnLook
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WearThemeSyncProtocolTest {
    private val samplePalette = SyncedPhonePalette(
        primary = 0xFFD0BCFF.toInt(),
        onPrimary = 0xFF381E72.toInt(),
        primaryContainer = 0xFF4F378B.toInt(),
        onPrimaryContainer = 0xFFEADDFF.toInt(),
        secondary = 0xFFCCC2DC.toInt(),
        onSecondary = 0xFF332D41.toInt(),
        secondaryContainer = 0xFF4A4458.toInt(),
        onSecondaryContainer = 0xFFE8DEF8.toInt(),
        tertiary = 0xFFEFB8C8.toInt(),
        onTertiary = 0xFF492532.toInt(),
        tertiaryContainer = 0xFF633B48.toInt(),
        onTertiaryContainer = 0xFFFFD8E4.toInt(),
        surfaceContainerLow = 0xFF1D1B20.toInt(),
        surfaceContainer = 0xFF211F26.toInt(),
        surfaceContainerHigh = 0xFF2B2930.toInt(),
        onSurface = 0xFFE6E0E9.toInt(),
        onSurfaceVariant = 0xFFCAC4D0.toInt(),
        outline = 0xFF938F99.toInt(),
        outlineVariant = 0xFF49454F.toInt(),
        error = 0xFFF2B8B5.toInt(),
        onError = 0xFF601410.toInt(),
        errorContainer = 0xFF8C1D18.toInt(),
        onErrorContainer = 0xFFF9DEDC.toInt(),
        inversePrimary = 0xFF6750A4.toInt(),
    )

    @Test
    fun roundTripsSyncedPhonePalette() {
        val encoded = WearThemeSyncProtocol.encode(samplePalette)
        val decoded = WearThemeSyncProtocol.decode(encoded)
        assertEquals(samplePalette, decoded)
    }

    @Test
    fun rejectsBlankOversizedAndMalformedPayloads() {
        assertNull(WearThemeSyncProtocol.decode(null))
        assertNull(WearThemeSyncProtocol.decode(""))
        assertNull(WearThemeSyncProtocol.decode("{not-json"))
        assertNull(WearThemeSyncProtocol.decode("a".repeat(WearThemeSyncProtocol.MAX_PAYLOAD_CHARS + 1)))
    }

    @Test
    fun blendArgbInterpolatesEndpointsAndMidpoint() {
        val white = 0xFFFFFFFF.toInt()
        val black = 0xFF000000.toInt()
        assertEquals(white, WearThemeSyncProtocol.blendArgb(white, black, 0f))
        assertEquals(black, WearThemeSyncProtocol.blendArgb(white, black, 1f))
        assertEquals(0xFF808080.toInt(), WearThemeSyncProtocol.blendArgb(white, black, 0.5f))
    }

    @Test
    fun loadsSharedTurnLookFromCoreResources() {
        val wave = TurnLook.shared.wave
        assertTrue(wave.height > 0f)
        assertTrue(wave.shapeMs > 0L)
        assertNotNull(wave.jump)
    }
}
