package io.github.m4r1vs.heycomputer.wear.data

import android.content.Context
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.preferencesDataStore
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
)

interface WearPrefsRepository {
    val prefs: StateFlow<WearPrefs>
    suspend fun setBackgroundConnectionEnabled(enabled: Boolean)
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
                    )
                }
        }
    }

    override suspend fun setBackgroundConnectionEnabled(enabled: Boolean) {
        dataStore.edit { it[KEY_BACKGROUND_CONNECTION] = enabled }
        _prefs.update { it.copy(backgroundConnectionEnabled = enabled) }
    }

    private companion object {
        val KEY_BACKGROUND_CONNECTION = booleanPreferencesKey("background_connection_enabled")
    }
}
