package io.github.m4r1vs.heycomputer.notify

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ChangeQueueTest {
    @Test
    fun aFailingChangeStopsNeitherTheOthersNorTheScope() = runTest {
        val made = mutableListOf<Int>()
        val queue = ChangeQueue(backgroundScope, StandardTestDispatcher(testScheduler))
        queue.add { made += 1 }
        queue.add { throw IllegalStateException() }
        queue.add { throw OutOfMemoryError() }
        queue.add { made += 2 }
        runCurrent()
        queue.add { made += 3 }
        runCurrent()
        assertEquals(listOf(1, 2, 3), made)
    }

    @Test
    fun aDismissalComesAfterTheUpdatesBeforeIt() = runTest {
        val made = mutableListOf<String>()
        val queue = ChangeQueue(backgroundScope, StandardTestDispatcher(testScheduler))
        queue.add { made += "update" }
        queue.add { made += "update" }
        queue.add { made += "dismissal" }
        runCurrent()
        assertEquals(listOf("update", "update", "dismissal"), made)
    }
}
