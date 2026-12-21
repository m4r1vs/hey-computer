package io.github.m4r1vs.heycomputer.stt

import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class OnDeviceSpeechControllerTest {
    @Test
    fun stripLocaleExtensionsRemovesCelsiusAndPrivateExtensions() {
        assertEquals("en-US", stripLocaleExtensions("en-US-u-mu-celsius"))
        assertEquals("en-GB", stripLocaleExtensions("en_GB_u_mu_celsius"))
        assertEquals("de-DE", stripLocaleExtensions("de-DE-u-fw-mon-mu-celsius"))
        assertEquals("en-US", stripLocaleExtensions("  en-US-x-custom  "))
        assertEquals("", stripLocaleExtensions("   "))
    }

    @Test
    fun defaultSpeechLanguagesAlwaysIncludesEnglishAndGerman() {
        val usCelsius = Locale.forLanguageTag("en-US-u-mu-celsius")
        assertEquals(listOf("en-US", "de-DE"), defaultSpeechLanguages(usCelsius))

        val gbCelsius = Locale.forLanguageTag("en-GB-u-mu-celsius")
        assertEquals(listOf("en-GB", "de-DE"), defaultSpeechLanguages(gbCelsius))

        val german = Locale.forLanguageTag("de-DE")
        assertEquals(listOf("de-DE", "en-US"), defaultSpeechLanguages(german))

        val french = Locale.forLanguageTag("fr-FR")
        assertEquals(listOf("fr-FR", "en-US", "de-DE"), defaultSpeechLanguages(french))
    }

    @Test
    fun parseConfiguredLanguagesCleansDeduplicatesAndFallsBack() {
        val usCelsius = Locale.forLanguageTag("en-US-u-mu-celsius")
        assertEquals(listOf("en-US", "de-DE"), parseConfiguredLanguages("", usCelsius))
        assertEquals(listOf("en-US", "de-DE"), parseConfiguredLanguages("   ", usCelsius))
        assertEquals(
            listOf("de-DE", "en-GB"),
            parseConfiguredLanguages("de_DE-u-mu-celsius, en-GB; DE-DE", usCelsius),
        )
    }

    @Test
    fun resolveLanguageMatchPrefersExactThenPrimarySubtag() {
        val exact = resolveLanguageMatch(
            requestedTag = "de-DE",
            installed = listOf("en-US", "de-DE"),
            supported = listOf("de-DE"),
            pending = emptyList(),
        )
        assertEquals("de-DE", exact.resolvedLanguageTag)
        assertFalse(exact.needsDownload)

        val primaryFallback = resolveLanguageMatch(
            requestedTag = "en-GB",
            installed = listOf("en-US"),
            supported = listOf("en-GB"),
            pending = emptyList(),
        )
        assertEquals("en-US", primaryFallback.resolvedLanguageTag)
        assertFalse(primaryFallback.needsDownload)

        val needsDownload = resolveLanguageMatch(
            requestedTag = "de-DE",
            installed = listOf("en-US"),
            supported = listOf("de-DE"),
            pending = emptyList(),
        )
        assertEquals("de-DE", needsDownload.resolvedLanguageTag)
        assertTrue(needsDownload.needsDownload)
    }
}
