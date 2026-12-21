package com.lx.music

/**
 * 可恢复式加载 liblx_music_android.so，供 core / player / lyric 三个桥接对象共用。
 * 库缺失或 ABI 不匹配时只降级为不可用，不让 UnsatisfiedLinkError 污染各 object 的初始化。
 */
object NativeLib {

    @Volatile
    var isAvailable: Boolean = false
        private set

    private val loadLock = Any()

    @Volatile
    private var loadAttempted = false

    fun ensureLoaded(): Boolean {
        if (loadAttempted) return isAvailable
        synchronized(loadLock) {
            if (loadAttempted) return isAvailable
            loadAttempted = true
            try {
                System.loadLibrary("lx_music_android")
                isAvailable = true
            } catch (t: Throwable) {
                isAvailable = false
                android.util.Log.e("NativeLib", "Failed to load liblx_music_android.so", t)
            }
        }
        return isAvailable
    }
}
