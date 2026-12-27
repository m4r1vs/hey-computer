package io.github.m4r1vs.heycomputer.wear

import android.content.Context
import com.google.android.gms.tasks.Task
import com.google.android.gms.wearable.Wearable
import io.github.m4r1vs.heycomputer.data.PairingLink
import io.github.m4r1vs.heycomputer.data.WearPairingProtocol
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

data class ConnectedWatch(
    val id: String,
    val displayName: String,
)

interface WatchPairingTransport {
    suspend fun connectedWatches(): Result<List<ConnectedWatch>>
    suspend fun sendPairingLink(watchId: String, link: PairingLink): Result<Unit>
}

/**
 * Uses Google Play Services Wearable Data Layer strictly as a one-time pairing handoff so the
 * watch does not have to type a URL and enrollment token on a round screen.
 */
class WearPairingSender(context: Context) : WatchPairingTransport {
    private val appContext = context.applicationContext

    override suspend fun connectedWatches(): Result<List<ConnectedWatch>> = runCatching {
        val nodes = Wearable.getNodeClient(appContext).connectedNodes.awaitTask()
        nodes.map { node ->
            ConnectedWatch(
                id = node.id,
                displayName = node.displayName.ifBlank { node.id },
            )
        }
    }

    override suspend fun sendPairingLink(watchId: String, link: PairingLink): Result<Unit> = runCatching {
        val payload = WearPairingProtocol.encodePairingLink(link)
        Wearable.getMessageClient(appContext)
            .sendMessage(watchId, WearPairingProtocol.PATH_ENROLL_WATCH, payload)
            .awaitTask()
        Unit
    }
}

private suspend fun <T> Task<T>.awaitTask(): T = suspendCancellableCoroutine { continuation ->
    addOnSuccessListener { value ->
        if (continuation.isActive) continuation.resume(value)
    }
    addOnFailureListener { error ->
        if (continuation.isActive) continuation.resumeWithException(error)
    }
    addOnCanceledListener {
        if (continuation.isActive) continuation.cancel()
    }
}
