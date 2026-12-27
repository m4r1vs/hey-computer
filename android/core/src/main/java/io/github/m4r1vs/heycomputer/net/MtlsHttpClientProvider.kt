package io.github.m4r1vs.heycomputer.net

import io.github.m4r1vs.heycomputer.crypto.MtlsKeyProvider
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import okhttp3.ConnectionSpec
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.TlsVersion

interface HttpClientProvider {
    val plainClient: OkHttpClient

    fun mtlsClientFor(alias: String, certPem: String): OkHttpClient

    fun evictMtlsClient(alias: String)
}

class MtlsHttpClientProvider(
    private val keyProvider: MtlsKeyProvider,
) : HttpClientProvider {
    private val tls13Spec: ConnectionSpec = ConnectionSpec.Builder(ConnectionSpec.MODERN_TLS)
        .tlsVersions(TlsVersion.TLS_1_3)
        .build()

    private val connectionSpecs: List<ConnectionSpec> = listOf(
        tls13Spec,
        ConnectionSpec.CLEARTEXT,
    )

    override val plainClient: OkHttpClient = OkHttpClient.Builder()
        .protocols(listOf(Protocol.HTTP_1_1))
        .connectionSpecs(connectionSpecs)
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(30, TimeUnit.SECONDS)
        .writeTimeout(30, TimeUnit.SECONDS)
        .build()

    private val mtlsClients = ConcurrentHashMap<Pair<String, String>, OkHttpClient>()

    override fun mtlsClientFor(alias: String, certPem: String): OkHttpClient {
        val cacheKey = alias to certPem
        return mtlsClients.computeIfAbsent(cacheKey) {
            val (socketFactory, trustManager) = keyProvider.buildMtlsSslContext(alias, certPem)
            OkHttpClient.Builder()
                .sslSocketFactory(socketFactory, trustManager)
                .protocols(listOf(Protocol.HTTP_1_1))
                .connectionSpecs(connectionSpecs)
                .connectTimeout(15, TimeUnit.SECONDS)
                .readTimeout(0, TimeUnit.MILLISECONDS)
                .writeTimeout(30, TimeUnit.SECONDS)
                .pingInterval(25, TimeUnit.SECONDS)
                .build()
        }
    }

    override fun evictMtlsClient(alias: String) {
        val keysToRemove = mtlsClients.keys.filter { it.first == alias }
        for (key in keysToRemove) {
            val client = mtlsClients.remove(key) ?: continue
            client.dispatcher.cancelAll()
            // Closing a TLS connection writes to it, which Android refuses on the main thread by
            // throwing. The callers are there, halfway through replacing a key.
            client.dispatcher.executorService.execute { client.connectionPool.evictAll() }
        }
    }
}
