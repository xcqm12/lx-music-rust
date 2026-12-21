package com.lx.music.lyric

import com.lx.music.NativeLib

/**
 * JNI bridge to the rust-core lyric manager.
 *
 * Symbol names must stay in sync with rust-core/crates/android/src/lyric_ffi.rs:
 * Java_com_lx_music_lyric_LyricBridge_<method>
 *
 * 与播放器相同：Rust 侧 `block_on`，必须在工作线程调用。未初始化时取行返回 -1、
 * 取文本返回 "{}"，所以自检要先 initialize。
 */
object LyricBridge {

    val isAvailable: Boolean get() = NativeLib.ensureLoaded()

    /** 创建 LyricManager 并启动事件处理任务 */
    external fun initialize()

    /** @param lyricInfoJson `common::LyricInfo` 的 JSON：{lyric,tlyric,rlyric,lxlyric}，文本而非地址 */
    external fun loadLyric(lyricInfoJson: String)

    /** @return `lyric::ParsedLyric` 的 JSON，无歌词时为 "{}" */
    external fun getCurrentLyric(): String

    /** @param timeMs 播放位置（毫秒） @return `lyric::LyricLine` 的 JSON，无匹配时为 "{}" */
    external fun getCurrentLine(timeMs: Long): String

    /** @param timeMs 播放位置（毫秒） @return 行索引，无歌词或无匹配时为 -1 */
    external fun getCurrentLineIndex(timeMs: Long): Int

    /** @param timeMs 播放位置（毫秒） @return 该行翻译，无翻译时为空串 */
    external fun getTranslation(timeMs: Long): String

    /** @param timeMs 播放位置（毫秒） @return 该行罗马音，无罗马音时为空串 */
    external fun getRomaji(timeMs: Long): String

    external fun clear()

    /**
     * 解析外部歌词文本，不写入当前歌词。
     * @param format "lrc" / "krc" / "yrc" / "qrc"，其他值走自动探测
     */
    external fun parseFile(content: String, format: String): String
}
