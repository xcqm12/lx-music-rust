//! JNI Bridge Module
//! 
//! Provides JNI bindings to expose Rust functions to Android Java/Kotlin code.
//! This is the bridge between TurboModule (C++) and Rust core library.

use jni::{
    objects::{JClass, JString, JObject, JByteArray, JShortArray},
    sys::{jstring, jobjectArray, jboolean, jfloat, jlong, jint},
    JNIEnv,
};
use base64::Engine;
use std::sync::{Mutex, Once};
use crate::player::PlayerEngine;
use crate::lyric::LyricEngine;
use crate::sources::{get_source_manager, kw, kg, mg};
use crate::audio_decoder::AudioDecoder;

/// panic 载荷转可读字符串
fn panic_to_string(e: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = e.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = e.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// 包裹返回 jstring 的 JNI 导出函数体：Rust panic 跨 FFI 边界会直接 abort 进程，
/// 这里统一 catch_unwind 拦截并降级为 fallback 字符串，保证不因 rust 层异常导致应用闪退。
macro_rules! ffi_guard {
    ($env:expr, $fallback:expr, $body:expr) => {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let env = &mut $env;
            $body
        })) {
            Ok(v) => v,
            Err(e) => {
                log::error!("RustBridge JNI panic: {}", panic_to_string(e));
                ($env).new_string($fallback).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
            }
        }
    };
}

/// 包裹返回原始值（jboolean/jint 等）的 JNI 导出函数体，panic 时降级为 fallback
macro_rules! ffi_guard_value {
    ($fallback:expr, $body:expr) => {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| $body)) {
            Ok(v) => v,
            Err(e) => {
                log::error!("RustBridge JNI panic: {}", panic_to_string(e));
                $fallback
            }
        }
    };
}

/// 包裹无返回值的 JNI 导出函数体，panic 时仅记录日志
macro_rules! ffi_guard_void {
    ($body:expr) => {
        {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| $body));
        }
    };
}

#[cfg(feature = "js-engine")]
use crate::js_engine::JsEngine;

static ENGINE_INIT: Once = Once::new();

#[cfg(feature = "js-engine")]
static JS_ENGINE: Mutex<Option<JsEngine>> = Mutex::new(None);

static PLAYER_ENGINE: Mutex<Option<PlayerEngine>> = Mutex::new(None);
static LYRIC_ENGINE: Mutex<Option<LyricEngine>> = Mutex::new(None);

/// Initialize all engines
fn init_engines() {
    ENGINE_INIT.call_once(|| {
        #[cfg(feature = "js-engine")]
        {
            if let Ok(engine) = JsEngine::new() {
                *JS_ENGINE.lock().unwrap() = Some(engine);
            }
        }
        
        *PLAYER_ENGINE.lock().unwrap() = Some(PlayerEngine::new());
        *LYRIC_ENGINE.lock().unwrap() = Some(LyricEngine::new());

        // Register native Rust music sources
        if let Ok(mut mgr) = get_source_manager().write() {
            mgr.register_native(Box::new(kw::KwSource::new()));
            mgr.register_native(Box::new(kg::KgSource::new()));
            mgr.register_native(Box::new(mg::MgSource::new()));
            // tx, wy still use JS engine
            mgr.register_js("tx", "QQ音乐");
            mgr.register_js("wy", "网易音乐");
        }
    });
}

/// Get player engine guard
fn get_player() -> std::sync::MutexGuard<'static, Option<PlayerEngine>> {
    init_engines();
    PLAYER_ENGINE.lock().unwrap()
}

/// Get lyric engine guard
fn get_lyric() -> std::sync::MutexGuard<'static, Option<LyricEngine>> {
    init_engines();
    LYRIC_ENGINE.lock().unwrap()
}

#[cfg(feature = "js-engine")]
fn get_js_engine() -> std::sync::MutexGuard<'static, Option<JsEngine>> {
    init_engines();
    JS_ENGINE.lock().unwrap()
}

// ============================================================================
// Initialization
// ============================================================================

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_initEngine(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    ffi_guard_value!(false as jboolean, {
        // 热路径巡检：正常安装下仅为一次缓存的原子读（见 crate::integrity::enforce）
        crate::integrity::enforce();
        init_engines();
        true as jboolean
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_isInitialized(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    ffi_guard_value!(false as jboolean, {
        let player_ok = PLAYER_ENGINE.lock().map(|g| g.is_some()).unwrap_or(false);
        let lyric_ok = LYRIC_ENGINE.lock().map(|g| g.is_some()).unwrap_or(false);
        (player_ok && lyric_ok) as jboolean
    })
}

// ============================================================================
// Music Source Functions (JNI)
// ============================================================================

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_loadSource(
    mut env: JNIEnv,
    _class: JClass,
    source_id: JString,
    source_name: JString,
    source_code: JString,
) -> jstring {
    ffi_guard!(env, "Error: panic in loadSource", {
        #[cfg(feature = "js-engine")]
        {
            let id: String = env.get_string(&source_id).unwrap().into();
            let name: String = env.get_string(&source_name).unwrap().into();
            let code: String = env.get_string(&source_code).unwrap().into();

            let result = match get_js_engine().as_mut() {
                Some(engine) => engine.load_source(&id, &name, &code).map(|_| "OK"),
                None => Err(crate::js_engine::JsError::EngineNotInitialized),
            };

            match result {
                Ok(msg) => env.new_string(msg).unwrap().into_raw(),
                Err(e) => env.new_string(format!("Error: {}", e)).unwrap().into_raw(),
            }
        }

        #[cfg(not(feature = "js-engine"))]
        {
            let _ = (&source_id, &source_name, &source_code);
            env.new_string("JS engine not available").unwrap().into_raw()
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_searchMusic(
    mut env: JNIEnv,
    _class: JClass,
    source_id: JString,
    keyword: JString,
) -> jstring {
    ffi_guard!(env, "Error: panic in searchMusic", {
        crate::integrity::enforce();
        #[cfg(feature = "js-engine")]
        {
            let id: String = env.get_string(&source_id).unwrap().into();
            let kw: String = env.get_string(&keyword).unwrap().into();

            let result = match get_js_engine().as_mut() {
                Some(engine) => engine.search(&id, &kw),
                None => Err(crate::js_engine::JsError::EngineNotInitialized),
            };

            match result {
                Ok(results) => {
                    let json = serde_json::to_string(&results).unwrap_or_else(|_| "[]".to_string());
                    env.new_string(json).unwrap().into_raw()
                }
                Err(e) => env.new_string(format!("Error: {}", e)).unwrap().into_raw(),
            }
        }

        #[cfg(not(feature = "js-engine"))]
        {
            let _ = (&source_id, &keyword);
            env.new_string("[]").unwrap().into_raw()
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_getMusicUrl(
    mut env: JNIEnv,
    _class: JClass,
    source_id: JString,
    music_id: JString,
    quality: JString,
) -> jstring {
    ffi_guard!(env, "Error: panic in getMusicUrl", {
        #[cfg(feature = "js-engine")]
        {
            let id: String = env.get_string(&source_id).unwrap().into();
            let mid: String = env.get_string(&music_id).unwrap().into();
            let q: String = env.get_string(&quality).unwrap().into();

            let result = match get_js_engine().as_mut() {
                Some(engine) => engine.get_music_url(&id, &mid, &q),
                None => Err(crate::js_engine::JsError::EngineNotInitialized),
            };

            match result {
                Ok(url) => {
                    let json = serde_json::to_string(&url).unwrap_or_else(|_| "null".to_string());
                    env.new_string(json).unwrap().into_raw()
                }
                Err(e) => env.new_string(format!("Error: {}", e)).unwrap().into_raw(),
            }
        }

        #[cfg(not(feature = "js-engine"))]
        {
            let _ = (&source_id, &music_id, &quality);
            env.new_string("null").unwrap().into_raw()
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_getLyric(
    mut env: JNIEnv,
    _class: JClass,
    source_id: JString,
    music_id: JString,
) -> jstring {
    ffi_guard!(env, "Error: panic in getLyric", {
        #[cfg(feature = "js-engine")]
        {
            let id: String = env.get_string(&source_id).unwrap().into();
            let mid: String = env.get_string(&music_id).unwrap().into();

            let result = match get_js_engine().as_mut() {
                Some(engine) => engine.get_lyric(&id, &mid),
                None => Err(crate::js_engine::JsError::EngineNotInitialized),
            };

            match result {
                Ok(lyric) => {
                    let json = serde_json::to_string(&lyric).unwrap_or_else(|_| "null".to_string());
                    env.new_string(json).unwrap().into_raw()
                }
                Err(e) => env.new_string(format!("Error: {}", e)).unwrap().into_raw(),
            }
        }

        #[cfg(not(feature = "js-engine"))]
        {
            let _ = (&source_id, &music_id);
            env.new_string("null").unwrap().into_raw()
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_getPic(
    mut env: JNIEnv,
    _class: JClass,
    source_id: JString,
    music_id: JString,
) -> jstring {
    ffi_guard!(env, "Error: panic in getPic", {
        #[cfg(feature = "js-engine")]
        {
            let id: String = env.get_string(&source_id).unwrap().into();
            let mid: String = env.get_string(&music_id).unwrap().into();

            let result = match get_js_engine().as_mut() {
                Some(engine) => engine.get_pic(&id, &mid),
                None => Err(crate::js_engine::JsError::EngineNotInitialized),
            };

            match result {
                Ok(pic) => {
                    let json = serde_json::to_string(&pic).unwrap_or_else(|_| "null".to_string());
                    env.new_string(json).unwrap().into_raw()
                }
                Err(e) => env.new_string(format!("Error: {}", e)).unwrap().into_raw(),
            }
        }

        #[cfg(not(feature = "js-engine"))]
        {
            let _ = (&source_id, &music_id);
            env.new_string("null").unwrap().into_raw()
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_getSources(
    mut env: JNIEnv,
    _class: JClass,
) -> jobjectArray {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let env = &mut env;
        #[cfg(feature = "js-engine")]
        {
            let sources = match get_js_engine().as_mut() {
                Some(engine) => engine.get_sources(),
                None => Vec::new(),
            };

            let java_string_class = env.find_class("java/lang/String").unwrap();
            let array = env.new_object_array(
                (sources.len() * 2) as i32,
                java_string_class,
                JObject::null(),
            ).unwrap();

            for (i, (id, name)) in sources.iter().enumerate() {
                let id_jstring = env.new_string(id).unwrap();
                let name_jstring = env.new_string(name).unwrap();
                env.set_object_array_element(array, (i * 2) as i32, id_jstring).unwrap();
                env.set_object_array_element(array, (i * 2 + 1) as i32, name_jstring).unwrap();
            }

            array.into_raw()
        }

        #[cfg(not(feature = "js-engine"))]
        {
            let java_string_class = env.find_class("java/lang/String").unwrap();
            env.new_object_array(0, java_string_class, JObject::null()).unwrap().into_raw()
        }
    })) {
        Ok(array) => array,
        Err(e) => {
            log::error!("RustBridge JNI panic in getSources: {}", panic_to_string(e));
            env.find_class("java/lang/String")
                .and_then(|cls| env.new_object_array(0, cls, JObject::null()))
                .map(|arr| arr.into_raw())
                .unwrap_or(std::ptr::null_mut())
        }
    }
}

// ============================================================================
// Player Functions (JNI)
// ============================================================================

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerPlay(
    _env: JNIEnv,
    _class: JClass,
) {
    ffi_guard_void!({
        crate::integrity::enforce();
        if let Some(player) = get_player().as_mut() {
            player.play();
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerPause(
    _env: JNIEnv,
    _class: JClass,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            player.pause();
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerStop(
    _env: JNIEnv,
    _class: JClass,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            player.stop();
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerToggle(
    _env: JNIEnv,
    _class: JClass,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            player.toggle_play();
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerNext(
    _env: JNIEnv,
    _class: JClass,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            player.next();
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerPrev(
    _env: JNIEnv,
    _class: JClass,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            player.prev();
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerSeek(
    _env: JNIEnv,
    _class: JClass,
    time: jlong,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            player.seek(time as u64);
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerSetVolume(
    _env: JNIEnv,
    _class: JClass,
    volume: jfloat,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            player.set_volume(volume as f32);
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerSetPlaybackRate(
    _env: JNIEnv,
    _class: JClass,
    rate: jfloat,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            player.set_playback_rate(rate as f32);
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerSetPlayMode(
    _env: JNIEnv,
    _class: JClass,
    mode: jint,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            player.set_play_mode_int(mode as i32);
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerSetPlaylist(
    mut env: JNIEnv,
    _class: JClass,
    playlist_json: JString,
) -> jstring {
    ffi_guard!(env, "Error: panic in playerSetPlaylist", {
        let playlist_str: String = env.get_string(&playlist_json).unwrap().into();

        if let Some(player) = get_player().as_mut() {
            match player.set_playlist_json(&playlist_str) {
                Ok(_) => env.new_string("OK").unwrap().into_raw(),
                Err(e) => env.new_string(format!("Error: {}", e)).unwrap().into_raw(),
            }
        } else {
            env.new_string("Error: Player not initialized").unwrap().into_raw()
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerPlayAtIndex(
    _env: JNIEnv,
    _class: JClass,
    index: jint,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            player.play_at_index(index as usize);
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerGetState(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    ffi_guard!(env, "{}", {
        let state_json = if let Some(player) = get_player().as_mut() {
            player.get_state_json()
        } else {
            "{}".to_string()
        };

        env.new_string(state_json).unwrap().into_raw()
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerAddToPlaylist(
    mut env: JNIEnv,
    _class: JClass,
    music_json: JString,
) -> jstring {
    ffi_guard!(env, "Error: panic in playerAddToPlaylist", {
        let music_str: String = env.get_string(&music_json).unwrap().into();

        if let Some(player) = get_player().as_mut() {
            match player.add_to_playlist_json(&music_str) {
                Ok(_) => env.new_string("OK").unwrap().into_raw(),
                Err(e) => env.new_string(format!("Error: {}", e)).unwrap().into_raw(),
            }
        } else {
            env.new_string("Error: Player not initialized").unwrap().into_raw()
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerRemoveFromPlaylist(
    _env: JNIEnv,
    _class: JClass,
    index: jint,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            player.remove_from_playlist(index as usize);
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_playerClearPlaylist(
    _env: JNIEnv,
    _class: JClass,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            player.clear_playlist();
        }
    })
}

// ============================================================================
// Lyric Functions (JNI)
// ============================================================================

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_lyricSetLyric(
    mut env: JNIEnv,
    _class: JClass,
    lyric: JString,
    translation: JString,
) {
    ffi_guard_void!({
        let lyric_str: String = env.get_string(&lyric).unwrap().into();
        let translation_str: String = env.get_string(&translation).unwrap().into();

        if let Some(lyric_engine) = get_lyric().as_mut() {
            lyric_engine.set_lyric(&lyric_str, &translation_str);
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_lyricGetCurrentLine(
    mut env: JNIEnv,
    _class: JClass,
    time_ms: jlong,
) -> jstring {
    ffi_guard!(env, "null", {
        let line_json = if let Some(lyric_engine) = get_lyric().as_mut() {
            lyric_engine.get_current_line_json(time_ms as u64)
        } else {
            "null".to_string()
        };

        env.new_string(line_json).unwrap().into_raw()
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_lyricGetLineIndex(
    _env: JNIEnv,
    _class: JClass,
    time_ms: jlong,
) -> jint {
    ffi_guard_value!(-1, {
        if let Some(lyric_engine) = get_lyric().as_mut() {
            lyric_engine.get_line_index(time_ms as u64)
        } else {
            -1
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_lyricGetLines(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    ffi_guard!(env, "[]", {
        let lines_json = if let Some(lyric_engine) = get_lyric().as_mut() {
            lyric_engine.get_lines_json()
        } else {
            "[]".to_string()
        };

        env.new_string(lines_json).unwrap().into_raw()
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_lyricSetPlaybackRate(
    _env: JNIEnv,
    _class: JClass,
    rate: jfloat,
) {
    ffi_guard_void!({
        if let Some(lyric_engine) = get_lyric().as_mut() {
            lyric_engine.set_playback_rate(rate as f32);
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_lyricToggleTranslation(
    _env: JNIEnv,
    _class: JClass,
    show: jboolean,
) {
    ffi_guard_void!({
        if let Some(lyric_engine) = get_lyric().as_mut() {
            lyric_engine.toggle_translation(show != 0);
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_lyricIsShowTranslation(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    ffi_guard_value!(false as jboolean, {
        if let Some(lyric_engine) = get_lyric().as_mut() {
            lyric_engine.is_show_translation() as jboolean
        } else {
            false as jboolean
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_lyricClear(
    _env: JNIEnv,
    _class: JClass,
) {
    ffi_guard_void!({
        if let Some(lyric_engine) = get_lyric().as_mut() {
            lyric_engine.clear();
        }
    })
}

// ============================================================================
// Audio Decoder Functions (JNI) - Symphonia
// ============================================================================

/// Probe audio data and return format info as JSON
#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_audioProbeFormat(
    mut env: JNIEnv,
    _class: JClass,
    data: JByteArray,
) -> jstring {
    ffi_guard!(env, "{}", {
        let data_len = env.get_array_length(&data).unwrap_or(0) as usize;
        if data_len == 0 {
            env.new_string("{}").unwrap().into_raw()
        } else {
            let mut buf = vec![0i8; data_len];
            env.get_byte_array_region(&data, 0, &mut buf).unwrap();

            let buf_u8: Vec<u8> = buf.iter().map(|&b| b as u8).collect();
            let result = match AudioDecoder::probe_format(&buf_u8) {
                Ok(format) => serde_json::json!({
                    "codec": format.codec,
                    "sampleRate": format.sample_rate,
                    "channels": format.channels,
                    "duration": format.duration_ms,
                    "bitrate": format.bitrate_kbps,
                    "totalFrames": format.total_frames,
                }).to_string(),
                Err(e) => serde_json::json!({
                    "error": e
                }).to_string(),
            };

            env.new_string(result).unwrap().into_raw()
        }
    })
}

/// Decode audio data and return PCM samples as i16 byte array
/// Returns JSON with metadata + base64-encoded PCM bytes
#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_audioDecode(
    mut env: JNIEnv,
    _class: JClass,
    data: JByteArray,
) -> jstring {
    ffi_guard!(env, "{}", {
        let data_len = env.get_array_length(&data).unwrap_or(0) as usize;
        if data_len == 0 {
            env.new_string("{}").unwrap().into_raw()
        } else {
            let mut buf = vec![0i8; data_len];
            env.get_byte_array_region(&data, 0, &mut buf).unwrap();

            let buf_u8: Vec<u8> = buf.iter().map(|&b| b as u8).collect();
            let result = match AudioDecoder::decode(&buf_u8) {
                Ok(decoded) => {
                    let pcm_bytes: Vec<u8> = decoded.samples.iter()
                        .flat_map(|s| s.to_le_bytes())
                        .collect();
                    let pcm_base64 = base64::engine::general_purpose::STANDARD.encode(&pcm_bytes);

                    serde_json::json!({
                        "sampleRate": decoded.sample_rate,
                        "channels": decoded.channels,
                        "duration": decoded.duration_ms,
                        "pcmBase64": pcm_base64,
                        "pcmSize": decoded.samples.len(),
                    }).to_string()
                }
                Err(e) => serde_json::json!({
                    "error": e
                }).to_string(),
            };

            env.new_string(result).unwrap().into_raw()
        }
    })
}

/// Decode audio data and resample to target sample rate
#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_audioDecodeResampled(
    mut env: JNIEnv,
    _class: JClass,
    data: JByteArray,
    target_sample_rate: jint,
) -> jstring {
    ffi_guard!(env, "{}", {
        let data_len = env.get_array_length(&data).unwrap_or(0) as usize;
        if data_len == 0 {
            env.new_string("{}").unwrap().into_raw()
        } else {
            let mut buf = vec![0i8; data_len];
            env.get_byte_array_region(&data, 0, &mut buf).unwrap();

            let buf_u8: Vec<u8> = buf.iter().map(|&b| b as u8).collect();
            let result = match AudioDecoder::decode_resampled(&buf_u8, target_sample_rate as u32) {
                Ok(decoded) => {
                    let pcm_bytes: Vec<u8> = decoded.samples.iter()
                        .flat_map(|s| s.to_le_bytes())
                        .collect();
                    let pcm_base64 = base64::engine::general_purpose::STANDARD.encode(&pcm_bytes);

                    serde_json::json!({
                        "sampleRate": decoded.sample_rate,
                        "channels": decoded.channels,
                        "duration": decoded.duration_ms,
                        "pcmBase64": pcm_base64,
                        "pcmSize": decoded.samples.len(),
                    }).to_string()
                }
                Err(e) => serde_json::json!({
                    "error": e
                }).to_string(),
            };

            env.new_string(result).unwrap().into_raw()
        }
    })
}

// ============================================================================
// Audio Output Functions (JNI)
// ============================================================================

/// Queue PCM buffer for playback
#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_audioQueueBuffer(
    mut env: JNIEnv,
    _class: JClass,
    samples: JShortArray,
    sample_rate: jint,
    channels: jint,
) {
    ffi_guard_void!({
        if let Some(player) = get_player().as_mut() {
            let len = env.get_array_length(&samples).unwrap_or(0) as usize;
            if len != 0 {
                let mut buf = vec![0i16; len];
                env.get_short_array_region(&samples, 0, &mut buf).unwrap();
                player.queue_audio_buffer(buf, sample_rate as u32, channels as u16);
            }
        }
    })
}

/// Dequeue next PCM buffer for Android AudioTrack
/// Returns JSON with base64 PCM data or null
#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_audioDequeueBuffer(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    ffi_guard!(env, "null", {
        if let Some(player) = get_player().as_mut() {
            match player.dequeue_audio_buffer() {
                Some(buffer) => {
                    let pcm_bytes: Vec<u8> = buffer.samples.iter()
                        .flat_map(|s| s.to_le_bytes())
                        .collect();
                    let pcm_base64 = base64::engine::general_purpose::STANDARD.encode(&pcm_bytes);
                    let result = serde_json::json!({
                        "sampleRate": buffer.sample_rate,
                        "channels": buffer.channels,
                        "pcmBase64": pcm_base64,
                        "pcmSize": buffer.samples.len(),
                    }).to_string();
                    env.new_string(result).unwrap().into_raw()
                }
                None => env.new_string("null").unwrap().into_raw(),
            }
        } else {
            env.new_string("null").unwrap().into_raw()
        }
    })
}

/// Get audio buffer count
#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_audioBufferCount(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    ffi_guard_value!(0, {
        if let Some(player) = get_player().as_mut() {
            player.audio_buffer_count() as jint
        } else {
            0
        }
    })
}

/// Get audio buffer size recommendation in bytes
#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_audioBufferSizeBytes(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    ffi_guard_value!(0, {
        if let Some(player) = get_player().as_mut() {
            player.audio_buffer_size_bytes() as jint
        } else {
            0
        }
    })
}

/// Check if audio output is playing
#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_audioIsPlaying(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    ffi_guard_value!(false as jboolean, {
        if let Some(player) = get_player().as_mut() {
            player.is_audio_playing() as jboolean
        } else {
            false as jboolean
        }
    })
}

// ============================================================================
// Integrity (防重打包校验；逻辑在 crate::integrity，判定不出 .so)
// ============================================================================

/// 本地签名校验结果码：0 = 通过；1 = 判定被重签名；2 = 原生层未配置或取不到指纹
/// （调用方对 2 回退 Kotlin 旧校验，未注入指纹的构建仍有兜底防护）
#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_runtimeCheck(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    ffi_guard_value!(crate::integrity::CODE_UNCONFIGURED, crate::integrity::verdict_code())
}

/// 运行时快照 JSON：{"certSha256","bundleSha256","soSha256"}，取不到的字段为空串
#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_runtimeSnapshot(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    ffi_guard!(env, "", {
        env.new_string(crate::integrity::snapshot_json()).unwrap().into_raw()
    })
}

/// 挑战-响应签名：HMAC-SHA256(key, "lx-integrity-v2|cert|bundle|so|nonce")；
/// 空串 = 构建期未注入密钥（调用方回退为不签名的历史协议）
#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_runtimeSign(
    mut env: JNIEnv,
    _class: JClass,
    nonce: JString,
) -> jstring {
    ffi_guard!(env, "", {
        let nonce: String = env.get_string(&nonce).unwrap().into();
        let signature = crate::integrity::sign(&nonce).unwrap_or_default();
        env.new_string(signature).unwrap().into_raw()
    })
}

/// 服务器判负后的本地复核：被否认的条目与运行时快照一致时返回 true 并排程自毁
/// （随机延迟 + 复核），与 JS 侧的即时自毁互为冗余
#[no_mangle]
pub extern "system" fn Java_cn_toside_music_mobile_RustBridge_runtimeAcceptVerdict(
    mut env: JNIEnv,
    _class: JClass,
    denied: JString,
) -> jboolean {
    ffi_guard_value!(false as jboolean, {
        let denied: String = env.get_string(&denied).unwrap().into();
        crate::integrity::accept_verdict(&denied) as jboolean
    })
}