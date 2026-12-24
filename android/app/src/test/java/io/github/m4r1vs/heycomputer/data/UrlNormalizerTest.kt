package io.github.m4r1vs.heycomputer.data

import org.junit.Assert.assertEquals
import org.junit.Test

class UrlNormalizerTest {
    @Test
    fun derivesTheApiUrlFromTheDashboard() {
        assertEquals("https://api.hc.example.com", UrlNormalizer.suggestApiUrl("https://hc.example.com/"))
        assertEquals("https://api.hc.example.com:8443", UrlNormalizer.suggestApiUrl("https://hc.example.com:8443"))
    }

    @Test
    fun namesAServerByHostAndPort() {
        assertEquals("hc.example.com", UrlNormalizer.serverName("https://hc.example.com"))
        assertEquals("hc.example.com:8443", UrlNormalizer.serverName("https://hc.example.com:8443/base"))
        assertEquals("", UrlNormalizer.serverName(""))
    }
}
