package io.github.m4r1vs.heycomputer.net

import io.github.m4r1vs.heycomputer.wire.Request
import java.net.Proxy
import java.security.GeneralSecurityException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.OkHttpClient
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test

class WidgetPicturesTest {
    private val server = MockWebServer()
    private val client = OkHttpClient.Builder().proxy(Proxy.NO_PROXY).readTimeout(0, TimeUnit.MILLISECONDS).build()
    private val request = Request.WidgetPicture(7L, "recipe", "9f2c", etag = "e1")

    @Before
    fun setUp() = server.start()

    @After
    fun tearDown() = server.close()

    private fun ask() = runBlocking { WidgetPictures().ask(server.url("/").toString(), { client }, request) }

    @Test
    fun theCardIsNamedAndThePhotoComes() {
        server.enqueue(MockResponse(body = """{"type":"widget_picture","outcome":"sent","etag":"e2","mime":"image/png","data_base64":"c291cA=="}"""))
        val reply = ask()!!
        assertEquals(listOf("sent", "e2", "image/png", "c291cA=="), listOf(reply.outcome, reply.etag, reply.mime, reply.dataBase64))
        assertFalse("not for a log", "c291cA" in "$reply")
        val sent = server.takeRequest()
        assertEquals("POST /v1/rpc", "${sent.method} ${sent.url.encodedPath}")
        assertEquals(
            Json.parseToJsonElement("""{"type":"widget_picture","turn_id":7,"widget_id":"recipe","rev":"9f2c","etag":"e1"}"""),
            Json.parseToJsonElement(sent.body!!.utf8()),
        )
    }

    @Test
    fun whateverElseComesIsNoAnswer() {
        val others = listOf(
            MockResponse(code = 400, body = """{"type":"error","message":"invalid request JSON"}"""),
            MockResponse(code = 403, body = "revoked"),
            MockResponse(body = """{"type":"error","message":"not now"}"""),
            MockResponse(body = "<html>"),
            MockResponse(body = "[]"),
            MockResponse(body = "x".repeat(15 * 1024 * 1024 + 1)),
        )
        for (other in others) {
            server.enqueue(other)
            assertNull("${other.code}", ask())
        }
        server.close()
        assertNull("no server", ask())
    }

    @Test
    fun withoutAKeyThereIsNoPhoto() = runBlocking {
        for (reason in listOf(IllegalStateException("no key"), GeneralSecurityException("no key"))) {
            assertNull(WidgetPictures().ask(server.url("/").toString(), { throw reason }, request))
        }
        assertEquals(0, server.requestCount)
    }

    @Test
    fun aDeadLineIsGivenUp() = runBlocking {
        server.enqueue(MockResponse.Builder().body("{}").headersDelay(30, TimeUnit.SECONDS).build())
        withTimeout(10_000) {
            assertNull(WidgetPictures(silenceMs = 200).ask(server.url("/").toString(), { client }, request))
        }
    }

    @Test
    fun whoIsGoneDoesNotWaitForIt() = runBlocking {
        server.enqueue(MockResponse.Builder().body("{}").headersDelay(30, TimeUnit.SECONDS).build())
        val job = launch(Dispatchers.Default) { WidgetPictures().ask(server.url("/").toString(), { client }, request) }
        server.takeRequest()
        withTimeout(5_000) { job.cancelAndJoin() }
    }
}
