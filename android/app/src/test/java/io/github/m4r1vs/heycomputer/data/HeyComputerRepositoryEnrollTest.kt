package io.github.m4r1vs.heycomputer.data

import io.github.m4r1vs.heycomputer.crypto.GeneratedKeyPair
import io.github.m4r1vs.heycomputer.crypto.MtlsKeyProvider
import io.github.m4r1vs.heycomputer.net.EnrollmentApi
import io.github.m4r1vs.heycomputer.net.HeyComputerWsClient
import io.github.m4r1vs.heycomputer.net.HttpClientProvider
import io.github.m4r1vs.heycomputer.wire.EnrollResponse
import io.github.m4r1vs.heycomputer.wire.Request
import java.net.Proxy
import javax.net.ssl.SSLSocketFactory
import javax.net.ssl.X509TrustManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import okhttp3.OkHttpClient
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class HeyComputerRepositoryEnrollTest {
    private val server = MockWebServer()
    private val httpClient = OkHttpClient.Builder().proxy(Proxy.NO_PROXY).build()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val keys = FakeKeys()
    private val working = EnrollmentState(
        dashboardBaseUrl = "https://old.example.com",
        apiBaseUrl = "https://api.old.example.com",
        deviceId = "dev-old",
        deviceName = "Phone",
        activeKeyAlias = "old-key",
        certPem = "old-cert",
    )

    private var enrollResponse = MockResponse(
        body = """{"device_id":"dev-new","cert_pem":"new-cert","ca_cert_pem":"ca",""" +
            """"ca_fingerprint":"fp","expires_at_ms":99}""",
    )
    private var whoamiResponse = MockResponse(
        body = """{"id":"dev-new","name":"New phone","role":"mobile","online":true,"locked":false,"created_at":1}""",
    )

    @Volatile
    private var onPicture: () -> MockResponse = { MockResponse(code = 404) }

    @Before
    fun setUp() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse = when (request.url.encodedPath) {
                "/api/v1/enroll" -> enrollResponse
                "/v1/whoami" -> whoamiResponse
                "/v1/rpc" -> onPicture()
                else -> MockResponse(code = 404)
            }
        }
        server.start()
    }

    @After
    fun tearDown() {
        scope.cancel()
        server.close()
    }

    private fun repository(store: FakeStore) = HeyComputerRepository(
        applicationScope = scope,
        store = store,
        keyProvider = keys,
        httpClientProvider = object : HttpClientProvider {
            override val plainClient = httpClient
            override fun mtlsClientFor(alias: String, certPem: String) = httpClient
            override fun evictMtlsClient(alias: String) = Unit
        },
        enrollmentApi = EnrollmentApi(httpClient),
        wsClient = HeyComputerWsClient(scope = scope, onRevoked = {}),
    )

    // A loopback address has no `api.` host, so the derived API URL is the mock server's too.
    private fun enroll(store: FakeStore) = runBlocking {
        repository(store).enroll(server.url("/").toString(), apiUrl = "", token = "token")
    }

    @Test
    fun replacesTheEnrollmentOnceTheServerAcceptsTheCertificate() {
        val store = FakeStore(working)
        assertEquals("New phone", enroll(store).getOrThrow().name)

        val url = server.url("/").toString().trimEnd('/')
        val state = store.state.value
        assertEquals(url, state.dashboardBaseUrl)
        assertEquals(url, state.apiBaseUrl)
        assertEquals("dev-new", state.deviceId)
        assertEquals("New phone", state.deviceName)
        assertEquals("new-cert", state.certPem)
        assertEquals(setOf(state.activeKeyAlias), keys.aliases)
    }

    @Test
    fun keepsTheWorkingEnrollmentWhenTheTokenIsRefused() {
        enrollResponse = MockResponse(code = 401, body = """{"error":"invalid or expired enrollment token"}""")
        assertKept()
    }

    @Test
    fun keepsTheWorkingEnrollmentWhenTheCertificateIsRefused() {
        for (code in listOf(401, 403, 404, 502)) {
            whoamiResponse = MockResponse(code = code)
            assertKept()
        }
    }

    @Test
    fun aPhotoIsAskedForOnceMoreIfTheKeyWasRenewed() {
        val enrolled = working.copy(apiBaseUrl = server.url("/").toString())
        fun timesAsked(meanwhile: EnrollmentState): Int {
            val store = FakeStore(enrolled)
            var times = 0
            onPicture = {
                times++
                store.state.value = meanwhile
                MockResponse(code = 401)
            }
            assertNull(runBlocking { repository(store).cardPicture(Request.WidgetPicture(7L, "recipe", "r1", null)) })
            return times
        }
        assertEquals(2, timesAsked(enrolled.copy(activeKeyAlias = "new-key")))
        assertEquals("the same key", 1, timesAsked(enrolled))
        assertEquals("another server", 1, timesAsked(enrolled.copy(activeKeyAlias = "new-key", apiBaseUrl = working.apiBaseUrl)))
    }

    private fun assertKept() {
        val store = FakeStore(working)
        assertTrue(enroll(store).isFailure)
        assertEquals(working, store.state.value)
        assertEquals(setOf("old-key"), keys.aliases)
    }

    internal class FakeKeys : MtlsKeyProvider {
        val aliases = mutableSetOf("old-key")
        private var count = 0

        override fun generateStagingKeyPair() =
            GeneratedKeyPair("new-key-${count++}").also { aliases += it.alias }

        override fun buildCsrPem(alias: String, commonName: String) = "csr"
        override fun buildMtlsSslContext(alias: String, certPem: String): Pair<SSLSocketFactory, X509TrustManager> =
            error("not used")

        override fun deleteKey(alias: String) {
            aliases -= alias
        }

        override fun hasKey(alias: String) = alias in aliases
    }

    internal class FakeStore(initial: EnrollmentState) : EnrollmentStore {
        override val state = MutableStateFlow(initial)

        override suspend fun saveEnrollment(
            dashboardBaseUrl: String,
            apiBaseUrl: String,
            deviceId: String,
            deviceName: String,
            activeKeyAlias: String,
            certPem: String,
            caCertPem: String,
            caFingerprint: String,
            expiresAtMs: Long,
        ) {
            state.value = EnrollmentState(
                dashboardBaseUrl = dashboardBaseUrl,
                apiBaseUrl = apiBaseUrl,
                deviceId = deviceId,
                deviceName = deviceName,
                activeKeyAlias = activeKeyAlias,
                certPem = certPem,
                caCertPem = caCertPem,
                caFingerprint = caFingerprint,
                expiresAtMs = expiresAtMs,
            )
        }

        override suspend fun markRevoked() {
            state.value = state.value.copy(revoked = true)
        }

        override suspend fun updateDeviceName(name: String) {
            state.value = state.value.copy(deviceName = name)
        }

        override suspend fun updateRotatedCert(newAlias: String, response: EnrollResponse) = error("not used")
        override suspend fun setPreferredLanguageTag(tag: String) = Unit
        override suspend fun setRemoteControlEnabled(enabled: Boolean) = Unit
        override suspend fun setHapticsEnabled(enabled: Boolean) = Unit
        override suspend fun setAutoUpdateEnabled(enabled: Boolean) = Unit
        override suspend fun clearEnrollment() = Unit
    }
}
