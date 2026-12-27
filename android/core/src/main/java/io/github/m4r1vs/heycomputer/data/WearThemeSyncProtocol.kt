package io.github.m4r1vs.heycomputer.data

import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlin.math.roundToInt

/**
 * Wearable Data Layer `DataClient` contract for syncing the paired phone's Material You dark
 * color palette to the Wear OS app so the watch matches the phone's theme color automatically.
 */
object WearThemeSyncProtocol {
    const val PATH_PHONE_THEME = "/hey-computer/phone-theme"
    const val KEY_PAYLOAD = "palette_json"
    const val MAX_PAYLOAD_CHARS = 8_192

    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    fun encode(palette: SyncedPhonePalette): String = json.encodeToString(palette)

    fun decode(raw: String?): SyncedPhonePalette? {
        if (raw.isNullOrBlank() || raw.length > MAX_PAYLOAD_CHARS) return null
        return runCatching { json.decodeFromString<SyncedPhonePalette>(raw) }.getOrNull()
    }

    /**
     * Blends two opaque ARGB colors in sRGB space to derive Wear's `*Dim` accent tokens from the
     * phone's dark-scheme accent roles without relying on Samsung One UI's `primaryFixedDim`.
     */
    fun blendArgb(fromArgb: Int, towardArgb: Int, fraction: Float): Int {
        val t = fraction.coerceIn(0f, 1f)
        val a1 = (fromArgb ushr 24) and 0xFF
        val r1 = (fromArgb ushr 16) and 0xFF
        val g1 = (fromArgb ushr 8) and 0xFF
        val b1 = fromArgb and 0xFF

        val a2 = (towardArgb ushr 24) and 0xFF
        val r2 = (towardArgb ushr 16) and 0xFF
        val g2 = (towardArgb ushr 8) and 0xFF
        val b2 = towardArgb and 0xFF

        val a = (a1 + (a2 - a1) * t).roundToInt().coerceIn(0, 255)
        val r = (r1 + (r2 - r1) * t).roundToInt().coerceIn(0, 255)
        val g = (g1 + (g2 - g1) * t).roundToInt().coerceIn(0, 255)
        val b = (b1 + (b2 - b1) * t).roundToInt().coerceIn(0, 255)
        return (a shl 24) or (r shl 16) or (g shl 8) or b
    }
}

@Serializable
data class SyncedPhonePalette(
    val version: Int = 1,
    val primary: Int,
    val onPrimary: Int,
    val primaryContainer: Int,
    val onPrimaryContainer: Int,
    val secondary: Int,
    val onSecondary: Int,
    val secondaryContainer: Int,
    val onSecondaryContainer: Int,
    val tertiary: Int,
    val onTertiary: Int,
    val tertiaryContainer: Int,
    val onTertiaryContainer: Int,
    val surfaceContainerLow: Int,
    val surfaceContainer: Int,
    val surfaceContainerHigh: Int,
    val onSurface: Int,
    val onSurfaceVariant: Int,
    val outline: Int,
    val outlineVariant: Int,
    val error: Int,
    val onError: Int,
    val errorContainer: Int,
    val onErrorContainer: Int,
    val inversePrimary: Int,
)
