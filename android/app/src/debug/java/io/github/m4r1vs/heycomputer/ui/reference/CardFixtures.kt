package io.github.m4r1vs.heycomputer.ui.reference

import android.content.Intent
import android.content.res.AssetManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import io.github.m4r1vs.heycomputer.MainRoute
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.markdown.LoadedImage
import io.github.m4r1vs.heycomputer.markdown.MarkdownImages
import io.github.m4r1vs.heycomputer.widget.Card
import io.github.m4r1vs.heycomputer.widget.CardActions
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardKey
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.CardPhotos
import io.github.m4r1vs.heycomputer.widget.InputValue
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.Base64
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject

/**
 * The widget of `tests/fixtures/widgets/<dir>/[name].json`. One that is private,
 * and so no part of the repository, is read from the device:
 *
 *     adb push card.json /data/local/tmp/hc-cards/
 */
internal fun fixture(assets: AssetManager, name: String, kind: String = name): WidgetSpec {
    val dir = listOf("widgets/expand", "widgets/authored", "widgets/tolerant")
        .firstOrNull { "$name.json" in assets.list(it).orEmpty() }
    val file = if (dir == null) File("/data/local/tmp/hc-cards/$name.json").inputStream() else assets.open("$dir/$name.json")
    val text = file.bufferedReader().use { it.readText() }
    val view = Json.parseToJsonElement(text).jsonObject["view"]
    val card = checkNotNull(Card.of(view)) { "$name is no card" }
    card.walk { node ->
        val url = (node as? CardNode.Image)?.url ?: (node as? CardNode.Cover)?.cover?.url ?: return@walk
        MarkdownImages.put(url, photo(url) ?: picture())
    }
    return WidgetSpec(id = kind, kind = kind, title = card.title, view = view, rev = "reference")
}

/**
 * A real one, for a look at a card with a photo. It is no part of the repository:
 *
 *     adb push negroni.jpg /data/local/tmp/hc-photos/
 */
private fun photo(url: String): LoadedImage? =
    BitmapFactory.decodeFile("/data/local/tmp/hc-photos/${url.substringAfterLast('/')}")?.let { LoadedImage(it, it.width) }

/** The addresses of the fixtures lead nowhere. */
private fun picture(): LoadedImage {
    val size = 256
    val pixels = IntArray(size * size) { at ->
        val x = at % size
        val y = at / size
        (0xFF shl 24) or ((40 + x / 2) shl 16) or ((70 + y / 3) shl 8) or (150 - x / 4 + y / 4)
    }
    return LoadedImage(Bitmap.createBitmap(pixels, size, size, Bitmap.Config.ARGB_8888), size)
}

private const val BRIEF = 7L
private const val REQUEST = "Morning brief"
private const val ANSWER = "Good morning. It stays dry until noon, and the first call is at 10:00.\n\n" +
    "::widget[day_plan]\n\nAnd for the way to the office:\n\n::widget[album_of_the_day]\n"

private fun brief(assets: AssetManager, plan: String) =
    listOf(fixture(assets, plan, kind = "day_plan"), fixture(assets, "album_of_the_day"))

/** A question that a designed card answers, by the end of the view's name. */
private val DESIGNED = mapOf(
    "weather" to Triple("weather_rain_week", "Wie wird das Wetter diese Woche?", "Bis zum Wochenende bleibt es nass, am Sonntag kann es schneien."),
    "storm" to Triple("weather_storm_day", "Wie schlimm wird der Sturm?", "Am stärksten ist er gegen 18 Uhr."),
    "calm" to Triple("weather_calm_evening", "Do I need an umbrella tonight?", "Hardly: a few drops until midnight."),
    "event" to Triple("calendar_event", "Was steht als Nächstes an?", "In 50 Minuten beginnt die Architekturrunde."),
    "day" to Triple("calendar_day", "Wie sieht mein Tag aus?", "Bis Mittag ist es dicht."),
    "week" to Triple("calendar_week", "Und die Woche?", "Am Mittwoch ist am meisten los."),
    "week-full" to Triple("calendar_week_full", "How busy is this week?", "Very, until Friday."),
    "merge" to Triple("merge_request_warn", "Kann das rein?", "Fast."),
    "vault" to Triple("recipe_vault_photo", "Wie ging die Suppe noch mal?", "So steht sie in deinem Vault."),
    "recipe" to Triple("recipe_negroni_photo", "Wie macht man einen Negroni?", "Drei Zutaten zu gleichen Teilen."),
)

/** One of the [DESIGNED] in the conversation. */
internal fun designedView(assets: AssetManager, name: String): MainReference? {
    val (card, request, answer) = DESIGNED[name.removePrefix("thread-")] ?: return null
    val turn = TurnRecord(
        id = BRIEF,
        lane = Lane.THREAD,
        status = TurnStatus.COMPLETED,
        profile = "fast",
        conversationId = BRIEF,
        createdAtMs = BRIEF,
        request = request,
        answer = "$answer\n\n::widget[$card]\n",
        widgets = listOf(fixture(assets, card)),
    )
    return MainReference(MainRoute.ThreadDetail(BRIEF, request), ReferenceBackend(turns = listOf(turn)))
}

/** The same in the assistant. */
internal fun designedOverlay(assets: AssetManager, name: String): OverlayUiState? =
    DESIGNED[name.removePrefix("overlay-")]?.let { (card, request, answer) ->
        completed("$answer\n\n::widget[$card]\n", listOf(fixture(assets, card))).copy(promptText = request)
    }

/** The morning brief in the conversation, before and after its plan was activated. */
internal fun briefView(assets: AssetManager, name: String): MainReference? {
    val plan = when (name) {
        "thread-brief", "thread-plan" -> "day_plan"
        "thread-brief-activated" -> "day_plan_activated"
        else -> return null
    }
    val turn = TurnRecord(
        id = BRIEF,
        lane = Lane.THREAD,
        status = TurnStatus.COMPLETED,
        profile = "deep",
        conversationId = BRIEF,
        createdAtMs = BRIEF,
        request = REQUEST,
        answer = if (name == "thread-plan") "" else ANSWER,
        widgets = if (name == "thread-plan") listOf(fixture(assets, plan, kind = "day_plan")) else brief(assets, plan),
    )
    return MainReference(MainRoute.ThreadDetail(BRIEF, REQUEST), ReferenceBackend(turns = listOf(turn)))
}

/** The same in the assistant, as a whole or as an answer that is only a card. */
internal fun briefOverlay(assets: AssetManager, name: String): OverlayUiState? = when (name) {
    "overlay-brief" -> completed(ANSWER, brief(assets, "day_plan"))
    "overlay-brief-activated" -> completed(ANSWER, brief(assets, "day_plan_activated"))
    "overlay-album" -> completed("::widget[album_of_the_day]", listOf(fixture(assets, "album_of_the_day")))
    "overlay-plan" -> completed("", listOf(fixture(assets, "day_plan")))
    "overlay-plan-running" -> OverlayUiState.Streaming(
        promptText = REQUEST,
        turnId = BRIEF,
        conversationId = BRIEF,
        progressStatus = "Looking for an album",
        streamedMarkdown = "::widget[day_plan]\n\n::widget[alb",
        widgets = listOf(fixture(assets, "day_plan")),
    )
    else -> null
}

private fun completed(answer: String, widgets: List<WidgetSpec>) = OverlayUiState.Completed(
    turnId = BRIEF,
    conversationId = BRIEF,
    promptText = REQUEST,
    answerMarkdown = answer,
    widgets = widgets,
)

/** The first [count] ticks of [card] are another way round than the card has them. */
internal fun CardInputs.tick(key: CardKey, card: Card, count: Int) {
    val items = buildList { card.walk { if (it is CardNode.Item && it.checked != null) add(it) } }
    for (item in items.take(count)) set(key, card, item, InputValue.Tick(item.checked != true))
}

/** On the plan of the morning brief. */
internal fun tickedBrief(assets: AssetManager, count: Int) = CardInputs().apply {
    if (count > 0) fixture(assets, "day_plan").let { tick(CardKey(BRIEF, it.id), checkNotNull(Card.of(it.view)), count) }
}

/**
 * Of the cards whose picture the daemon has: `vault.jpg` on the device (see [photo]), or a picture that is made here.
 * With the extra `photo missing` there is none, and `--ei photoMs 2500` is how long it takes.
 */
internal fun referencePhotos(intent: Intent) = CardPhotos { request ->
    delay(intent.getIntExtra("photoMs", 0).toLong())
    if (intent.getStringExtra("photo") == "missing") return@CardPhotos Reply.WidgetPicture("missing")
    val bytes = withContext(Dispatchers.IO) {
        val file = File("/data/local/tmp/hc-photos/vault.jpg")
        if (file.exists()) return@withContext file.readBytes()
        ByteArrayOutputStream().also { picture().bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
    }
    Reply.WidgetPicture("sent", etag = request.rev, mime = "image/jpeg", dataBase64 = Base64.getEncoder().encodeToString(bytes))
}

/** The daemon of the galleries refuses everything. */
@Composable
internal fun referenceActions(): CardActions {
    val scope = rememberCoroutineScope()
    return remember {
        CardActions(scope, CardInputs()) {
            Reply.WidgetActionResult(outcome = "refused", message = "This card has changed. Look at it again.")
        }
    }
}
