package io.github.m4r1vs.heycomputer.widget

import io.github.m4r1vs.heycomputer.markdown.CodeToken
import kotlinx.serialization.descriptors.elementNames
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull

/**
 * Reads the tree of a card as forgivingly as the daemon does, whose rules are in `src/widget/tree.rs`: the app may
 * be older than the daemon that made the tree. `tests/fixtures/widgets` holds every host to the same reading.
 *
 * - An element that is not known, or that lacks what it needs, becomes [CardNode.Unknown] and keeps its children.
 * - What is no element at all is left out, and costs its siblings nothing.
 * - An unknown tone, role, aspect, token or icon is the plain one, an unknown scene or sky is none. An unknown action disables its control.
 * - A stop whose state is unknown is a plain one, and the end of such a track is open. An unknown look is solid, and
 *   an unknown answer is none yet.
 * - Only the word `active` is active.
 */
internal object CardReader {
    /**
     * Deeper than any daemon makes them (8), and far from where walking a tree overflows the stack. What is
     * further down is left out.
     */
    private const val MAX_DEPTH = 32

    /** A part that is not as it has to be. It is caught here, and needs no trace. */
    private class Unreadable : Exception(null, null, false, false)

    fun card(view: JsonElement?): Card? = readOrNull {
        val raw = view as? JsonObject ?: throw Unreadable()
        val card = Fields(raw)
        Card(
            title = card.text("title"),
            subtitle = card.textOrNull("subtitle"),
            group = card.textOrNull("group"),
            isActive = (raw["state"] as? JsonPrimitive)?.let { it.isString && it.content == "active" } == true,
            children = nodes(raw["children"], depth = 1),
        )
    }

    private fun nodes(raw: JsonElement?, depth: Int): List<CardNode> {
        if (raw !is JsonArray || depth > MAX_DEPTH) return emptyList()
        return raw.mapNotNull { element ->
            (element as? JsonObject)?.let { fields ->
                val children = nodes(fields["children"], depth + 1)
                readOrNull { node(Fields(fields), children, depth) } ?: CardNode.Unknown(children)
            }
        }
    }

    private fun node(node: Fields, children: List<CardNode>, depth: Int): CardNode? = when (node.text("type")) {
        "section" -> CardNode.Section(node.textOrNull("title"), children)
        "row" -> CardNode.Row(children)
        "grid" -> CardNode.Grid(children)
        "list" -> CardNode.Rows(children, isNumbered = node.flag("numbered"))
        "item" -> CardNode.Item(
            title = node.text("title"),
            subtitle = node.textOrNull("subtitle"),
            meta = node.textOrNull("meta"),
            icon = node.icon(),
            tone = node.tone(),
            url = node.textOrNull("url"),
            name = node.textOrNull("name"),
            checked = node.flagOrNull("checked"),
            action = node.action(),
            children = children,
            portion = node.objectOrNull("portion")?.let(::portion),
        )
        "disclosure" -> CardNode.Disclosure(node.text("title"), node.flag("open"), children)
        "text" -> CardNode.Text(node.text("text"), node.word("role", TEXT_ROLES, TextRole.BODY), node.tone())
        "badge" -> CardNode.Badge(node.text("text"), node.tone(), node.icon())
        "code" -> CardNode.Code(node.textOrNull("lang"), node.list("lines", ::runs))
        "diff" -> CardNode.Diff(node.textOrNull("lang"), node.list("lines", ::diffLine))
        "progress" -> CardNode.Progress(
            value = node.number("value", UNSIGNED),
            max = node.number("max", UNSIGNED),
            label = node.textOrNull("label"),
        )
        "image" -> CardNode.Image(
            url = node.text("url"),
            alt = node.text("alt", default = ""),
            aspect = node.word("aspect", ASPECTS, Aspect.SQUARE),
        )
        "divider" -> CardNode.Divider
        "count" -> CardNode.Count(node.text("of"), node.text("label"))
        "button" -> CardNode.Button(
            name = node.text("name"),
            label = node.text("label"),
            tone = node.tone(),
            icon = node.icon(),
            action = node.action(),
        )
        "toggle" -> CardNode.Toggle(node.text("name"), node.text("label"), node.flag("checked"), node.action())
        "slider" -> CardNode.Slider(
            name = node.text("name"),
            label = node.text("label"),
            min = node.number("min", SIGNED),
            max = node.number("max", SIGNED),
            step = node.number("step", UNSIGNED),
            value = node.number("value", SIGNED),
            unit = node.textOrNull("unit"),
            action = node.action(),
        )
        "choice" -> CardNode.Choice(
            name = node.text("name"),
            label = node.text("label"),
            value = node.textOrNull("value"),
            action = node.action(),
            children = children,
        )
        "option" -> CardNode.Option(node.text("value"), node.text("label"))
        "field" -> CardNode.Field(
            name = node.text("name"),
            label = node.text("label"),
            value = node.textOrNull("value"),
            action = node.action(),
        )
        // Their children are for an app that does not know them.
        "cover" -> CardNode.Cover(cover(node))
        "course" -> CardNode.Course(
            amountLabel = node.textOrNull("amount_label"),
            extraLabel = node.textOrNull("extra_label"),
            current = node.numberOrNull("current", UNSIGNED)?.toInt(),
            points = node.list("points", ::point),
            per = node.textOrNull("per")?.let(PERS::get),
        )
        "split" -> CardNode.Split(children)
        "stepper" -> CardNode.Stepper(
            name = node.text("name"),
            label = node.text("label"),
            min = node.number("min", SIGNED),
            max = node.number("max", SIGNED),
            value = node.number("value", SIGNED),
            texts = node.list("texts", ::plainText),
        )
        "agenda" -> CardNode.Agenda(node.list("entries", ::entry))
        "people" -> CardNode.People(node.list("groups", ::group))
        "pages" -> CardNode.Pages(
            current = node.wholeOrNull("current", UNSIGNED) ?: 0,
            pages = node.list("pages") { nodes((it as? JsonObject ?: throw Unreadable())["children"], depth + 1) },
        )
        else -> null
    }

    private fun cover(cover: Fields) = CardCover(
        scene = cover.textOrNull("scene")?.let(SCENES::get),
        url = cover.textOrNull("url"),
        stored = cover.flag("stored"),
        alt = cover.text("alt", default = ""),
        over = cover.textOrNull("over"),
        overNote = cover.textOrNull("over_note"),
        figure = cover.textOrNull("figure"),
        title = cover.textOrNull("title"),
        note = cover.textOrNull("note"),
        track = cover.objectOrNull("track")?.let(::track),
        hours = cover.objectOrNull("hours")?.let(::hours),
        figures = cover.list("figures") { raw ->
            val figure = fields(raw)
            Figure(figure.text("label"), figure.text("value"), figure.textOrNull("unit"))
        },
    )

    private fun track(track: Fields) = Track(
        into = track.textOrNull("into"),
        state = track.word("state", TRACK_STATES, StopState.OPEN),
        isDraft = track.flag("draft"),
        stops = track.list("stops") { raw ->
            val stop = fields(raw)
            Stop(stop.text("label"), stop.textOrNull("value"), stop.word("state", STOP_STATES, StopState.PLAIN))
        },
    )

    private fun hours(hours: Fields) = Hours(
        from = hours.whole("from"),
        to = hours.whole("to"),
        now = hours.wholeOrNull("now"),
        nowText = hours.textOrNull("now_text"),
        ticks = hours.list("ticks") { raw -> with(fields(raw)) { Tick(whole("at"), text("text")) } },
        rows = hours.list("rows") { raw ->
            val row = fields(raw)
            HoursRow(
                label = row.textOrNull("label"),
                note = row.textOrNull("note"),
                isToday = row.flag("today"),
                aside = row.textOrNull("aside"),
                spans = row.list("spans", ::span),
            )
        },
        panes = hours.list("panes") { raw ->
            val pane = fields(raw)
            Pane(
                first = pane.whole("first", UNSIGNED),
                last = pane.whole("last", UNSIGNED),
                title = pane.text("title"),
                look = pane.look(),
                begins = pane.flagOrNull("begins") ?: true,
                ends = pane.flagOrNull("ends") ?: true,
            )
        },
    )

    private fun span(raw: JsonElement): Span {
        val span = fields(raw)
        val lanes = (span.wholeOrNull("lanes", UNSIGNED) ?: 1).coerceAtLeast(1)
        return Span(
            from = span.whole("from"),
            to = span.whole("to"),
            lane = (span.wholeOrNull("lane", UNSIGNED) ?: 0).coerceAtMost(lanes - 1),
            lanes = lanes,
            look = span.look(),
            title = span.textOrNull("title"),
            isOpen = span.flag("open"),
            isFaint = span.flag("faint"),
        )
    }

    private fun entry(raw: JsonElement): Entry {
        val entry = fields(raw)
        return Entry(
            title = entry.text("title"),
            at = entry.textOrNull("when"),
            atNote = entry.textOrNull("when_note"),
            look = entry.look(),
            lane = entry.wholeOrNull("lane", UNSIGNED) ?: 0,
            isFaint = entry.flag("faint"),
            isJourney = entry.flag("journey"),
            subtitle = entry.textOrNull("subtitle"),
            notes = entry.list("notes") { note -> with(fields(note)) { EntryNote(text("text"), icon(), tone()) } },
            url = entry.textOrNull("url"),
            // One that cannot be read costs only itself.
            button = (entry.present("button") as? JsonObject)?.let { button ->
                readOrNull { node(Fields(button), emptyList(), MAX_DEPTH) } as? CardNode.Button
            },
        )
    }

    private fun group(raw: JsonElement): PeopleGroup {
        val group = fields(raw)
        return PeopleGroup(
            label = group.text("label"),
            answer = group.word("answer", ANSWERS, Answer.OPEN),
            people = group.list("people") { person ->
                with(fields(person)) { Person(text("name"), text("initials"), textOrNull("note")) }
            },
            more = group.textOrNull("more"),
        )
    }

    private fun Fields.look(): Look = word("look", LOOKS, Look.SOLID)

    private fun point(raw: JsonElement): CoursePoint {
        val point = fields(raw)
        return CoursePoint(
            label = point.text("label"),
            sky = point.textOrNull("sky")?.let(SKIES::get),
            low = point.numberOrNull("low", SIGNED)?.toInt(),
            high = point.numberOrNull("high", SIGNED)?.toInt(),
            amount = point.numberOrNull("amount", UNSIGNED)?.coerceAtMost(FULL_AMOUNT)?.toInt(),
            amountText = point.textOrNull("amount_text"),
            extra = point.textOrNull("extra"),
            tone = point.tone(),
            cover = point.objectOrNull("cover")?.let(::cover),
        )
    }

    private fun portion(portion: Fields) = Portion(
        of = portion.textOrNull("of"),
        amounts = portion.list("amounts", ::plainText),
        units = portion.list("units", ::plainText),
    )

    private fun fields(raw: JsonElement) = Fields(raw as? JsonObject ?: throw Unreadable())

    private fun plainText(raw: JsonElement): String =
        (raw as? JsonPrimitive)?.takeIf { it.isString }?.content ?: throw Unreadable()

    private fun Fields.action(): CardAction? {
        val raw = present("action") ?: return null
        val action = fields(raw)
        return when (action.text("type")) {
            "prompt" -> CardAction.Prompt(action.text("text"))
            "compose" -> CardAction.Compose(action.text("text", default = ""), action.textOrNull("hint"))
            "url" -> CardAction.Url(action.text("url"))
            "submit" -> CardAction.Submit(action.text("text"))
            "host" -> CardAction.Host(action.text("id"), action.isTrue("sends"))
            else -> CardAction.Unknown
        }
    }

    private fun Fields.tone(): Tone = word("tone", TONES, Tone.NEUTRAL)

    private fun Fields.icon(): CardIcon? = textOrNull("icon")?.let(ICONS::get)

    private fun runs(line: JsonElement): List<Run> = (line as? JsonArray ?: throw Unreadable()).map(::run)

    private fun run(raw: JsonElement): Run {
        val run = fields(raw)
        return Run(TOKENS[run.text("token")] ?: CodeToken.FOREGROUND, run.text("text"))
    }

    private fun diffLine(raw: JsonElement): DiffLine {
        val line = fields(raw)
        return DiffLine(DIFF_OPS[line.text("op")] ?: DiffOp.SAME, line.list("runs", ::run))
    }

    /** What is there must be of the right kind. An optional one may be null too, one with a default may not. */
    private class Fields(private val raw: JsonObject) {
        fun present(key: String): JsonElement? = raw[key].takeIf { it !is JsonNull }

        fun textOrNull(key: String): String? = present(key)?.let(::asText)

        fun text(key: String): String = asText(raw[key])

        fun text(key: String, default: String): String = if (key in raw) text(key) else default

        fun flagOrNull(key: String): Boolean? = present(key)?.let(::asFlag)

        fun flag(key: String): Boolean = if (key in raw) asFlag(raw[key]) else false

        /** For what is worth less than the element it is in: anything odd is a no. */
        fun isTrue(key: String): Boolean = (raw[key] as? JsonPrimitive)?.takeIf { !it.isString }?.booleanOrNull == true

        fun number(key: String, range: LongRange): Long =
            (raw[key] as? JsonPrimitive)?.takeIf { !it.isString }?.content?.toLongOrNull()?.takeIf { it in range }
                ?: throw Unreadable()

        fun numberOrNull(key: String, range: LongRange): Long? = present(key)?.let { number(key, range) }

        /** One that is too large for this is as far away as it can be. */
        fun whole(key: String, range: LongRange = SIGNED): Int = number(key, range).coerceAtMost(SIGNED.last).toInt()

        fun wholeOrNull(key: String, range: LongRange = SIGNED): Int? = present(key)?.let { whole(key, range) }

        fun objectOrNull(key: String): Fields? = present(key)?.let(::fields)

        fun <T> word(key: String, words: Map<String, T>, plain: T): T =
            if (key in raw) words[text(key)] ?: plain else plain

        fun <T> list(key: String, read: (JsonElement) -> T): List<T> =
            if (key in raw) (raw[key] as? JsonArray ?: throw Unreadable()).map(read) else emptyList()

        private fun asText(value: JsonElement?): String = plainText(value ?: throw Unreadable())

        private fun asFlag(value: JsonElement?): Boolean =
            (value as? JsonPrimitive)?.takeIf { !it.isString }?.booleanOrNull ?: throw Unreadable()
    }

    private inline fun <T> readOrNull(read: () -> T): T? = try {
        read()
    } catch (_: Unreadable) {
        null
    }

    private val SIGNED = Int.MIN_VALUE.toLong()..Int.MAX_VALUE.toLong()
    private val UNSIGNED = 0L..UInt.MAX_VALUE.toLong()

    private const val FULL_AMOUNT = 1000L

    private val TONES = Tone.entries.associateBy { it.name.lowercase() }
    private val ASPECTS = Aspect.entries.associateBy { it.name.lowercase() }
    private val TEXT_ROLES = TextRole.entries.associateBy { it.name.lowercase() }
    private val DIFF_OPS = DiffOp.entries.associateBy { it.name.lowercase() }
    private val ICONS = CardIcon.entries.associateBy { it.name.lowercase() }
    private val SCENES = Scene.entries.associateBy { it.name.lowercase() }
    private val STOP_STATES = StopState.entries.associateBy { it.name.lowercase() }
    private val TRACK_STATES = STOP_STATES - listOf("plain", "warn")
    private val LOOKS = Look.entries.associateBy { it.name.lowercase() }
    private val ANSWERS = Answer.entries.associateBy { it.name.lowercase() }
    private val PERS = Per.entries.associateBy { it.name.lowercase() }
    private val SKIES = Sky.entries.associateBy { it.name.lowercase() }
    private val TOKENS = CodeToken.serializer().descriptor.elementNames.zip(CodeToken.entries).toMap()
}
