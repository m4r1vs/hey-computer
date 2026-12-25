package io.github.m4r1vs.heycomputer.update

import java.io.File
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request

/**
 * The APK a server publishes next to its pairing page, and its hash (`nix/nixos-server.nix`).
 *
 * The hash is what tells one build from another: `versionCode` never changes, and the server signs
 * the same app to the same bytes. It protects nothing by itself, as both come from the same server.
 * That an APK is ours is for Android to check, which refuses one signed with another key.
 */
class UpdateServer(private val client: OkHttpClient) {
    /** `null` if the server publishes no app. */
    suspend fun publishedHash(dashboardBaseUrl: String): String? = withContext(Dispatchers.IO) {
        val request = Request.Builder().url("${apkUrl(dashboardBaseUrl)}.sha256").build()
        client.newCall(request).execute().use { response ->
            if (response.code == 404) return@withContext null
            if (!response.isSuccessful) throw IOException("The server answered with HTTP ${response.code}")
            val text = response.peekBody(MAX_HASH_RESPONSE_BYTES).string().trim()
            // An older server answers unknown paths with the dashboard's page.
            text.takeIf(HASH::matches)
        }
    }

    /**
     * Returns the APK with exactly this [hash] in [directory], which holds nothing else afterwards.
     * One that is already there is not downloaded again.
     */
    suspend fun fetchApk(
        dashboardBaseUrl: String,
        hash: String,
        directory: File,
        onProgress: (percent: Int) -> Unit,
    ): File = withContext(Dispatchers.IO) {
        val apk = File(directory, "$hash.apk")
        directory.listFiles().orEmpty().filter { it != apk }.forEach(File::delete)
        if (apk.isFile) {
            if (apk.inputStream().use { sha256(it) } == hash) return@withContext apk
            apk.delete()
        }
        if (!directory.isDirectory && !directory.mkdirs()) throw IOException("No room for the download")

        val partial = File(directory, "$hash.part")
        try {
            val request = Request.Builder().url(apkUrl(dashboardBaseUrl)).build()
            client.newCall(request).execute().use { response ->
                if (!response.isSuccessful) throw IOException("The server answered with HTTP ${response.code}")
                val total = response.body.contentLength()
                var lastPercent = -1
                val actual = partial.outputStream().use { output ->
                    sha256(response.body.byteStream()) { buffer, count, copied ->
                        ensureActive()
                        if (copied > MAX_APK_BYTES) throw IOException("The download is too large")
                        output.write(buffer, 0, count)
                        val percent = if (total > 0) (copied * 100 / total).toInt() else 0
                        if (percent != lastPercent) {
                            lastPercent = percent
                            onProgress(percent)
                        }
                    }
                }
                // Also when the server has published another build since it was asked for the hash.
                if (actual != hash) throw IOException("The download does not match the published hash")
            }
            if (!partial.renameTo(apk)) throw IOException("The download could not be saved")
            apk
        } finally {
            partial.delete()
        }
    }

    private fun apkUrl(dashboardBaseUrl: String) = "${dashboardBaseUrl.trimEnd('/')}/pair/hey-computer.apk"

    companion object {
        private const val MAX_HASH_RESPONSE_BYTES = 256L
        private const val MAX_APK_BYTES = 512L * 1024 * 1024
        private val HASH = Regex("[0-9a-f]{64}")

        fun sha256(
            input: InputStream,
            onChunk: (buffer: ByteArray, count: Int, total: Long) -> Unit = { _, _, _ -> },
        ): String {
            val digest = MessageDigest.getInstance("SHA-256")
            val buffer = ByteArray(64 * 1024)
            var total = 0L
            while (true) {
                val count = input.read(buffer)
                if (count < 0) break
                digest.update(buffer, 0, count)
                total += count
                onChunk(buffer, count, total)
            }
            return digest.digest().joinToString("") { "%02x".format(it) }
        }
    }
}
