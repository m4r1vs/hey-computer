package io.github.m4r1vs.heycomputer.net

import io.github.m4r1vs.heycomputer.wire.CertRenewRequest
import io.github.m4r1vs.heycomputer.wire.DeviceRecord
import io.github.m4r1vs.heycomputer.wire.EnrollRequest
import io.github.m4r1vs.heycomputer.wire.EnrollResponse
import io.github.m4r1vs.heycomputer.wire.InboundJson
import io.github.m4r1vs.heycomputer.wire.OutboundJson
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.Call
import okhttp3.Callback
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import kotlin.coroutines.resume

sealed interface ApiResult<out T> {
    data class Success<out T>(val value: T) : ApiResult<T>
    data class Revoked(val message: String) : ApiResult<Nothing>
    data class Unauthorized(val message: String) : ApiResult<Nothing>
    data class Failure(val statusCode: Int?, val message: String) : ApiResult<Nothing>
}

class EnrollmentApi(
    private val plainClient: OkHttpClient,
) {
    suspend fun enroll(
        dashboardBaseUrl: String,
        request: EnrollRequest,
    ): Result<EnrollResponse> {
        val url = "${dashboardBaseUrl.trimEnd('/')}/api/v1/enroll"
        val jsonBody = OutboundJson.encodeToString(EnrollRequest.serializer(), request)
        val httpRequest = Request.Builder()
            .url(url)
            .header("Content-Type", "application/json")
            .post(jsonBody.toRequestBody(JSON_MEDIA_TYPE))
            .build()

        return when (val result = executeRaw(plainClient, httpRequest)) {
            is RawResponse.NetworkError -> Result.failure(result.error)
            is RawResponse.Http -> {
                val (code, body, fallback) = result
                when {
                    code in 200..299 -> try {
                        val parsed = InboundJson.decodeFromString(EnrollResponse.serializer(), body)
                        Result.success(parsed)
                    } catch (e: SerializationException) {
                        Result.failure(IOException("Invalid enrollment response: ${e.message}", e))
                    } catch (e: IllegalArgumentException) {
                        Result.failure(IOException("Invalid enrollment response: ${e.message}", e))
                    }

                    code == 400 -> Result.failure(
                        IOException(extractErrorMessage(body, "Invalid enrollment request (400)")),
                    )

                    code == 401 -> Result.failure(
                        IOException(extractErrorMessage(body, "Invalid or expired enrollment token (401)")),
                    )

                    code == 422 -> Result.failure(
                        IOException(extractErrorMessage(body, "Enrollment request rejected (422)")),
                    )

                    code == 429 -> Result.failure(
                        IOException(extractErrorMessage(body, "Too many enrollment attempts; try again later (429)")),
                    )

                    else -> Result.failure(
                        IOException(extractErrorMessage(body, "Enrollment failed (HTTP $code${formatSuffix(fallback)})")),
                    )
                }
            }
        }
    }

    suspend fun whoami(
        apiBaseUrl: String,
        client: OkHttpClient,
    ): ApiResult<DeviceRecord> {
        val url = "${apiBaseUrl.trimEnd('/')}/v1/whoami"
        val httpRequest = Request.Builder()
            .url(url)
            .get()
            .build()

        return when (val result = executeRaw(client, httpRequest)) {
            is RawResponse.NetworkError -> ApiResult.Failure(
                statusCode = null,
                message = result.error.message ?: "Network error contacting /v1/whoami",
            )

            is RawResponse.Http -> {
                val (code, body, fallback) = result
                when {
                    code == 200 -> try {
                        val record = InboundJson.decodeFromString(DeviceRecord.serializer(), body)
                        ApiResult.Success(record)
                    } catch (e: SerializationException) {
                        ApiResult.Failure(code, "Invalid /v1/whoami response: ${e.message}")
                    } catch (e: IllegalArgumentException) {
                        ApiResult.Failure(code, "Invalid /v1/whoami response: ${e.message}")
                    }

                    code == 403 -> ApiResult.Revoked(
                        extractErrorMessage(body, "Device certificate has been revoked (403)"),
                    )

                    code == 401 -> ApiResult.Unauthorized(
                        extractErrorMessage(body, "Client certificate was rejected (401)"),
                    )

                    else -> ApiResult.Failure(
                        statusCode = code,
                        message = extractErrorMessage(body, "HTTP $code${formatSuffix(fallback)}"),
                    )
                }
            }
        }
    }

    suspend fun renewCert(
        apiBaseUrl: String,
        client: OkHttpClient,
        csrPem: String,
    ): ApiResult<EnrollResponse> {
        val url = "${apiBaseUrl.trimEnd('/')}/v1/cert/renew"
        val jsonBody = OutboundJson.encodeToString(
            CertRenewRequest.serializer(),
            CertRenewRequest(csrPem = csrPem),
        )
        val httpRequest = Request.Builder()
            .url(url)
            .header("Content-Type", "application/json")
            .post(jsonBody.toRequestBody(JSON_MEDIA_TYPE))
            .build()

        return when (val result = executeRaw(client, httpRequest)) {
            is RawResponse.NetworkError -> ApiResult.Failure(
                statusCode = null,
                message = result.error.message ?: "Network error renewing certificate",
            )

            is RawResponse.Http -> {
                val (code, body, fallback) = result
                when {
                    code in 200..299 -> try {
                        val response = InboundJson.decodeFromString(EnrollResponse.serializer(), body)
                        ApiResult.Success(response)
                    } catch (e: SerializationException) {
                        ApiResult.Failure(code, "Invalid /v1/cert/renew response: ${e.message}")
                    } catch (e: IllegalArgumentException) {
                        ApiResult.Failure(code, "Invalid /v1/cert/renew response: ${e.message}")
                    }

                    code == 403 -> ApiResult.Revoked(
                        extractErrorMessage(body, "Device certificate has been revoked (403)"),
                    )

                    code == 401 -> ApiResult.Unauthorized(
                        extractErrorMessage(body, "Client certificate was rejected (401)"),
                    )

                    else -> ApiResult.Failure(
                        statusCode = code,
                        message = extractErrorMessage(body, "Certificate renewal failed (HTTP $code${formatSuffix(fallback)})"),
                    )
                }
            }
        }
    }

    private sealed interface RawResponse {
        data class Http(val code: Int, val body: String, val message: String) : RawResponse
        data class NetworkError(val error: IOException) : RawResponse
    }

    private suspend fun executeRaw(client: OkHttpClient, request: Request): RawResponse =
        suspendCancellableCoroutine { continuation ->
            val call = client.newCall(request)
            // The mTLS client has no read timeout, for the WebSocket's sake. Without a limit here a
            // silent server would hold up an enrollment or a renewal for ever.
            call.timeout().timeout(CALL_TIMEOUT_SECONDS, TimeUnit.SECONDS)
            continuation.invokeOnCancellation { call.cancel() }
            call.enqueue(object : Callback {
                override fun onFailure(call: Call, e: IOException) {
                    if (continuation.isActive) {
                        continuation.resume(RawResponse.NetworkError(e))
                    }
                }

                override fun onResponse(call: Call, response: Response) {
                    response.use { res ->
                        val body = try {
                            res.body.string()
                        } catch (e: IOException) {
                            if (continuation.isActive) {
                                continuation.resume(RawResponse.NetworkError(e))
                            }
                            return
                        }
                        if (continuation.isActive) {
                            continuation.resume(
                                RawResponse.Http(
                                    code = res.code,
                                    body = body,
                                    message = res.message,
                                ),
                            )
                        }
                    }
                }
            })
        }

    private fun extractErrorMessage(body: String, defaultMessage: String): String {
        val trimmed = body.trim()
        if (trimmed.isEmpty()) return defaultMessage
        return try {
            val element = InboundJson.decodeFromString(JsonObject.serializer(), trimmed)
            element["error"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
                ?: element["message"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
                ?: element["detail"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
                ?: defaultMessage
        } catch (_: Exception) {
            trimmed.take(240)
        }
    }

    private fun formatSuffix(message: String): String =
        if (message.isBlank()) "" else " $message"

    private companion object {
        const val CALL_TIMEOUT_SECONDS = 45L
        val JSON_MEDIA_TYPE = "application/json; charset=utf-8".toMediaType()
    }
}
