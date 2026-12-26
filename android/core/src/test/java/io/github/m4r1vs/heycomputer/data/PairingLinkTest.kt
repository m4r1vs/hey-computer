package io.github.m4r1vs.heycomputer.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class PairingLinkTest {
    private val token = "abcDEF012345_-abcDEF012345_-abcDEF012345_-a"

    private fun dashboardOf(text: String): String? = PairingLink.parse(text)?.dashboardUrl

    private fun assertRejected(vararg texts: String) {
        for (text in texts) assertNull(text, PairingLink.parse(text))
    }

    @Test
    fun acceptsThePairingLinkOfAnyHost() {
        val link = PairingLink.parse("https://hc.example.com/pair#t=$token")!!
        assertEquals("https://hc.example.com", link.dashboardUrl)
        assertEquals(token, link.token)
        assertEquals("https://other.example.net", dashboardOf("https://other.example.net/pair#t=$token"))
        assertEquals("https://192.0.2.7", dashboardOf("https://192.0.2.7/pair#t=$token"))
    }

    @Test
    fun keepsAPortUnlessItIsTheDefault() {
        assertEquals("https://hc.example.com:8443", dashboardOf("https://hc.example.com:8443/pair#t=$token"))
        assertEquals("https://hc.example.com", dashboardOf("https://hc.example.com:443/pair#t=$token"))
        assertRejected(
            "https://hc.example.com:0/pair#t=$token",
            "https://hc.example.com:65536/pair#t=$token",
            "https://hc.example.com:x/pair#t=$token",
        )
    }

    @Test
    fun lowersTheHostAndTakesInternationalNamesOnlyAsPunycode() {
        assertEquals("https://hc.example.com", dashboardOf("HTTPS://HC.Example.COM/pair#t=$token"))
        assertEquals("https://xn--bcher-kva.example", dashboardOf("https://xn--bcher-kva.example/pair#t=$token"))
        // The second one is a Cyrillic letter that looks like the Latin one.
        assertRejected("https://bücher.example/pair#t=$token", "https://hc.ex\u0430mple.com/pair#t=$token")
    }

    @Test
    fun rejectsOtherSchemesAndForms() {
        assertRejected(
            "",
            token,
            "http://hc.example.com/pair#t=$token",
            "heycomputer://pair#t=$token",
            "intent://hc.example.com/pair#t=$token",
            "javascript:alert(1)#t=$token",
            "//hc.example.com/pair#t=$token",
            "https:///pair#t=$token",
            """{"server":"https://hc.example.com","token":"$token"}""",
            " https://hc.example.com/pair#t=$token",
        )
    }

    @Test
    fun rejectsUserInfoAndQuery() {
        assertRejected(
            "https://hc.example.com@evil.example/pair#t=$token",
            "https://user:secret@hc.example.com/pair#t=$token",
            "https://@hc.example.com/pair#t=$token",
            "https://hc.example.com\\@evil.example/pair#t=$token",
            "https://hc.example.com/pair?t=$token",
            "https://hc.example.com/pair?#t=$token",
            "https://hc.example.com/pair?x=1#t=$token",
        )
    }

    @Test
    fun rejectsEveryOtherPath() {
        assertRejected(
            "https://hc.example.com#t=$token",
            "https://hc.example.com/#t=$token",
            "https://hc.example.com/pair/#t=$token",
            "https://hc.example.com//pair#t=$token",
            "https://hc.example.com/x/../pair#t=$token",
            "https://hc.example.com/%70air#t=$token",
            "https://hc.example.com/PAIR#t=$token",
            "https://hc.example.com/pair.html#t=$token",
        )
    }

    @Test
    fun rejectsAMissingRepeatedOrMalformedToken() {
        assertRejected(
            "https://hc.example.com/pair",
            "https://hc.example.com/pair#",
            "https://hc.example.com/pair#t=",
            "https://hc.example.com/pair#$token",
            "https://hc.example.com/pair#t=$token&t=$token",
            "https://hc.example.com/pair#t=$token&v=1",
            "https://hc.example.com/pair#v=1&t=$token",
            "https://hc.example.com/pair#t=${"a".repeat(19)}",
            "https://hc.example.com/pair#t=${"a".repeat(129)}",
            "https://hc.example.com/pair#t=$token%41",
            "https://hc.example.com/pair#t=$token.x",
            "https://hc.example.com/pair#t=$token\n",
        )
        assertNotNull(PairingLink.parse("https://hc.example.com/pair#t=${"a".repeat(20)}"))
        assertNotNull(PairingLink.parse("https://hc.example.com/pair#t=${"a".repeat(128)}"))
    }

    @Test
    fun rejectsOversizedInput() {
        val host = List(300) { "aaaa" }.joinToString(".")
        assertRejected("https://$host/pair#t=$token", "x".repeat(1_000_000))
    }

    @Test
    fun doesNotPrintTheToken() {
        val link = PairingLink.parse("https://hc.example.com/pair#t=$token")
        assertFalse(link.toString().contains(token))
    }
}
