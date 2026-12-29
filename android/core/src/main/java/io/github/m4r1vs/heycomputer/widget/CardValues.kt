package io.github.m4r1vs.heycomputer.widget

import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull

/** What an input holds. The rules here are those of `src/widget/values.rs`, held to by the shared fixtures. */
sealed interface InputValue {
    data class Tick(val isOn: Boolean) : InputValue

    data class Level(val level: Long) : InputValue

    /** What a field holds, or the value of the chosen option. */
    data class Text(val text: String) : InputValue {
        // Somebody typed it, so it must not get into a log by way of the object that holds it.
        override fun toString() = "Text(${text.length} characters)"
    }

    fun toJson(): JsonPrimitive = when (this) {
        is Tick -> JsonPrimitive(isOn)
        is Level -> JsonPrimitive(level)
        is Text -> JsonPrimitive(text)
    }

    companion object {
        fun of(raw: JsonElement): InputValue? {
            val value = raw as? JsonPrimitive ?: return null
            if (value.isString) return Text(value.content)
            return value.booleanOrNull?.let(::Tick) ?: value.content.toLongOrNull()?.let(::Level)
        }
    }
}

/**
 * What the element holds as the card shows it, or null if it is no input. A choice with nothing chosen
 * is one, but holds nothing. What the card gives an input that this cannot hold is brought into its range, since
 * the daemon would refuse it.
 */
fun CardNode.initialValue(): InputValue? = when (this) {
    is CardNode.Item -> if (name != null) checked?.let(InputValue::Tick) else null
    is CardNode.Toggle -> InputValue.Tick(checked)
    is CardNode.Slider -> InputValue.Level(nearest(value))
    is CardNode.Stepper -> InputValue.Level(nearest(value))
    is CardNode.Choice -> value?.takeIf { it in options.map(CardNode.Option::value) }?.let(InputValue::Text)
    is CardNode.Field -> InputValue.Text(fieldText(value.orEmpty()))
    else -> null
}

/** The nearest level the slider can have. */
fun CardNode.Slider.nearest(level: Long): Long {
    if (max <= min) return min
    val steps = step.coerceAtLeast(1)
    val above = level.coerceIn(min, max) - min
    return min + ((above + steps / 2) / steps).coerceAtMost((max - min) / steps) * steps
}

fun CardNode.Slider.textOf(level: Long): String = when (unit) {
    null, "" -> "$level"
    "%" -> "$level%"
    else -> "$level\u00A0$unit"
}

/** The nearest number the stepper can have. */
fun CardNode.Stepper.nearest(level: Long): Long = if (max <= min) min else level.coerceIn(min, max)

/** What it shows at [level]. The daemon has worded it: a number and its unit, in the language of the card. */
fun CardNode.Stepper.textOf(level: Long): String = texts.at(level - min) ?: "$level"

private fun List<String>.at(index: Long): String? = getOrNull(index.coerceIn(-1L, size.toLong()).toInt())

/** How much of an item there is, with its unit if it has one. */
data class Amount(val number: String, val unit: String?)

/** The [stepper] is the one it goes by, which stands at [level]. */
fun Portion.at(stepper: CardNode.Stepper?, level: Long): Amount? {
    val index = if (of == null || stepper == null) 0L else level - stepper.min
    return amounts.at(index)?.let { Amount(it, units.at(index)?.ifEmpty { null }) }
}

/** What every input of the card holds before anything is touched, by the name of the input. */
fun Card.initialValues(): Map<String, InputValue> = buildMap {
    walk { node ->
        if (node is CardNode.Control) {
            val name = node.name
            val value = node.initialValue()
            if (name != null && value != null) put(name, value)
        }
    }
}

/**
 * Whether the daemon would take [value] for this input of an active card. It refuses what the card does not offer
 * and changes nothing about it, so a value from before a change of the card has to be looked at again.
 */
fun CardNode.accepts(value: InputValue): Boolean = when (this) {
    is CardNode.Item -> name != null && checked != null && value is InputValue.Tick
    is CardNode.Toggle -> value is InputValue.Tick
    is CardNode.Slider ->
        value is InputValue.Level && value.level in min..max && (step == 0L || (value.level - min) % step == 0L)
    is CardNode.Stepper -> value is InputValue.Level && value.level in min..max
    is CardNode.Choice -> value is InputValue.Text && options.any { it.value == value.text }
    is CardNode.Field -> value is InputValue.Text && isFieldText(value.text)
    else -> false
}

/** In characters as Rust counts them, where one outside the basic plane is one. */
const val MAX_FIELD_CHARACTERS = 2_000

/** What of [typed] a field can hold: one line, and no more than the daemon takes. */
fun fieldText(typed: String): String {
    val line = typed.map { if (isNoFieldCharacter(it)) ' ' else it }.joinToString("")
    if (line.codePointCount(0, line.length) <= MAX_FIELD_CHARACTERS) return line
    return line.substring(0, line.offsetByCodePoints(0, MAX_FIELD_CHARACTERS))
}

private fun isNoFieldCharacter(it: Char) = it.isISOControl() || it == '\u2028' || it == '\u2029'

/** A field is one line, because what it holds may be written into a file as one. */
private fun isFieldText(text: String): Boolean =
    text.codePointCount(0, text.length) <= MAX_FIELD_CHARACTERS &&
        text.none(::isNoFieldCharacter)

/**
 * `<ticked>/<all> <label>` when the inputs hold [values]. Counted is what can be ticked and whose name has
 * the `of` of [count] as its first segment. An input without a value holds what the card shows.
 */
fun Card.countText(count: CardNode.Count, values: Map<String, InputValue>): String {
    var ticked = 0
    var all = 0
    walk { node ->
        val shown = node.initialValue() as? InputValue.Tick ?: return@walk
        val name = (node as? CardNode.Control)?.name ?: return@walk
        if (name.substringBefore('.') != count.of) return@walk
        all++
        if ((values[name] as? InputValue.Tick ?: shown).isOn) ticked++
    }
    return "$ticked/$all ${count.label}"
}

/**
 * All that this input and what is in it tell the reader, but not what it holds. What was ticked beside other words
 * is no answer to these.
 */
fun CardNode.words(): String = buildList {
    fun add(node: CardNode) {
        addAll(
            when (node) {
                is CardNode.Item -> listOf(node.title, node.subtitle, node.meta)
                is CardNode.Toggle -> listOf(node.label)
                is CardNode.Slider -> listOf(node.label, node.unit)
                is CardNode.Stepper -> listOf(node.label) + node.texts
                is CardNode.Choice -> listOf(node.label)
                is CardNode.Option -> listOf(node.label)
                is CardNode.Field -> listOf(node.label)
                is CardNode.Button -> listOf(node.label)
                is CardNode.Text -> listOf(node.text)
                is CardNode.Badge -> listOf(node.text)
                is CardNode.Section -> listOf(node.title)
                is CardNode.Disclosure -> listOf(node.title)
                is CardNode.Progress -> listOf(node.label)
                is CardNode.Image -> listOf(node.alt)
                is CardNode.Count -> listOf(node.label)
                is CardNode.Code -> node.lines.map { line -> line.joinToString("") { it.text } }
                is CardNode.Diff -> node.lines.map { line -> "${line.op}" + line.runs.joinToString("") { it.text } }
                is CardNode.Cover -> with(node.cover) { listOf(over, overNote, figure, title, note) }
                is CardNode.Course -> node.points.map { it.label }
                is CardNode.Agenda -> node.entries.flatMap { listOf(it.at, it.title, it.subtitle) }
                is CardNode.People -> node.groups.flatMap { group -> listOf(group.label) + group.people.map { it.name } }
                is CardNode.Row, is CardNode.Rows, is CardNode.Grid, is CardNode.Split, is CardNode.Pages,
                is CardNode.Unknown, CardNode.Divider,
                -> emptyList()
            },
        )
        node.children.forEach(::add)
    }
    add(this@words)
}.joinToString("\n") { it.orEmpty() }

/** A line for each input that holds something else in [values] than the card came with, in the order of the card. */
fun Card.changes(values: Map<String, InputValue>): List<String> = buildList {
    walk { node ->
        val value = values[(node as? CardNode.Control)?.name] ?: return@walk
        if (value != node.initialValue()) node.changeText(value)?.let(::add)
    }
}

/**
 * How a message says that this input holds [value]. Null for one with an action: that has done it already, or has a
 * button for it.
 */
fun CardNode.changeText(value: InputValue): String? {
    if ((this as? CardNode.Control)?.action != null) return null
    val line = when (this) {
        is CardNode.Item -> tickLine(title, value)
        is CardNode.Toggle -> tickLine(label, value)
        is CardNode.Slider -> (value as? InputValue.Level)?.let { "$label: ${textOf(it.level)}" }
        is CardNode.Stepper -> (value as? InputValue.Level)?.let { "$label: ${textOf(it.level)}" }
        is CardNode.Choice -> options.firstOrNull { InputValue.Text(it.value) == value }?.let { "$label: ${it.label}" }
        is CardNode.Field -> (value as? InputValue.Text)?.let { "$label: ${it.text}" }
        else -> null
    }
    // Always one line, or it could not be found again in a message.
    return line?.replace(SPACE, " ")?.trim()
}

/** Java and Android do not agree on whether `\s` is a space that does not break as well. */
private val SPACE = Regex("[\\s\\p{Z}]+")

private fun tickLine(title: String, value: InputValue): String? =
    (value as? InputValue.Tick)?.let { if (it.isOn) "✓ $title" else "✗ $title" }

/** What a `compose` with [text] puts into the composer. The reader sees what was changed, and can edit it. */
fun Card.composed(text: String, values: Map<String, InputValue>, heading: String): String =
    withChanges(text, changes(values), heading)

/** [text] with the lines [changes] below it. */
fun withChanges(text: String, changes: List<String>, heading: String): String {
    if (changes.isEmpty()) return text
    val lines = (listOf(heading) + changes).joinToString("\n")
    return if (text.isBlank()) lines else "$text\n\n$lines"
}
