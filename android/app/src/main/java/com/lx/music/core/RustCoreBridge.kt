package com.lx.music.core

import com.lx.music.NativeLib

/**
 * JNI bridge to the core helpers of liblx_music_android.so.
 *
 * Symbol names must stay in sync with rust-core/crates/android/src/lib.rs:
 * Java_com_lx_music_core_RustCoreBridge_<method>
 */
object RustCoreBridge {

    val isAvailable: Boolean get() = NativeLib.ensureLoaded()

    /** 初始化 android_logger，之后 Rust 侧的 log::info!/error! 才会进 logcat */
    external fun initLogging()

    external fun getVersion(): String
}
