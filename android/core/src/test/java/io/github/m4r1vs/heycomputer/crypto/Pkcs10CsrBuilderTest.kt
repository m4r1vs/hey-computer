package io.github.m4r1vs.heycomputer.crypto

import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.Base64
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class Pkcs10CsrBuilderTest {
    @Test
    fun buildsValidRfc5758EcdsaSha256Pkcs10CsrPem() {
        val kpg = KeyPairGenerator.getInstance("EC")
        kpg.initialize(ECGenParameterSpec("secp256r1"))
        val keyPair = kpg.generateKeyPair()

        val pem = Pkcs10CsrBuilder.buildCsrPem(
            publicKeySpkiDer = keyPair.public.encoded,
            commonName = "pending",
            signSha256WithEcdsa = { criDer ->
                Signature.getInstance("SHA256withECDSA").run {
                    initSign(keyPair.private)
                    update(criDer)
                    sign()
                }
            },
        )

        assertTrue(pem.startsWith("-----BEGIN CERTIFICATE REQUEST-----\n"))
        assertTrue(pem.endsWith("\n-----END CERTIFICATE REQUEST-----\n"))

        val lines = pem.trimEnd().lines()
        val bodyLines = lines.subList(1, lines.size - 1)
        assertTrue("PEM must contain base64 body lines", bodyLines.isNotEmpty())
        assertTrue(
            "All base64 PEM lines must be <= 64 chars",
            bodyLines.all { it.length <= 64 },
        )

        val csrDer = Base64.getDecoder().decode(bodyLines.joinToString(""))
        val outer = parseDerTlv(csrDer, 0)
        assertEquals(0x30, outer.tag)
        assertEquals(csrDer.size, outer.endOffset)

        val outerChildren = parseChildren(csrDer, outer)
        assertEquals("Outer CSR SEQUENCE must have 3 elements", 3, outerChildren.size)

        // 1. CertificationRequestInfo
        val criNode = outerChildren[0]
        val criDer = csrDer.copyOfRange(criNode.startOffset, criNode.endOffset)
        assertEquals(0x30, criNode.tag)

        val criChildren = parseChildren(csrDer, criNode)
        assertEquals("CertificationRequestInfo must have 4 elements", 4, criChildren.size)

        // Version: INTEGER 0
        assertEquals(0x02, criChildren[0].tag)
        assertArrayEquals(byteArrayOf(0x00), criChildren[0].content(csrDer))

        // Subject: SEQUENCE { SET { SEQUENCE { OID 2.5.4.3, UTF8String("pending") } } }
        val subjectNode = criChildren[1]
        assertEquals(0x30, subjectNode.tag)
        val rdnNodes = parseChildren(csrDer, subjectNode)
        assertEquals(1, rdnNodes.size)
        assertEquals(0x31, rdnNodes[0].tag)
        val atvNodes = parseChildren(csrDer, rdnNodes[0])
        assertEquals(1, atvNodes.size)
        assertEquals(0x30, atvNodes[0].tag)
        val atvParts = parseChildren(csrDer, atvNodes[0])
        assertEquals(2, atvParts.size)
        assertEquals(0x06, atvParts[0].tag)
        assertArrayEquals(byteArrayOf(0x55, 0x04, 0x03), atvParts[0].content(csrDer))
        assertEquals(0x0C, atvParts[1].tag)
        assertEquals("pending", atvParts[1].content(csrDer).toString(Charsets.UTF_8))

        // SubjectPublicKeyInfo: exact match with keyPair.public.encoded
        val spkiNode = criChildren[2]
        assertArrayEquals(
            keyPair.public.encoded,
            csrDer.copyOfRange(spkiNode.startOffset, spkiNode.endOffset),
        )

        // Attributes: empty context-specific [0] (A0 00)
        val attrsNode = criChildren[3]
        assertArrayEquals(
            byteArrayOf(0xA0.toByte(), 0x00),
            csrDer.copyOfRange(attrsNode.startOffset, attrsNode.endOffset),
        )

        // 2. SignatureAlgorithm: SEQUENCE { OID 1.2.840.10045.4.3.2 } (NO NULL param per RFC 5758 §3.2)
        val sigAlgNode = outerChildren[1]
        assertEquals(0x30, sigAlgNode.tag)
        val sigAlgParts = parseChildren(csrDer, sigAlgNode)
        assertEquals(
            "ecdsa-with-SHA256 AlgorithmIdentifier must omit NULL parameters",
            1,
            sigAlgParts.size,
        )
        assertEquals(0x06, sigAlgParts[0].tag)
        assertArrayEquals(
            byteArrayOf(
                0x2A,
                0x86.toByte(),
                0x48,
                0xCE.toByte(),
                0x3D,
                0x04,
                0x03,
                0x02,
            ),
            sigAlgParts[0].content(csrDer),
        )

        // 3. Signature BIT STRING: 0x00 unused bits + valid DER ECDSA signature over exact criDer
        val sigNode = outerChildren[2]
        assertEquals(0x03, sigNode.tag)
        val sigContent = sigNode.content(csrDer)
        assertTrue(sigContent.size > 1)
        assertEquals(0x00.toByte(), sigContent[0])
        val signatureBytes = sigContent.copyOfRange(1, sigContent.size)

        val verified = Signature.getInstance("SHA256withECDSA").run {
            initVerify(keyPair.public)
            update(criDer)
            verify(signatureBytes)
        }
        assertTrue("CSR ECDSA signature must verify over CertificationRequestInfo DER", verified)
    }

    @Test
    fun encodeLengthHandlesShortAndMultiByteForms() {
        assertArrayEquals(byteArrayOf(0x00), Pkcs10CsrBuilder.encodeLength(0))
        assertArrayEquals(byteArrayOf(0x7F), Pkcs10CsrBuilder.encodeLength(127))
        assertArrayEquals(byteArrayOf(0x81.toByte(), 0x80.toByte()), Pkcs10CsrBuilder.encodeLength(128))
        assertArrayEquals(byteArrayOf(0x81.toByte(), 0xFF.toByte()), Pkcs10CsrBuilder.encodeLength(255))
        assertArrayEquals(byteArrayOf(0x82.toByte(), 0x01, 0x00), Pkcs10CsrBuilder.encodeLength(256))
        assertArrayEquals(
            byteArrayOf(0x82.toByte(), 0xFF.toByte(), 0xFF.toByte()),
            Pkcs10CsrBuilder.encodeLength(65535),
        )
        assertArrayEquals(
            byteArrayOf(0x83.toByte(), 0x01, 0x00, 0x00),
            Pkcs10CsrBuilder.encodeLength(65536),
        )
    }

    private data class DerNode(
        val tag: Int,
        val startOffset: Int,
        val contentOffset: Int,
        val contentLength: Int,
    ) {
        val endOffset: Int get() = contentOffset + contentLength
        fun content(data: ByteArray): ByteArray =
            data.copyOfRange(contentOffset, endOffset)
    }

    private fun parseDerTlv(data: ByteArray, offset: Int): DerNode {
        val tag = data[offset].toInt() and 0xFF
        val lenFirst = data[offset + 1].toInt() and 0xFF
        var pos = offset + 2
        val contentLength = if ((lenFirst and 0x80) == 0) {
            lenFirst
        } else {
            val numBytes = lenFirst and 0x7F
            require(numBytes in 1..4) { "Unsupported DER length byte count: $numBytes" }
            var acc = 0
            repeat(numBytes) {
                acc = (acc shl 8) or (data[pos].toInt() and 0xFF)
                pos++
            }
            acc
        }
        return DerNode(
            tag = tag,
            startOffset = offset,
            contentOffset = pos,
            contentLength = contentLength,
        )
    }

    private fun parseChildren(data: ByteArray, parent: DerNode): List<DerNode> {
        val out = mutableListOf<DerNode>()
        var cursor = parent.contentOffset
        while (cursor < parent.endOffset) {
            val child = parseDerTlv(data, cursor)
            out += child
            cursor = child.endOffset
        }
        assertEquals(parent.endOffset, cursor)
        return out
    }
}
