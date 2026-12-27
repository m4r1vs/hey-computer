package io.github.m4r1vs.heycomputer.wear.service

import android.content.Intent
import com.google.android.gms.wearable.DataEvent
import com.google.android.gms.wearable.DataEventBuffer
import com.google.android.gms.wearable.DataMapItem
import com.google.android.gms.wearable.MessageEvent
import com.google.android.gms.wearable.WearableListenerService
import io.github.m4r1vs.heycomputer.data.WearPairingProtocol
import io.github.m4r1vs.heycomputer.data.WearThemeSyncProtocol
import io.github.m4r1vs.heycomputer.wear.MainActivity
import io.github.m4r1vs.heycomputer.wear.WearApp
import kotlinx.coroutines.launch

/**
 * Receives Wearable Data Layer messages and data items from the paired phone:
 * - `/hey-computer/enroll-watch` (`MessageClient`): one-time QR pairing handoff.
 * - `/hey-computer/phone-theme` (`DataClient`): automatic Material You palette sync.
 */
class WearPairingListenerService : WearableListenerService() {
    override fun onMessageReceived(messageEvent: MessageEvent) {
        if (messageEvent.path != WearPairingProtocol.PATH_ENROLL_WATCH) return
        val link = WearPairingProtocol.decodePairingLink(messageEvent.data) ?: return
        val app = applicationContext as? WearApp ?: return
        val container = app.container

        // Deliver in-process if MainActivity is already visible (avoids Android 14+ BAL blocks).
        container.emitIncomingPairingLink(link)

        // Also notify and best-effort bring MainActivity forward when the watch app is backgrounded.
        val rawLink = "${link.dashboardUrl}/pair#t=${link.token}"
        if (!container.notificationManager.isActivityResumed) {
            container.notificationManager.showPairingReadyNotification(link.dashboardUrl, rawLink)
            runCatching {
                startActivity(
                    Intent(this, MainActivity::class.java).apply {
                        flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
                        putExtra(MainActivity.EXTRA_PAIRING_LINK, rawLink)
                    },
                )
            }
        }
    }

    override fun onDataChanged(dataEvents: DataEventBuffer) {
        val app = applicationContext as? WearApp ?: return
        val container = app.container
        for (event in dataEvents) {
            if (event.type != DataEvent.TYPE_CHANGED) continue
            val item = event.dataItem
            if (item.uri.path != WearThemeSyncProtocol.PATH_PHONE_THEME) continue
            val raw = runCatching {
                DataMapItem.fromDataItem(item).dataMap.getString(WearThemeSyncProtocol.KEY_PAYLOAD)
            }.getOrNull()
            val palette = WearThemeSyncProtocol.decode(raw) ?: continue
            container.applicationScope.launch {
                container.wearPrefs.saveSyncedPhonePalette(palette)
            }
        }
    }
}
