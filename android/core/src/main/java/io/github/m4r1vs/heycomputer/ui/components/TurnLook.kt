package io.github.m4r1vs.heycomputer.ui.components

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** `assets/turn.json`: the wave of a turn, its splashes, and the color of what waits for the user. Lengths are in dp. */
@Serializable
class TurnLook(
    val wave: Wave,
    val flow: Flow,
    val vessel: Vessel,
    val splash: Splashes,
    val step: Bump,
    val voice: Voice,
    val tones: Tones,
    val needsYou: NeedsYou,
) {
    @Serializable
    class Wave(val startMs: Double, val crossingMs: Double, val jump: Jump)

    @Serializable
    class Jump(val height: Double, val velocity: Double, val damping: Double, val stiffness: Double)

    @Serializable
    class Flow(val running: Double, val drifting: Double, val glide: Double, val stillAfterMs: Double)

    @Serializable
    class Vessel(
        val level: Double,
        val speed: Double,
        val pull: Double,
        val damping: Double,
        val stopped: Double,
        val give: Double,
        val most: Double,
        val least: Double,
        val listening: Double,
    )

    @Serializable
    class Splashes(@SerialName("in") val dive: Splash, val swell: Splash, val out: Splash, val catch: Bump)

    /** [lifts] are places beside it, widths and heights; [push] is a width and a speed. */
    @Serializable
    class Splash(val lifts: List<List<Double>>, val push: List<Double>, val drops: Int, val power: Double)

    @Serializable
    class Bump(val height: Double, val width: Double)

    @Serializable
    class Voice(val loud: Double, val rippleMs: Double, val steady: Double, val floodMs: Double, val ebbMs: Double)

    @Serializable
    class Tones(val workMs: Double, val restMs: Double)

    @Serializable
    class NeedsYou(val light: Violet, val dark: Violet)

    /** [fill] is a card, [mark] what stands out on it, and [sign] what stands on anything else. */
    @Serializable
    class Violet(
        val fill: String,
        val ink: String,
        val mark: String,
        val markInk: String,
        val sign: String,
        val signInk: String,
    )

    companion object {
        val shared: TurnLook by lazy { read("turn.json") }
    }
}

/** `assets/face.json`: the glyph, the moods and the jump of the face. Android has the outlines from Material itself. */
@Serializable
class FaceLook(
    val glyph: Glyph,
    val moods: Map<Mood, Expression>,
    val reactions: Map<String, List<Beat>>,
    val springs: Springs,
    val life: Life,
    val jump: Jump,
) {
    @Serializable
    class Glyph(
        val middle: List<Float>,
        val width: Float,
        val part: Float,
        val eyes: List<List<Float>>,
        val ringRadius: Float,
        val ringWidth: Float,
        val pupilRadius: Float,
        val pupilReach: Float,
        val browHeight: Float,
        val leftBrow: String,
        val rightBrow: String,
    )

    /** The brows go up by [lifts], and further by [voice]; [frown] turns their inner ends down, [tilt] the whole face. */
    @Serializable
    class Expression(val lifts: List<Float>, val frown: Float, val open: Float, val tilt: Float, val voice: Float)

    @Serializable
    class Beat(val mood: Mood, val ms: Long, val look: List<Float>)

    @Serializable
    class Springs(
        val pupils: Spring,
        val brows: Spring,
        val lean: Spring,
        val mood: Spring,
        val quick: Spring,
        val near: Spring,
        val drift: Spring,
    )

    @Serializable
    class Spring(val damping: Double, val stiffness: Double)

    @Serializable
    class Life(
        val blinkEveryMs: List<Long>,
        val blinkCloseMs: Int,
        val blinkOpenMs: Int,
        val glanceWaitMs: List<Long>,
        val glanceHoldMs: List<Long>,
        val glances: List<List<Float>>,
        val restAfterMs: Long,
        val turnMs: Long,
        val shapeMs: Long,
        val answerMs: Double,
        val puzzledMs: Double,
    )

    @Serializable
    class Jump(
        val gravity: Double,
        val clear: Double,
        val beside: Double,
        val deep: Double,
        val crouchMs: Double,
        val turn: Double,
        val swellMs: Double,
        val lean: Double,
        val hop: Double,
    )

    companion object {
        val shared: FaceLook by lazy { read("face.json") }
    }
}

/** What the face says beside where it looks. The numbers are in `face.json`. */
@Serializable
enum class Mood {
    @SerialName("asleep") ASLEEP,
    @SerialName("calm") CALM,
    @SerialName("reading") READING,
    @SerialName("listening") LISTENING,
    @SerialName("asking") ASKING,
    @SerialName("braced") BRACED,
    @SerialName("surprised") SURPRISED,
    @SerialName("happy") HAPPY,
    @SerialName("beaming") BEAMING,
    @SerialName("offended") OFFENDED,
    @SerialName("sulking") SULKING,
    @SerialName("puzzled") PUZZLED,
    @SerialName("rueful") RUEFUL,
    @SerialName("thinking") THINKING,
    @SerialName("speaking") SPEAKING,
    ;

    val look: FaceLook.Expression get() = FaceLook.shared.moods.getValue(this)
}

/** A color of the files, as Android writes it. */
fun argb(hex: String): Int = (0xFF000000 or hex.drop(1).toLong(16)).toInt()

private val LookJson = Json { ignoreUnknownKeys = true }

private inline fun <reified T> read(name: String): T {
    val file = checkNotNull(TurnLook::class.java.getResource("/$name")) { "$name is not in the app" }
    return LookJson.decodeFromString(file.readText())
}
