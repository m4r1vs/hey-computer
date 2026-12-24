package io.github.m4r1vs.heycomputer.data

import java.net.URI
import java.net.URISyntaxException

/**
 * The dashboard's pairing link `https://<dashboard host>[:port]/pair#t=<token>`, from a QR code or
 * an App Link. Anyone can make one, so it only ever leads to a question to the user.
 *
 * Not a data class: its `toString` would carry the token.
 */
class PairingLink private constructor(
    val dashboardUrl: String,
    val token: String,
) {
    companion object {
        private const val MAX_LENGTH = 1024
        private val FRAGMENT = Regex("t=([A-Za-z0-9_-]{20,128})")

        /** `null` for everything that is not exactly a pairing link. */
        fun parse(text: String): PairingLink? {
            if (text.length > MAX_LENGTH) return null
            val uri = try {
                URI(text)
            } catch (_: URISyntaxException) {
                return null
            }
            // `host` is null for a name with characters outside ASCII. A browser writes such a name as
            // `xn--…`, which is also the form that cannot pass for another host in the question.
            val host = uri.host?.lowercase() ?: return null
            val isPairingPage = uri.scheme.equals("https", ignoreCase = true) &&
                uri.rawUserInfo == null &&
                uri.rawPath == "/pair" &&
                uri.rawQuery == null &&
                (uri.port == -1 || uri.port in 1..65535)
            if (!isPairingPage) return null
            val token = FRAGMENT.matchEntire(uri.rawFragment.orEmpty())?.groupValues?.get(1) ?: return null
            val port = if (uri.port == -1 || uri.port == 443) "" else ":${uri.port}"
            return PairingLink(dashboardUrl = "https://$host$port", token = token)
        }
    }
}
