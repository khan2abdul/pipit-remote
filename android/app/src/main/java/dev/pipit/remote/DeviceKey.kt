package dev.pipit.remote

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.Signature
import java.security.spec.ECGenParameterSpec

object DeviceKey {
    private const val ALIAS = "pipit_device_key"
    private const val PROVIDER = "AndroidKeyStore"

    fun publicKeyDer(): ByteArray = keyPair().public.encoded

    fun signNonce(nonce: String): ByteArray {
        val signature = Signature.getInstance("SHA256withECDSA")
        signature.initSign(keyPair().private)
        signature.update("pipit-auth-v1".toByteArray(Charsets.UTF_8))
        signature.update(nonce.toByteArray(Charsets.UTF_8))
        return signature.sign()
    }

    fun delete() {
        val keyStore = KeyStore.getInstance(PROVIDER).apply { load(null) }
        if (keyStore.containsAlias(ALIAS)) {
            keyStore.deleteEntry(ALIAS)
        }
    }

    fun base64Url(bytes: ByteArray): String =
        Base64.encodeToString(bytes, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)

    private fun keyPair(): java.security.KeyPair {
        val keyStore = KeyStore.getInstance(PROVIDER).apply { load(null) }
        val privateKey = keyStore.getKey(ALIAS, null) as? java.security.PrivateKey
        val publicKey = keyStore.getCertificate(ALIAS)?.publicKey
        if (privateKey != null && publicKey != null) {
            return java.security.KeyPair(publicKey, privateKey)
        }

        val generator = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, PROVIDER)
        val spec = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .setUserAuthenticationRequired(false)
            .build()
        generator.initialize(spec)
        return generator.generateKeyPair()
    }
}
