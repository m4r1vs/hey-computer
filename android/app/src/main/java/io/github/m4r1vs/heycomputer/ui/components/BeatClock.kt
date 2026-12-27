package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.animation.core.withInfiniteAnimationFrameMillis
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.LongState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.MotionDurationScale
import kotlinx.coroutines.currentCoroutineContext

/**
 * The time for an animation without an end, in milliseconds from [startMs] on. [onBeat] is called in the
 * very frame that is the first of the next [beatMs], so that what it does is in time with what is drawn.
 * There are no frames, and so no beats, while the window is hidden, and none for the time it was.
 *
 * It stands still, without beats, unless it [isRunning], and for those who switched animations off.
 */
@Composable
internal fun rememberBeatClock(
    beatMs: Long,
    startMs: Long = 0L,
    isRunning: Boolean = true,
    onBeat: () -> Unit,
): LongState {
    val clock = remember { mutableLongStateOf(startMs) }
    val beat by rememberUpdatedState(onBeat)
    LaunchedEffect(clock, beatMs, isRunning) {
        if (!isRunning || currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
        val start = withInfiniteAnimationFrameMillis { it } - clock.longValue
        while (true) {
            withInfiniteAnimationFrameMillis {
                val now = it - start
                val isNext = now / beatMs == clock.longValue / beatMs + 1
                clock.longValue = now
                if (isNext) beat()
            }
        }
    }
    return clock
}
