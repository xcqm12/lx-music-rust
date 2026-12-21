use crate::types::{from_jstring, to_jstring};
use common::{MusicInfo, MusicQuality, MusicSource};
use jni::objects::{JClass, JString};
use jni::JNIEnv;
use music_source::MusicSourceManager;
use serde::Serialize;
use serde_json::{json, Value};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;

const STEP_TIMEOUT: Duration = Duration::from_secs(20);
const CROSS_SOURCE_TIMEOUT: Duration = Duration::from_secs(60);

fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(4)
            .thread_name("lx-native-source")
            .build()
            .expect("Failed to create Tokio runtime")
    })
}

fn manager() -> Arc<MusicSourceManager> {
    static MANAGER: OnceLock<Arc<MusicSourceManager>> = OnceLock::new();
    Arc::clone(MANAGER.get_or_init(|| Arc::new(MusicSourceManager::new())))
}

fn ok_data<T: Serialize>(data: T) -> String {
    match serde_json::to_value(data) {
        Ok(value) => json!({ "ok": true, "data": value }).to_string(),
        Err(e) => err_msg(format!("序列化失败: {e}")),
    }
}

fn err_msg(msg: impl Into<String>) -> String {
    json!({ "ok": false, "error": msg.into() }).to_string()
}

fn parse_source(source_str: &str) -> Result<MusicSource, String> {
    MusicSource::try_from(source_str.trim())
        .map_err(|_| format!("未知音乐源: {}", source_str.trim()))
}

fn parse_music_info<'local>(env: &mut JNIEnv<'local>, jstr: &JString<'local>) -> Result<MusicInfo, String> {
    let raw = from_jstring(env, jstr).ok_or_else(|| "musicInfo 参数为空".to_string())?;
    serde_json::from_str(&raw).map_err(|e| format!("musicInfo 解析失败: {e}"))
}

fn parse_quality<'local>(env: &mut JNIEnv<'local>, jstr: &JString<'local>) -> Result<MusicQuality, String> {
    let raw = from_jstring(env, jstr).ok_or_else(|| "quality 参数为空".to_string())?;
    let normalized = raw.trim().trim_matches('"').to_lowercase();
    match normalized.as_str() {
        "lq" | "128k" => Ok(MusicQuality::Lq),
        "mq" | "192k" => Ok(MusicQuality::Mq),
        "hq" | "320k" => Ok(MusicQuality::Hq),
        "sq" | "flac" => Ok(MusicQuality::Sq),
        "hires" => Ok(MusicQuality::Hires),
        _ => serde_json::from_value(Value::String(normalized))
            .map_err(|e| format!("quality 解析失败: {e}")),
    }
}

fn source_display_name(source: &MusicSource) -> &'static str {
    match source {
        MusicSource::Kw => "酷我音乐",
        MusicSource::Kg => "酷狗音乐",
        MusicSource::Tx => "QQ音乐",
        MusicSource::Wy => "网易云音乐",
        MusicSource::Mg => "咪咕音乐",
        MusicSource::Local => "本地音乐",
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StepReport {
    ok: bool,
    elapsed_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl StepReport {
    fn skipped(reason: &str) -> Self {
        Self {
            ok: false,
            elapsed_ms: 0,
            value: None,
            error: Some(reason.to_string()),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceTestReport {
    source: String,
    source_name: String,
    keyword: String,
    ok: bool,
    total_ms: u128,
    items: Vec<MusicInfo>,
    search: StepReport,
    url: StepReport,
    lyric: StepReport,
    pic: StepReport,
}

async fn run_step<T, E, Fut>(fut: Fut) -> StepReport
where
    T: Serialize,
    E: std::fmt::Display,
    Fut: Future<Output = Result<T, E>>,
{
    let start = Instant::now();
    match tokio::time::timeout(STEP_TIMEOUT, fut).await {
        Ok(Ok(value)) => StepReport {
            ok: true,
            elapsed_ms: start.elapsed().as_millis(),
            value: serde_json::to_value(value).ok(),
            error: None,
        },
        Ok(Err(e)) => StepReport {
            ok: false,
            elapsed_ms: start.elapsed().as_millis(),
            value: None,
            error: Some(e.to_string()),
        },
        Err(_) => StepReport {
            ok: false,
            elapsed_ms: start.elapsed().as_millis(),
            value: None,
            error: Some("请求超时".to_string()),
        },
    }
}

async fn test_source(
    manager: Arc<MusicSourceManager>,
    source: MusicSource,
    keyword: String,
    limit: u32,
) -> SourceTestReport {
    let source_id = source.as_str().to_string();
    let source_name = source_display_name(&source).to_string();
    let total_start = Instant::now();

    let search_start = Instant::now();
    let search_outcome = tokio::time::timeout(
        STEP_TIMEOUT,
        manager.search(source.clone(), &keyword, 1, limit),
    )
    .await;

    let (search, items) = match search_outcome {
        Ok(Ok(list)) => {
            let search = StepReport {
                ok: true,
                elapsed_ms: search_start.elapsed().as_millis(),
                value: Some(json!(list.len())),
                error: None,
            };
            (search, list)
        }
        Ok(Err(e)) => {
            log::warn!("native source {} search failed: {}", source_id, e);
            let search = StepReport {
                ok: false,
                elapsed_ms: search_start.elapsed().as_millis(),
                value: None,
                error: Some(e.to_string()),
            };
            (search, Vec::new())
        }
        Err(_) => {
            log::warn!("native source {} search timed out", source_id);
            let search = StepReport {
                ok: false,
                elapsed_ms: search_start.elapsed().as_millis(),
                value: None,
                error: Some("搜索请求超时".to_string()),
            };
            (search, Vec::new())
        }
    };

    let (url, lyric, pic) = match items.first().cloned() {
        Some(music) => {
            let url = run_step(manager.get_music_url(&music, MusicQuality::Hq)).await;
            let lyric = run_step(manager.get_lyric(&music)).await;
            let pic = run_step(manager.get_pic_url(&music)).await;
            (url, lyric, pic)
        }
        None => (
            StepReport::skipped("无搜索结果，跳过"),
            StepReport::skipped("无搜索结果，跳过"),
            StepReport::skipped("无搜索结果，跳过"),
        ),
    };

    let ok = search.ok && url.ok && lyric.ok;
    SourceTestReport {
        source: source_id,
        source_name,
        keyword,
        ok,
        total_ms: total_start.elapsed().as_millis(),
        items: items.into_iter().take(5).collect(),
        search,
        url,
        lyric,
        pic,
    }
}

async fn test_all_sources(
    manager: Arc<MusicSourceManager>,
    keyword: String,
    limit: u32,
) -> Vec<SourceTestReport> {
    let (kw, kg, tx, wy, mg) = tokio::join!(
        test_source(manager.clone(), MusicSource::Kw, keyword.clone(), limit),
        test_source(manager.clone(), MusicSource::Kg, keyword.clone(), limit),
        test_source(manager.clone(), MusicSource::Tx, keyword.clone(), limit),
        test_source(manager.clone(), MusicSource::Wy, keyword.clone(), limit),
        test_source(manager.clone(), MusicSource::Mg, keyword.clone(), limit),
    );
    vec![kw, kg, tx, wy, mg]
}

/// 初始化音乐源管理器
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_initialize(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    let _ = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let _ = manager();
    }));
}

/// 原生库是否可用（能调用到该符号即代表已加载）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_isInitialized<'local>(
    _env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> jni::sys::jboolean {
    1
}

/// 搜索音乐
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_search<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    source_id: JString<'local>,
    keyword: JString<'local>,
    page: jni::sys::jint,
    limit: jni::sys::jint,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let source_str = from_jstring(&mut env, &source_id).unwrap_or_default();
        let keyword_str = from_jstring(&mut env, &keyword).unwrap_or_default();
        let source = match parse_source(&source_str) {
            Ok(s) => s,
            Err(e) => return err_msg(e),
        };
        if keyword_str.trim().is_empty() {
            return err_msg("搜索关键词不能为空");
        }
        let page = page.max(1) as u32;
        let limit = limit.clamp(1, 100) as u32;
        let mgr = manager();
        match runtime().block_on(async {
            tokio::time::timeout(STEP_TIMEOUT, mgr.search(source, &keyword_str, page, limit)).await
        }) {
            Ok(Ok(results)) => ok_data(results),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("搜索请求超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 获取音乐 URL
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_getMusicUrl<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    music_info_json: JString<'local>,
    quality_json: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let music_info = match parse_music_info(&mut env, &music_info_json) {
            Ok(m) => m,
            Err(e) => return err_msg(e),
        };
        let quality = match parse_quality(&mut env, &quality_json) {
            Ok(q) => q,
            Err(e) => return err_msg(e),
        };
        let mgr = manager();
        match runtime().block_on(async {
            tokio::time::timeout(STEP_TIMEOUT, mgr.get_music_url(&music_info, quality)).await
        }) {
            Ok(Ok(url)) => ok_data(url),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("获取播放链接超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 获取歌词
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_getLyric<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    music_info_json: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let music_info = match parse_music_info(&mut env, &music_info_json) {
            Ok(m) => m,
            Err(e) => return err_msg(e),
        };
        let mgr = manager();
        match runtime().block_on(async {
            tokio::time::timeout(STEP_TIMEOUT, mgr.get_lyric(&music_info)).await
        }) {
            Ok(Ok(lyric)) => ok_data(lyric),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("获取歌词超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 获取封面图片地址
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_getPic<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    music_info_json: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let music_info = match parse_music_info(&mut env, &music_info_json) {
            Ok(m) => m,
            Err(e) => return err_msg(e),
        };
        let mgr = manager();
        match runtime().block_on(async {
            tokio::time::timeout(STEP_TIMEOUT, mgr.get_pic_url(&music_info)).await
        }) {
            Ok(Ok(url)) => ok_data(url),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("获取封面地址超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 跨源查找音乐
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_findMusicCrossSource<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    music_info_json: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let music_info = match parse_music_info(&mut env, &music_info_json) {
            Ok(m) => m,
            Err(e) => return err_msg(e),
        };
        let mgr = manager();
        match runtime().block_on(async {
            tokio::time::timeout(
                CROSS_SOURCE_TIMEOUT,
                mgr.find_music_cross_source(&music_info),
            )
            .await
        }) {
            Ok(Ok(results)) => ok_data(results),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("跨源查找超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 获取可用音乐源
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_getAvailableSources<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let sources: Vec<&str> = vec!["kw", "kg", "tx", "wy", "mg"];
    to_jstring(&mut env, &ok_data(sources))
}

/// 单源端到端测试：搜索 -> 取 URL / 歌词 / 封面
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_testSource<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    source_id: JString<'local>,
    keyword: JString<'local>,
    limit: jni::sys::jint,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let source_str = from_jstring(&mut env, &source_id).unwrap_or_default();
        let keyword_str = from_jstring(&mut env, &keyword)
            .unwrap_or_default()
            .trim()
            .to_string();
        if keyword_str.is_empty() {
            return err_msg("搜索关键词不能为空");
        }
        let source = match parse_source(&source_str) {
            Ok(s) => s,
            Err(e) => return err_msg(e),
        };
        let limit = limit.clamp(1, 10) as u32;
        let report = runtime().block_on(test_source(manager(), source, keyword_str, limit));
        ok_data(report)
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 全源并发端到端测试
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_testAllSources<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    keyword: JString<'local>,
    limit: jni::sys::jint,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let keyword_str = from_jstring(&mut env, &keyword)
            .unwrap_or_default()
            .trim()
            .to_string();
        if keyword_str.is_empty() {
            return err_msg("搜索关键词不能为空");
        }
        let limit = limit.clamp(1, 10) as u32;
        let report = runtime().block_on(test_all_sources(manager(), keyword_str, limit));
        ok_data(report)
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 解析网页版 Cookie 为 QQ 音乐凭据（不保存到内存）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qqParseCookie<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    cookie: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let raw = from_jstring(&mut env, &cookie).unwrap_or_default();
        match music_source::qq_auth::parse_cookie(&raw) {
            Ok(cred) => ok_data(cred),
            Err(e) => err_msg(e.to_string()),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 设置当前内存中的 QQ 音乐凭据
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qqSetCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    credential_json: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let raw = from_jstring(&mut env, &credential_json).unwrap_or_default();
        let cred: music_source::qq_auth::QqCredential = match serde_json::from_str(&raw) {
            Ok(c) => c,
            Err(e) => return err_msg(format!("凭据解析失败: {e}")),
        };
        if !cred.is_complete() {
            return err_msg("QQ 音乐凭据不完整");
        }
        music_source::qq_auth::set_stored_credential(Some(cred.clone()));
        ok_data(cred)
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 读取当前内存中的 QQ 音乐凭据（未登录时 data 为 null）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qqGetCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        ok_data(music_source::qq_auth::get_stored_credential())
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 清除内存中的 QQ 音乐凭据
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qqClearCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        music_source::qq_auth::clear_stored_credential();
        ok_data(true)
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 需要时续期 QQ 音乐会话，返回 { refreshed, credential }
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qqEnsureSession<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::qq_auth::ensure_session(&client),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("QQ 音乐会话续期超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 强制续期 QQ 音乐会话（忽略有效期判断），新凭据写回内存
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qqRefreshCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(current) = music_source::qq_auth::get_stored_credential() else {
            return err_msg("QQ 音乐未登录");
        };
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::qq_auth::refresh_credential(&client, &current),
            )
            .await
        }) {
            Ok(Ok(next)) => {
                music_source::qq_auth::set_stored_credential(Some(next.clone()));
                ok_data(next)
            }
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("QQ 音乐会话续期超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 校验当前登录态并返回用户信息 { uin, nick, avatar }
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qqLoginInfo<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(current) = music_source::qq_auth::get_stored_credential() else {
            return err_msg("QQ 音乐未登录");
        };
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::qq_auth::fetch_login_info(&client, &current),
            )
            .await
        }) {
            Ok(Ok(info)) => ok_data(info),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("获取 QQ 音乐用户信息超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

// ---------------------------------------------------------------------------
// 酷狗音乐登录态（kg_auth）
// ---------------------------------------------------------------------------

/// 设置当前内存中的酷狗凭据（设备信息或完整登录态）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_kgSetCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    credential_json: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let raw = from_jstring(&mut env, &credential_json).unwrap_or_default();
        let cred: music_source::kg_auth::KgCredential = match serde_json::from_str(&raw) {
            Ok(c) => c,
            Err(e) => return err_msg(format!("凭据解析失败: {e}")),
        };
        if !cred.has_device() {
            return err_msg("酷狗音乐凭据缺少设备信息");
        }
        music_source::kg_auth::set_stored_credential(Some(cred.clone()));
        ok_data(cred)
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 读取当前内存中的酷狗凭据（未登录/无凭据时 data 为 null）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_kgGetCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        ok_data(music_source::kg_auth::get_stored_credential())
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 清除内存中的酷狗凭据（含设备信息）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_kgClearCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        music_source::kg_auth::clear_stored_credential();
        ok_data(true)
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 退出酷狗登录：仅清除登录字段并保留设备指纹，返回剩余凭据（无凭据时 null）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_kgLogout<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        ok_data(music_source::kg_auth::logout())
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 生成酷狗扫码登录二维码（内部完成设备注册）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_kgQrCreate<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::kg_auth::create_qr_login(&client),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("获取酷狗登录二维码超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 轮询酷狗扫码状态：返回 { status, message, credential? }
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_kgQrCheck<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    key: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let key_str = from_jstring(&mut env, &key).unwrap_or_default();
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::kg_auth::check_qr_login(&client, &key_str),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("轮询酷狗扫码状态超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 酷狗登录态探活（get_my_userinfo）：失效时清登录态并返回错误
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_kgValidate<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::kg_auth::validate_session(&client),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("酷狗登录校验超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

// ---------------------------------------------------------------------------
// 酷我音乐登录态（kw_auth）
// ---------------------------------------------------------------------------

/// 解析酷我 Cookie 为凭据（不保存到内存）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_kwParseCookie<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    cookie: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let raw = from_jstring(&mut env, &cookie).unwrap_or_default();
        match music_source::kw_auth::parse_cookie(&raw) {
            Ok(cred) => ok_data(cred),
            Err(e) => err_msg(e.to_string()),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 设置当前内存中的酷我凭据
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_kwSetCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    credential_json: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let raw = from_jstring(&mut env, &credential_json).unwrap_or_default();
        let cred: music_source::kw_auth::KwCredential = match serde_json::from_str(&raw) {
            Ok(c) => c,
            Err(e) => return err_msg(format!("凭据解析失败: {e}")),
        };
        if !cred.is_complete() {
            return err_msg("酷我音乐凭据不完整");
        }
        music_source::kw_auth::set_stored_credential(Some(cred.clone()));
        ok_data(cred)
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 读取当前内存中的酷我凭据（未登录时 data 为 null）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_kwGetCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        ok_data(music_source::kw_auth::get_stored_credential())
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 清除内存中的酷我凭据
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_kwClearCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        music_source::kw_auth::clear_stored_credential();
        ok_data(true)
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 校验酷我登录态（带 Cookie 访问首页解析 SSR userInfo）；失效时清凭据并返回错误
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_kwValidate<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(current) = music_source::kw_auth::get_stored_credential() else {
            return err_msg("酷我音乐未登录");
        };
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::kw_auth::validate_and_refresh(&client, &current),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("酷我登录校验超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 生成 QQ 音乐扫码登录二维码（服务端 PNG，返回 data URL）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qqQrCreate<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::qq_auth::create_qr_login(&client),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("获取 QQ 音乐登录二维码超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 轮询 QQ 音乐扫码状态：返回 { status, message, credential? }
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qqQrCheck<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    key: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let key_str = from_jstring(&mut env, &key).unwrap_or_default();
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::qq_auth::check_qr_login(&client, &key_str),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("轮询 QQ 音乐扫码状态超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

// ---------------------------------------------------------------------------
// 网易云音乐登录态（wy_auth）
// ---------------------------------------------------------------------------

/// 解析网页版 Cookie 为网易云凭据（不保存到内存）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_wyParseCookie<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    cookie: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let raw = from_jstring(&mut env, &cookie).unwrap_or_default();
        match music_source::wy_auth::parse_cookie(&raw) {
            Ok(cred) => ok_data(cred),
            Err(e) => err_msg(e.to_string()),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 设置当前内存中的网易云凭据
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_wySetCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    credential_json: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let raw = from_jstring(&mut env, &credential_json).unwrap_or_default();
        let cred: music_source::wy_auth::WyCredential = match serde_json::from_str(&raw) {
            Ok(c) => c,
            Err(e) => return err_msg(format!("凭据解析失败: {e}")),
        };
        if !cred.is_complete() {
            return err_msg("网易云音乐凭据不完整");
        }
        music_source::wy_auth::set_stored_credential(Some(cred.clone()));
        ok_data(cred)
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 读取当前内存中的网易云凭据（未登录时 data 为 null）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_wyGetCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        ok_data(music_source::wy_auth::get_stored_credential())
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 清除内存中的网易云凭据
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_wyClearCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        music_source::wy_auth::clear_stored_credential();
        ok_data(true)
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 校验网易云登录态并刷新资料，返回 { credential, info }
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_wyValidate<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(current) = music_source::wy_auth::get_stored_credential() else {
            return err_msg("网易云音乐未登录");
        };
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::wy_auth::validate_and_refresh(&client, &current),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("网易云登录校验超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 生成网易云扫码登录二维码（返回二维码内容 URL，前端渲染）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_wyQrCreate<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::wy_auth::create_qr_login(&client),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("获取网易云登录二维码超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 轮询网易云扫码状态：返回 { status, message, credential? }
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_wyQrCheck<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    key: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let key_str = from_jstring(&mut env, &key).unwrap_or_default();
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::wy_auth::check_qr_login(&client, &key_str),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("轮询网易云扫码状态超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

// ---------------------------------------------------------------------------
// 汽水音乐登录态（qishui_auth）
// ---------------------------------------------------------------------------

/// 解析网页版 Cookie 为汽水凭据（不保存到内存）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qsParseCookie<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    cookie: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let raw = from_jstring(&mut env, &cookie).unwrap_or_default();
        match music_source::qishui_auth::parse_cookie(&raw) {
            Ok(cred) => ok_data(cred),
            Err(e) => err_msg(e.to_string()),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 设置当前内存中的汽水凭据
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qsSetCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    credential_json: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let raw = from_jstring(&mut env, &credential_json).unwrap_or_default();
        let cred: music_source::qishui_auth::QsCredential = match serde_json::from_str(&raw) {
            Ok(c) => c,
            Err(e) => return err_msg(format!("凭据解析失败: {e}")),
        };
        if !cred.is_complete() {
            return err_msg("汽水音乐凭据不完整");
        }
        music_source::qishui_auth::set_stored_credential(Some(cred.clone()));
        ok_data(cred)
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 读取当前内存中的汽水凭据（未登录时 data 为 null）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qsGetCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        ok_data(music_source::qishui_auth::get_stored_credential())
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 清除内存中的汽水凭据
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qsClearCredential<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        music_source::qishui_auth::clear_stored_credential();
        ok_data(true)
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 校验汽水登录态并刷新资料，返回 { credential, info }
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qsValidate<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(current) = music_source::qishui_auth::get_stored_credential() else {
            return err_msg("汽水音乐未登录");
        };
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::qishui_auth::validate_and_refresh(&client, &current),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("汽水登录校验超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 生成汽水扫码登录二维码（返回二维码内容 URL，前端渲染）
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qsQrCreate<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::qishui_auth::create_qr_login(&client),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("获取汽水登录二维码超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}

/// 轮询汽水扫码状态：返回 { status, message, credential? }
#[no_mangle]
pub extern "C" fn Java_com_lx_music_musicsource_MusicSourceBridge_qsQrCheck<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    key: JString<'local>,
) -> JString<'local> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let key_str = from_jstring(&mut env, &key).unwrap_or_default();
        let client = manager().http_client();
        match runtime().block_on(async {
            tokio::time::timeout(
                STEP_TIMEOUT,
                music_source::qishui_auth::check_qr_login(&client, &key_str),
            )
            .await
        }) {
            Ok(Ok(res)) => ok_data(res),
            Ok(Err(e)) => err_msg(e.to_string()),
            Err(_) => err_msg("轮询汽水扫码状态超时"),
        }
    }));
    match result {
        Ok(json) => to_jstring(&mut env, &json),
        Err(_) => to_jstring(&mut env, &err_msg("native panic")),
    }
}
