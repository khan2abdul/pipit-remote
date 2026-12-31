package dev.pipit.remote

import android.content.Context
import android.content.SharedPreferences
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey

data class SavedDesktop(
    val host: String,
    val port: Int,
    val deviceName: String,
    val deviceId: String,
    val pinHex: String,
)

class PipitStorage(context: Context) {
    private val prefs: SharedPreferences = run {
        val masterKey = MasterKey.Builder(context)
            .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
            .build()
        EncryptedSharedPreferences.create(
            context,
            "pipit_secure",
            masterKey,
            EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
            EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM,
        )
    }

    fun load(): SavedDesktop? {
        val host = prefs.getString("host", null) ?: return null
        val deviceId = prefs.getString("device_id", null) ?: return null
        val pin = prefs.getString("pin_hex", null) ?: return null
        return SavedDesktop(
            host = host,
            port = prefs.getInt("port", 8443),
            deviceName = prefs.getString("device_name", "Android phone") ?: "Android phone",
            deviceId = deviceId,
            pinHex = pin,
        )
    }

    fun save(desktop: SavedDesktop) {
        prefs.edit()
            .putString("host", desktop.host)
            .putInt("port", desktop.port)
            .putString("device_name", desktop.deviceName)
            .putString("device_id", desktop.deviceId)
            .putString("pin_hex", desktop.pinHex)
            .apply()
    }

    fun clear() {
        prefs.edit().clear().apply()
    }
}
