package io.github.m4r1vs.heycomputer.crypto

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.ByteArrayInputStream
import java.net.Socket
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.Principal
import java.security.PrivateKey
import java.security.Signature
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.security.spec.ECGenParameterSpec
import java.util.UUID
import javax.net.ssl.KeyManager
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLEngine
import javax.net.ssl.SSLSocketFactory
import javax.net.ssl.TrustManager
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509ExtendedKeyManager
import javax.net.ssl.X509TrustManager

data class GeneratedKeyPair(val alias: String)

interface MtlsKeyProvider {
    fun generateStagingKeyPair(): GeneratedKeyPair
    fun buildCsrPem(alias: String, commonName: String = "pending"): String
    fun buildMtlsSslContext(alias: String, certPem: String): Pair<SSLSocketFactory, X509TrustManager>
    fun deleteKey(alias: String)
    fun hasKey(alias: String): Boolean
}

/**
 * Manages EC P-256 mTLS client keys backed by `AndroidKeyStore`.
 *
 * Keys are generated with both `DIGEST_SHA256` (for CSR signing) and
 * `DIGEST_NONE` (required by TLS 1.3 `CertificateVerify`).
 *
 * Server certificate verification always uses the default platform
 * [X509TrustManager] — the server's private client-auth CA certificate
 * (`ca_cert_pem`) is never added as a server trust anchor.
 */
class AndroidKeystoreMtlsManager : MtlsKeyProvider {
    private fun loadKeyStore(): KeyStore =
        KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }

    override fun generateStagingKeyPair(): GeneratedKeyPair {
        val alias = "hc_mtls_${UUID.randomUUID()}"
        val keyPairGenerator = KeyPairGenerator.getInstance(
            KeyProperties.KEY_ALGORITHM_EC,
            ANDROID_KEYSTORE,
        )
        val spec = KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_SIGN)
            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
            .setDigests(KeyProperties.DIGEST_SHA256, KeyProperties.DIGEST_NONE)
            .build()
        keyPairGenerator.initialize(spec)
        keyPairGenerator.generateKeyPair()
        return GeneratedKeyPair(alias = alias)
    }

    override fun buildCsrPem(alias: String, commonName: String): String {
        val keyStore = loadKeyStore()
        val privateKey = keyStore.getKey(alias, null) as? PrivateKey
            ?: throw IllegalStateException("Missing private key for alias: $alias")
        val certificate = keyStore.getCertificate(alias)
            ?: throw IllegalStateException("Missing certificate/public key for alias: $alias")
        val spkiDer = certificate.publicKey.encoded

        return Pkcs10CsrBuilder.buildCsrPem(
            publicKeySpkiDer = spkiDer,
            commonName = commonName,
            signSha256WithEcdsa = { data ->
                Signature.getInstance(SIGNATURE_ALGORITHM).run {
                    initSign(privateKey)
                    update(data)
                    sign()
                }
            },
        )
    }

    override fun buildMtlsSslContext(
        alias: String,
        certPem: String,
    ): Pair<SSLSocketFactory, X509TrustManager> {
        val keyStore = loadKeyStore()
        val privateKey = keyStore.getKey(alias, null) as? PrivateKey
            ?: throw IllegalStateException("Missing private key for alias: $alias")
        val leafCert = parseLeafCertificate(certPem)
        val chain = arrayOf(leafCert)

        val keyManager = object : X509ExtendedKeyManager() {
            override fun getClientAliases(
                keyType: String?,
                issuers: Array<out Principal>?,
            ): Array<String> = arrayOf(alias)

            override fun chooseClientAlias(
                keyType: Array<out String>?,
                issuers: Array<out Principal>?,
                socket: Socket?,
            ): String = alias

            override fun chooseEngineClientAlias(
                keyType: Array<out String>?,
                issuers: Array<out Principal>?,
                engine: SSLEngine?,
            ): String = alias

            override fun getServerAliases(
                keyType: String?,
                issuers: Array<out Principal>?,
            ): Array<String>? = null

            override fun chooseServerAlias(
                keyType: String?,
                issuers: Array<out Principal>?,
                socket: Socket?,
            ): String? = null

            override fun chooseEngineServerAlias(
                keyType: String?,
                issuers: Array<out Principal>?,
                engine: SSLEngine?,
            ): String? = null

            override fun getCertificateChain(requestedAlias: String?): Array<X509Certificate>? =
                if (requestedAlias == alias) chain.copyOf() else null

            override fun getPrivateKey(requestedAlias: String?): PrivateKey? =
                if (requestedAlias == alias) privateKey else null
        }

        val trustManager = defaultPlatformTrustManager()
        val sslContext = SSLContext.getInstance(TLS_PROTOCOL).apply {
            init(arrayOf<KeyManager>(keyManager), arrayOf<TrustManager>(trustManager), null)
        }
        return sslContext.socketFactory to trustManager
    }

    override fun deleteKey(alias: String) {
        val keyStore = loadKeyStore()
        if (keyStore.containsAlias(alias)) {
            keyStore.deleteEntry(alias)
        }
    }

    override fun hasKey(alias: String): Boolean = loadKeyStore().containsAlias(alias)

    private fun parseLeafCertificate(certPem: String): X509Certificate {
        val factory = CertificateFactory.getInstance("X.509")
        val bytes = certPem.toByteArray(Charsets.UTF_8)
        return factory.generateCertificate(ByteArrayInputStream(bytes)) as X509Certificate
    }

    private fun defaultPlatformTrustManager(): X509TrustManager {
        val factory = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
        factory.init(null as KeyStore?)
        return factory.trustManagers
            .filterIsInstance<X509TrustManager>()
            .firstOrNull()
            ?: throw IllegalStateException("No platform X509TrustManager available")
    }

    private companion object {
        const val ANDROID_KEYSTORE = "AndroidKeyStore"
        const val SIGNATURE_ALGORITHM = "SHA256withECDSA"
        const val TLS_PROTOCOL = "TLSv1.3"
    }
}
