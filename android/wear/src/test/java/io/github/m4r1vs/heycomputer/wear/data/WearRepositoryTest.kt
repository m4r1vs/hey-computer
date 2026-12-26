package io.github.m4r1vs.heycomputer.wear.data

import io.github.m4r1vs.heycomputer.crypto.GeneratedKeyPair
import io.github.m4r1vs.heycomputer.crypto.MtlsKeyProvider
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.EnrollmentStore
import io.github.m4r1vs.heycomputer.net.EnrollmentApi
import io.github.m4r1vs.heycomputer.net.HeyComputerWsClient
import io.github.m4r1vs.heycomputer.net.HttpClientProvider
import io.github.m4r1vs.heycomputer.wire.EnrollResponse
import java.util.concurrent.atomic.AtomicInteger
import javax.net.ssl.SSLSocketFactory
import javax.net.ssl.X509TrustManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.runBlocking
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.OkHttpClient
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class WearRepositoryTest {
    private class FakeStore(initial: EnrollmentState = EnrollmentState()) : EnrollmentStore {
        private val _state = MutableStateFlow(initial)
        override val state: StateFlow<EnrollmentState> = _state.asStateFlow()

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
            _state.value = EnrollmentState(
                dashboardBaseUrl = dashboardBaseUrl,
                apiBaseUrl = apiBaseUrl,
                deviceId = deviceId,
                deviceName = deviceName,
                activeKeyAlias = activeKeyAlias,
                certPem = certPem,
                caCertPem = caCertPem,
                caFingerprint = caFingerprint,
                expiresAtMs = expiresAtMs,
                revoked = false,
            )
        }

        override suspend fun updateRotatedCert(newAlias: String, response: EnrollResponse) {
            _state.update {
                it.copy(
                    deviceId = response.deviceId,
                    activeKeyAlias = newAlias,
                    certPem = response.certPem,
                    caCertPem = response.caCertPem,
                    caFingerprint = response.caFingerprint,
                    expiresAtMs = response.expiresAtMs,
                    revoked = false,
                )
            }
        }

        override suspend fun updateDeviceName(name: String) {
            _state.update { it.copy(deviceName = name) }
        }

        override suspend fun markRevoked() {
            _state.update { it.copy(revoked = true) }
        }

        override suspend fun setPreferredLanguageTag(tag: String) = Unit
        override suspend fun setRemoteControlEnabled(enabled: Boolean) = Unit
        override suspend fun setHapticsEnabled(enabled: Boolean) = Unit
        override suspend fun setAutoUpdateEnabled(enabled: Boolean) = Unit

        override suspend fun clearEnrollment() {
            _state.value = EnrollmentState()
        }
    }

    private class FakeKeys : MtlsKeyProvider {
        private val seq = AtomicInteger(0)
        val keys = mutableSetOf<String>()

        override fun generateStagingKeyPair(): GeneratedKeyPair {
            val alias = "key-${seq.incrementAndGet()}"
            keys += alias
            return GeneratedKeyPair(alias)
        }

        override fun buildCsrPem(alias: String, commonName: String): String =
            "-----BEGIN CERTIFICATE REQUEST-----\nTEST\n-----END CERTIFICATE REQUEST-----\n"

        override fun buildMtlsSslContext(alias: String, certPem: String): Pair<SSLSocketFactory, X509TrustManager> =
            throw UnsupportedOperationException("Not used with FakeHttpProvider")

        override fun deleteKey(alias: String) {
            keys -= alias
        }

        override fun hasKey(alias: String): Boolean = alias in keys
    }

    private class FakeHttpProvider(override val plainClient: OkHttpClient) : HttpClientProvider {
        val evicted = mutableListOf<String>()

        override fun mtlsClientFor(alias: String, certPem: String): OkHttpClient = plainClient

        override fun evictMtlsClient(alias: String) {
            evicted += alias
        }
    }

    @Test
    fun enrollSendsAndroidWearPlatformAndSavesAfterWhoami() = runBlocking {
        val server = MockWebServer()
        server.start()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        try {
            server.enqueue(
                MockResponse(
                    code = 200,
                    body = """
                        {
                          "device_id": "dev-watch123",
                          "cert_pem": "CERT-PEM",
                          "ca_cert_pem": "CA-PEM",
                          "ca_fingerprint": "fp-1",
                          "expires_at_ms": 2000000000000
                        }
                    """.trimIndent(),
                ),
            )
            server.enqueue(
                MockResponse(
                    code = 200,
                    body = """
                        {
                          "id": "dev-watch123",
                          "name": "galaxy-watch",
                          "role": "mobile",
                          "platform": "android-wear",
                          "capabilities": ["phone_notify"],
                          "online": true,
                          "locked": false,
                          "created_at": 1000
                        }
                    """.trimIndent(),
                ),
            )

            val baseUrl = server.url("").toString().trimEnd('/')
            val store = FakeStore()
            val keys = FakeKeys()
            val client = OkHttpClient()
            val http = FakeHttpProvider(client)
            val wsClient = HeyComputerWsClient(scope)
            val repo = WearRepository(
                applicationScope = scope,
                store = store,
                keyProvider = keys,
                httpClientProvider = http,
                enrollmentApi = EnrollmentApi(client),
                wsClient = wsClient,
                hasNotificationPermission = { true },
            )

            val result = repo.enroll(baseUrl, baseUrl, "hc_e_test_token_1234567890")
            assertTrue(result.isSuccess)
            val enrollReq = server.takeRequest()
            assertEquals("/api/v1/enroll", enrollReq.target)
            assertTrue(enrollReq.body?.utf8().orEmpty().contains("\"platform\":\"android-wear\""))

            val whoamiReq = server.takeRequest()
            assertEquals("/v1/whoami", whoamiReq.target)

            assertTrue(store.state.value.isEnrolled)
            assertEquals("dev-watch123", store.state.value.deviceId)
            assertEquals("galaxy-watch", store.state.value.deviceName)
            assertEquals(setOf("key-1"), keys.keys)
            wsClient.stop()
        } finally {
            scope.cancel()
            server.close()
        }
    }

    @Test
    fun failedWhoamiDeletesStagingKeyAndPreservesPreviousEnrollment() = runBlocking {
        val server = MockWebServer()
        server.start()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        try {
            server.enqueue(
                MockResponse(
                    code = 200,
                    body = """
                        {
                          "device_id": "dev-new",
                          "cert_pem": "NEW-CERT",
                          "ca_cert_pem": "CA-PEM",
                          "ca_fingerprint": "fp-new",
                          "expires_at_ms": 2000000000000
                        }
                    """.trimIndent(),
                ),
            )
            server.enqueue(MockResponse(code = 401, body = """{"error":"rejected"}"""))

            val baseUrl = server.url("").toString().trimEnd('/')
            val existing = EnrollmentState(
                dashboardBaseUrl = "https://old.example.com",
                apiBaseUrl = "https://api.old.example.com",
                deviceId = "dev-old",
                deviceName = "old-watch",
                activeKeyAlias = "key-old",
                certPem = "OLD-CERT",
            )
            val store = FakeStore(existing)
            val keys = FakeKeys().apply { keys += "key-old" }
            val client = OkHttpClient()
            val http = FakeHttpProvider(client)
            val wsClient = HeyComputerWsClient(scope)
            val repo = WearRepository(
                applicationScope = scope,
                store = store,
                keyProvider = keys,
                httpClientProvider = http,
                enrollmentApi = EnrollmentApi(client),
                wsClient = wsClient,
                hasNotificationPermission = { true },
            )

            val result = repo.enroll(baseUrl, baseUrl, "hc_e_test_token_1234567890")
            assertFalse(result.isSuccess)
            assertEquals("dev-old", store.state.value.deviceId)
            assertEquals(setOf("key-old"), keys.keys)
            wsClient.stop()
        } finally {
            scope.cancel()
            server.close()
        }
    }
}
