package io.github.m4r1vs.heycomputer.widget

import io.github.m4r1vs.heycomputer.markdown.CodeToken
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The cases of `tests/fixtures/widgets`, which every host has to read alike. */
class CardFixturesTest {
    private fun fixtures(vararg dirs: String): List<Pair<String, JsonObject>> {
        val widgets = File(checkNotNull(System.getProperty("hc.fixtures.path")), "widgets")
        val found = dirs.flatMap { dir ->
            File(widgets, dir).listFiles { file -> file.extension == "json" }!!.sorted().map {
                "$dir/${it.name}" to Json.parseToJsonElement(it.readText()).jsonObject
            }
        }
        assertTrue(found.isNotEmpty())
        return found
    }

    private fun card(name: String, fixture: JsonObject): Card =
        checkNotNull(Card.of(fixture.getValue("view"))) { "$name is no card" }

    private fun values(raw: JsonElement): Map<String, InputValue> =
        raw.jsonObject.mapValues { (name, value) -> checkNotNull(InputValue.of(value)) { name } }

    private fun Card.counts(values: Map<String, InputValue>) = buildList {
        walk { if (it is CardNode.Count) add(countText(it, values)) }
    }

    private fun Card.control(name: String): CardNode.Control? {
        var found: CardNode.Control? = null
        walk { if (it is CardNode.Control && it.name == name) found = it }
        return found
    }

    @Test
    fun everyElementOfAKnownCardIsRead() {
        for ((name, fixture) in fixtures("expand", "authored")) {
            val card = card(name, fixture)
            card.walk { node ->
                assertFalse("$name: $node", node is CardNode.Unknown)
                assertFalse("$name: $node", node is CardNode.Control && node.action == CardAction.Unknown)
            }
            assertEquals(name, texts(fixture.getValue("view")), read(card))
        }
    }

    @Test
    fun aPhotoFromTheVaultIsAnnounced() {
        fun isStored(name: String) = fixtures("expand").single { it.first == "expand/$name.json" }.let { (name, fixture) ->
            card(name, fixture).children.filterIsInstance<CardNode.Cover>().single().cover.stored
        }
        assertTrue(isStored("recipe_vault_photo"))
        assertFalse(isStored("recipe_negroni"))
    }

    /** All words of the tree that somebody can read or that mean something, so that no field is left behind. */
    private fun texts(view: JsonElement): List<String> = buildList {
        fun go(raw: JsonElement) {
            when (raw) {
                is JsonArray -> raw.forEach(::go)
                is JsonObject -> for ((key, value) in raw) if (key !in WORDS && !isForOlderClients(key, raw)) go(value)
                is JsonNull -> Unit
                is JsonPrimitive -> if (raw.isString) add(raw.content)
            }
        }
        go(view)
    }.sorted()

    /** What these say with elements of their own, they say again in older ones. */
    private fun isForOlderClients(key: String, element: JsonObject): Boolean =
        key == "children" && element["type"]?.jsonPrimitive?.content in setOf("cover", "course", "stepper", "agenda", "people", "pages")

    private fun textsOf(cover: CardCover): List<String?> = with(cover) {
        listOf(url, alt.ifEmpty { null }, over, overNote, figure, title, note) +
            figures.flatMap { listOf(it.label, it.value, it.unit) } + track?.into +
            track?.stops.orEmpty().flatMap { listOf(it.label, it.value) } + hours?.let(::textsOf).orEmpty()
    }

    private fun textsOf(hours: Hours): List<String?> = listOf(hours.nowText) + hours.ticks.map { it.text } +
        hours.panes.map { it.title } +
        hours.rows.flatMap { row -> listOf(row.label, row.note, row.aside) + row.spans.map { it.title } }

    private fun read(card: Card): List<String> = buildList {
        fun say(vararg texts: String?) = addAll(texts.filterNotNull())
        fun runs(runs: List<Run>) = runs.forEach { say(it.text) }
        say(card.title, card.subtitle, card.group)
        card.walk { node ->
            if (node is CardNode.Control) {
                say(node.name)
                when (val action = node.action) {
                    is CardAction.Prompt -> say(action.text)
                    is CardAction.Compose -> say(action.text, action.hint)
                    is CardAction.Url -> say(action.url)
                    is CardAction.Submit -> say(action.text)
                    is CardAction.Host -> say(action.id)
                    CardAction.Unknown, null -> Unit
                }
            }
            when (node) {
                is CardNode.Section -> say(node.title)
                is CardNode.Item -> {
                    say(node.title, node.subtitle, node.meta, node.url)
                    node.portion?.let { say(it.of, *it.amounts.toTypedArray(), *it.units.toTypedArray()) }
                }
                is CardNode.Cover -> addAll(textsOf(node.cover).filterNotNull())
                is CardNode.Course -> {
                    say(node.amountLabel, node.extraLabel)
                    for (point in node.points) {
                        say(point.label, point.amountText, point.extra)
                        point.cover?.let { addAll(textsOf(it).filterNotNull()) }
                    }
                }
                is CardNode.Stepper -> say(node.label, *node.texts.toTypedArray())
                is CardNode.Agenda -> for (entry in node.entries) {
                    with(entry) { say(at, atNote, title, subtitle, url, *notes.map { it.text }.toTypedArray()) }
                }
                is CardNode.People -> for (group in node.groups) {
                    say(group.label, group.more)
                    for (person in group.people) say(person.name, person.initials, person.note)
                }
                is CardNode.Disclosure -> say(node.title)
                is CardNode.Text -> say(node.text)
                is CardNode.Badge -> say(node.text)
                is CardNode.Code -> {
                    say(node.lang)
                    node.lines.forEach(::runs)
                }
                is CardNode.Diff -> {
                    say(node.lang)
                    node.lines.forEach { runs(it.runs) }
                }
                is CardNode.Progress -> say(node.label)
                is CardNode.Image -> say(node.url, node.alt)
                is CardNode.Count -> say(node.of, node.label)
                is CardNode.Button -> say(node.label)
                is CardNode.Toggle -> say(node.label)
                is CardNode.Slider -> say(node.label, node.unit)
                is CardNode.Choice -> say(node.label, node.value)
                is CardNode.Option -> say(node.value, node.label)
                is CardNode.Field -> say(node.label, node.value)
                is CardNode.Row, is CardNode.Grid, is CardNode.Rows, is CardNode.Split, CardNode.Divider,
                is CardNode.Pages, is CardNode.Unknown,
                -> Unit
            }
        }
    }.sorted()

    /** Words with a meaning are drawn, not shown. All of them have to be known. */
    @Test
    fun everyWordOfAKnownCardIsKnown() {
        val seen = mutableSetOf<Any>()
        for ((name, fixture) in fixtures("expand", "authored")) {
            val card = card(name, fixture)
            val state = fixture.getValue("view").jsonObject.getValue("state").jsonPrimitive.content
            assertEquals(name, state == "active", card.isActive)
            card.walk { node ->
                when (node) {
                    is CardNode.Item -> seen.addAll(listOfNotNull(node.tone, node.icon))
                    is CardNode.Badge -> seen.addAll(listOfNotNull(node.tone, node.icon))
                    is CardNode.Button -> seen.addAll(listOfNotNull(node.tone, node.icon))
                    is CardNode.Text -> seen.addAll(listOf(node.tone, node.role))
                    is CardNode.Image -> seen.add(node.aspect)
                    is CardNode.Code -> node.lines.flatten().mapTo(seen) { it.token }
                    is CardNode.Diff -> node.lines.mapTo(seen) { it.op }
                    is CardNode.Cover -> with(node.cover) {
                        scene?.let(seen::add)
                        track?.stops?.mapTo(seen) { it.state }
                        hours?.rows?.flatMap { it.spans }?.mapTo(seen) { it.look }
                    }
                    is CardNode.Agenda -> node.entries.forEach { entry ->
                        seen.add(entry.look)
                        entry.notes.forEach { seen.addAll(listOfNotNull(it.tone, it.icon)) }
                    }
                    is CardNode.People -> node.groups.mapTo(seen) { it.answer }
                    is CardNode.Course -> node.points.forEach { point ->
                        node.per?.let(seen::add)
                        seen.addAll(listOfNotNull(point.sky, point.cover?.scene))
                    }
                    else -> Unit
                }
            }
            count(fixture.getValue("view")).let { (tones, icons) ->
                var readTones = 0
                var readIcons = 0
                card.walk { node ->
                    val (tone, icon) = when (node) {
                        is CardNode.Item -> node.tone to node.icon
                        is CardNode.Badge -> node.tone to node.icon
                        is CardNode.Button -> node.tone to node.icon
                        is CardNode.Text -> node.tone to null
                        else -> Tone.NEUTRAL to null
                    }
                    if (tone != Tone.NEUTRAL) readTones++
                    if (icon != null) readIcons++
                    if (node is CardNode.Course) readTones += node.points.count { it.tone != Tone.NEUTRAL }
                    if (node is CardNode.Agenda) {
                        val notes = node.entries.flatMap { it.notes }
                        readTones += notes.count { it.tone != Tone.NEUTRAL }
                        readIcons += notes.count { it.icon != null }
                    }
                }
                assertEquals("$name: tones", tones, readTones)
                assertEquals("$name: icons", icons, readIcons)
            }
        }
        for (some in listOf(Tone.GOOD, TextRole.LEAD, DiffOp.DEL, DiffOp.ADD, CodeToken.KEYWORD) + Sky.entries +
            StopState.entries + Look.entries + Answer.entries + Per.entries) {
            assertTrue("$some is in no fixture", some in seen)
        }
    }

    private fun count(view: JsonElement): Pair<Int, Int> {
        var tones = 0
        var icons = 0
        fun go(raw: JsonElement) {
            when (raw) {
                is JsonArray -> raw.forEach(::go)
                is JsonObject -> {
                    if ("tone" in raw) tones++
                    if ("icon" in raw) icons++
                    for ((key, value) in raw) if (!isForOlderClients(key, raw)) go(value)
                }
                is JsonPrimitive -> Unit
            }
        }
        go(view)
        return tones to icons
    }

    @Test
    fun theInputsHoldWhatTheDaemonSaysTheyHold() {
        for ((name, fixture) in fixtures("expand", "authored")) {
            assertEquals(name, values(fixture.getValue("values")), card(name, fixture).initialValues())
        }
    }

    @Test
    fun countsFollowTheValues() {
        var vectors = 0
        for ((name, fixture) in fixtures("expand", "authored")) {
            val card = card(name, fixture)
            for (vector in fixture["vectors"]?.jsonArray.orEmpty()) {
                val values = values(vector.jsonObject.getValue("values"))
                val counts = vector.jsonObject["counts"]?.jsonArray?.map { it.jsonPrimitive.content }
                if (counts != null) {
                    vectors++
                    assertEquals(name, counts, card.counts(card.initialValues() + values))
                    assertEquals("$name: only what changed", counts, card.counts(values))
                    for ((input, value) in values) {
                        assertTrue("$name: $input", card.control(input)!!.accepts(value))
                    }
                } else {
                    val fits = values.all { (input, value) -> card.control(input)?.accepts(value) == true }
                    val isTaken = card.isActive && fits
                    assertFalse("$name: ${vector.jsonObject["refused"]}", isTaken)
                }
            }
        }
        assertTrue(vectors > 0)
    }

    @Test
    fun aCardFromANewerDaemonIsStillShown() {
        for ((name, fixture) in fixtures("tolerant")) {
            val card = card(name, fixture)
            fun words(key: String) = fixture.getValue(key).jsonArray.map { it.jsonPrimitive.content }
            assertEquals("$name: texts", words("texts"), card.visibleTexts())
            assertEquals("$name: disabled", words("disabled"), card.disabled())
            assertEquals("$name: state", fixture.getValue("state").jsonPrimitive.content == "active", card.isActive)
        }
    }

    private fun Card.visibleTexts(): List<String> = buildList {
        fun say(vararg texts: String?) = addAll(texts.filterNotNull())
        say(title, subtitle)
        walk { node ->
            when (node) {
                is CardNode.Section -> say(node.title)
                is CardNode.Item -> say(node.title, node.subtitle, node.meta)
                is CardNode.Disclosure -> say(node.title)
                is CardNode.Text -> say(node.text)
                is CardNode.Badge -> say(node.text)
                is CardNode.Progress -> say(node.label)
                is CardNode.Image -> say(node.alt)
                is CardNode.Button -> say(node.label)
                is CardNode.Toggle -> say(node.label)
                is CardNode.Slider -> say(node.label)
                is CardNode.Choice -> say(node.label)
                is CardNode.Option -> say(node.label)
                is CardNode.Field -> say(node.label)
                is CardNode.Stepper -> say(node.label)
                else -> Unit
            }
        }
    }

    private fun Card.disabled(): List<String> = buildList {
        walk { node ->
            if (node is CardNode.Control && node.action == CardAction.Unknown) node.name?.let(::add)
        }
    }

    @Test
    fun namesThatAreNotKnownReadAsThePlainOnes() {
        val nodes = mutableListOf<CardNode>()
        fixtures("tolerant").single { it.first.endsWith("unknown_values.json") }
            .let { (name, fixture) -> card(name, fixture) }.walk(nodes::add)
        assertEquals(
            listOf(
                CardNode.Badge("Flaky", Tone.NEUTRAL, null),
                CardNode.Text("Read me", TextRole.BODY, Tone.NEUTRAL),
                CardNode.Image("https://img.example.org/graph.png", "Build times", Aspect.SQUARE),
                CardNode.Code("text", listOf(listOf(Run(CodeToken.FOREGROUND, "a+")))),
                CardNode.Diff(
                    null,
                    listOf(
                        DiffLine(DiffOp.SAME, listOf(Run(CodeToken.FOREGROUND, "moved"))),
                        DiffLine(DiffOp.ADD, emptyList()),
                    ),
                ),
                CardNode.Item("Job"),
            ),
            nodes,
        )
    }

    private fun only(node: String): CardNode? =
        Card.of(Json.parseToJsonElement("""{"title":"T","children":[$node]}"""))!!.children.singleOrNull()

    @Test
    fun whatHasTheWrongKindCostsOnlyThatElement() {
        val inside = """"children":[{"type":"divider"}]"""
        val unknown = CardNode.Unknown(listOf(CardNode.Divider))
        for (node in listOf(
            """{"type":"item","title":7,$inside}""",
            """{"type":"item","title":"A","subtitle":["b"],$inside}""",
            """{"type":"item","title":"A","tone":null,$inside}""",
            """{"type":"item","title":"A","action":"go",$inside}""",
            """{"type":"item","title":"A","action":{"type":"prompt"},$inside}""",
            """{"type":"toggle","name":"a","label":"A","checked":"yes",$inside}""",
            """{"type":"slider","name":"a","label":"A","min":0,"max":9.5,"step":1,"value":1,$inside}""",
            """{"type":"slider","name":"a","label":"A","min":0,"max":3000000000,"step":1,"value":1,$inside}""",
            """{"type":"progress","value":-1,"max":3,$inside}""",
            """{"type":7,$inside}""",
        )) {
            assertEquals(node, unknown, only(node))
        }
        assertEquals(
            CardNode.Item("A", children = listOf(CardNode.Divider)),
            only("""{"type":"item","title":"A","subtitle":null,"checked":null,"action":null,"icon":null,$inside}"""),
        )
    }

    @Test
    fun aPointKeepsWhatIsNotKnownApartFromNothing() {
        val course = only(
            """{"type":"course","current":7,"points":[{"label":"Mo","high":0,"amount":0,"amount_text":"0","sky":"frogs"},
                {"label":"Di"}],"children":[{"type":"text","text":"Mo 0"}]}""",
        ) as CardNode.Course
        assertEquals(listOf(CoursePoint("Mo", high = 0, amount = 0, amountText = "0"), CoursePoint("Di")), course.points)
        assertEquals("the older elements are not drawn as well", emptyList<CardNode>(), course.children)
        assertFalse(course.isOfDays)
    }

    @Test
    fun aCourseSaysWhatItsPointsAre() {
        fun course(more: String) =
            only("""{"type":"course","points":[{"label":"Mo","high":3$more}""") as CardNode.Course
        assertTrue("a day of which only one number is known", course("""}],"per":"day"""").isOfDays)
        assertFalse(course(""","low":1}],"per":"hour"""").isOfDays)
        assertTrue("an older server does not say it", course(""","low":1}]""").isOfDays)
        assertTrue("nor is this known", course(""","low":1}],"per":"moon"""").isOfDays)
    }

    @Test
    fun whatIsPlannedIsReadForgivingly() {
        val hours = (
            only(
                """{"type":"cover","hours":{"from":-60,"to":1500,"rows":[{"spans":[{"from":-90,"to":30,"look":"frogs"},
                {"from":60,"to":90,"lane":7,"lanes":2},{"from":60,"to":90,"lanes":0}]}],
                "panes":[{"first":0,"last":0,"title":"A","ends":false}]}}""",
            ) as CardNode.Cover
        ).cover.hours!!
        val expected = listOf(Span(-90, 30), Span(60, 90, lane = 1, lanes = 2), Span(60, 90))
        assertEquals("in one of the lanes that there are", expected, hours.rows.single().spans)
        assertEquals(listOf(Pane(0, 0, "A", ends = false)), hours.panes)
    }

    @Test
    fun aButtonOfAnEntryIsAControlOfTheCard() {
        val agenda = only(
            """{"type":"agenda","entries":[{"title":"A","button":{"type":"button","name":"a","label":"Join"}},
                {"title":"B","button":{"type":"button"}},{"title":"C","look":"free"}],"children":[{"type":"divider"}]}""",
        ) as CardNode.Agenda
        assertEquals(listOf("A", "B", "C"), agenda.entries.map { it.title })
        assertEquals("one that cannot be read costs only itself", listOf("a"), agenda.children.map { (it as CardNode.Button).name })
    }

    @Test
    fun whatIsOnAllPagesIsPartOfTheCard() {
        val pages = only(
            """{"type":"pages","current":2,"pages":[{"children":[{"type":"text","text":"A"}]},{},{"children":[{"type":"frogs"}]}],
                "children":[{"type":"text","text":"older"}]}""",
        ) as CardNode.Pages
        assertEquals(2, pages.current)
        assertEquals(listOf(1, 0, 1), pages.pages.map { it.size })
        assertEquals(listOf(CardNode.Text("A", TextRole.BODY, Tone.NEUTRAL), CardNode.Unknown(emptyList())), pages.children)
    }

    @Test
    fun aSceneThatIsNotKnownLeavesAQuietHead() {
        val cover = only("""{"type":"cover","scene":"frogs","title":"A","children":[{"type":"text","text":"A"}]}""")
        assertEquals(CardNode.Cover(CardCover(title = "A")), cover)
    }

    @Test
    fun whatIsNoCardIsNull() {
        for (view in listOf("null", "7", "[]", "\"card\"", "{}", """{"title":null}""", """{"title":"A","group":1}""")) {
            assertNull(view, Card.of(Json.parseToJsonElement(view)))
        }
        assertNull(Card.of(null))
    }

    @Test
    fun aTreeOfAnyDepthIsRead() {
        var view: JsonElement = JsonObject(mapOf("type" to JsonPrimitive("divider")))
        repeat(20_000) {
            view = JsonObject(mapOf("type" to JsonPrimitive("section"), "children" to JsonArray(listOf(view))))
        }
        val card = Card.of(JsonObject(mapOf("title" to JsonPrimitive("Deep"), "children" to JsonArray(listOf(view)))))
        assertNotNull(card)
        var nodes = 0
        card!!.walk { nodes++ }
        assertEquals(32, nodes)
    }

    @Test
    fun anInputTakesOnlyWhatTheDaemonTakes() {
        fun text(length: Int, part: String = "a") = InputValue.Text(part.repeat(length))
        val slider = CardNode.Slider("a", "A", min = -5, max = 10, step = 5, value = 0, unit = null, action = null)
        val field = CardNode.Field("a", "A", null, null)
        val choice = CardNode.Choice("a", "A", null, null, listOf(CardNode.Option("x", "X")))
        for ((control, taken, refused) in listOf(
            Triple(
                slider,
                listOf(InputValue.Level(-5), InputValue.Level(10)),
                listOf(InputValue.Level(-10), InputValue.Level(3), InputValue.Level(15), InputValue.Tick(true)),
            ),
            Triple(
                field,
                listOf(text(0), text(MAX_FIELD_CHARACTERS), text(MAX_FIELD_CHARACTERS, "\uD83D\uDE80")),
                listOf(text(MAX_FIELD_CHARACTERS + 1), InputValue.Text("a\nb"), InputValue.Text("a\u2028b")),
            ),
            Triple(choice, listOf(InputValue.Text("x")), listOf(InputValue.Text("X"), InputValue.Level(1))),
            Triple(CardNode.Item("A", checked = true), emptyList(), listOf(InputValue.Tick(true))),
        )) {
            for (value in taken) assertTrue("$control $value", control.accepts(value))
            for (value in refused) assertFalse("$control $value", control.accepts(value))
        }
        assertNull(choice.initialValue())
        assertEquals("Text(4 characters)", InputValue.Text("help").toString())
    }

    private companion object {
        /** Keys whose text is not shown but means something. */
        val WORDS = setOf("type", "state", "tone", "icon", "role", "aspect", "token", "op", "scene", "sky", "look",
            "answer", "per")
    }

    @Test
    fun aFieldCannotHoldWhatTheDaemonRefuses() {
        val field = CardNode.Field("a", "A", null, null)
        assertEquals("one line", fieldText("one line"))
        assertEquals("two lines", fieldText("two\nlines"))
        for (typed in listOf("a\tb\r\nc\u2028d", "x".repeat(3_000), "\uD83D\uDE82".repeat(2_001))) {
            assertTrue(field.accepts(InputValue.Text(fieldText(typed))))
        }
        assertEquals(4_000, fieldText("\uD83D\uDE82".repeat(2_001)).length)
    }

    @Test
    fun anActionOfTheDaemonSaysWhetherItSends() {
        fun sends(extra: String): Boolean {
            val button = """{"type":"button","name":"a","label":"A","action":{"type":"host","id":"x"$extra}}"""
            val card = Card.of(Json.parseToJsonElement("""{"title":"T","state":"active","children":[$button]}"""))
            return ((card!!.children.single() as CardNode.Button).action as CardAction.Host).sends
        }
        assertTrue(sends(""","sends":true"""))
        for (extra in listOf("", ""","sends":false""", ""","sends":null""", ""","sends":"true"""", ""","sends":1""")) {
            assertFalse(extra, sends(extra))
        }
    }
}
