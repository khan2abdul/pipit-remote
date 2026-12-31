package dev.pipit.remote

import android.content.Context
import android.content.SharedPreferences
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

data class SavedDesktop(
    val host: String,
    val port: Int,
    val deviceName: String,
    val deviceId: String,
    val pinHex: String,
)

@Serializable
private data class StoredDesktop(
    val host: String,
    val port: Int,
    val deviceName: String,
    val deviceId: String,
    val pinHex: String,
)

class PipitStorage(context: Context) {
    private val prefs: SharedPreferences =
        context.getSharedPreferences("pipit_secure_v2", Context.MODE_PRIVATE)

    init {
        migrateLegacy(context)
    }

    fun load(): SavedDesktop? {
        val blob = prefs.getString("desktop", null) ?: return null
        return try {
            val bytes = Base64.decode(blob, Base64.NO_WRAP)
            if (bytes.size < 13) return null
            val iv = bytes.copyOfRange(0, 12)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, encryptionKey(), GCMParameterSpec(128, iv))
            val plain = cipher.doFinal(bytes, 12, bytes.size - 12)
            val stored = PipitJson.decodeFromString<StoredDesktop>(plain.toString(Charsets.UTF_8))
            SavedDesktop(stored.host, stored.port, stored.deviceName, stored.deviceId, stored.pinHex)
        } catch (_: Exception) {
            null
        }
    }

    fun save(desktop: SavedDesktop) {
        val plain = PipitJson.encodeToString(
            StoredDesktop(
                host = desktop.host,
                port = desktop.port,
                deviceName = desktop.deviceName,
                deviceId = desktop.deviceId,
                pinHex = desktop.pinHex,
            ),
        ).toByteArray(Charsets.UTF_8)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, encryptionKey())
        val encrypted = cipher.doFinal(plain)
        val blob = Base64.encodeToString(cipher.iv + encrypted, Base64.NO_WRAP)
        prefs.edit().putString("desktop", blob).apply()
    }

    fun clear() {
        prefs.edit().remove("desktop").apply()
    }

    private fun encryptionKey(): SecretKey {
        val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (keyStore.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val generator =
            KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec.Builder(
                ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .setRandomizedEncryptionRequired(true)
                .build(),
        )
        return generator.generateKey()
    }

    @Suppress("DEPRECATION")
    private fun migrateLegacy(context: Context) {
        if (prefs.contains("desktop")) return
        try {
            val legacy = EncryptedSharedPreferences.create(
                context,
                "pipit_secure",
                MasterKey.Builder(context)
                    .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
                    .build(),
                EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
                EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM,
            )
            val host = legacy.getString("host", null) ?: return
            val deviceId = legacy.getString("device_id", null) ?: return
            val pin = legacy.getString("pin_hex", null) ?: return
            save(
                SavedDesktop(
                    host = host,
                    port = legacy.getInt("port", 8443),
                    deviceName = legacy.getString("device_name", "Android phone") ?: "Android phone",
                    deviceId = deviceId,
                    pinHex = pin,
                ),
            )
            legacy.edit().clear().apply()
        } catch (_: Exception) {
        }
    }

    companion object {
        const val ALIAS = "pipit_storage_key"
    }
}
