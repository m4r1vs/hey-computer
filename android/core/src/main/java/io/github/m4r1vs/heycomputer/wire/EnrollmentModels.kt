package io.github.m4r1vs.heycomputer.wire

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
enum class DeviceRole {
    @SerialName("host_node")
    HOST_NODE,

    @SerialName("mobile")
    MOBILE,

    @SerialName("cli")
    CLI,

    @SerialName("web")
    WEB,
}

/**
 * Body of `POST /api/v1/enroll`.
 *
 * Callers should pass `platform = "android"` so it is emitted on the wire.
 * Empty `platform` is omitted (never `null`) under [OutboundJson].
 */
@Serializable
data class EnrollRequest(
    val token: String,
    @SerialName("csr_pem")
    val csrPem: String,
    val platform: String = "",
)

/**
 * Body of `POST /v1/cert/renew`.
 */
@Serializable
data class CertRenewRequest(
    @SerialName("csr_pem")
    val csrPem: String,
)

/**
 * Response from `POST /api/v1/enroll` and `POST /v1/cert/renew`.
 */
@Serializable
data class EnrollResponse(
    @SerialName("device_id")
    val deviceId: String,
    @SerialName("cert_pem")
    val certPem: String,
    @SerialName("ca_cert_pem")
    val caCertPem: String,
    @SerialName("ca_fingerprint")
    val caFingerprint: String,
    @SerialName("expires_at_ms")
    val expiresAtMs: Long,
)

/**
 * Enrolled device or host node row matching `docs/openapi.json#/components/schemas/DeviceRecord`.
 */
@Serializable
data class DeviceRecord(
    val id: String,
    val name: String,
    val role: DeviceRole,
    val platform: String = "",
    @SerialName("cert_serial")
    val certSerial: String? = null,
    @SerialName("cert_fingerprint")
    val certFingerprint: String? = null,
    val capabilities: List<String> = emptyList(),
    val online: Boolean,
    val locked: Boolean,
    @SerialName("location_tag")
    val locationTag: String = "",
    @SerialName("last_seen_at")
    val lastSeenAt: Long? = null,
    @SerialName("created_at")
    val createdAt: Long,
    @SerialName("revoked_at")
    val revokedAt: Long? = null,
)
