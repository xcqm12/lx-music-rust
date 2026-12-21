package cn.toside.music.mobile

import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import com.facebook.react.module.annotations.ReactModule
import com.lx.music.musicsource.MusicSourceBridge
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

/**
 * Bridge for rust-core native music sources. Kept separate from LXMusicCore
 * (src/rust based source scripts) so the settings test page cannot affect
 * existing search/playback flows.
 *
 * JNI calls block while Rust awaits HTTP, so they must not run on the React
 * Native native-modules queue (otherwise parallel source searches serialize
 * and every other native module call stalls behind them).
 */
@ReactModule(name = "RustSource")
class RustSourceModule(reactContext: ReactApplicationContext) : ReactContextBaseJavaModule(reactContext) {

    companion object {
        const val NAME = "RustSource"
        private const val LIB_UNAVAILABLE = "{\"ok\":false,\"error\":\"liblx_music_android.so 未加载\"}"
        private val worker: ExecutorService = Executors.newCachedThreadPool()
    }

    override fun getName(): String = NAME

    private fun isReady(): Boolean = MusicSourceBridge.isAvailable && MusicSourceBridge.isInitialized()

    private fun runAsync(promise: Promise, errorCode: String, block: () -> String) {
        if (!isReady()) {
            promise.resolve(LIB_UNAVAILABLE)
            return
        }
        worker.execute {
            try {
                promise.resolve(block())
            } catch (t: Throwable) {
                promise.reject(errorCode, t.message, t)
            }
        }
    }

    @ReactMethod
    fun isAvailable(promise: Promise) {
        try {
            promise.resolve(isReady())
        } catch (t: Throwable) {
            promise.resolve(false)
        }
    }

    @ReactMethod
    fun testAllSources(keyword: String, limit: Int, promise: Promise) {
        runAsync(promise, "NATIVE_SOURCE_ERROR") {
            MusicSourceBridge.testAllSources(keyword, limit)
        }
    }

    @ReactMethod
    fun testSource(sourceId: String, keyword: String, limit: Int, promise: Promise) {
        runAsync(promise, "NATIVE_SOURCE_ERROR") {
            MusicSourceBridge.testSource(sourceId, keyword, limit)
        }
    }

    @ReactMethod
    fun search(sourceId: String, keyword: String, page: Int, limit: Int, promise: Promise) {
        runAsync(promise, "NATIVE_SEARCH_ERROR") {
            MusicSourceBridge.search(sourceId, keyword, page, limit)
        }
    }

    @ReactMethod
    fun getMusicUrl(musicInfoJson: String, quality: String, promise: Promise) {
        runAsync(promise, "NATIVE_URL_ERROR") {
            MusicSourceBridge.getMusicUrl(musicInfoJson, quality)
        }
    }

    @ReactMethod
    fun getLyric(musicInfoJson: String, promise: Promise) {
        runAsync(promise, "NATIVE_LYRIC_ERROR") {
            MusicSourceBridge.getLyric(musicInfoJson)
        }
    }

    @ReactMethod
    fun getPic(musicInfoJson: String, promise: Promise) {
        runAsync(promise, "NATIVE_PIC_ERROR") {
            MusicSourceBridge.getPic(musicInfoJson)
        }
    }

    @ReactMethod
    fun getAvailableSources(promise: Promise) {
        runAsync(promise, "NATIVE_SOURCES_ERROR") {
            MusicSourceBridge.getAvailableSources()
        }
    }

    @ReactMethod
    fun qqParseCookie(cookie: String, promise: Promise) {
        runAsync(promise, "QQ_AUTH_ERROR") {
            MusicSourceBridge.qqParseCookie(cookie)
        }
    }

    @ReactMethod
    fun qqSetCredential(credentialJson: String, promise: Promise) {
        runAsync(promise, "QQ_AUTH_ERROR") {
            MusicSourceBridge.qqSetCredential(credentialJson)
        }
    }

    @ReactMethod
    fun qqGetCredential(promise: Promise) {
        runAsync(promise, "QQ_AUTH_ERROR") {
            MusicSourceBridge.qqGetCredential()
        }
    }

    @ReactMethod
    fun qqClearCredential(promise: Promise) {
        runAsync(promise, "QQ_AUTH_ERROR") {
            MusicSourceBridge.qqClearCredential()
        }
    }

    @ReactMethod
    fun qqEnsureSession(promise: Promise) {
        runAsync(promise, "QQ_AUTH_ERROR") {
            MusicSourceBridge.qqEnsureSession()
        }
    }

    @ReactMethod
    fun qqRefreshCredential(promise: Promise) {
        runAsync(promise, "QQ_AUTH_ERROR") {
            MusicSourceBridge.qqRefreshCredential()
        }
    }

    @ReactMethod
    fun qqLoginInfo(promise: Promise) {
        runAsync(promise, "QQ_AUTH_ERROR") {
            MusicSourceBridge.qqLoginInfo()
        }
    }

    @ReactMethod
    fun kgSetCredential(credentialJson: String, promise: Promise) {
        runAsync(promise, "KG_AUTH_ERROR") {
            MusicSourceBridge.kgSetCredential(credentialJson)
        }
    }

    @ReactMethod
    fun kgGetCredential(promise: Promise) {
        runAsync(promise, "KG_AUTH_ERROR") {
            MusicSourceBridge.kgGetCredential()
        }
    }

    @ReactMethod
    fun kgClearCredential(promise: Promise) {
        runAsync(promise, "KG_AUTH_ERROR") {
            MusicSourceBridge.kgClearCredential()
        }
    }

    @ReactMethod
    fun kgLogout(promise: Promise) {
        runAsync(promise, "KG_AUTH_ERROR") {
            MusicSourceBridge.kgLogout()
        }
    }

    @ReactMethod
    fun kgQrCreate(promise: Promise) {
        runAsync(promise, "KG_AUTH_ERROR") {
            MusicSourceBridge.kgQrCreate()
        }
    }

    @ReactMethod
    fun kgQrCheck(key: String, promise: Promise) {
        runAsync(promise, "KG_AUTH_ERROR") {
            MusicSourceBridge.kgQrCheck(key)
        }
    }

    @ReactMethod
    fun kgValidate(promise: Promise) {
        runAsync(promise, "KG_AUTH_ERROR") {
            MusicSourceBridge.kgValidate()
        }
    }

    @ReactMethod
    fun kwParseCookie(cookie: String, promise: Promise) {
        runAsync(promise, "KW_AUTH_ERROR") {
            MusicSourceBridge.kwParseCookie(cookie)
        }
    }

    @ReactMethod
    fun kwSetCredential(credentialJson: String, promise: Promise) {
        runAsync(promise, "KW_AUTH_ERROR") {
            MusicSourceBridge.kwSetCredential(credentialJson)
        }
    }

    @ReactMethod
    fun kwGetCredential(promise: Promise) {
        runAsync(promise, "KW_AUTH_ERROR") {
            MusicSourceBridge.kwGetCredential()
        }
    }

    @ReactMethod
    fun kwClearCredential(promise: Promise) {
        runAsync(promise, "KW_AUTH_ERROR") {
            MusicSourceBridge.kwClearCredential()
        }
    }

    @ReactMethod
    fun kwValidate(promise: Promise) {
        runAsync(promise, "KW_AUTH_ERROR") {
            MusicSourceBridge.kwValidate()
        }
    }

    @ReactMethod
    fun qqQrCreate(promise: Promise) {
        runAsync(promise, "QQ_AUTH_ERROR") {
            MusicSourceBridge.qqQrCreate()
        }
    }

    @ReactMethod
    fun qqQrCheck(key: String, promise: Promise) {
        runAsync(promise, "QQ_AUTH_ERROR") {
            MusicSourceBridge.qqQrCheck(key)
        }
    }

    @ReactMethod
    fun wyParseCookie(cookie: String, promise: Promise) {
        runAsync(promise, "WY_AUTH_ERROR") {
            MusicSourceBridge.wyParseCookie(cookie)
        }
    }

    @ReactMethod
    fun wySetCredential(credentialJson: String, promise: Promise) {
        runAsync(promise, "WY_AUTH_ERROR") {
            MusicSourceBridge.wySetCredential(credentialJson)
        }
    }

    @ReactMethod
    fun wyGetCredential(promise: Promise) {
        runAsync(promise, "WY_AUTH_ERROR") {
            MusicSourceBridge.wyGetCredential()
        }
    }

    @ReactMethod
    fun wyClearCredential(promise: Promise) {
        runAsync(promise, "WY_AUTH_ERROR") {
            MusicSourceBridge.wyClearCredential()
        }
    }

    @ReactMethod
    fun wyValidate(promise: Promise) {
        runAsync(promise, "WY_AUTH_ERROR") {
            MusicSourceBridge.wyValidate()
        }
    }

    @ReactMethod
    fun wyQrCreate(promise: Promise) {
        runAsync(promise, "WY_AUTH_ERROR") {
            MusicSourceBridge.wyQrCreate()
        }
    }

    @ReactMethod
    fun wyQrCheck(key: String, promise: Promise) {
        runAsync(promise, "WY_AUTH_ERROR") {
            MusicSourceBridge.wyQrCheck(key)
        }
    }

    @ReactMethod
    fun qsParseCookie(cookie: String, promise: Promise) {
        runAsync(promise, "QS_AUTH_ERROR") {
            MusicSourceBridge.qsParseCookie(cookie)
        }
    }

    @ReactMethod
    fun qsSetCredential(credentialJson: String, promise: Promise) {
        runAsync(promise, "QS_AUTH_ERROR") {
            MusicSourceBridge.qsSetCredential(credentialJson)
        }
    }

    @ReactMethod
    fun qsGetCredential(promise: Promise) {
        runAsync(promise, "QS_AUTH_ERROR") {
            MusicSourceBridge.qsGetCredential()
        }
    }

    @ReactMethod
    fun qsClearCredential(promise: Promise) {
        runAsync(promise, "QS_AUTH_ERROR") {
            MusicSourceBridge.qsClearCredential()
        }
    }

    @ReactMethod
    fun qsValidate(promise: Promise) {
        runAsync(promise, "QS_AUTH_ERROR") {
            MusicSourceBridge.qsValidate()
        }
    }

    @ReactMethod
    fun qsQrCreate(promise: Promise) {
        runAsync(promise, "QS_AUTH_ERROR") {
            MusicSourceBridge.qsQrCreate()
        }
    }

    @ReactMethod
    fun qsQrCheck(key: String, promise: Promise) {
        runAsync(promise, "QS_AUTH_ERROR") {
            MusicSourceBridge.qsQrCheck(key)
        }
    }
}