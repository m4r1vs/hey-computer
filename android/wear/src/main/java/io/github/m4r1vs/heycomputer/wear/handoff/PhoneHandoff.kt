package io.github.m4r1vs.heycomputer.wear.handoff

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.wear.remote.interactions.RemoteActivityHelper
import com.google.common.util.concurrent.ListenableFuture
import io.github.m4r1vs.heycomputer.data.ConversationDeepLink
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

class PhoneHandoff(context: Context) {
    private val executor = Executors.newSingleThreadExecutor()
    private val helper = RemoteActivityHelper(context.applicationContext, executor)

    suspend fun openConversationOnPhone(conversationId: Long?): Result<Unit> {
        val uri = if (conversationId != null && conversationId >= 0L) {
            ConversationDeepLink.conversationUri(conversationId)
        } else {
            ConversationDeepLink.conversationsUri()
        }
        return openUriOnPhone(uri)
    }

    suspend fun openWatchPairingOnPhone(): Result<Unit> =
        openUriOnPhone(ConversationDeepLink.pairWatchUri())

    private suspend fun openUriOnPhone(uri: String): Result<Unit> {
        val intent = Intent(Intent.ACTION_VIEW)
            .addCategory(Intent.CATEGORY_BROWSABLE)
            .setData(Uri.parse(uri))

        return runCatching {
            helper.startRemoteActivity(intent).await(executor)
            Unit
        }
    }
}

private suspend fun <T> ListenableFuture<T>.await(
    executor: java.util.concurrent.Executor,
): T = suspendCancellableCoroutine { continuation ->
    addListener(
        {
            try {
                if (continuation.isActive) {
                    continuation.resume(get())
                }
            } catch (e: ExecutionException) {
                if (continuation.isActive) {
                    continuation.resumeWithException(e.cause ?: e)
                }
            } catch (e: Throwable) {
                if (continuation.isActive) {
                    continuation.resumeWithException(e)
                }
            }
        },
        executor,
    )
    continuation.invokeOnCancellation { cancel(false) }
}
