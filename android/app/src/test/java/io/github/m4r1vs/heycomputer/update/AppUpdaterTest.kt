package io.github.m4r1vs.heycomputer.update

import io.github.m4r1vs.heycomputer.data.EnrollmentState
import java.io.File
import java.net.Proxy
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import okhttp3.OkHttpClient
import okio.Buffer
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class AppUpdaterTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val server = MockWebServer()
    private val oldApk = ByteArray(200_000) { 1 }
    private val newApk = ByteArray(300_000) { (it % 251).toByte() }
    private val platform = FakePlatform()
    private val downloads by lazy { File(folder.root, "update") }
    private val enrollment by lazy {
        MutableStateFlow(
            EnrollmentState(
                dashboardBaseUrl = server.url("/").toString().trimEnd('/'),
                apiBaseUrl = "https://api.example.com",
                activeKeyAlias = "key",
                certPem = "cert",
            ),
        )
    }
    private val updater by lazy {
        AppUpdater(
            enrollment = enrollment,
            server = UpdateServer(OkHttpClient.Builder().proxy(Proxy.NO_PROXY).build()),
            platform = platform,
            downloads = downloads,
        )
    }

    private var hashResponse = MockResponse(body = "${hash(newApk)}\n")
    private var published = newApk
    private var apkRequests = 0

    @Before
    fun setUp() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse = when (request.url.encodedPath) {
                "/pair/hey-computer.apk.sha256" -> hashResponse
                "/pair/hey-computer.apk" -> {
                    apkRequests++
                    MockResponse.Builder().body(Buffer().write(published)).build()
                }
                else -> MockResponse(code = 404)
            }
        }
        server.start()
    }

    @After
    fun tearDown() = server.close()

    @Test
    fun `installs exactly the published build`() = runBlocking {
        assertFalse(updater.run(UpdateTrigger.CONNECTED))

        assertArrayEquals(newApk, platform.installed.single())
        assertEquals(UpdateStatus.Installing, updater.status.value)
    }

    @Test
    fun `leaves the published build alone when it is installed`() = runBlocking {
        platform.installedApk = newApk
        downloads.mkdirs()
        File(downloads, "${hash(newApk)}.apk").writeBytes(newApk)

        assertFalse(updater.run(UpdateTrigger.DAILY))

        assertEquals(UpdateStatus.UpToDate, updater.status.value)
        assertEquals(0, apkRequests)
        assertFalse(downloads.exists())
        assertEquals(1, platform.withdrawals)
    }

    @Test
    fun `waits until the phone is idle and downloads only once`() = runBlocking {
        platform.idle = false
        assertTrue(updater.run(UpdateTrigger.CONNECTED))
        assertEquals(UpdateStatus.Waiting, updater.status.value)
        assertTrue(platform.installed.isEmpty())

        platform.idle = true
        assertFalse(updater.run(UpdateTrigger.CONNECTED))
        assertEquals(1, platform.installed.size)
        assertEquals(1, apkRequests)
    }

    @Test
    fun `the button in Setup does not wait and ignores the switch`() = runBlocking {
        platform.idle = false
        enrollment.value = enrollment.value.copy(autoUpdateEnabled = false)

        assertFalse(updater.run(UpdateTrigger.DAILY))
        assertTrue(platform.installed.isEmpty())
        assertEquals(0, server.requestCount)

        assertFalse(updater.run(UpdateTrigger.USER))
        assertEquals(1, platform.installed.size)
        assertTrue(updater.isUserWaiting)
    }

    @Test
    fun `a phone that is not enrolled asks no server`() = runBlocking {
        enrollment.value = enrollment.value.copy(revoked = true)
        assertFalse(updater.run(UpdateTrigger.USER))
        assertEquals(0, server.requestCount)
    }

    @Test
    fun `does not install a download with another hash`() = runBlocking {
        published = oldApk
        assertTrue(updater.run(UpdateTrigger.CONNECTED))

        assertTrue(updater.status.value is UpdateStatus.Failed)
        assertTrue(platform.installed.isEmpty())
        assertEquals(emptyList<String>(), downloads.list().orEmpty().toList())
    }

    @Test
    fun `replaces a damaged download and forgets older ones`() = runBlocking {
        downloads.mkdirs()
        File(downloads, "${hash(newApk)}.apk").writeBytes(oldApk)
        File(downloads, "${hash(oldApk)}.apk").writeBytes(oldApk)

        updater.run(UpdateTrigger.CONNECTED)

        assertArrayEquals(newApk, platform.installed.single())
        assertEquals(listOf("${hash(newApk)}.apk"), downloads.list().orEmpty().toList())
    }

    @Test
    fun `a server without published app is no error`() = runBlocking {
        for (response in listOf(MockResponse(code = 404), MockResponse(body = "<!doctype html><html>".repeat(100)))) {
            hashResponse = response
            assertFalse(updater.run(UpdateTrigger.CONNECTED))
            assertEquals(UpdateStatus.NotOffered, updater.status.value)
        }
    }

    @Test
    fun `tries again after a server error`() = runBlocking {
        hashResponse = MockResponse(code = 502)
        assertTrue(updater.run(UpdateTrigger.CONNECTED))
        assertTrue(updater.status.value is UpdateStatus.Failed)
    }

    @Test
    fun `downloads nothing that it may not install`() = runBlocking {
        platform.allowed = false
        assertFalse(updater.run(UpdateTrigger.CONNECTED))
        assertEquals(UpdateStatus.NotAllowed, updater.status.value)
        assertEquals(0, apkRequests)
    }

    @Test
    fun `asks about a build again once a day and not at every reconnect`() = runBlocking {
        updater.run(UpdateTrigger.CONNECTED)
        updater.onNotInstalled(sessionId = 1, message = null)

        updater.run(UpdateTrigger.CONNECTED)
        assertEquals(1, platform.installed.size)
        assertEquals(UpdateStatus.NeedsConfirmation, updater.status.value)

        updater.run(UpdateTrigger.DAILY)
        assertEquals(2, platform.installed.size)

        updater.onNotInstalled(sessionId = 2, message = "refused")
        published = ByteArray(1000) { 3 }
        hashResponse = MockResponse(body = hash(published))
        updater.run(UpdateTrigger.CONNECTED)
        assertEquals(3, platform.installed.size)
    }

    @Test
    fun `the end of a replaced installation is not that of the new one`() = runBlocking {
        updater.run(UpdateTrigger.DAILY)
        assertTrue(updater.onNotInstalled(sessionId = 1, message = null))
        updater.run(UpdateTrigger.DAILY)

        assertFalse(updater.onNotInstalled(sessionId = 1, message = "aborted"))
        assertEquals(UpdateStatus.Installing, updater.status.value)
    }

    private inner class FakePlatform : UpdatePlatform {
        var installedApk = oldApk
        var allowed = true
        var idle = true
        val installed = mutableListOf<ByteArray>()
        var withdrawals = 0

        override suspend fun installedHash() = hash(installedApk)
        override fun canInstall() = allowed
        override fun isIdle() = idle
        override suspend fun install(apk: File) {
            installed += apk.readBytes()
        }

        override fun isCurrent(sessionId: Int) = sessionId == installed.size

        override suspend fun withdraw() {
            withdrawals++
        }
    }

    private fun hash(bytes: ByteArray) = UpdateServer.sha256(bytes.inputStream())
}
