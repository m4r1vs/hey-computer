package io.github.m4r1vs.heycomputer.notify

import android.util.Log
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch

/** Makes changes in the background, one after the other in the order they were added. */
internal class ChangeQueue(scope: CoroutineScope, dispatcher: CoroutineDispatcher = Dispatchers.Default) {
    private val changes = Channel<() -> Unit>(Channel.UNLIMITED)

    init {
        scope.launch(dispatcher) {
            for (change in changes) {
                try {
                    change()
                } catch (e: Throwable) {
                    // One that the system refuses must not stop those after it. The message can quote
                    // the notification, so only the class is logged.
                    Log.w("ChangeQueue", e.javaClass.name)
                }
            }
        }
    }

    fun add(change: () -> Unit) {
        changes.trySend(change)
    }
}
