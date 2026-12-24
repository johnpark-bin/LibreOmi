package org.libreomi.app.platform

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import uniffi.libreomi.PlatformFailure
import uniffi.libreomi.SecretStore

/** Keystore의 키로 암호화한 값만 앱 전용 파일에 둔다. 키는 기기 밖으로 나가지 않는다. */
class KeystoreSecrets(context: Context) : SecretStore {
    private val prefs = context.getSharedPreferences("secrets", Context.MODE_PRIVATE)

    override fun get(key: String): String? {
        val stored = prefs.getString(key, null) ?: return null
        val bytes = Base64.decode(stored, Base64.NO_WRAP)
        return guarded {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            val iv = GCMParameterSpec(TAG_BITS, bytes, 0, IV_BYTES)
            cipher.init(Cipher.DECRYPT_MODE, masterKey(), iv)
            // 다른 이름의 값과 바꿔치기하지 못하게 이름을 함께 인증한다.
            cipher.updateAAD(key.toByteArray())
            String(cipher.doFinal(bytes, IV_BYTES, bytes.size - IV_BYTES))
        }
    }

    override fun set(key: String, value: String) {
        val edit = prefs.edit()
        if (value.isEmpty()) {
            edit.remove(key)
        } else {
            val encrypted = guarded {
                val cipher = Cipher.getInstance(TRANSFORMATION)
                cipher.init(Cipher.ENCRYPT_MODE, masterKey())
                cipher.updateAAD(key.toByteArray())
                cipher.iv + cipher.doFinal(value.toByteArray())
            }
            edit.putString(key, Base64.encodeToString(encrypted, Base64.NO_WRAP))
        }
        if (!edit.commit()) throw PlatformFailure.Failed("could not write secrets")
    }

    private fun masterKey(): SecretKey {
        val store = KeyStore.getInstance(PROVIDER).apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val spec = KeyGenParameterSpec.Builder(
            ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER)
            .apply { init(spec) }
            .generateKey()
    }

    private fun <T> guarded(block: () -> T): T = try {
        block()
    } catch (e: GeneralSecurityException) {
        throw PlatformFailure.Failed("keystore: ${e.javaClass.simpleName}")
    }

    private companion object {
        const val PROVIDER = "AndroidKeyStore"
        const val ALIAS = "libreomi.secrets"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_BYTES = 12
        const val TAG_BITS = 128
    }
}
