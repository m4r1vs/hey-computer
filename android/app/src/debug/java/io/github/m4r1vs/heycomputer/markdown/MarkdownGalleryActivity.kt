package io.github.m4r1vs.heycomputer.markdown

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme
import java.io.File
import kotlinx.coroutines.delay

/**
 * Shows `files/gallery.md`, or the tree in `files/gallery.json` if there is one, as the Mac viewer
 * shows a document: for screenshots to compare. Extras: `dark` and `stream` (boolean), `scroll`
 * (pixels). `stream` plays the text in small pieces, with one reset.
 *
 *     adb root
 *     adb shell am start -S -n io.github.m4r1vs.heycomputer/.markdown.MarkdownGalleryActivity \
 *         --ez dark true --ei scroll 2000
 */
class MarkdownGalleryActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        val tree = read("gallery.json")?.let(MarkdownDocument::decode)
        val text = read("gallery.md").orEmpty()
        val isDark = intent.getBooleanExtra("dark", false)
        val stream = intent.getBooleanExtra("stream", false)
        val scroll = intent.getIntExtra("scroll", 0)
        setContent {
            HeyComputerTheme(darkTheme = isDark) {
                Gallery(tree, text, rememberMarkdownTheme(isDark), stream, scroll)
            }
        }
    }

    private fun read(name: String): String? = File(filesDir, name).takeIf { it.isFile }?.readText()
}

@Composable
private fun Gallery(tree: MarkdownDocument?, text: String, theme: MarkdownTheme, stream: Boolean, scroll: Int) {
    val scrollState = rememberScrollState()
    LaunchedEffect(scrollState.maxValue) { scrollState.scrollTo(scroll) }
    Box(
        Modifier
            .fillMaxSize()
            .background(theme.page)
            .systemBarsPadding()
            .verticalScroll(scrollState)
            .padding(horizontal = 20.dp),
    ) {
        when {
            tree != null -> MarkdownTree(tree, theme, Modifier.fillMaxWidth())
            stream -> StreamedMarkdown(text, theme)
            else -> AssistantMarkdown(
                text, streaming = false, Modifier.fillMaxWidth(), theme, selectable = true,
            )
        }
    }
}

@Composable
private fun StreamedMarkdown(text: String, theme: MarkdownTheme) {
    var shown by remember { mutableStateOf("") }
    var streaming by remember { mutableStateOf(true) }
    LaunchedEffect(text) {
        suspend fun play(end: Int) {
            for (length in 0..end step 7) {
                shown = text.take(length)
                delay(16)
            }
        }
        play(text.length / 4)
        play(text.length)
        shown = text
        streaming = false
    }
    AssistantMarkdown(shown, streaming, Modifier.fillMaxWidth(), theme, selectable = true)
}
