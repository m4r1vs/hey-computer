package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.core.graphics.withSave
import io.github.m4r1vs.heycomputer.markdown.hasNoText
import io.github.m4r1vs.heycomputer.ui.components.ComputerMascot
import io.github.m4r1vs.heycomputer.ui.components.MascotState
import io.github.m4r1vs.heycomputer.ui.components.Mood
import io.github.m4r1vs.heycomputer.ui.components.Reactions
import io.github.m4r1vs.heycomputer.ui.components.WaveBar
import io.github.m4r1vs.heycomputer.ui.components.WaveDrawing
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.withTimeoutOrNull

/**
 * A [WaveBar] on the screen: it gives it the frames, and tells the face what it does there. [Composer] draws the bar, and
 * [BarFace] the face, wherever its owner has it.
 */
@Stable
internal class BarWave(val mascot: MascotState) {
    private val bar = WaveBar()
    private val drawing = WaveDrawing(bar)
    private val news = Channel<Unit>(Channel.CONFLATED)
    private var isKnown = false

    /** Written for each picture, so that only who draws reads it. */
    private var picture by mutableIntStateOf(0)

    /** Whether it is on its seat, where it can be poked. */
    var isSeated by mutableStateOf(true)
        private set

    /** Whether all of it is under the surface. */
    var isUnder by mutableStateOf(false)
        private set

    /** Where the bar is in the root. */
    var corner by mutableStateOf(Offset.Zero)

    /** How loud it is, from 0 to 1, while it listens. */
    var level: () -> Float = { 0f }
    val loudness: Float get() = picture.let { bar.heard.toFloat() }

    /** Where the writing goes on, in the root. */
    var caret by mutableStateOf<Offset?>(null)

    /** The face that it makes when what goes on is not a turn. */
    var mood by mutableStateOf<Mood?>(null)

    /** Each time that the crest turns round at an end. */
    var onBeat: () -> Unit = {}

    /** The first one was there before this: nobody sees how it came to it. */
    fun become(state: WaveBar.State) {
        bar.become(state, isNew = isKnown)
        isKnown = true
        follow()
        news.trySend(Unit)
    }

    fun start(state: WaveBar.State) {
        if (!isKnown) become(state)
    }

    fun step() {
        bar.step()
        news.trySend(Unit)
    }

    suspend fun run() {
        val motion = currentCoroutineContext()[MotionDurationScale]
        var last = withFrameNanos { it }
        var beats = bar.beats
        while (true) {
            val slowness = motion?.scaleFactor ?: 1f
            bar.reduce(slowness == 0f)
            follow()
            val wait = bar.nextIn()
            if (wait != 0.0) {
                val isOver = withTimeoutOrNull(wait?.times(1000)?.toLong()?.plus(1) ?: Long.MAX_VALUE) { news.receive() } == null
                last = withFrameNanos { it }
                if (isOver && wait != null) bar.advance(wait)
                picture++
                continue
            }
            withFrameNanos { now ->
                bar.hear(level().toDouble())
                bar.advance((now - last) / 1e9 / slowness)
                last = now
                picture++
            }
            if (bar.beats != beats) onBeat()
            beats = bar.beats
        }
    }

    private var nods = 0
    private val toCaret = { caret }

    private fun follow() {
        isSeated = bar.phase == WaveBar.Phase.SEAT
        isUnder = bar.phase == WaveBar.Phase.UNDER
        mascot.mood = mood?.takeIf { isSeated } ?: bar.mood
        val look = bar.gaze
        val isWriting = look == WaveBar.Attention.CARET
        mascot.attention = toCaret.takeIf { isWriting && caret != null }
        mascot.heading = if (look == WaveBar.Attention.YOU) null else Offset(look.x, look.y)
        mascot.looksAround = isSeated && mascot.mood == Mood.CALM && mascot.heading == null
        if (bar.nods != nods) mascot.react(Reactions.Nod)
        nods = bar.nods
    }

    fun DrawScope.drawBar(tones: WaveDrawing.Tones) {
        picture
        val scale = density
        bar.place((size.width / density).toDouble(), (size.height / density).toDouble())
        drawIntoCanvas { canvas ->
            canvas.nativeCanvas.withSave {
                scale(scale, scale)
                drawing.draw(this, tones)
            }
        }
    }

    /** The edge that it looks over is so many dp above the bar, and will be at [goal]. */
    fun lookOver(above: Float, goal: Float) = bar.lineAt(above.toDouble(), goal.toDouble())

    /** The middle of the face from the corner of the bar, in dp. */
    val middle: Offset get() = picture.let { Offset(bar.x.toFloat(), bar.y.toFloat()) }
    val line: Float get() = bar.line.toFloat()

    /** Cuts off what is behind the edge or under water. The corner of the bar is at [origin]. */
    fun DrawScope.drawCut(origin: Offset, draw: () -> Unit) {
        picture
        val scale = density
        if (!bar.isFaceSeen) return
        drawIntoCanvas { canvas ->
            canvas.nativeCanvas.withSave {
                translate(origin.x, origin.y)
                scale(scale, scale)
                drawing.clipFace(this)
                scale(1 / scale, 1 / scale)
                translate(-origin.x, -origin.y)
                draw()
            }
        }
    }

    val angle: Float get() = bar.angle.toFloat()
    val stretch: Offset get() = Offset(bar.scaleX.toFloat(), bar.scaleY.toFloat())
}

/** What a turn is at. It comes out of the water for the first word, and not for what is still being done after it. */
internal fun turnState(isRunning: Boolean, isAsked: Boolean, hasAnswer: Boolean): WaveBar.State = when {
    isAsked -> WaveBar.State.QUESTION
    hasAnswer -> WaveBar.State.ANSWER
    isRunning -> WaveBar.State.THINKING
    // Stopped, or failed.
    else -> WaveBar.State.STOPPED
}

internal fun hasAnswer(markdown: String, widgets: List<*>): Boolean = !hasNoText(markdown, isGrowing = true) || widgets.isNotEmpty()

/** Listening and writing come before what the turn is at, except that nobody writes while it is under. */
internal fun composerState(turn: WaveBar.State?, isListening: Boolean, text: String, isWriting: Boolean): WaveBar.State = when {
    isListening -> WaveBar.State.LISTENING
    turn == WaveBar.State.THINKING -> turn
    text.isNotBlank() || (isWriting && turn != WaveBar.State.QUESTION) -> WaveBar.State.TYPING
    else -> turn ?: WaveBar.State.REST
}

/** [wave] in [state], with each new [step] of the work as a swell. */
@Composable
internal fun Waves(wave: BarWave, state: WaveBar.State, step: Any?, haptics: HapticsPlayer) {
    val player by rememberUpdatedState(haptics)
    val isThinking = state == WaveBar.State.THINKING
    // Before the first picture, and not after it as an effect.
    remember(wave) { wave.start(state) }
    LaunchedEffect(wave) { wave.run() }
    LaunchedEffect(wave, state) {
        wave.onBeat = { if (isThinking) player.play(HapticCue.THINKING_BEAT) }
        wave.become(state)
    }
    LaunchedEffect(wave, step) {
        if (step == null) return@LaunchedEffect
        val isMoving = currentCoroutineContext()[MotionDurationScale]?.scaleFactor != 0f
        if (isThinking && isMoving) player.play(HapticCue.THINKING_STEP)
        wave.step()
    }
}

/** The face while something else has it: its middle, its size, and below where nothing of it is seen. */
internal class Carried(val at: Offset, val scale: Float, val below: Float)

/**
 * The face of [wave], in front of the bar and of what is on it: the edge and the water cut off what is behind them. The
 * corner of the bar is at [origin] in here. A screen reader does not find it: the composer says all that it shows.
 */
@Composable
internal fun BarFace(
    wave: BarWave,
    modifier: Modifier = Modifier,
    origin: () -> Offset = { Offset.Zero },
    /** Before each picture, for who moves the edge. */
    onPicture: () -> Unit = {},
    /** What has it at the moment, from its place on the bar. */
    carried: (seat: Offset) -> Carried? = { null },
    sway: () -> Float = { 0f },
    onPoke: () -> Unit = {},
) {
    val mascot = wave.mascot
    val poked by rememberUpdatedState(onPoke)
    val density = LocalDensity.current.density
    Box(modifier) {
        ComputerMascot(
            state = mascot,
            isAwake = !wave.isUnder,
            modifier = Modifier
                .size(FACE)
                .drawWithContent {
                    onPicture()
                    val carrier = carried(origin() + wave.middle * density)
                    if (carrier == null) {
                        with(wave) { drawCut(origin()) { drawContent() } }
                    } else {
                        drawContext.canvas.save()
                        drawContext.canvas.clipRect(-FAR, -FAR, FAR, carrier.below)
                        drawContent()
                        drawContext.canvas.restore()
                    }
                }
                .graphicsLayer {
                    onPicture()
                    val seat = origin() + wave.middle * density
                    val carrier = carried(seat)
                    val at = carrier?.at ?: seat
                    // It is only held at its lower end.
                    transformOrigin = if (sway() != 0f) TransformOrigin(0.5f, 1f) else TransformOrigin.Center
                    translationX = at.x - size.width / 2 + sway() * density
                    translationY = at.y - size.height / 2
                    rotationZ = wave.angle + sway() * SWAY_DEGREES
                    scaleX = (carrier?.scale ?: 1f) * wave.stretch.x
                    scaleY = (carrier?.scale ?: 1f) * wave.stretch.y
                },
        )
        LaunchedEffect(mascot) {
            mascot.bounds = { Rect(wave.corner + wave.middle * density, FACE.value * density / 2) }
        }
        if (wave.isSeated) {
            Box(
                Modifier
                    .size(FACE, TOUCH_HEIGHT)
                    .graphicsLayer {
                        onPicture()
                        translationX = origin().x + wave.middle.x * density - size.width / 2
                        translationY = origin().y + wave.line * density - size.height
                    }
                    .pointerInput(wave) {
                        detectTapGestures(
                            onPress = { at ->
                                val upper = wave.corner + Offset(wave.middle.x * density - size.width / 2, wave.line * density - size.height)
                                mascot.touch(upper + at, isOnIt = true)
                                poked()
                                tryAwaitRelease()
                                mascot.release()
                            },
                        )
                    },
            )
        }
    }
}

/** Neutral, so that it does not compete with what is said above it. At work, the wave has the color of the face. */
internal val ColorScheme.waveTones: WaveDrawing.Tones
    get() = WaveDrawing.Tones(surfaceContainerHighest.toArgb(), surfaceContainerHigh.toArgb(), primaryContainer.toArgb())

@Composable
internal fun rememberWaveTones(): WaveDrawing.Tones {
    val colors = MaterialTheme.colorScheme
    return remember(colors) { colors.waveTones }
}

internal val FACE = 52.dp

/** From the start of the bar to the middle of the face. */
internal val FACE_INSET = 68.dp
private val TOUCH_HEIGHT = 48.dp

/** More than any screen. */
private const val FAR = 10_000f

/** For each dp to the side. */
private const val SWAY_DEGREES = 1.5f
