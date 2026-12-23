package io.github.m4r1vs.heycomputer.markdown

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.test.currentTime
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class MarkdownParsingTest {
    @Test
    fun aStreamIsParsedAtIntervalsAndToItsEnd() = runTest {
        val parsedAt = mutableListOf<Long>()
        val results = flow {
            for (length in 1..100) {
                emit("x".repeat(length))
                delay(10)
            }
        }.parsedAtMostEvery({ 80 }) {
            parsedAt += currentTime
            MarkdownDocument(emptyList())
        }.toList()

        assertTrue(parsedAt.zipWithNext().all { (first, second) -> second - first >= 80 })
        assertTrue(parsedAt.size in 12..14)
        assertEquals("x".repeat(100), results.last().source)
    }

    @Test
    fun aFinishedAnswerDoesNotWait() = runTest {
        flow { repeat(3) { emit("text $it"); delay(1) } }
            .parsedAtMostEvery({ 0 }) { MarkdownDocument(emptyList()) }
            .toList()
            .let { assertEquals(listOf("text 0", "text 1", "text 2"), it.map(ParsedMarkdown::source)) }
        assertEquals(3, currentTime)
    }

    @Test
    fun textThatCannotBeParsedIsKept() = runTest {
        val result = flow { emit("*text*") }.parsedAtMostEvery({ 0 }) { null }.toList().single()
        assertEquals("*text*", result.source)
        assertNull(result.document)
    }

    @Test
    fun plainTextFallsBackToTheSource() {
        assertEquals("bold", plainTextOrSource("**bold**") { "bold" })
        assertEquals("**bold**", plainTextOrSource("**bold**") { null })
        assertEquals("![](x)", plainTextOrSource("![](x)") { " " })
    }

    @Test
    fun onlyWebAndMailAddressesOpen() {
        for (url in listOf("http://a.example", "HTTPS://a.example/b?c", "mailto:a@b.example")) {
            assertTrue(url, isOpenableUrl(url))
        }
        for (url in listOf(
            "intent://scan/#Intent;scheme=zxing;end", "javascript:alert(1)", "file:///etc/hosts",
            "content://sms", "tel:112", "data:text/html,x", "//a.example", "/path", "#anchor", "",
            " https://a.example",
        )) {
            assertFalse(url, isOpenableUrl(url))
        }
    }

    @Test
    fun imagesAreLoadedOverHttpsOnly() {
        assertEquals("a.example", imageAddress("https://a.example/b.png")?.host)
        for (url in listOf("http://a.example/b.png", "file:///b.png", "data:image/png;base64,", "b.png")) {
            assertNull(url, imageAddress(url))
        }
    }

    @Test
    fun largeImagesAreMadeSmaller() {
        assertEquals(1, imageSampleSize(1, 1))
        assertEquals(1, imageSampleSize(2000, 2000))
        assertEquals(2, imageSampleSize(4000, 4000))
        assertEquals(2, imageSampleSize(100, 4097))
        assertTrue(4_000_000 / imageSampleSize(1, 4_000_000) <= 4096)
        assertTrue(100_000 / imageSampleSize(100_000, 100_000) <= 2000)
    }

    @Test
    fun aCopyHoldsNoLayoutCharacters() {
        assertEquals("run ls -l now", withoutLayoutCharacters("run ${PAD}ls -l$PAD now"))
        assertEquals("a hyphenated well-known", withoutLayoutCharacters("a hyphen${LAYOUT_HYPHEN}ated well-known"))
    }
}
