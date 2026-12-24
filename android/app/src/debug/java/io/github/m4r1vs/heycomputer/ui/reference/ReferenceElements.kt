package io.github.m4r1vs.heycomputer.ui.reference

import android.view.View
import android.view.ViewGroup
import android.view.inspector.WindowInspector
import androidx.activity.ComponentActivity
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.AnnotatedString
import androidx.lifecycle.lifecycleScope
import java.io.File
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

/**
 * Brings the view into the state the extras ask for, then writes where its elements are to
 * `files/reference.json`, whose appearance says that the view is ready.
 *
 * - `tap`: texts or content descriptions to tap in turn, separated by `|`.
 * - `type`: what to type into the last text field.
 * - `to_top`: whether to scroll the list to its top.
 * - `settle`: milliseconds to wait before and after all of that.
 */
internal fun ComponentActivity.prepare() {
    val out = File(filesDir, "reference.json").apply { delete() }
    val settle = intent.getIntExtra("settle", 700).toLong()
    lifecycleScope.launch {
        delay(settle)
        for (label in intent.getStringExtra("tap").orEmpty().split('|').filter(String::isNotEmpty)) {
            val node = nodes().first { it.matches(label) }
            val target = generateSequence(node) { it.parent }.first { SemanticsActions.OnClick in it.config }
            target.config[SemanticsActions.OnClick].action?.invoke()
            delay(TAP_MS)
        }
        intent.getStringExtra("type")?.let { text ->
            val field = nodes().last { SemanticsActions.SetText in it.config }
            field.config[SemanticsActions.SetText].action?.invoke(AnnotatedString(text))
        }
        if (intent.getBooleanExtra("to_top", false)) {
            val list = nodes().first { SemanticsActions.ScrollToIndex in it.config }
            list.config[SemanticsActions.ScrollToIndex].action?.invoke(0)
        }
        delay(settle)
        val partial = File(filesDir, "reference.json.part")
        partial.writeText(JSONArray(nodes().map(SemanticsNode::toJson)).toString())
        partial.renameTo(out)
    }
}

private const val TAP_MS = 350L

private fun nodes(): List<SemanticsNode> =
    WindowInspector.getGlobalWindowViews().flatMap(::roots).flatMap { root ->
        fun walk(node: SemanticsNode): List<SemanticsNode> = listOf(node) + node.children.flatMap(::walk)
        walk(root.semanticsOwner.unmergedRootSemanticsNode)
    }

private fun roots(view: View): List<RootForTest> = when (view) {
    is RootForTest -> listOf(view)
    is ViewGroup -> (0 until view.childCount).flatMap { roots(view.getChildAt(it)) }
    else -> emptyList()
}

private val SemanticsNode.text: String
    get() = (config.getOrNull(SemanticsProperties.Text).orEmpty() +
        listOfNotNull(config.getOrNull(SemanticsProperties.EditableText))).joinToString("\n")

private val SemanticsNode.description: String
    get() = config.getOrNull(SemanticsProperties.ContentDescription).orEmpty().joinToString("\n")

private fun SemanticsNode.matches(label: String) = text == label || description == label

private fun SemanticsNode.toJson(): JSONObject {
    val at = positionOnScreen
    return JSONObject()
        .put("id", id)
        .put("parent", parent?.id ?: -1)
        .put("text", text)
        .put("desc", description)
        .put("role", config.getOrNull(SemanticsProperties.Role)?.toString().orEmpty())
        .put("click", SemanticsActions.OnClick in config)
        .put("progress", SemanticsProperties.ProgressBarRangeInfo in config)
        .put("edit", SemanticsActions.SetText in config)
        .put("rect", JSONArray(listOf(at.x, at.y, size.width, size.height)))
}
