package cn.toside.music.mobile

import android.content.Context
import android.os.Build
import android.provider.Settings
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import com.facebook.react.module.annotations.ReactModule
import java.security.KeyStore
import java.security.MessageDigest
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * 音乐账号凭据的静态加密存储：Android 6.0+ 使用 Android Keystore 内不可导出的 AES-256-GCM 密钥，
 * Android 5.x 没有 Keystore AES-GCM，退化为设备信息派生的 AES-256-GCM 密钥（仍不以明文落盘）。
 * SharedPreferences 只落盘 "base64(iv):base64(ciphertext)"，不会出现明文 token。
 * key 参数由 JS 传入（如 tx / kg / kw），这里仅做普通字符串键名。
 */
@ReactModule(name = CredentialStoreModule.NAME)
class CredentialStoreModule(private val reactContext: ReactApplicationContext) : ReactContextBaseJavaModule(reactContext) {

    companion object {
        const val NAME = "CredentialStore"
        private const val TAG = "CredentialStore"
        private const val KEY_ALIAS = "lx_credential_key_v1"
        private const val PREFS_NAME = "credential_secure"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val GCM_TAG_BITS = 128
    }

    override fun getName(): String = NAME

    private val prefs by lazy {
        reactContext.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
    }

    /**
     * Android 5.x（API 21/22）没有可用的 AndroidKeyStore AES 密钥：用包名 + ANDROID_ID 派生
     * 256 位密钥。它挡不住拿到设备数据的定向读取，但可避免凭据以明文出现在 SharedPreferences 中，
     * 与 Android 6+ 的 Keystore 路径使用同一套 AES-GCM 落盘格式。
     */
    private fun getLegacyKey(): SecretKey {
        val androidId = try {
            Settings.Secure.getString(reactContext.contentResolver, Settings.Secure.ANDROID_ID) ?: ""
        } catch (t: Throwable) {
            ""
        }
        val material = "$KEY_ALIAS|${reactContext.packageName}|$androidId".toByteArray(Charsets.UTF_8)
        val digest = MessageDigest.getInstance("SHA-256").digest(material)
        return SecretKeySpec(digest, "AES")
    }

    private fun getOrCreateKey(): SecretKey {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M) return getLegacyKey()
        val keyStore = KeyStore.getInstance("AndroidKeyStore")
        keyStore.load(null)
        val existing = keyStore.getKey(KEY_ALIAS, null) as? SecretKey
        if (existing != null) return existing

        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec.Builder(
                KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .setRandomizedEncryptionRequired(true)
                .build()
        )
        return generator.generateKey()
    }

    @Synchronized
    private fun saveSync(key: String, value: String): Boolean {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateKey())
        val iv = cipher.iv
        val cipherText = cipher.doFinal(value.toByteArray(Charsets.UTF_8))
        val encoded = Base64.encodeToString(iv, Base64.NO_WRAP) +
            ":" +
            Base64.encodeToString(cipherText, Base64.NO_WRAP)
        return prefs.edit().putString(key, encoded).commit()
    }

    @Synchronized
    private fun loadSync(key: String): String? {
        val raw = prefs.getString(key, null) ?: return null
        val sep = raw.indexOf(':')
        if (sep <= 0 || sep >= raw.length - 1) {
            prefs.edit().remove(key).apply()
            return null
        }
        return try {
            val iv = Base64.decode(raw.substring(0, sep), Base64.NO_WRAP)
            val cipherText = Base64.decode(raw.substring(sep + 1), Base64.NO_WRAP)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, getOrCreateKey(), GCMParameterSpec(GCM_TAG_BITS, iv))
            String(cipher.doFinal(cipherText), Charsets.UTF_8)
        } catch (t: Throwable) {
            // 密钥被系统轮换/清除或密文损坏时丢弃该条目，相当于未登录
            Log.w(TAG, "failed to decrypt credential entry [$key], dropping it", t)
            prefs.edit().remove(key).apply()
            null
        }
    }

    @ReactMethod
    fun load(key: String, promise: Promise) {
        try {
            promise.resolve(loadSync(key))
        } catch (t: Throwable) {
            promise.reject("CREDENTIAL_LOAD_ERROR", t.message, t)
        }
    }

    @ReactMethod
    fun save(key: String, value: String, promise: Promise) {
        try {
            promise.resolve(saveSync(key, value))
        } catch (t: Throwable) {
            promise.reject("CREDENTIAL_SAVE_ERROR", t.message, t)
        }
    }

    @ReactMethod
    fun clear(key: String, promise: Promise) {
        try {
            promise.resolve(prefs.edit().remove(key).commit())
        } catch (t: Throwable) {
            promise.reject("CREDENTIAL_CLEAR_ERROR", t.message, t)
        }
    }
}
