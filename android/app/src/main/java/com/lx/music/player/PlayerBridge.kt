package com.lx.music.player

import com.lx.music.NativeLib

/**
 * JNI bridge to the rust-core player state machine.
 *
 * Symbol names must stay in sync with rust-core/crates/android/src/player_ffi.rs:
 * Java_com_lx_music_player_PlayerBridge_<method>
 *
 * 每个方法都在 Rust 侧 `block_on` tokio，调用方必须放到工作线程，不能走 RN 主线程队列。
 * Rust 侧吞掉的错误只进 logcat，所以 getState/getProgress 是判断是否真正初始化的依据。
 */
object PlayerBridge {

    val isAvailable: Boolean get() = NativeLib.ensureLoaded()

    /** @param configJson `common::PlayerConfig` 的 JSON；解析失败时 Rust 回落到默认配置 */
    external fun initialize(configJson: String)

    external fun play()

    external fun pause()

    external fun stop()

    /** @param positionMs 目标位置（毫秒） */
    external fun seek(positionMs: Long)

    external fun setVolume(volume: Float)

    /** 未初始化时返回 1.0，可用一个非 1.0 的初始音量判断初始化是否生效 */
    external fun getVolume(): Float

    /** @param modeJson `common::PlayMode` 的 JSON 字面量，如 "order" / "loop" / "random" / "single" */
    external fun setPlayMode(modeJson: String)

    /** @param musicInfoJson `common::MusicInfo` 的 JSON，quality 里的值会被当作音频地址 */
    external fun playTrack(musicInfoJson: String)

    external fun next()

    external fun previous()

    external fun addToPlaylist(musicInfoJson: String)

    /** @return `common::PlayState` 的 Debug 文本：Idle / Playing / Paused / Stopped / Buffering / Error */
    external fun getState(): String

    /** @return `common::PlayProgress` 的 JSON：{position,duration,buffered}（秒） */
    external fun getProgress(): String
}
