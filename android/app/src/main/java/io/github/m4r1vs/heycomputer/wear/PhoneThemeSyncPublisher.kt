package io.github.m4r1vs.heycomputer.wear

import android.content.Context
import android.os.Build
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.ui.graphics.toArgb
import com.google.android.gms.wearable.PutDataMapRequest
import com.google.android.gms.wearable.Wearable
import io.github.m4r1vs.heycomputer.data.SyncedPhonePalette
import io.github.m4r1vs.heycomputer.data.WearThemeSyncProtocol
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/**
 * Publishes the phone's current Material You dark color palette to Google Play Services Wearable
 * Data Layer (`DataClient`) so the Wear OS app automatically matches the phone's theme color even
 * when the watch app was closed during a wallpaper change.
 */
object PhoneThemeSyncPublisher {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @Volatile
    private var lastPublishedJson: String? = null

    fun publishCurrentDarkTheme(context: Context) {
        val appContext = context.applicationContext
        val scheme = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            runCatching { dynamicDarkColorScheme(appContext) }.getOrElse { darkColorScheme() }
        } else {
            darkColorScheme()
        }
        publishColorScheme(appContext, scheme)
    }

    fun publishColorScheme(context: Context, darkScheme: ColorScheme) {
        val appContext = context.applicationContext
        val palette = darkScheme.toSyncedPhonePalette()
        val encoded = WearThemeSyncProtocol.encode(palette)
        if (encoded == lastPublishedJson) return

        scope.launch {
            runCatching {
                val request = PutDataMapRequest.create(WearThemeSyncProtocol.PATH_PHONE_THEME).apply {
                    dataMap.putString(WearThemeSyncProtocol.KEY_PAYLOAD, encoded)
                }.asPutDataRequest().setUrgent()

                Wearable.getDataClient(appContext)
                    .putDataItem(request)
                    .addOnSuccessListener {
                        lastPublishedJson = encoded
                    }
            }
        }
    }

    internal fun ColorScheme.toSyncedPhonePalette(): SyncedPhonePalette = SyncedPhonePalette(
        primary = primary.toArgb(),
        onPrimary = onPrimary.toArgb(),
        primaryContainer = primaryContainer.toArgb(),
        onPrimaryContainer = onPrimaryContainer.toArgb(),
        secondary = secondary.toArgb(),
        onSecondary = onSecondary.toArgb(),
        secondaryContainer = secondaryContainer.toArgb(),
        onSecondaryContainer = onSecondaryContainer.toArgb(),
        tertiary = tertiary.toArgb(),
        onTertiary = onTertiary.toArgb(),
        tertiaryContainer = tertiaryContainer.toArgb(),
        onTertiaryContainer = onTertiaryContainer.toArgb(),
        surfaceContainerLow = surfaceContainerLow.toArgb(),
        surfaceContainer = surfaceContainer.toArgb(),
        surfaceContainerHigh = surfaceContainerHigh.toArgb(),
        onSurface = onSurface.toArgb(),
        onSurfaceVariant = onSurfaceVariant.toArgb(),
        outline = outline.toArgb(),
        outlineVariant = outlineVariant.toArgb(),
        error = error.toArgb(),
        onError = onError.toArgb(),
        errorContainer = errorContainer.toArgb(),
        onErrorContainer = onErrorContainer.toArgb(),
        inversePrimary = inversePrimary.toArgb(),
    )
}
