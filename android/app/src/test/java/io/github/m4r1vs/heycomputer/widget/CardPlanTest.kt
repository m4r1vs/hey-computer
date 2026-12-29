package io.github.m4r1vs.heycomputer.widget

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CardPlanTest {
    private fun card(vararg nodes: CardNode) = Card("Card", isActive = true, children = nodes.toList())
    private fun item(title: String, vararg children: CardNode) = CardNode.Item(title, children = children.toList())
    private fun button(name: String, tone: Tone = Tone.NEUTRAL, action: CardAction? = CardAction.Prompt("Go")) =
        CardNode.Button(name, name, tone, null, action)
    private fun badge(text: String) = CardNode.Badge(text, Tone.NEUTRAL, null)
    private fun text(text: String) = CardNode.Text(text, TextRole.BODY, Tone.NEUTRAL)
    private fun fold(title: String, vararg children: CardNode) = CardNode.Disclosure(title, false, children.toList())
    private fun options(vararg labels: String) = labels.map { CardNode.Option(it, it) }

    private val phone = CardRoom(328f, 1f)

    private fun textsOf(row: CardRow.Entry): List<String?> =
        listOf(textOf(row.item)) + row.facts.map { it.text } + textsOf(row.body) + row.buttons.map { it.label }

    /** Every text of the plan, where it would be drawn. */
    private fun textsOf(blocks: List<CardBlock>): List<String?> = blocks.flatMap { block ->
        when (block) {
            is CardBlock.Part -> listOf(block.title, block.count?.label, block.stepper?.label) + textsOf(block.blocks)
            is CardBlock.Steps -> block.steps.map { it.title }
            is CardBlock.Split -> block.parts.flatMap(::textsOf)
            is CardBlock.Highlight -> textsOf(block.row)
            is CardBlock.Cells -> block.cells.flatMap(::textsOf)
            is CardBlock.Facts -> block.badges.map { it.text }
            is CardBlock.Buttons -> block.buttons.map { it.label }
            is CardBlock.Pages -> block.pages.flatMap(::textsOf)
            // The buttons of what is planned are in it.
            is CardBlock.Single -> listOf(textOf(block.node)) + (block.node as? CardNode.Agenda)?.children.orEmpty().map(::textOf)
            is CardBlock.Rows -> block.rows.flatMap { row ->
                when (row) {
                    is CardRow.Entry -> textsOf(row)
                    is CardRow.Fold -> listOf(row.title) + textsOf(row.body)
                    is CardRow.Input -> listOf(textOf(row.control)) +
                        (row.control as? CardNode.Choice)?.options.orEmpty().map { it.label }
                }
            }
        }
    }

    private fun textOf(node: CardNode): String? = when (node) {
        is CardNode.Section -> node.title
        is CardNode.Item -> node.title
        is CardNode.Disclosure -> node.title
        is CardNode.Text -> node.text
        is CardNode.Badge -> node.text
        is CardNode.Count -> node.label
        is CardNode.Button -> node.label
        is CardNode.Toggle -> node.label
        is CardNode.Slider -> node.label
        is CardNode.Choice -> node.label
        is CardNode.Option -> node.label
        is CardNode.Field -> node.label
        is CardNode.Progress -> node.label
        is CardNode.Image -> node.alt
        is CardNode.Code -> "code of ${node.lines.size}"
        is CardNode.Diff -> "diff of ${node.lines.size}"
        is CardNode.Cover -> node.cover.title
        is CardNode.Course -> node.points.joinToString { it.label }
        is CardNode.Stepper -> node.label
        is CardNode.Agenda -> node.entries.joinToString { it.title }
        is CardNode.People -> node.groups.joinToString { it.label }
        is CardNode.Row, is CardNode.Grid, is CardNode.Rows, is CardNode.Split, is CardNode.Pages, is CardNode.Unknown,
        CardNode.Divider,
        -> null
    }

    @Test
    fun nothingOfACardIsLost() {
        val cards = listOf("expand", "authored", "tolerant").flatMap { dir ->
            val folder = File(checkNotNull(System.getProperty("hc.fixtures.path")), "widgets/$dir")
            folder.listFiles { file -> file.extension == "json" }!!.map {
                it.name to checkNotNull(Card.of(Json.parseToJsonElement(it.readText()).jsonObject["view"]))
            }
        }
        assertTrue(cards.size > 15)
        for ((name, card) in cards) {
            val written = buildList { card.walk { add(textOf(it)) } }.filterNotNull().sorted()
            val plan = planOf(card)
            val drawn = (textsOf(plan.blocks) + plan.count?.label + plan.cover?.title).filterNotNull().sorted()
            assertEquals(name, written, drawn)
            card.walk { node ->
                val control = (node as? CardNode.Control)?.takeIf { it.action != null }?.name ?: return@walk
                assertTrue("$name: $control", plan.blocks.hasPlaceFor(control))
            }
        }
    }

    @Test
    fun aCoverIsTheHeadOnlyIfItComesFirst() {
        val cover = CardNode.Cover(CardCover(title = "Negroni"))
        val first = planOf(card(cover, text("a")))
        assertEquals(cover.cover, first.cover)
        assertEquals(listOf(CardBlock.Single(text("a"))), first.blocks)
        val later = planOf(card(text("a"), cover))
        assertNull("the card says its own title", later.cover)
        assertEquals(CardBlock.Single(cover), later.blocks.last())
    }

    @Test
    fun stepsAreLargeUnlessTheyHoldMoreThanWords() {
        val steps = listOf(CardNode.Item("Stir", "30 seconds", "5 min"), item("Strain"))
        assertEquals(CardBlock.Steps(steps), planOf(card(CardNode.Rows(steps, isNumbered = true))).blocks.single())
        assertTrue(planOf(card(CardNode.Rows(steps))).blocks.single() is CardBlock.Rows)
        val ticks = listOf(CardNode.Item("Stir", name = "a", checked = false), item("Strain"))
        val rows = planOf(card(CardNode.Rows(ticks, isNumbered = true))).blocks.single() as CardBlock.Rows
        assertEquals(listOf("1. Stir", "2. Strain"), rows.rows.map { (it as CardRow.Entry).title })
    }

    @Test
    fun aStepperStandsBesideTheHeadingOfItsPart() {
        val stepper = CardNode.Stepper("n", "Portionen", 1, 2, 1, listOf("1 Glas", "2 Gläser"))
        val part = planOf(card(CardNode.Section("Zutaten", listOf(stepper, item("Gin"))))).blocks.single() as CardBlock.Part
        assertEquals(stepper, part.stepper)
        assertEquals(1, part.blocks.size)
        assertTrue(phone.hasStepperAtEnd("Zutaten", stepper))
        assertFalse(phone.copy(fontScale = 2f).hasStepperAtEnd("Zutaten", stepper))
    }

    @Test
    fun twoPartsStandBesideEachOtherOnlyWhereThereIsRoom() {
        assertNull(phone.splitWidths())
        assertNull(CardRoom(700f, 2f).splitWidths())
        val (narrow, wide) = CardRoom(700f, 1f).splitWidths()!!
        assertTrue(narrow < wide && narrow + wide < 700f)
    }

    @Test
    fun noFigureIsAloneInItsLine() {
        val room = CardRoom(296f, 1f)
        fun columns(figures: List<Float>) = room.figureColumns(figures)
        fun of(count: Int, width: Float) = List(count) { width }
        assertEquals(3, columns(of(3, 80f)))
        assertEquals("they fit as wide as each is", 3, columns(listOf(102f, 98f, 54f)))
        assertEquals("not two and one", 1, columns(listOf(120f, 98f, 54f)))
        assertEquals("not three and one", 2, columns(of(4, 80f)))
        assertEquals("three and two", 3, columns(of(5, 40f)))
        assertEquals("not two, two and one", 1, columns(of(5, 100f)))
        assertEquals(1, columns(of(1, 80f)))
        assertEquals(1, columns(emptyList()))
    }

    @Test
    fun figuresHaveEqualColumnsWhereTheyFitIntoThem() {
        val room = CardRoom(296f, 1f)
        assertEquals(listOf(88f, 88f, 88f), room.figureWidths(listOf(80f, 50f, 60f), 3))
        val own = room.figureWidths(listOf(102f, 98f, 54f), 3)
        assertEquals("all of the room", 264f, own.sum(), 0.01f)
        assertTrue(own[0] > 102f && own[1] > 98f && own[2] > 54f)
        assertEquals("the widest of a column counts", listOf(150f, 130f), room.figureWidths(listOf(60f, 60f, 145f, 125f), 2))
        val wide = CardRoom(700f, 1f)
        assertEquals("not far apart", listOf(176f, 176f), wide.figureWidths(listOf(80f, 90f), 2))
        assertEquals("but never cut", listOf(240f, 176f), wide.figureWidths(listOf(240f, 90f), 2))
    }

    @Test
    fun everyHeightOfTheFiguresIsKeptFree() {
        val room = CardRoom(200f, 2f)
        fun rows(label: Float) = listOf(FigureSize(label, 80f), FigureSize(100f, 90f), FigureSize(90f, 60f))
        val covers = listOf(rows(60f), rows(70f), rows(150f), rows(80f), emptyList(), rows(150f))
        assertEquals("a long word wraps", listOf(0, 2, 4), room.figureShapes(covers))
        val long = listOf(FigureSize(40f, 130f), FigureSize(100f, 90f), FigureSize(90f, 60f))
        assertEquals("a long number does", listOf(0, 1), room.figureShapes(listOf(rows(60f), long)))
        assertEquals("in a row nothing does", listOf(0), CardRoom(700f, 1f).figureShapes(listOf(rows(60f), rows(150f), long)))
    }

    @Test
    fun whatCameOfAPressStandsBelowIt() {
        val rows = card(CardNode.Rows(listOf(item("1", button("a")), item("2", button("b")))), button("c"))
        val (list, buttons) = planOf(rows).blocks
        assertTrue((list as CardBlock.Rows).rows.map { (it as CardRow.Entry).hasButton("a") } == listOf(true, false))
        assertFalse(list.isPlaceFor("a"))
        assertTrue(buttons.isPlaceFor("c"))
        assertFalse(planOf(rows).blocks.hasPlaceFor("gone"))
    }

    @Test
    fun rowsOfOneParentShareAnOutlineAndTwoListsDoNot() {
        val toggle = CardNode.Toggle("a", "A", true, null)
        val slider = CardNode.Slider("b", "B", 0, 10, 1, 5, null, null)
        assertEquals(1, planOf(card(toggle, slider, fold("More"))).blocks.size)
        val lists = card(CardNode.Rows(listOf(item("1"), item("2"))), CardNode.Rows(listOf(item("3"))))
        assertEquals(listOf(2, 1), planOf(lists).blocks.map { (it as CardBlock.Rows).rows.size })
    }

    @Test
    fun badgesAndButtonsHaveTheirPlacesInAnItem() {
        val row = CardNode.Row(listOf(badge("Todo"), button("sum"), button("move")))
        val item = item("Issue", row, text("Reason"), badge("Late"))
        val entry = (planOf(card(item)).blocks.single() as CardBlock.Rows).rows.single() as CardRow.Entry
        assertEquals(listOf("Todo", "Late"), entry.facts.map { it.text })
        assertEquals(listOf("sum", "move"), entry.buttons.map { it.name })
        assertEquals(1, entry.body.size)
    }

    @Test
    fun anAccentedItemIsTheHighlightUnlessItIsInAList() {
        val item = CardNode.Item("Focus", tone = Tone.ACCENT)
        assertTrue(planOf(card(item)).blocks.single() is CardBlock.Highlight)
        assertTrue(planOf(card(CardNode.Rows(listOf(item)))).blocks.single() is CardBlock.Rows)
    }

    @Test
    fun aHighlightIsAStatementOnlyWithLargeWords() {
        fun highlight(vararg children: CardNode) =
            planOf(card(CardNode.Item("Focus", tone = Tone.ACCENT, children = children.toList()))).blocks.single()
                as CardBlock.Highlight
        assertFalse(highlight().isStatement)
        assertFalse(highlight(CardNode.Text("On the way", TextRole.BODY, Tone.NEUTRAL)).isStatement)
        assertTrue(highlight(CardNode.Text("Finish the offer", TextRole.LEAD, Tone.NEUTRAL)).isStatement)
    }

    @Test
    fun aRowOfButtonsIsOneLine() {
        fun lines(vararg nodes: CardNode) = planOf(card(*nodes)).blocks.map { (it as CardBlock.Buttons).buttons.size }
        assertEquals(listOf(2), lines(button("a"), button("b")))
        assertEquals(listOf(1, 2, 1), lines(button("a"), CardNode.Row(listOf(button("b"), button("c"))), button("d")))
    }

    @Test
    fun aCardAboutOneThingIsAFeature() {
        val image = CardNode.Image("https://example.org/a.jpg", "Cover", Aspect.SQUARE)
        val part = CardNode.Section("Album", listOf(text("Artist"), button("play")))
        assertTrue(planOf(card(image, part)).isFeature)
        assertTrue(planOf(card(part)).isFeature)
        assertFalse(planOf(card(part, part)).isFeature)
        assertFalse(planOf(card(CardNode.Section("Tasks", listOf(item("One"))))).isFeature)
        assertFalse(planOf(card(part).copy(subtitle = "Today")).isFeature)
    }

    @Test
    fun theFirstCountStandsBesideTheHeading() {
        val count = CardNode.Count("a", "done")
        val other = CardNode.Count("b", "read")
        val plan = planOf(card(CardNode.Section("Tasks", listOf(count, item("One"), other))))
        val part = plan.blocks.single() as CardBlock.Part
        assertEquals(count, part.count)
        assertEquals(CardBlock.Single(other), part.blocks.last())
        assertNull(plan.count)
    }

    @Test
    fun onlyOneButtonHasTheMostWeight() {
        val inItem = item("Row", button("row", Tone.ACCENT))
        assertNull(planOf(card(inItem, button("plain"))).filled)
        assertEquals("first", planOf(card(inItem, button("first", Tone.ACCENT), button("second", Tone.ACCENT))).filled)
        assertEquals("live", planOf(card(button("dead", Tone.ACCENT, null), button("live", Tone.ACCENT))).filled)
    }

    @Test
    fun aFoldKeepsItsNameWhenOneIsAddedAboveIt() {
        fun keys(card: Card) = (planOf(card).blocks.single() as CardBlock.Rows).rows.map { (it as CardRow.Fold).key }
        assertEquals(listOf("Log"), keys(card(fold("Log"))))
        assertEquals(listOf("New", "Log", "Log#1"), keys(card(fold("New"), fold("Log"), fold("Log"))))
    }

    @Test
    fun singleRowsOfAGridJoinInOneColumn() {
        val cells = (planOf(card(CardNode.Grid(listOf(item("1"), item("2"))))).blocks.single() as CardBlock.Cells).cells
        assertEquals(2, cells.size)
        assertEquals(2, (stacked(cells).single() as CardBlock.Rows).rows.size)
    }

    @Test
    fun columnsNeedRoomAndLargeTextNeedsMore() {
        assertEquals(1, phone.columnsFor(3))
        assertEquals(2, CardRoom(700f, 1f).columnsFor(3))
        assertEquals(3, CardRoom(1000f, 1f).columnsFor(5))
        assertEquals(1, CardRoom(700f, 2f).columnsFor(3))
        assertEquals(1, CardRoom(1000f, 1f).columnsFor(1))
        assertEquals(1, CardRoom(0f, 1f).columnsFor(0))
    }

    @Test
    fun aLongMetaGetsItsOwnLine() {
        assertTrue(phone.hasMetaAtEnd("09:30–11:00"))
        assertFalse(phone.hasMetaAtEnd("Offer 2026-031 · 5h"))
        assertFalse(phone.copy(fontScale = 2f).hasMetaAtEnd("09:30–11:00"))
        assertFalse(phone.hasStateAtEnd("High priority"))
        assertTrue(CardRoom(700f, 1f).hasStateAtEnd("High priority"))
    }

    @Test
    fun aChoiceIsOneLineOfButtonsOrTwoOrAMenu() {
        fun CardRoom.sizes(vararg labels: String) = linesOf(options(*labels))?.map { it.size }
        assertEquals(listOf(3), phone.sizes("Cool", "Neutral", "Warm"))
        assertEquals(listOf(1), phone.sizes("Only"))
        assertEquals(listOf(1, 1), phone.copy(fontScale = 1.2f).sizes("On the way there today", "On the way back today"))
        assertEquals(listOf(2, 2), phone.sizes("Candlelight", "Evening film", "Bright day", "Reading corner"))
        assertEquals(listOf(2, 1), phone.sizes("Vegetarian", "Vegetarian", "Everything else"))
        assertNull(phone.sizes("One that is much too long for any line of a phone", "Other"))
        assertNull(phone.sizes("a", "b", "c", "d", "e", "f"))
        assertNull(phone.sizes())
    }

    @Test
    fun theButtonsOfALineAreEquallyWideIfTheirWordsAllowIt() {
        assertEquals(listOf(1f, 1f), phone.sharesOf(options("Window", "Aisle")))
        val (short, long) = phone.sharesOf(options("Any", "Only by the window please"))
        assertTrue(long > short)
    }

    @Test
    fun aSliderHasOnlyValuesTheDaemonTakes() {
        val slider = CardNode.Slider("s", "S", 10, 41, 5, 25, "min", null)
        for (raw in listOf(-5f, 10f, 12.4f, 12.6f, 39f, 41f, 99f)) {
            assertTrue("$raw", slider.accepts(InputValue.Level(slider.nearest(raw))))
        }
        assertEquals(40, slider.nearest(41f))
        assertEquals(0, slider.marks)
        assertEquals(5, slider.copy(max = 40).marks)
        assertEquals(0, slider.copy(min = 0, max = 100, step = 1).marks)
        assertEquals(10, slider.copy(max = 10).nearest(50f))
        assertEquals("25\u00A0min", slider.textOf(25))
        assertEquals("80%", slider.copy(unit = "%").textOf(80))
    }

    @Test
    fun whatSendsAMessageWaitsForTheAnswer() {
        val busy = CardAbilities(isAnswering = true, hasDaemonActions = true)
        val prompt = CardAction.Prompt("Go")
        assertEquals(Access.READY, accessTo(prompt, CardState.LIVE, CardAbilities()))
        assertEquals(Access.BUSY, accessTo(prompt, CardState.LIVE, busy))
        assertEquals(Access.BUSY, accessTo(prompt, CardState.DONE, busy))
        assertEquals(Access.BUSY, accessTo(CardAction.Submit("Go"), CardState.LIVE, busy))
        assertEquals(Access.READY, accessTo(CardAction.Host("a"), CardState.LIVE, busy))
        val sending = CardAction.Host("a", sends = true)
        assertEquals(Access.BUSY, accessTo(sending, CardState.LIVE, busy))
        assertEquals(Access.READY, accessTo(sending, CardState.LIVE, busy.copy(isAnswering = false)))
        assertEquals(Access.LATER, accessTo(sending, CardState.LIVE, CardAbilities(isAnswering = true)))
        assertEquals(Access.READY, accessTo(CardAction.Compose("Go", null), CardState.LIVE, busy))
        val nowhere = busy.copy(canCompose = false)
        assertEquals(Access.BUSY, accessTo(CardAction.Compose("Go", null), CardState.LIVE, nowhere))
        assertEquals(Access.LATER, accessTo(CardAction.Host("a"), CardState.LIVE, CardAbilities()))
        assertEquals(Access.LATER, accessTo(CardAction.Submit("Go"), CardState.LIVE, CardAbilities()))
    }

    @Test
    fun aReplacedCardOnlyOpensPages() {
        val all = CardAbilities(hasDaemonActions = true)
        val web = CardAction.Url("https://example.org")
        for (state in CardState.entries) {
            assertEquals(Access.READY, accessTo(web, state, all))
            assertEquals(Access.DEAD, accessTo(CardAction.Url("http://example.org"), state, all))
        }
        for (action in listOf(CardAction.Prompt("Go"), CardAction.Host("a"), CardAction.Unknown, null)) {
            assertEquals(Access.GONE, accessTo(action, CardState.REPLACED, all))
        }
        assertEquals(Access.READY, accessTo(CardAction.Prompt("Go"), CardState.DONE, all))
        assertEquals(Access.GONE, accessTo(null, CardState.DONE, all))
        assertEquals(Access.DEAD, accessTo(CardAction.Unknown, CardState.LIVE, all))
    }

    @Test
    fun aDoneCardSaysSoBesideANewerOne() {
        assertEquals(CardState.DONE, shownStateOf(isActive = false, isReplaced = true))
        assertEquals(CardState.DONE, shownStateOf(isActive = false, isReplaced = false))
        assertEquals(CardState.REPLACED, shownStateOf(isActive = true, isReplaced = true))
        assertEquals(CardState.LIVE, shownStateOf(isActive = true, isReplaced = false))
        // The daemon refuses whatever its buttons would ask for.
        val state = stateOf(isActive = false, isReplaced = true)
        assertEquals(Access.GONE, accessTo(CardAction.Prompt("Go"), state, CardAbilities(hasDaemonActions = true)))
    }

    @Test
    fun anInputCanBeChangedWhenItsActionCanRun() {
        val held = CardNode.Toggle("a", "A", true, null)
        val asking = held.copy(action = CardAction.Prompt("Go"))
        val field = CardNode.Field("f", "F", null, CardAction.Prompt("Go"))
        val busy = CardAbilities(isAnswering = true)
        assertTrue(canChange(held, CardState.LIVE, busy))
        assertFalse(canChange(held, CardState.DONE, CardAbilities()))
        assertFalse(canChange(asking, CardState.LIVE, busy))
        assertTrue(canChange(field, CardState.LIVE, busy))
        assertFalse(canChange(field.copy(action = CardAction.Host("a")), CardState.LIVE, busy))
    }
}
