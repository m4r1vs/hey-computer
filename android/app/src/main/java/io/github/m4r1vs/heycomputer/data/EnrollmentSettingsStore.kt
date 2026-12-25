package io.github.m4r1vs.heycomputer.data

import android.content.Context
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.core.longPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import io.github.m4r1vs.heycomputer.ui.haptics.HapticStyle
import io.github.m4r1vs.heycomputer.wire.EnrollResponse
import java.io.IOException
import java.net.URI
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

private val Context.enrollmentDataStore by preferencesDataStore(name = "hey_computer_enrollment")

data class EnrollmentState(
    val dashboardBaseUrl: String = "",
    val apiBaseUrl: String = "",
    val deviceId: String = "",
    val deviceName: String = "",
    val activeKeyAlias: String = "",
    val certPem: String = "",
    val caCertPem: String = "",
    val caFingerprint: String = "",
    val expiresAtMs: Long = 0L,
    val revoked: Boolean = false,
    val preferredLanguageTag: String = "",
    val remoteControlEnabled: Boolean = true,
    val hapticsEnabled: Boolean = true,
    val hapticStyle: String = HapticStyle.CRISP.id,
    val autoUpdateEnabled: Boolean = true,
) {
    val isEnrolled: Boolean
        get() = apiBaseUrl.isNotBlank() &&
            activeKeyAlias.isNotBlank() &&
            certPem.isNotBlank() &&
            !revoked
}

object UrlNormalizer {
    private val LOOPBACK_HOSTS = setOf("localhost", "127.0.0.1", "[::1]", "::1")
    private val IPV4_REGEX = Regex("""^\d{1,3}(\.\d{1,3}){3}$""")

    fun normalizeBaseUrl(raw: String): Result<String> {
        val trimmed = raw.trim().trimEnd('/')
        if (trimmed.isEmpty()) {
            return Result.failure(IllegalArgumentException("URL cannot be empty"))
        }
        val uri = try {
            URI(trimmed)
        } catch (e: Exception) {
            return Result.failure(IllegalArgumentException("Invalid URL: ${e.message ?: trimmed}", e))
        }
        val scheme = uri.scheme?.lowercase()
            ?: return Result.failure(IllegalArgumentException("URL must include https://"))
        val host = uri.host?.lowercase()
            ?: return Result.failure(IllegalArgumentException("URL must include a hostname"))
        if (uri.rawQuery != null || uri.rawFragment != null) {
            return Result.failure(IllegalArgumentException("Base URL must not contain query parameters or fragments"))
        }
        val isLoopback = host in LOOPBACK_HOSTS
        when (scheme) {
            "https" -> Unit
            "http" -> if (!isLoopback) {
                return Result.failure(
                    IllegalArgumentException("HTTPS is required for non-loopback hosts"),
                )
            }
            else -> return Result.failure(IllegalArgumentException("Unsupported URL scheme: $scheme"))
        }
        val formattedHost = if (host.contains(':') && !host.startsWith('[')) "[$host]" else host
        val portPart = if (uri.port != -1) ":${uri.port}" else ""
        val pathPart = uri.rawPath?.trimEnd('/').orEmpty()
        return Result.success("$scheme://$formattedHost$portPart$pathPart")
    }

    fun deriveWsUrl(apiBaseUrl: String): String {
        val trimmed = apiBaseUrl.trim().trimEnd('/')
        val wsBase = when {
            trimmed.startsWith("https://", ignoreCase = true) -> "wss://" + trimmed.substring(8)
            trimmed.startsWith("http://", ignoreCase = true) -> "ws://" + trimmed.substring(7)
            else -> trimmed
        }
        return if (wsBase.endsWith("/v1/ws")) wsBase else "$wsBase/v1/ws"
    }

    /** How the app names a server to the user: host, and port if it has one. */
    fun serverName(baseUrl: String): String =
        baseUrl.substringAfter("://").substringBefore('/')

    fun suggestApiUrl(dashboardBaseUrl: String): String {
        val trimmed = dashboardBaseUrl.trim().trimEnd('/')
        if (trimmed.isEmpty()) return ""
        val uri = try {
            URI(trimmed)
        } catch (_: Exception) {
            return trimmed
        }
        val scheme = uri.scheme?.lowercase() ?: return trimmed
        if (scheme != "https" && scheme != "http") return trimmed
        val host = uri.host ?: return trimmed
        val lowerHost = host.lowercase()
        val isLoopback = lowerHost in LOOPBACK_HOSTS
        val isIpLiteral = lowerHost.contains(':') || IPV4_REGEX.matches(lowerHost)
        if (lowerHost.startsWith("api.") || isLoopback || isIpLiteral) {
            return trimmed
        }
        val portPart = if (uri.port != -1) ":${uri.port}" else ""
        return "$scheme://api.$host$portPart"
    }
}

interface EnrollmentStore {
    val state: StateFlow<EnrollmentState>

    suspend fun saveEnrollment(
        dashboardBaseUrl: String,
        apiBaseUrl: String,
        deviceId: String,
        deviceName: String,
        activeKeyAlias: String,
        certPem: String,
        caCertPem: String,
        caFingerprint: String,
        expiresAtMs: Long,
    )

    suspend fun updateRotatedCert(newAlias: String, response: EnrollResponse)

    suspend fun updateDeviceName(name: String)

    suspend fun markRevoked()

    suspend fun setPreferredLanguageTag(tag: String)

    suspend fun setRemoteControlEnabled(enabled: Boolean)

    suspend fun setHapticsEnabled(enabled: Boolean)

    suspend fun setHapticStyle(styleId: String)

    suspend fun setAutoUpdateEnabled(enabled: Boolean)

    suspend fun clearEnrollment()
}

class DataStoreEnrollmentSettingsStore(
    context: Context,
    scope: CoroutineScope,
) : EnrollmentStore {
    private val dataStore = context.applicationContext.enrollmentDataStore

    private val _state = MutableStateFlow(EnrollmentState())
    override val state: StateFlow<EnrollmentState> = _state.asStateFlow()

    private val _isLoaded = MutableStateFlow(false)
    val isLoaded: StateFlow<Boolean> = _isLoaded.asStateFlow()

    init {
        scope.launch {
            dataStore.data
                .catch { error ->
                    if (error is IOException) {
                        emit(emptyPreferences())
                    } else {
                        throw error
                    }
                }
                .collect { prefs ->
                    _state.value = prefs.toEnrollmentState()
                    _isLoaded.value = true
                }
        }
    }

    suspend fun awaitLoaded() {
        isLoaded.first { it }
    }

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
        dataStore.edit { prefs ->
            prefs[KEY_DASHBOARD_BASE_URL] = dashboardBaseUrl
            prefs[KEY_API_BASE_URL] = apiBaseUrl
            prefs[KEY_DEVICE_ID] = deviceId
            prefs[KEY_DEVICE_NAME] = deviceName
            prefs[KEY_ACTIVE_KEY_ALIAS] = activeKeyAlias
            prefs[KEY_CERT_PEM] = certPem
            prefs[KEY_CA_CERT_PEM] = caCertPem
            prefs[KEY_CA_FINGERPRINT] = caFingerprint
            prefs[KEY_EXPIRES_AT_MS] = expiresAtMs
            prefs[KEY_REVOKED] = false
        }
        _state.update {
            it.copy(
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
    }

    override suspend fun updateRotatedCert(newAlias: String, response: EnrollResponse) {
        dataStore.edit { prefs ->
            prefs[KEY_DEVICE_ID] = response.deviceId
            prefs[KEY_ACTIVE_KEY_ALIAS] = newAlias
            prefs[KEY_CERT_PEM] = response.certPem
            prefs[KEY_CA_CERT_PEM] = response.caCertPem
            prefs[KEY_CA_FINGERPRINT] = response.caFingerprint
            prefs[KEY_EXPIRES_AT_MS] = response.expiresAtMs
            prefs[KEY_REVOKED] = false
        }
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
        dataStore.edit { prefs ->
            prefs[KEY_DEVICE_NAME] = name
        }
        _state.update { it.copy(deviceName = name) }
    }

    override suspend fun markRevoked() {
        dataStore.edit { prefs ->
            prefs[KEY_REVOKED] = true
        }
        _state.update { it.copy(revoked = true) }
    }

    override suspend fun setPreferredLanguageTag(tag: String) {
        dataStore.edit { prefs ->
            prefs[KEY_PREFERRED_LANGUAGE_TAG] = tag
        }
        _state.update { it.copy(preferredLanguageTag = tag) }
    }

    override suspend fun setRemoteControlEnabled(enabled: Boolean) {
        dataStore.edit { prefs ->
            prefs[KEY_REMOTE_CONTROL_ENABLED] = enabled
        }
        _state.update { it.copy(remoteControlEnabled = enabled) }
    }

    override suspend fun setHapticsEnabled(enabled: Boolean) {
        dataStore.edit { prefs ->
            prefs[KEY_HAPTICS_ENABLED] = enabled
        }
        _state.update { it.copy(hapticsEnabled = enabled) }
    }

    override suspend fun setHapticStyle(styleId: String) {
        val normalized = HapticStyle.fromId(styleId).id
        dataStore.edit { prefs ->
            prefs[KEY_HAPTIC_STYLE] = normalized
        }
        _state.update { it.copy(hapticStyle = normalized) }
    }

    override suspend fun setAutoUpdateEnabled(enabled: Boolean) {
        dataStore.edit { prefs ->
            prefs[KEY_AUTO_UPDATE_ENABLED] = enabled
        }
        _state.update { it.copy(autoUpdateEnabled = enabled) }
    }

    override suspend fun clearEnrollment() {
        var savedLang = ""
        var savedRemoteControl = true
        var savedHapticsEnabled = true
        var savedHapticStyle = HapticStyle.CRISP.id
        var savedAutoUpdate = true
        dataStore.edit { prefs ->
            savedLang = prefs[KEY_PREFERRED_LANGUAGE_TAG].orEmpty()
            savedRemoteControl = prefs[KEY_REMOTE_CONTROL_ENABLED] ?: true
            savedHapticsEnabled = prefs[KEY_HAPTICS_ENABLED] ?: true
            savedHapticStyle = prefs[KEY_HAPTIC_STYLE] ?: HapticStyle.CRISP.id
            savedAutoUpdate = prefs[KEY_AUTO_UPDATE_ENABLED] ?: true
            prefs.clear()
            if (savedLang.isNotEmpty()) {
                prefs[KEY_PREFERRED_LANGUAGE_TAG] = savedLang
            }
            prefs[KEY_REMOTE_CONTROL_ENABLED] = savedRemoteControl
            prefs[KEY_HAPTICS_ENABLED] = savedHapticsEnabled
            prefs[KEY_HAPTIC_STYLE] = savedHapticStyle
            prefs[KEY_AUTO_UPDATE_ENABLED] = savedAutoUpdate
        }
        _state.value = EnrollmentState(
            preferredLanguageTag = savedLang,
            remoteControlEnabled = savedRemoteControl,
            hapticsEnabled = savedHapticsEnabled,
            hapticStyle = savedHapticStyle,
            autoUpdateEnabled = savedAutoUpdate,
        )
    }

    private fun Preferences.toEnrollmentState(): EnrollmentState = EnrollmentState(
        dashboardBaseUrl = this[KEY_DASHBOARD_BASE_URL].orEmpty(),
        apiBaseUrl = this[KEY_API_BASE_URL].orEmpty(),
        deviceId = this[KEY_DEVICE_ID].orEmpty(),
        deviceName = this[KEY_DEVICE_NAME].orEmpty(),
        activeKeyAlias = this[KEY_ACTIVE_KEY_ALIAS].orEmpty(),
        certPem = this[KEY_CERT_PEM].orEmpty(),
        caCertPem = this[KEY_CA_CERT_PEM].orEmpty(),
        caFingerprint = this[KEY_CA_FINGERPRINT].orEmpty(),
        expiresAtMs = this[KEY_EXPIRES_AT_MS] ?: 0L,
        revoked = this[KEY_REVOKED] ?: false,
        preferredLanguageTag = this[KEY_PREFERRED_LANGUAGE_TAG].orEmpty(),
        remoteControlEnabled = this[KEY_REMOTE_CONTROL_ENABLED] ?: true,
        hapticsEnabled = this[KEY_HAPTICS_ENABLED] ?: true,
        hapticStyle = this[KEY_HAPTIC_STYLE] ?: HapticStyle.CRISP.id,
        autoUpdateEnabled = this[KEY_AUTO_UPDATE_ENABLED] ?: true,
    )

    private companion object {
        val KEY_DASHBOARD_BASE_URL = stringPreferencesKey("dashboard_base_url")
        val KEY_API_BASE_URL = stringPreferencesKey("api_base_url")
        val KEY_DEVICE_ID = stringPreferencesKey("device_id")
        val KEY_DEVICE_NAME = stringPreferencesKey("device_name")
        val KEY_ACTIVE_KEY_ALIAS = stringPreferencesKey("active_key_alias")
        val KEY_CERT_PEM = stringPreferencesKey("cert_pem")
        val KEY_CA_CERT_PEM = stringPreferencesKey("ca_cert_pem")
        val KEY_CA_FINGERPRINT = stringPreferencesKey("ca_fingerprint")
        val KEY_EXPIRES_AT_MS = longPreferencesKey("expires_at_ms")
        val KEY_REVOKED = booleanPreferencesKey("revoked")
        val KEY_PREFERRED_LANGUAGE_TAG = stringPreferencesKey("preferred_language_tag")
        val KEY_REMOTE_CONTROL_ENABLED = booleanPreferencesKey("remote_control_enabled")
        val KEY_HAPTICS_ENABLED = booleanPreferencesKey("haptics_enabled")
        val KEY_HAPTIC_STYLE = stringPreferencesKey("haptic_style")
        val KEY_AUTO_UPDATE_ENABLED = booleanPreferencesKey("auto_update_enabled")
    }
}
