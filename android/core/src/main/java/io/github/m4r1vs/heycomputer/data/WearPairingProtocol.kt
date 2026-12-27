package io.github.m4r1vs.heycomputer.data

/**
 * Wearable Data Layer message contract for one-time phone-to-watch enrollment handoff.
 * After the watch confirms and enrolls, it talks directly to `hey-computer` over mTLS.
 */
object WearPairingProtocol {
    const val PATH_ENROLL_WATCH = "/hey-computer/enroll-watch"

    fun encodePairingLink(link: PairingLink): ByteArray =
        "${link.dashboardUrl}/pair#t=${link.token}".toByteArray(Charsets.UTF_8)

    fun decodePairingLink(payload: ByteArray): PairingLink? {
        if (payload.isEmpty() || payload.size > 2048) return null
        return PairingLink.parse(payload.toString(Charsets.UTF_8))
    }
}
