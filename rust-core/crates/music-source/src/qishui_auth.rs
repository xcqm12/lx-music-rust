//! 汽水音乐登录态（扫码登录 + Cookie 导入 + /luna/pc/me 探活）
//!
//! 扫码流程：
//! 1. GET `api.qishui.com/passport/web/get_qrcode/`（公共参数只带 aid 等，next 为
//!    `https://api.qishui.com`），拿 `data.qrcode_index_url`（官方扫码地址，直接作为
//!    二维码内容）与 `data.token`，保存会话 Cookie（passport_csrf_token 等）与 is_frontier；
//! 2. POST `.../check_qrconnect/`，表单体固定顺序，`x-ss-stub` 为表单体 MD5 大写；
//! 3. 状态归一顺序：2046 二次验证（不绕过）→ error_code=2 或 status 过期词 → 确认
//!    （status=confirmed/success/3 或 logged_in）→ error_code=7 限流 → 其他非零
//!    error_code 失败 → status=scanned/scanning/2 已扫码 → 等待；
//! 4. 确认后登录 Cookie 可能在响应体（session_cookie/cookie/sessionid/auth.sessionid）、
//!    本次 Set-Cookie，或需跟 redirect_url 走（仅 https 且 qishui.com 域，最多 3 跳）
//!    才下发，要求存在 sessionid/sessionid_ss/sid_tt/sid_guard 之一。

use crate::cookies::CookieJar;
use crate::crypto;
use common::{Error, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const QS_ORIGIN: &str = "https://api.qishui.com";
pub const QS_GET_QRCODE_URL: &str = "https://api.qishui.com/passport/web/get_qrcode/";
pub const QS_CHECK_QRCONNECT_URL: &str = "https://api.qishui.com/passport/web/check_qrconnect/";
pub const QS_ME_URL: &str = "https://api.qishui.com/luna/pc/me";
/// 扫码确认入口。os/computer_name 固定按 Windows 客户端基线上报，
/// 官方 PC 流程就是这个形态，登录态本身与上报的机器名无关
pub const QS_SCAN_URL: &str = "https://bff-pc.qishui.com/light/invoke/scan_login";
const QS_COMPUTER_NAME: &str = "Windows-PC";
/// 汽水 passport 握手走的是官方 PC 客户端的 Electron 壳 UA；换用 LunaPC 原生 UA 会被判成
/// 客户端形态不符（出码/轮询都正常，手机确认后才回 error_code=2156）
pub const QS_UA_PASSPORT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) SodaMusic/3.2.1 Chrome/136.0.7103.59 Electron/36.4.0 Safari/537.36";
const QS_AID: &str = "386088";
const QS_ACCOUNT_SDK_VERSION: &str = "2.4.13";
const QS_SECURE_SDK_VERSION: &str = "3.3.5";
const QS_VERIFY_SDK_VERSION: &str = "1.0.29";
const QS_BDMS_VERSION: &str = "1.0.0.41";
const QS_VERSION_CODE: &str = "3.5.2";
pub const QS_UA_PC: &str = "LunaPC/3.3.0(359450208)";
/// 汽水票据失效时 /luna/pc/me 的 status_code（HTTP 200）
const QS_AUTH_INVALID_CODE: i64 = 1000016;
/// 本地认为二维码可用的时长。要 ≥ 2 × QS_QR_POLL_MIN_INTERVAL，否则 120s 节奏下第一次轮询还没
/// 轮到码就判过期；服务端真正过期会以 error_code=2 回来，放宽本地值不会误报登录成功
const QS_QR_TTL_SECS: i64 = 300;
const QS_QR_SESSION_TTL: Duration = Duration::from_secs(10 * 60);
const QS_HTTP_TIMEOUT: Duration = Duration::from_secs(12);
const QS_LOGIN_COOKIE_NAMES: [&str; 4] = ["sessionid", "sessionid_ss", "sid_tt", "sid_guard"];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QsCredential {
    #[serde(default)]
    pub cookie: String,
    #[serde(default)]
    pub sessionid: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub avatar: String,
    #[serde(default)]
    pub userid: String,
    #[serde(default)]
    pub vip: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub validated_at: i64,
}

impl QsCredential {
    pub fn is_complete(&self) -> bool {
        has_login_cookie(&self.cookie)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QsLoginInfo {
    pub userid: String,
    pub nickname: String,
    pub avatar: String,
    pub vip: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QsValidateResult {
    pub credential: QsCredential,
    pub info: QsLoginInfo,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QsQrCreateResult {
    pub key: String,
    /// 二维码内容（服务端下发的 qrcode_index_url 原样）
    pub url: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QsQrCheckResult {
    /// expired | waiting | scanned | success | failed
    pub status: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<QsCredential>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QsQrState {
    Waiting,
    Scanned,
    Expired,
    Confirmed,
    RateLimited,
    SecondVerify,
    Failed,
}

/// check_qrconnect 状态归一（判定顺序有讲究：error_code=2 是过期，status="2" 却是已扫码）
pub fn qishui_qr_state(error_code: Option<i64>, status: Option<&str>, logged_in: bool) -> QsQrState {
    let normalized = status.unwrap_or("").trim().to_lowercase();
    if error_code == Some(2046) {
        return QsQrState::SecondVerify;
    }
    if error_code == Some(2) || matches!(normalized.as_str(), "expired" | "expire" | "timeout") {
        return QsQrState::Expired;
    }
    if matches!(normalized.as_str(), "confirmed" | "success" | "3") || logged_in {
        return QsQrState::Confirmed;
    }
    if error_code == Some(7) {
        return QsQrState::RateLimited;
    }
    if let Some(code) = error_code {
        if code != 0 {
            return QsQrState::Failed;
        }
    }
    if matches!(normalized.as_str(), "scanned" | "scanning" | "2") {
        return QsQrState::Scanned;
    }
    QsQrState::Waiting
}

/// 二维码本身有时效（本地按 QS_QR_TTL_SECS 计），超时后 passport 常回空 data / 非预期结构，此时应报过期而不是异常
fn is_expired_response(error_code: Option<i64>, status: Option<&str>, past_ttl: bool) -> bool {
    past_ttl || matches!(qishui_qr_state(error_code, status, false), QsQrState::Expired)
}

#[derive(Debug, Clone, PartialEq)]
enum MeProbe {
    LoggedIn(QsLoginInfo),
    Expired,
    Unknown(String),
}

struct QsQrSession {
    jar: CookieJar,
    is_frontier: bool,
    created_at: Instant,
    /// check_qrconnect 频控很紧（十几次就回 error_code=7），未到间隔时复用上一次的等待结果
    last_poll: Option<Instant>,
    last_wait: Option<(String, String)>,
    /// 撞到频控后本次会话的最小轮询间隔，按 2 倍退避到上限；读到真实状态即复位
    next_gap: Duration,
}

/// 同一 token 两次 check_qrconnect 的最小间隔。频控按**累计请求数**算，不是每秒速率：3s 与 10s
/// 两种节奏都撑到第 16 次才回 error_code=7，且换二维码/隔十几分钟都不清零。既然额度只会随请求
/// 次数消耗，节奏就放到 120s：一张码整个生命周期只花 2 次，扫码慢一点也不至于撞频控。
const QS_QR_POLL_MIN_INTERVAL: Duration = Duration::from_secs(120);
/// 频控退避上限：超过这个节奏再撞就是服务端长时间封禁，不是轮询太快
const QS_QR_POLL_MAX_GAP: Duration = Duration::from_secs(240);

/// passport 握手用的设备标识：出码与轮询必须共用同一份身份，中途变更会被服务端判定为会话不符
struct PassportIdentity {
    device_id: String,
    install_id: String,
    ms_token: String,
    verify_portrait: String,
}

fn random_digits(len: usize) -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let mut out = String::with_capacity(len);
    for i in 0..len {
        let lo = if i == 0 { 1 } else { 0 };
        out.push(char::from_digit(rng.gen_range(lo..10), 10).unwrap_or('0'));
    }
    out
}

/// 官方 SDK 的 portrait id 是纯数字分段（不是十六进制 UUID），形态不符会被判定为伪造客户端
fn random_portrait_id() -> String {
    format!(
        "{}-{}-{}-{}-{}.login",
        random_digits(8),
        random_digits(4),
        random_digits(4),
        random_digits(4),
        random_digits(11)
    )
}

/// msToken 固定 88 位十六进制 + `==` 结尾
fn random_ms_token() -> String {
    let mut buf = [0u8; 66];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut buf);
    let hex = crypto::hex_encode(&buf);
    format!("{}==", &hex[..88])
}

/// passport 公共参数：出码与轮询逐字一致，只有 biz_trace_id 每次换新，
/// 且必须与请求头 x-tt-passport-trace-id 同值
fn passport_query(biz_trace_id: &str) -> String {
    let id = passport_identity();
    let pairs: [(&str, &str); 23] = [
        ("passport_jssdk_version", QS_ACCOUNT_SDK_VERSION),
        ("passport_jssdk_type", "normal"),
        ("is_from_ttaccountsdk", "1"),
        ("aid", QS_AID),
        ("language", "zh"),
        ("account_sdk_source", "web"),
        ("p_js_v", QS_ACCOUNT_SDK_VERSION),
        ("p_js_t", "pro"),
        ("p_zt", QS_SECURE_SDK_VERSION),
        ("p_ver", QS_VERIFY_SDK_VERSION),
        // 线上值本身已是转义串，整串再转义一次才是 SDK 实际发出的形态
        ("request_host", "app%3A%2F%2Fresources"),
        ("p_bd", QS_BDMS_VERSION),
        ("biz_trace_id", biz_trace_id),
        ("is_new_login", "1"),
        ("is_from_iesaccountsaas", "1"),
        ("device_id", id.device_id.as_str()),
        ("install_id", id.install_id.as_str()),
        ("did", id.device_id.as_str()),
        ("iid", id.install_id.as_str()),
        ("device_platform", "PC"),
        ("version_code", QS_VERSION_CODE),
        ("account_sdk_source_info", "00"),
        ("msToken", id.ms_token.as_str()),
    ];
    let mut out = String::new();
    for (name, value) in pairs {
        if !out.is_empty() {
            out.push('&');
        }
        out.push_str(name);
        out.push('=');
        out.push_str(&urlencoding::encode(value));
    }
    out
}

/// 每次请求一个新的链路 id（8 位十六进制，与 SDK 的 4 字节随机数一致）
fn new_biz_trace_id() -> String {
    use rand::Rng;
    format!("{:08x}", rand::thread_rng().gen::<u32>())
}

fn passport_identity() -> &'static PassportIdentity {
    static IDENTITY: OnceLock<PassportIdentity> = OnceLock::new();
    IDENTITY.get_or_init(|| {
        let device_id = random_digits(16);
        let install_id = random_digits(15);
        PassportIdentity {
            ms_token: random_ms_token(),
            verify_portrait: random_portrait_id(),
            device_id,
            install_id,
        }
    })
}

/// 补齐 passport 期望的设备 Cookie（已有则保留服务端下发值）
fn apply_passport_cookies(jar: &mut CookieJar) {
    let id = passport_identity();
    for (name, value) in [
        ("device_id", id.device_id.as_str()),
        ("did", id.device_id.as_str()),
        ("install_id", id.install_id.as_str()),
        ("iid", id.install_id.as_str()),
    ] {
        if jar.get_non_empty(name).is_none() {
            jar.set(name, value);
        }
    }
}

static CREDENTIAL: OnceLock<RwLock<Option<QsCredential>>> = OnceLock::new();
static QR_SESSIONS: OnceLock<Mutex<HashMap<String, QsQrSession>>> = OnceLock::new();
static NO_REDIRECT_CLIENT: OnceLock<Client> = OnceLock::new();

fn credential_lock() -> &'static RwLock<Option<QsCredential>> {
    CREDENTIAL.get_or_init(|| RwLock::new(None))
}

fn qr_sessions() -> &'static Mutex<HashMap<String, QsQrSession>> {
    QR_SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 登录收尾逐跳读取 Set-Cookie / Location 用的不自动跟随重定向客户端
fn no_redirect_client() -> &'static Client {
    NO_REDIRECT_CLIENT.get_or_init(|| {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(QS_HTTP_TIMEOUT)
            .build()
            .expect("Failed to create no-redirect HTTP client")
    })
}

pub fn get_stored_credential() -> Option<QsCredential> {
    credential_lock().read().ok().and_then(|g| g.clone())
}

pub fn set_stored_credential(cred: Option<QsCredential>) {
    if let Ok(mut guard) = credential_lock().write() {
        *guard = cred;
    }
}

pub fn clear_stored_credential() {
    set_stored_credential(None);
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn value_to_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn value_as_i64(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64)),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn status_string(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// 是否存在登录 Cookie（sessionid/sessionid_ss/sid_tt/sid_guard 任一非空）
pub fn has_login_cookie(cookie_header: &str) -> bool {
    let jar = CookieJar::from_header(cookie_header);
    QS_LOGIN_COOKIE_NAMES
        .iter()
        .any(|name| jar.get_non_empty(name).is_some())
}

fn pick_sessionid(jar: &CookieJar) -> String {
    QS_LOGIN_COOKIE_NAMES
        .iter()
        .find_map(|name| jar.get_non_empty(name))
        .unwrap_or("")
        .to_string()
}

/// 解析从浏览器复制来的汽水 Cookie
pub fn parse_cookie(cookie: &str) -> Result<QsCredential> {
    let jar = CookieJar::from_header(cookie);
    if !has_login_cookie(&jar.to_header()) {
        return Err(Error::MusicSource(
            "Cookie 中缺少登录字段 sessionid（或 sessionid_ss / sid_tt / sid_guard）".to_string(),
        ));
    }
    Ok(QsCredential {
        cookie: jar.to_header(),
        sessionid: pick_sessionid(&jar),
        nickname: String::new(),
        avatar: String::new(),
        userid: String::new(),
        vip: false,
        created_at: now_secs(),
        validated_at: 0,
    })
}

/// 鉴权请求使用的 Cookie 头
pub fn cookie_header_for(cred: &QsCredential) -> String {
    if !cred.cookie.trim().is_empty() {
        return cred.cookie.trim().to_string();
    }
    let mut jar = CookieJar::new();
    if !cred.sessionid.trim().is_empty() {
        jar.set("sessionid", cred.sessionid.trim());
    }
    jar.to_header()
}

fn evaluate_me_json(json: &Value) -> MeProbe {
    let status_code = value_as_i64(json.get("status_code")).unwrap_or(0);
    let my_info = json
        .get("my_info")
        .and_then(Value::as_object)
        .filter(|o| !o.is_empty())
        .or_else(|| {
            json.get("data")
                .and_then(|d| d.get("my_info"))
                .and_then(Value::as_object)
                .filter(|o| !o.is_empty())
        });
    let Some(my_info) = my_info else {
        if status_code == QS_AUTH_INVALID_CODE {
            return MeProbe::Expired;
        }
        return MeProbe::Unknown(format!(
            "汽水账号接口未返回用户信息（status_code={status_code}）"
        ));
    };
    let info_val = Value::Object(my_info.clone());
    let avatar_obj = info_val
        .get("larger_avatar_url")
        .filter(|v| v.is_object())
        .or_else(|| info_val.get("avatar_url").filter(|v| v.is_object()))
        .or_else(|| info_val.get("avatar").filter(|v| v.is_object()));
    let mut avatar = String::new();
    if let Some(obj) = avatar_obj {
        let urls = obj
            .get("urls")
            .or_else(|| obj.get("url_list"))
            .and_then(Value::as_array);
        avatar = urls
            .and_then(|list| list.first())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let uri = obj.get("uri").and_then(Value::as_str).unwrap_or("");
        if !avatar.is_empty() && !uri.is_empty() && !avatar.contains(uri) {
            avatar.push_str(uri);
        } else if avatar.is_empty() && uri.starts_with("http") {
            avatar = uri.to_string();
        }
    }
    let stage = value_to_string(info_val.get("vip_stage")).to_lowercase();
    let is_svip = stage.contains("svip") || stage.contains("super");
    let is_vip = info_val.get("is_vip").and_then(Value::as_bool) == Some(true)
        || is_svip
        || (!stage.is_empty() && stage != "free");
    let nickname = {
        let n = value_to_string(info_val.get("nickname"));
        if !n.is_empty() {
            n
        } else {
            let n = value_to_string(info_val.get("nick_name"));
            if !n.is_empty() {
                n
            } else {
                value_to_string(info_val.get("public_name"))
            }
        }
    };
    MeProbe::LoggedIn(QsLoginInfo {
        userid: value_to_string(info_val.get("id")),
        nickname,
        avatar,
        vip: is_vip,
    })
}

fn pc_app_query() -> String {
    let now = now_millis();
    let params: [(&str, String); 20] = [
        ("aid", "386088".to_string()),
        ("app_name", "luna_pc".to_string()),
        ("region", "cn".to_string()),
        ("geo_region", "cn".to_string()),
        ("os_region", "cn".to_string()),
        ("device_id", now.to_string()),
        ("cdid", String::new()),
        ("iid", (now + 1).to_string()),
        ("version_name", "3.5.2".to_string()),
        ("version_code", "30030000".to_string()),
        ("channel", "official".to_string()),
        ("build_mode", "master".to_string()),
        ("network_carrier", String::new()),
        ("ac", "wifi".to_string()),
        ("tz_name", "Asia/Shanghai".to_string()),
        ("resolution", String::new()),
        ("device_platform", "windows".to_string()),
        ("device_type", "Windows".to_string()),
        ("os_version", "Windows 11".to_string()),
        ("fp", now.to_string()),
    ];
    params
        .iter()
        .map(|(k, v)| format!("{k}={}", urlencoding::encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

async fn probe_me(client: &Client, cookie_header: &str) -> MeProbe {
    let url = format!("{QS_ME_URL}?{}", pc_app_query());
    let resp = match client
        .get(&url)
        .header("Accept", "application/json,text/plain,*/*")
        .header("User-Agent", QS_UA_PC)
        .header("x-luna-background-type", "foreground")
        .header("x-luna-is-background-req", "0")
        .header("x-luna-is-local-user", "1")
        .header("Cookie", cookie_header)
        .timeout(QS_HTTP_TIMEOUT)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return MeProbe::Unknown(format!("请求汽水账号信息失败: {e}")),
    };
    if !resp.status().is_success() {
        return MeProbe::Unknown(format!(
            "汽水账号接口返回 HTTP {}",
            resp.status().as_u16()
        ));
    }
    let text = match resp.text().await {
        Ok(t) => t,
        Err(e) => return MeProbe::Unknown(format!("读取汽水账号响应失败: {e}")),
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(json) => evaluate_me_json(&json),
        Err(e) => MeProbe::Unknown(format!("汽水账号响应解析失败: {e}")),
    }
}

/// 校验登录态并刷新资料；status_code=1000016 且无 my_info 视为失效并清凭据，
/// 网络/其他异常按未知处理，不清登录态。
pub async fn validate_and_refresh(
    client: &Client,
    cred: &QsCredential,
) -> Result<QsValidateResult> {
    if !cred.is_complete() {
        return Err(Error::MusicSource("汽水音乐凭据不完整".to_string()));
    }
    let header = cookie_header_for(cred);
    match probe_me(client, &header).await {
        MeProbe::LoggedIn(info) => {
            let mut next = cred.clone();
            if next.cookie.trim().is_empty() {
                next.cookie = header;
            }
            if !info.userid.is_empty() {
                next.userid = info.userid.clone();
            }
            if !info.nickname.is_empty() {
                next.nickname = info.nickname.clone();
            }
            if !info.avatar.is_empty() {
                next.avatar = info.avatar.clone();
            }
            next.vip = info.vip;
            let now = now_secs();
            if next.created_at == 0 {
                next.created_at = now;
            }
            next.validated_at = now;
            set_stored_credential(Some(next.clone()));
            Ok(QsValidateResult {
                info,
                credential: next,
            })
        }
        MeProbe::Expired => {
            clear_stored_credential();
            Err(Error::MusicSource(
                "汽水音乐登录已失效，请重新导入 Cookie 或扫码登录".to_string(),
            ))
        }
        MeProbe::Unknown(msg) => Err(Error::MusicSource(msg)),
    }
}

fn qr_result(status: &str, message: impl Into<String>) -> QsQrCheckResult {
    QsQrCheckResult {
        status: status.to_string(),
        message: message.into(),
        credential: None,
    }
}

/// 记下这次「未完成」的结果并续期 Cookie，供最小轮询间隔内复用
/// `bump` 为真表示本次撞到频控，把复用窗口按 2 倍退避；读到真实状态即复位
fn remember_wait(key: &str, jar: CookieJar, status: &str, message: &str, bump: bool) {
    if let Ok(mut sessions) = qr_sessions().lock() {
        if let Some(s) = sessions.get_mut(key) {
            s.jar = jar;
            s.last_poll = Some(Instant::now());
            s.last_wait = Some((status.to_string(), message.to_string()));
            s.next_gap = if bump {
                (s.next_gap * 2).min(QS_QR_POLL_MAX_GAP)
            } else {
                QS_QR_POLL_MIN_INTERVAL
            };
        }
    }
}

/// 生成汽水扫码登录二维码
pub async fn create_qr_login(client: &Client) -> Result<QsQrCreateResult> {
    let biz = new_biz_trace_id();
    let url = format!(
        "{QS_GET_QRCODE_URL}?{}&next={}&need_logo=false&need_short_url=false",
        passport_query(&biz),
        urlencoding::encode(QS_ORIGIN)
    );
    let mut jar = CookieJar::new();
    apply_passport_cookies(&mut jar);
    let resp = client
        .get(&url)
        .header("User-Agent", QS_UA_PASSPORT)
        .header("Accept", "application/json, text/javascript")
        .header("x-tt-passport-verify-portrait", passport_identity().verify_portrait.as_str())
        .header("x-tt-passport-trace-id", biz.as_str())
        .header("Cookie", jar.to_header())
        .timeout(QS_HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|e| Error::MusicSource(format!("请求汽水登录二维码失败: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(Error::MusicSource(format!(
            "汽水二维码生成失败（HTTP {}），请稍后重试",
            status.as_u16()
        )));
    }
    jar.apply_set_cookies(resp.headers());
    let text = resp.text().await.unwrap_or_default();
    let json: Value = serde_json::from_str(&text)
        .map_err(|_| Error::MusicSource("汽水二维码接口返回异常".to_string()))?;
    let data = json.get("data").and_then(Value::as_object);
    #[cfg(debug_assertions)]
    if std::env::var_os("QS_QR_DEBUG").is_some() {
        let map_keys = |o: &serde_json::Map<String, Value>| -> String {
            o.keys().cloned().collect::<Vec<_>>().join(",")
        };
        let cookies = jar
            .to_header()
            .split("; ")
            .filter_map(|part| part.split('=').next())
            .collect::<Vec<_>>()
            .join(",");
        eprintln!(
            "[qs-qr] create http={} top=[{}] data=[{}] cookies=[{}]",
            status.as_u16(),
            json.as_object().map(map_keys).unwrap_or_default(),
            data.map(map_keys).unwrap_or_default(),
            cookies
        );
    }
    let error_code = data.and_then(|d| value_as_i64(d.get("error_code")));
    let qr_content = data
        .map(|d| value_to_string(d.get("qrcode_index_url")))
        .unwrap_or_default();
    let token = data
        .map(|d| value_to_string(d.get("token")))
        .unwrap_or_default();
    if qr_content.is_empty() || token.is_empty() {
        let code_part = error_code
            .map(|c| format!("（error_code={c}）"))
            .unwrap_or_default();
        let desc = data
            .map(|d| value_to_string(d.get("description")))
            .unwrap_or_default();
        let detail = if desc.is_empty() {
            "，请稍后重试".to_string()
        } else {
            format!("：{desc}")
        };
        return Err(Error::MusicSource(format!(
            "汽水扫码被服务端拒绝{code_part}{detail}"
        )));
    }
    // 官方 PC 流程恒带 is_frontier=true，响应里没有这个字段时不能退成 false
    let is_frontier = data
        .and_then(|d| d.get("is_frontier"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mut sessions = qr_sessions()
        .lock()
        .map_err(|_| Error::MusicSource("汽水扫码会话异常".to_string()))?;
    sessions.retain(|_, s| s.created_at.elapsed() < QS_QR_SESSION_TTL);
    sessions.insert(
        token.clone(),
        QsQrSession {
            jar,
            is_frontier,
            created_at: Instant::now(),
            last_poll: None,
            last_wait: None,
            next_gap: QS_QR_POLL_MIN_INTERVAL,
        },
    );
    Ok(QsQrCreateResult {
        key: token.clone(),
        url: official_scan_url(&qr_content, &token),
        expires_at: now_secs() + QS_QR_TTL_SECS,
    })
}

/// `qrcode_index_url` 本体（`/ucenter_web/app/sdk-next`）直接访问是 404，
/// 汽水 App「扫一扫」真正绑会话的是 `/light/invoke/scan_login`，参数只取 token
fn official_scan_url(index_url: &str, fallback_token: &str) -> String {
    let token = url::Url::parse(index_url)
        .ok()
        .and_then(|u| {
            u.query_pairs()
                .into_owned()
                .find(|(k, _)| k == "token")
                .map(|(_, v)| v)
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| fallback_token.to_string());
    format!(
        "{QS_SCAN_URL}?token={}&os=Windows&computer_name={}",
        urlencoding::encode(&token),
        urlencoding::encode(QS_COMPUTER_NAME)
    )
}

fn is_qishui_https_url(target: &str) -> bool {
    let Ok(parsed) = url::Url::parse(target) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.to_lowercase();
    host == "qishui.com" || host.ends_with(".qishui.com")
}

/// 轮询汽水扫码状态
pub async fn check_qr_login(client: &Client, key: &str) -> Result<QsQrCheckResult> {
    let key = key.trim();
    if key.is_empty() {
        return Err(Error::MusicSource("缺少二维码 token".to_string()));
    }
    let (session_jar, is_frontier, session_age, throttled) = {
        let mut sessions = qr_sessions()
            .lock()
            .map_err(|_| Error::MusicSource("汽水扫码会话异常".to_string()))?;
        sessions.retain(|_, s| s.created_at.elapsed() < QS_QR_SESSION_TTL);
        match sessions.get(key) {
            Some(s) => {
                let gap = s.next_gap;
                let cached = match (&s.last_poll, &s.last_wait) {
                    (Some(ts), Some(wait)) if ts.elapsed() < gap => Some(wait.clone()),
                    _ => None,
                };
                (s.jar.clone(), s.is_frontier, s.created_at.elapsed(), cached)
            }
            None => return Ok(qr_result("expired", "二维码已过期，请重新获取")),
        }
    };
    if let Some((status, message)) = throttled {
        return Ok(qr_result(&status, message));
    }
    let body = format!(
        "need_logo=false&need_short_url=false&is_frontier={}&token={}&is_new_login=1&next={}",
        is_frontier,
        urlencoding::encode(key),
        urlencoding::encode(QS_ORIGIN)
    );
    let biz = new_biz_trace_id();
    let url = format!("{QS_CHECK_QRCONNECT_URL}?{}", passport_query(&biz));
    let mut session_jar = session_jar;
    apply_passport_cookies(&mut session_jar);
    let mut req = client
        .post(&url)
        .header("User-Agent", QS_UA_PASSPORT)
        .header("Accept", "application/json, text/javascript")
        .header("x-tt-passport-verify-portrait", passport_identity().verify_portrait.as_str())
        .header("x-tt-passport-trace-id", biz.as_str())
        .header("x-ss-stub", crypto::md5_upper(&body))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .timeout(QS_HTTP_TIMEOUT)
        .body(body);
    let cookie_header = session_jar.to_header();
    if !cookie_header.is_empty() {
        req = req.header("Cookie", cookie_header);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| Error::MusicSource(format!("查询汽水扫码状态失败: {e}")))?;
    let http_status = resp.status().as_u16();
    let mut jar = session_jar;
    jar.apply_set_cookies(resp.headers());
    let text = resp.text().await.unwrap_or_default();
    let json: Value = serde_json::from_str(&text)
        .map_err(|_| Error::MusicSource("汽水扫码状态返回异常".to_string()))?;
    #[cfg(debug_assertions)]
    if std::env::var_os("QS_QR_DEBUG").is_some() {
        // 会话类字段只报长度，其余原样，便于判断状态是被服务端回退还是被我们解析漏了
        let clip = |s: String| -> String {
            if s.chars().count() > 120 {
                format!("{}…", s.chars().take(120).collect::<String>())
            } else {
                s
            }
        };
        let datam = json.get("data").and_then(Value::as_object);
        let mut fields = Vec::new();
        if let Some(d) = datam {
            for (k, v) in d {
                let shown = match k.as_str() {
                    "session_cookie" | "redirect_url" | "qrcode" | "icon" | "logo" => {
                        format!("len={}", v.to_string().chars().count())
                    }
                    _ => clip(v.to_string()),
                };
                fields.push(format!("{k}={shown}"));
            }
        }
        let names = jar
            .to_header()
            .split("; ")
            .filter_map(|p| p.split('=').next())
            .collect::<Vec<_>>()
            .join(",");
        let top = json
            .as_object()
            .map(|o| o.keys().cloned().collect::<Vec<_>>().join(","))
            .unwrap_or_default();
        eprintln!(
            "[qs-qr] poll http={http_status} top=[{top}] jar=[{names}] {}",
            fields.join(" ")
        );
    }
    let Some(data) = json.get("data").and_then(Value::as_object) else {
        let error_code = value_as_i64(json.get("error_code"));
        let status = status_string(json.get("status"));
        if is_expired_response(error_code, status.as_deref(), session_age.as_secs() as i64 > QS_QR_TTL_SECS) {
            if let Ok(mut sessions) = qr_sessions().lock() {
                sessions.remove(key);
            }
            return Ok(qr_result("expired", "二维码已过期，请重新获取"));
        }
        if let Ok(mut sessions) = qr_sessions().lock() {
            if let Some(s) = sessions.get_mut(key) {
                s.jar = jar;
            }
        }
        let keys = json
            .as_object()
            .map(|o| o.keys().cloned().collect::<Vec<_>>().join(","))
            .unwrap_or_default();
        return Ok(qr_result(
            "failed",
            format!("汽水扫码状态返回异常（error_code={error_code:?} keys={keys}）"),
        ));
    };
    let error_code = value_as_i64(data.get("error_code"));
    let status = status_string(data.get("status"));
    let logged_in = data.get("logged_in").and_then(Value::as_bool) == Some(true)
        // 纯 HTTP 流程里成功信号常常只体现在 Set-Cookie 上，不等 status 变 confirmed
        || has_login_cookie(&jar.to_header());
    let description = value_to_string(data.get("description"));
    match qishui_qr_state(error_code, status.as_deref(), logged_in) {
        QsQrState::Waiting => {
            remember_wait(key, jar, "waiting", "等待扫码", false);
            Ok(qr_result("waiting", "等待扫码"))
        }
        QsQrState::RateLimited => {
            let msg = "汽水接口访问频繁，已自动放慢轮询，请稍候";
            remember_wait(key, jar, "waiting", msg, true);
            Ok(qr_result("waiting", msg))
        }
        QsQrState::Scanned => {
            remember_wait(key, jar, "scanned", "已扫码，请在手机上确认登录", false);
            Ok(qr_result("scanned", "已扫码，请在手机上确认登录"))
        }
        QsQrState::Expired => {
            if let Ok(mut sessions) = qr_sessions().lock() {
                sessions.remove(key);
            }
            Ok(qr_result("expired", "二维码已过期，请重新获取"))
        }
        QsQrState::SecondVerify => Ok(qr_result(
            "failed",
            "汽水要求二次验证（error_code=2046），本应用不绕过验证；请先在汽水/抖音 App 内完成验证，再重新扫码",
        )),
        QsQrState::Failed => {
            // 服务端已经拒绝这个 token，继续轮询只会撞频控，直接作废让上层换码
            if let Ok(mut sessions) = qr_sessions().lock() {
                sessions.remove(key);
            }
            let code_part = error_code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "未知".to_string());
            let detail = if description.is_empty() {
                String::new()
            } else {
                format!("：{description}")
            };
            Ok(qr_result(
                "failed",
                format!(
                    "汽水扫码被拒绝（error_code={code_part}）{detail}；响应字段: {}",
                    data.keys().cloned().collect::<Vec<_>>().join(",")
                ),
            ))
        }
        QsQrState::Confirmed => {
            if let Ok(mut sessions) = qr_sessions().lock() {
                sessions.remove(key);
            }
            finish_qr_login(client, jar, &Value::Object(data.clone())).await
        }
    }
}

async fn finish_qr_login(
    client: &Client,
    mut jar: CookieJar,
    data: &Value,
) -> Result<QsQrCheckResult> {
    let body_parts = [
        value_to_string(data.get("session_cookie")),
        value_to_string(data.get("cookie")),
        {
            let v = value_to_string(data.get("sessionid"));
            if v.is_empty() {
                String::new()
            } else {
                format!("sessionid={v}")
            }
        },
        {
            let v = value_to_string(data.get("auth").and_then(|a| a.get("sessionid")));
            if v.is_empty() {
                String::new()
            } else {
                format!("sessionid={v}")
            }
        },
    ];
    for part in body_parts {
        if !part.trim().is_empty() {
            jar.apply_set_cookie(&part);
        }
    }
    let mut redirect = value_to_string(data.get("redirect_url"));
    let mut hops = 0;
    let hops_client = no_redirect_client();
    while !has_login_cookie(&jar.to_header()) && !redirect.is_empty() && hops < 3 {
        if !is_qishui_https_url(&redirect) {
            break;
        }
        let cookie_header = jar.to_header();
        let mut req = hops_client
            .get(&redirect)
            .header("User-Agent", QS_UA_PASSPORT)
            .header("Accept", "application/json, text/plain, */*");
        if !cookie_header.is_empty() {
            req = req.header("Cookie", cookie_header);
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(_) => break,
        };
        jar.apply_set_cookies(resp.headers());
        redirect = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
        hops += 1;
    }
    let cookie = jar.to_header();
    if !has_login_cookie(&cookie) {
        return Ok(qr_result(
            "failed",
            "汽水已确认，但没拿到登录 cookie，请重新扫码",
        ));
    }
    let now = now_secs();
    let mut cred = QsCredential {
        sessionid: pick_sessionid(&jar),
        cookie: cookie.clone(),
        nickname: String::new(),
        avatar: String::new(),
        userid: String::new(),
        vip: false,
        created_at: now,
        validated_at: 0,
    };
    if let MeProbe::LoggedIn(info) = probe_me(client, &cookie).await {
        if !info.userid.is_empty() {
            cred.userid = info.userid;
        }
        if !info.nickname.is_empty() {
            cred.nickname = info.nickname;
        }
        if !info.avatar.is_empty() {
            cred.avatar = info.avatar;
        }
        cred.vip = info.vip;
        cred.validated_at = now_secs();
    }
    set_stored_credential(Some(cred.clone()));
    Ok(QsQrCheckResult {
        status: "success".to_string(),
        message: "登录成功".to_string(),
        credential: Some(cred),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_qr_state_priority() {
        // 2046 二次验证优先级最高（即使同时带 logged_in）
        assert_eq!(qishui_qr_state(Some(2046), Some("confirmed"), true), QsQrState::SecondVerify);
        // error_code=2 是过期，优先于 status="2"（已扫码）
        assert_eq!(qishui_qr_state(Some(2), Some("2"), false), QsQrState::Expired);
        assert_eq!(qishui_qr_state(None, Some("expired"), false), QsQrState::Expired);
        assert_eq!(qishui_qr_state(None, Some(" TIMEOUT "), false), QsQrState::Expired);
        assert_eq!(qishui_qr_state(None, Some("expire"), false), QsQrState::Expired);
        // 确认
        assert_eq!(qishui_qr_state(None, Some("confirmed"), false), QsQrState::Confirmed);
        assert_eq!(qishui_qr_state(Some(0), Some("success"), false), QsQrState::Confirmed);
        assert_eq!(qishui_qr_state(None, Some("3"), false), QsQrState::Confirmed);
        assert_eq!(qishui_qr_state(None, None, true), QsQrState::Confirmed);
        // 限流
        assert_eq!(qishui_qr_state(Some(7), Some("scanned"), false), QsQrState::RateLimited);
        // 其他非零错误码失败
        assert_eq!(qishui_qr_state(Some(3), None, false), QsQrState::Failed);
        assert_eq!(qishui_qr_state(Some(99), Some("scanned"), false), QsQrState::Failed);
        // 已扫码
        assert_eq!(qishui_qr_state(None, Some("scanned"), false), QsQrState::Scanned);
        assert_eq!(qishui_qr_state(None, Some("scanning"), false), QsQrState::Scanned);
        assert_eq!(qishui_qr_state(Some(0), Some("2"), false), QsQrState::Scanned);
        // 等待
        assert_eq!(qishui_qr_state(None, None, false), QsQrState::Waiting);
        assert_eq!(qishui_qr_state(Some(0), Some("waiting"), false), QsQrState::Waiting);
        assert_eq!(qishui_qr_state(None, Some("weird"), false), QsQrState::Waiting);
    }

    #[test]
    fn test_login_cookie_detection() {
        for name in ["sessionid", "sessionid_ss", "sid_tt", "sid_guard"] {
            assert!(has_login_cookie(&format!("passport_csrf_token=x; {name}=abc123")));
        }
        assert!(!has_login_cookie("passport_csrf_token=x; sessionid="));
        assert!(!has_login_cookie(""));
        assert!(!has_login_cookie("other=1"));
    }

    #[test]
    fn test_parse_cookie() {
        let cred = parse_cookie(" passport_csrf_token=abc ; sessionid_ss=sess_123 ; extra=1 ").unwrap();
        assert!(cred.is_complete());
        assert_eq!(cred.sessionid, "sess_123");
        assert!(cred.cookie.contains("sessionid_ss=sess_123"));
        assert!(parse_cookie("foo=bar").is_err());
        assert!(parse_cookie("sid_tt=").is_err());
        // cookie 为空时按 sessionid 兜底
        let bare = QsCredential {
            sessionid: "s1".to_string(),
            ..Default::default()
        };
        assert!(!bare.is_complete());
        assert_eq!(cookie_header_for(&bare), "sessionid=s1");
    }

    #[test]
    fn test_official_scan_url_rebuild() {
        let index = "https://bff-pc.qishui.com/ucenter_web/app/sdk-next?device_platform=PC&qr_source_aid=386088&token=abc123_lq&uc_sdk=scan-auth";
        assert_eq!(
            official_scan_url(index, "ignored"),
            "https://bff-pc.qishui.com/light/invoke/scan_login?token=abc123_lq&os=Windows&computer_name=Windows-PC"
        );
        // 拿不到 token 参数时退回会话 key，不能让二维码指向 404 页
        assert!(official_scan_url("not a url", "tok_9").contains("token=tok_9"));
    }

    #[test]
    fn test_passport_query_matches_official_shape() {
        let q = passport_query("deadbeef");
        for needle in [
            "aid=386088",
            "passport_jssdk_version=2.4.13",
            "p_js_t=pro",
            "p_zt=3.3.5",
            "p_ver=1.0.29",
            "p_bd=1.0.0.41",
            "account_sdk_source=web",
            "account_sdk_source_info=00",
            "device_platform=PC",
            "version_code=3.5.2",
            "biz_trace_id=deadbeef",
        ] {
            assert!(q.contains(needle), "passport 公共参数缺 {needle}: {q}");
        }
        // request_host 线上是二次转义形态
        assert!(q.contains("request_host=app%253A%252F%252Fresources"));
        let id = passport_identity();
        assert!(q.contains(&format!("device_id={}", id.device_id)));
        assert!(q.contains(&format!("iid={}", id.install_id)));
        assert!(q.contains(&format!("msToken={}", urlencoding::encode(&id.ms_token))));
        assert_eq!(q.matches("device_id=").count(), 1);
        assert_eq!(q.matches("install_id=").count(), 1);
    }

    #[test]
    fn test_passport_security_fields_shape() {
        let id = passport_identity();
        // 88 位十六进制 + ==，官方 SDK 固定形态
        assert_eq!(id.ms_token.chars().count(), 90);
        assert!(id.ms_token.ends_with("=="));
        assert!(id.ms_token[..88].chars().all(|c| c.is_ascii_hexdigit()));
        // portrait id 是纯数字分段，不是十六进制 UUID
        let body = id.verify_portrait.trim_end_matches(".login");
        let parts: Vec<&str> = body.split('-').collect();
        assert_eq!(parts.len(), 5, "portrait 形态异常: {body}");
        assert!(parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())));
        assert_eq!(body.chars().filter(|c| *c == '-').count(), 4);
        assert_eq!(new_biz_trace_id().chars().count(), 8);
    }

    #[test]
    fn test_passport_identity_is_stable() {
        let first = passport_identity().device_id.clone();
        assert_eq!(first, passport_identity().device_id, "进程内 device_id 不能变");
        assert_eq!(first.len(), 16);
        assert!(first.chars().all(|c| c.is_ascii_digit()));
        assert_ne!(first.chars().next(), Some('0'));
        assert!(passport_identity().install_id.chars().all(|c| c.is_ascii_digit()));
        assert!(passport_identity().verify_portrait.ends_with(".login"));

        let mut jar = CookieJar::from_header("device_id=SERVER_VALUE");
        apply_passport_cookies(&mut jar);
        assert_eq!(jar.get("device_id"), Some("SERVER_VALUE"), "服务端下发值优先");
        assert_eq!(jar.get("did"), Some(first.as_str()));
        assert_eq!(jar.get("iid"), Some(passport_identity().install_id.as_str()));
    }

    #[test]
    fn test_is_expired_response() {
        // 超出二维码时效后即使结构异常也按过期处理
        assert!(is_expired_response(None, None, true));
        assert!(is_expired_response(Some(2), None, false));
        assert!(is_expired_response(None, Some("expired"), false));
        // 未超时且服务端没说过期时不能误判（限流 7 仍应继续等待）
        assert!(!is_expired_response(Some(7), None, false));
        assert!(!is_expired_response(Some(0), Some("2"), false));
        assert!(!is_expired_response(None, None, false));
    }

    #[test]
    fn test_evaluate_me_json() {
        // 失效：status_code=1000016 且无 my_info
        assert_eq!(
            evaluate_me_json(&json!({"status_code": 1000016, "status_msg": "登录状态已失效，请重新登录"})),
            MeProbe::Expired
        );
        // 无 my_info 但不是失效码 → 未知
        match evaluate_me_json(&json!({"status_code": 0, "data": {}})) {
            MeProbe::Unknown(_) => {}
            other => panic!("expected unknown, got {other:?}"),
        }
        match evaluate_me_json(&json!({"unexpected": true})) {
            MeProbe::Unknown(_) => {}
            other => panic!("expected unknown, got {other:?}"),
        }

        // 非会员
        let free = json!({
            "status_code": 0,
            "status_info": {"a": 1},
            "my_info": {
                "id": 123456,
                "nickname": "汽水用户",
                "is_vip": false,
                "vip_stage": "free",
                "larger_avatar_url": {"urls": ["https://p3.douyinpic.com/a~c5_100x100.jpeg?"], "uri": "a~c5_100x100.jpeg"}
            }
        });
        match evaluate_me_json(&free) {
            MeProbe::LoggedIn(info) => {
                assert_eq!(info.userid, "123456");
                assert_eq!(info.nickname, "汽水用户");
                assert_eq!(info.vip, false);
                assert!(info.avatar.starts_with("https://p3.douyinpic.com/a~c5_100x100.jpeg?"));
            }
            other => panic!("expected logged in, got {other:?}"),
        }

        // 会员（vip_stage 非 free）+ data.my_info 形态 + 字符串 id + nick_name
        let svip = json!({
            "status_code": 0,
            "data": {
                "my_info": {
                    "id": "987654321",
                    "nick_name": "会员",
                    "vip_stage": "SVIP",
                    "avatar_url": {"url_list": ["https://p.example.com/x.jpg"], "uri": "x.jpg"}
                }
            }
        });
        match evaluate_me_json(&svip) {
            MeProbe::LoggedIn(info) => {
                assert_eq!(info.userid, "987654321");
                assert_eq!(info.nickname, "会员");
                assert_eq!(info.vip, true);
                assert_eq!(info.avatar, "https://p.example.com/x.jpg");
            }
            other => panic!("expected logged in, got {other:?}"),
        }

        // is_vip=true 但 stage=free → 仍算会员；avatar 为空时用 http uri
        let by_flag = json!({
            "status_code": 0,
            "my_info": {
                "id": 1,
                "public_name": "公开名",
                "is_vip": true,
                "vip_stage": "free",
                "avatar": {"uri": "https://p.example.com/only.jpg"}
            }
        });
        match evaluate_me_json(&by_flag) {
            MeProbe::LoggedIn(info) => {
                assert_eq!(info.nickname, "公开名");
                assert_eq!(info.vip, true);
                assert_eq!(info.avatar, "https://p.example.com/only.jpg");
            }
            other => panic!("expected logged in, got {other:?}"),
        }
    }

    #[test]
    fn test_pc_app_query() {
        let qs = pc_app_query();
        assert!(qs.contains("aid=386088"));
        assert!(qs.contains("app_name=luna_pc"));
        assert!(qs.contains("version_code=30030000"));
        assert!(qs.contains("tz_name=Asia%2FShanghai"));
        assert!(qs.contains("device_platform=windows"));
        assert_eq!(qs.matches("device_id=").count(), 1);
    }

    #[test]
    fn test_redirect_url_guard() {
        assert!(is_qishui_https_url("https://api.qishui.com/x?y=1"));
        assert!(is_qishui_https_url("https://qishui.com/"));
        assert!(is_qishui_https_url("https://bff-pc.qishui.com/light/invoke"));
        assert!(!is_qishui_https_url("http://api.qishui.com/x"));
        assert!(!is_qishui_https_url("https://evilqishui.com/x"));
        assert!(!is_qishui_https_url("https://qishui.com.evil.com/x"));
        assert!(!is_qishui_https_url("javascript:alert(1)"));
        assert!(!is_qishui_https_url(""));
    }

    #[test]
    fn test_stub_hash() {
        let body = "need_logo=false&need_short_url=false&is_frontier=false&token=abc&is_new_login=1&next=https%3A%2F%2Fapi.qishui.com";
        let stub = crypto::md5_upper(body);
        assert_eq!(stub.len(), 32);
        assert_eq!(stub, crypto::md5(body).to_uppercase());
    }

    #[test]
    fn test_credential_serde_roundtrip() {
        let cred = parse_cookie("sessionid=s1; passport_csrf_token=t").unwrap();
        let json = serde_json::to_string(&cred).unwrap();
        assert!(json.contains("\"sessionid\":\"s1\""));
        assert!(json.contains("\"vip\":false"));
        let back: QsCredential = serde_json::from_str(&json).unwrap();
        assert_eq!(back.cookie, cred.cookie);
        assert!(back.is_complete());
    }
}
