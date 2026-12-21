package cn.toside.music.mobile

import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import com.facebook.react.module.annotations.ReactModule
import com.lx.music.core.RustCoreBridge
import com.lx.music.lyric.LyricBridge
import com.lx.music.player.PlayerBridge
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import kotlin.math.roundToInt
import org.json.JSONObject

/**
 * Bridge for the rust-core player / lyric / core helpers (liblx_music_android.so).
 *
 * 与 [RustSourceModule] 分开注册：这套桥接目前只用于接线自检，真正的播放仍然走
 * 应用原有的播放器，任何 Rust 侧的阻塞或 panic 都不应该影响正常听歌。
 *
 * 单线程队列：player/lyric 在 Rust 侧是全局单例状态，自检要按顺序执行；
 * 同时 JNI 调用会 `block_on` tokio，不能占用 RN 的 native-modules 线程。
 */
@ReactModule(name = RustCoreModule.NAME)
class RustCoreModule(reactContext: ReactApplicationContext) : ReactContextBaseJavaModule(reactContext) {

    companion object {
        const val NAME = "RustCore"
        private val worker: ExecutorService = Executors.newSingleThreadExecutor()
    }

    override fun getName(): String = NAME

    private fun unavailable(): String =
        JSONObject().put("ok", false).put("error", "liblx_music_android.so 未加载").toString()

    private fun resolve(promise: Promise, data: Any?, asJson: Boolean) {
        val envelope = JSONObject().put("ok", true)
        when {
            data == null -> envelope.put("data", JSONObject.NULL)
            asJson && data is String -> envelope.put("data", parseJson(data))
            data is Float -> envelope.put("data", (data.toDouble() * 10000.0).roundToInt() / 10000.0)
            else -> envelope.put("data", data)
        }
        promise.resolve(envelope.toString())
    }

    private fun parseJson(raw: String): Any = try {
        JSONObject(raw)
    } catch (_: Throwable) {
        try {
            JSONObject().put("__error", "not json").put("raw", raw)
        } catch (_: Throwable) {
            raw
        }
    }

    private fun runAsync(promise: Promise, errorCode: String, asJson: Boolean = false, block: () -> Any?) {
        if (!RustCoreBridge.isAvailable) {
            promise.resolve(unavailable())
            return
        }
        worker.execute {
            try {
                resolve(promise, block(), asJson)
            } catch (t: Throwable) {
                promise.reject(errorCode, t.message, t)
            }
        }
    }

    @ReactMethod
    fun isAvailable(promise: Promise) {
        try {
            promise.resolve(RustCoreBridge.isAvailable)
        } catch (t: Throwable) {
            promise.resolve(false)
        }
    }

    @ReactMethod
    fun initLogging(promise: Promise) {
        runAsync(promise, "RUST_CORE_ERROR") {
            RustCoreBridge.initLogging()
            true
        }
    }

    @ReactMethod
    fun getVersion(promise: Promise) {
        runAsync(promise, "RUST_CORE_ERROR") { RustCoreBridge.getVersion() }
    }

    @ReactMethod
    fun playerInitialize(configJson: String, promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") {
            PlayerBridge.initialize(configJson)
            true
        }
    }

    @ReactMethod
    fun playerPlay(promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") {
            PlayerBridge.play()
            true
        }
    }

    @ReactMethod
    fun playerPause(promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") {
            PlayerBridge.pause()
            true
        }
    }

    @ReactMethod
    fun playerStop(promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") {
            PlayerBridge.stop()
            true
        }
    }

    @ReactMethod
    fun playerSeek(positionMs: Double, promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") {
            PlayerBridge.seek(positionMs.toLong())
            true
        }
    }

    @ReactMethod
    fun playerSetVolume(volume: Double, promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") {
            PlayerBridge.setVolume(volume.toFloat())
            true
        }
    }

    @ReactMethod
    fun playerGetVolume(promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") { PlayerBridge.getVolume() }
    }

    @ReactMethod
    fun playerSetPlayMode(modeJson: String, promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") {
            PlayerBridge.setPlayMode(modeJson)
            true
        }
    }

    @ReactMethod
    fun playerPlayTrack(musicInfoJson: String, promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") {
            PlayerBridge.playTrack(musicInfoJson)
            true
        }
    }

    @ReactMethod
    fun playerNext(promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") {
            PlayerBridge.next()
            true
        }
    }

    @ReactMethod
    fun playerPrevious(promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") {
            PlayerBridge.previous()
            true
        }
    }

    @ReactMethod
    fun playerAddToPlaylist(musicInfoJson: String, promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") {
            PlayerBridge.addToPlaylist(musicInfoJson)
            true
        }
    }

    @ReactMethod
    fun playerGetState(promise: Promise) {
        runAsync(promise, "PLAYER_ERROR") { PlayerBridge.getState() }
    }

    @ReactMethod
    fun playerGetProgress(promise: Promise) {
        runAsync(promise, "PLAYER_ERROR", asJson = true) { PlayerBridge.getProgress() }
    }

    @ReactMethod
    fun lyricInitialize(promise: Promise) {
        runAsync(promise, "LYRIC_ERROR") {
            LyricBridge.initialize()
            true
        }
    }

    @ReactMethod
    fun lyricLoadLyric(lyricInfoJson: String, promise: Promise) {
        runAsync(promise, "LYRIC_ERROR") {
            LyricBridge.loadLyric(lyricInfoJson)
            true
        }
    }

    @ReactMethod
    fun lyricGetCurrentLyric(promise: Promise) {
        runAsync(promise, "LYRIC_ERROR", asJson = true) { LyricBridge.getCurrentLyric() }
    }

    @ReactMethod
    fun lyricGetCurrentLine(timeMs: Double, promise: Promise) {
        runAsync(promise, "LYRIC_ERROR", asJson = true) { LyricBridge.getCurrentLine(timeMs.toLong()) }
    }

    @ReactMethod
    fun lyricGetCurrentLineIndex(timeMs: Double, promise: Promise) {
        runAsync(promise, "LYRIC_ERROR") { LyricBridge.getCurrentLineIndex(timeMs.toLong()) }
    }

    @ReactMethod
    fun lyricGetTranslation(timeMs: Double, promise: Promise) {
        runAsync(promise, "LYRIC_ERROR") { LyricBridge.getTranslation(timeMs.toLong()) }
    }

    @ReactMethod
    fun lyricGetRomaji(timeMs: Double, promise: Promise) {
        runAsync(promise, "LYRIC_ERROR") { LyricBridge.getRomaji(timeMs.toLong()) }
    }

    @ReactMethod
    fun lyricClear(promise: Promise) {
        runAsync(promise, "LYRIC_ERROR") {
            LyricBridge.clear()
            true
        }
    }

    @ReactMethod
    fun lyricParseFile(content: String, format: String, promise: Promise) {
        runAsync(promise, "LYRIC_ERROR", asJson = true) { LyricBridge.parseFile(content, format) }
    }
}
