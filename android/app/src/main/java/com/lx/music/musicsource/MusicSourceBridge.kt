package com.lx.music.musicsource

/**
 * JNI bridge to liblx_music_android.so (rust-core native music sources).
 *
 * Symbol names must stay in sync with rust-core/crates/android/src/music_source_ffi.rs:
 * Java_com_lx_music_musicsource_MusicSourceBridge_<method>
 */
object MusicSourceBridge {

    /**
     * 可恢复式加载：库缺失或 ABI 不匹配时只降级，不让 JVM 污染 object 初始化。
     * 调用方需通过 [isAvailable] 判断是否可用。
     */
    @Volatile
    var isAvailable: Boolean = false
        private set

    private val loadLock = Any()

    @Volatile
    private var loadAttempted = false

    private fun ensureLoaded(): Boolean {
        if (loadAttempted) return isAvailable
        synchronized(loadLock) {
            if (loadAttempted) return isAvailable
            loadAttempted = true
            try {
                System.loadLibrary("lx_music_android")
                isAvailable = true
            } catch (t: Throwable) {
                isAvailable = false
                android.util.Log.e("MusicSourceBridge", "Failed to load liblx_music_android.so", t)
            }
        }
        return isAvailable
    }

    init {
        ensureLoaded()
    }

    external fun initialize()

    external fun isInitialized(): Boolean

    /** @return JSON envelope: {"ok":true,"data":[...]} | {"ok":false,"error":"..."} */
    external fun search(sourceId: String, keyword: String, page: Int, limit: Int): String

    external fun getMusicUrl(musicInfoJson: String, quality: String): String

    external fun getLyric(musicInfoJson: String): String

    external fun getPic(musicInfoJson: String): String

    external fun testSource(sourceId: String, keyword: String, limit: Int): String

    external fun testAllSources(keyword: String, limit: Int): String

    external fun findMusicCrossSource(musicInfoJson: String): String

    external fun getAvailableSources(): String

    // QQ 音乐登录态（qq_auth）
    external fun qqParseCookie(cookie: String): String

    external fun qqSetCredential(credentialJson: String): String

    external fun qqGetCredential(): String

    external fun qqClearCredential(): String

    external fun qqEnsureSession(): String

    external fun qqRefreshCredential(): String

    external fun qqLoginInfo(): String

    external fun qqQrCreate(): String

    external fun qqQrCheck(key: String): String

    // 网易云音乐登录态（wy_auth）
    external fun wyParseCookie(cookie: String): String

    external fun wySetCredential(credentialJson: String): String

    external fun wyGetCredential(): String

    external fun wyClearCredential(): String

    external fun wyValidate(): String

    external fun wyQrCreate(): String

    external fun wyQrCheck(key: String): String

    // 汽水音乐登录态（qishui_auth）
    external fun qsParseCookie(cookie: String): String

    external fun qsSetCredential(credentialJson: String): String

    external fun qsGetCredential(): String

    external fun qsClearCredential(): String

    external fun qsValidate(): String

    external fun qsQrCreate(): String

    external fun qsQrCheck(key: String): String

    // 酷狗音乐登录态（kg_auth）
    external fun kgSetCredential(credentialJson: String): String

    external fun kgGetCredential(): String

    external fun kgClearCredential(): String

    external fun kgLogout(): String

    external fun kgQrCreate(): String

    external fun kgQrCheck(key: String): String

    external fun kgValidate(): String

    // 酷我音乐登录态（kw_auth）
    external fun kwParseCookie(cookie: String): String

    external fun kwSetCredential(credentialJson: String): String

    external fun kwGetCredential(): String

    external fun kwClearCredential(): String

    external fun kwValidate(): String
}