package io.github.m4r1vs.heycomputer.crypto

import java.util.Base64

/**
 * Pure-Kotlin ASN.1 DER encoder for PKCS#10 Certificate Signing Requests
 * signed with `ecdsa-with-SHA256` (RFC 2986 / RFC 5758 §3.2).
 *
 * Intentionally has zero dependency on BouncyCastle.
 */
object Pkcs10CsrBuilder {
    private const val TAG_INTEGER: Byte = 0x02
    private const val TAG_BIT_STRING: Byte = 0x03
    private const val TAG_OID: Byte = 0x06
    private const val TAG_UTF8_STRING: Byte = 0x0C
    private const val TAG_SEQUENCE: Byte = 0x30
    private const val TAG_SET: Byte = 0x31

    // OID 2.5.4.3 (id-at-commonName)
    private val OID_COMMON_NAME = byteArrayOf(0x55, 0x04, 0x03)

    // OID 1.2.840.10045.4.3.2 (ecdsa-with-SHA256)
    private val OID_ECDSA_WITH_SHA256 = byteArrayOf(
        0x2A,
        0x86.toByte(),
        0x48,
        0xCE.toByte(),
        0x3D,
        0x04,
        0x03,
        0x02,
    )

    // Empty context-specific [0] constructed tag for CSR attributes.
    private val EMPTY_ATTRIBUTES = byteArrayOf(0xA0.toByte(), 0x00)

    /**
     * Encode an ASN.1 DER definite length field.
     */
    fun encodeLength(len: Int): ByteArray {
        require(len >= 0) { "ASN.1 length must be non-negative, got $len" }
        return when {
            len < 128 -> byteArrayOf(len.toByte())
            len <= 0xFF -> byteArrayOf(0x81.toByte(), len.toByte())
            len <= 0xFFFF -> byteArrayOf(
                0x82.toByte(),
                (len ushr 8).toByte(),
                len.toByte(),
            )
            len <= 0xFFFFFF -> byteArrayOf(
                0x83.toByte(),
                (len ushr 16).toByte(),
                (len ushr 8).toByte(),
                len.toByte(),
            )
            else -> byteArrayOf(
                0x84.toByte(),
                (len ushr 24).toByte(),
                (len ushr 16).toByte(),
                (len ushr 8).toByte(),
                len.toByte(),
            )
        }
    }

    /**
     * Build the DER-encoded `CertificationRequestInfo` structure:
     * ```
     * SEQUENCE {
     *   INTEGER 0,
     *   SEQUENCE { SET { SEQUENCE { OID 2.5.4.3, UTF8String(commonName) } } },
     *   SubjectPublicKeyInfo,
     *   [0] {}
     * }
     * ```
     */
    fun buildCertificationRequestInfoDer(
        publicKeySpkiDer: ByteArray,
        commonName: String = "pending",
    ): ByteArray {
        require(publicKeySpkiDer.isNotEmpty()) { "publicKeySpkiDer must not be empty" }
        require(commonName.isNotBlank()) { "commonName must not be blank" }

        val version = tlv(TAG_INTEGER, byteArrayOf(0x00))
        val attrTypeAndValue = tlv(
            TAG_SEQUENCE,
            concat(
                tlv(TAG_OID, OID_COMMON_NAME),
                tlv(TAG_UTF8_STRING, commonName.toByteArray(Charsets.UTF_8)),
            ),
        )
        val rdn = tlv(TAG_SET, attrTypeAndValue)
        val subject = tlv(TAG_SEQUENCE, rdn)

        return tlv(
            TAG_SEQUENCE,
            concat(version, subject, publicKeySpkiDer, EMPTY_ATTRIBUTES),
        )
    }

    /**
     * Build a complete DER-encoded PKCS#10 `CertificationRequest`.
     *
     * The `AlgorithmIdentifier` intentionally omits `NULL` parameters as
     * required for `ecdsa-with-SHA256` by RFC 5758 §3.2.
     */
    fun buildCsrDer(
        publicKeySpkiDer: ByteArray,
        commonName: String = "pending",
        signSha256WithEcdsa: (ByteArray) -> ByteArray,
    ): ByteArray {
        val criDer = buildCertificationRequestInfoDer(publicKeySpkiDer, commonName)
        val signatureDer = signSha256WithEcdsa(criDer)
        require(signatureDer.isNotEmpty()) { "signatureDer must not be empty" }

        val signatureAlgorithm = tlv(TAG_SEQUENCE, tlv(TAG_OID, OID_ECDSA_WITH_SHA256))
        val signatureBitString = tlv(TAG_BIT_STRING, concat(byteArrayOf(0x00), signatureDer))

        return tlv(
            TAG_SEQUENCE,
            concat(criDer, signatureAlgorithm, signatureBitString),
        )
    }

    /**
     * Build a PEM-encoded PKCS#10 CSR with 64-character base64 lines.
     */
    fun buildCsrPem(
        publicKeySpkiDer: ByteArray,
        commonName: String = "pending",
        signSha256WithEcdsa: (ByteArray) -> ByteArray,
    ): String {
        val csrDer = buildCsrDer(publicKeySpkiDer, commonName, signSha256WithEcdsa)
        val base64Lines = Base64.getEncoder()
            .encodeToString(csrDer)
            .chunked(64)
            .joinToString("\n")
        return "-----BEGIN CERTIFICATE REQUEST-----\n$base64Lines\n-----END CERTIFICATE REQUEST-----\n"
    }

    private fun tlv(tag: Byte, value: ByteArray): ByteArray {
        val length = encodeLength(value.size)
        val out = ByteArray(1 + length.size + value.size)
        out[0] = tag
        length.copyInto(out, destinationOffset = 1)
        value.copyInto(out, destinationOffset = 1 + length.size)
        return out
    }

    private fun concat(vararg parts: ByteArray): ByteArray {
        var total = 0
        for (part in parts) total += part.size
        val out = ByteArray(total)
        var offset = 0
        for (part in parts) {
            part.copyInto(out, destinationOffset = offset)
            offset += part.size
        }
        return out
    }
}
