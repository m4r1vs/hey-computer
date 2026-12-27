package io.github.m4r1vs.heycomputer.wear.data

import android.content.Context
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import io.github.m4r1vs.heycomputer.data.SyncedPhonePalette
import io.github.m4r1vs.heycomputer.data.WearThemeSyncProtocol
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

private val Context.wearPrefsDataStore by preferencesDataStore(name = "hey_computer_wear_prefs")

data class WearPrefs(
    val backgroundConnectionEnabled: Boolean = true,
    val matchPhoneTheme: Boolean = true,
    val syncedPhonePalette: SyncedPhonePalette? = null,
)

interface WearPrefsRepository {
    val prefs: StateFlow<WearPrefs>
    suspend fun setBackgroundConnectionEnabled(enabled: Boolean)
    suspend fun setMatchPhoneTheme(enabled: Boolean)
    suspend fun saveSyncedPhonePalette(palette: SyncedPhonePalette)
}

class DataStoreWearPrefsStore(
    context: Context,
    scope: CoroutineScope,
) : WearPrefsRepository {
    private val dataStore = context.applicationContext.wearPrefsDataStore

    private val _prefs = MutableStateFlow(WearPrefs())
    override val prefs: StateFlow<WearPrefs> = _prefs.asStateFlow()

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
                .collect { values ->
                    _prefs.value = WearPrefs(
                        backgroundConnectionEnabled = values[KEY_BACKGROUND_CONNECTION] ?: true,
                        matchPhoneTheme = values[KEY_MATCH_PHONE_THEME] ?: true,
                        syncedPhonePalette = WearThemeSyncProtocol.decode(values[KEY_SYNCED_PHONE_PALETTE]),
                    )
                }
        }
    }

    override suspend fun setBackgroundConnectionEnabled(enabled: Boolean) {
        dataStore.edit { it[KEY_BACKGROUND_CONNECTION] = enabled }
        _prefs.update { it.copy(backgroundConnectionEnabled = enabled) }
    }

    override suspend fun setMatchPhoneTheme(enabled: Boolean) {
        dataStore.edit { it[KEY_MATCH_PHONE_THEME] = enabled }
        _prefs.update { it.copy(matchPhoneTheme = enabled) }
    }

    override suspend fun saveSyncedPhonePalette(palette: SyncedPhonePalette) {
        val encoded = WearThemeSyncProtocol.encode(palette)
        dataStore.edit { it[KEY_SYNCED_PHONE_PALETTE] = encoded }
        _prefs.update { it.copy(syncedPhonePalette = palette) }
    }

    private companion object {
        val KEY_BACKGROUND_CONNECTION = booleanPreferencesKey("background_connection_enabled")
        val KEY_MATCH_PHONE_THEME = booleanPreferencesKey("match_phone_theme")
        val KEY_SYNCED_PHONE_PALETTE = stringPreferencesKey("synced_phone_palette_json")
    }
}
