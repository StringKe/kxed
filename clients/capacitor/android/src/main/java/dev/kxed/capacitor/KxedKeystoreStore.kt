package dev.kxed.capacitor

import android.content.Context
import android.content.SharedPreferences
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey

/** Manages Bearer tokens exclusively via Android Keystore EncryptedSharedPreferences (no plaintext fallback). */
class KxedKeystoreStore(
    private val context: Context,
    private val prefsName: String = "kxed_capacitor_secure_auth"
) {
    companion object {
        private const val KEY_BEARER_TOKEN = "bearer_token"
    }

    private fun openEncryptedPrefs(): SharedPreferences {
        val masterKey = MasterKey.Builder(context)
            .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
            .build()
        return EncryptedSharedPreferences.create(
            context,
            prefsName,
            masterKey,
            EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
            EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM
        )
    }

    fun isAvailable(): Boolean {
        return try {
            openEncryptedPrefs()
            true
        } catch (_: Throwable) {
            false
        }
    }

    fun saveToken(token: String) {
        try {
            val prefs = openEncryptedPrefs()
            val committed = prefs.edit().putString(KEY_BEARER_TOKEN, token).commit()
            if (!committed) {
                throw SecurityException("Failed to commit token into Android Keystore EncryptedSharedPreferences")
            }
        } catch (t: Throwable) {
            throw SecurityException("Android Keystore unavailable; refusing plaintext token fallback: ${t.message}", t)
        }
    }

    fun loadToken(): String? {
        return try {
            val prefs = openEncryptedPrefs()
            prefs.getString(KEY_BEARER_TOKEN, null)
        } catch (t: Throwable) {
            throw SecurityException("Android Keystore read failed: ${t.message}", t)
        }
    }

    fun clearToken() {
        try {
            val prefs = openEncryptedPrefs()
            prefs.edit().remove(KEY_BEARER_TOKEN).commit()
        } catch (t: Throwable) {
            throw SecurityException("Android Keystore clear failed: ${t.message}", t)
        }
    }
}
