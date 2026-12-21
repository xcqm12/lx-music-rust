//! QQ 音乐登录态与保活
//!
//! 登录凭据（Cookie 导入或会话续期得到）保存在进程内存中，由 Android 端负责加密落盘。
//! 续期协议：musicu.fcg -> music.login.LoginServer/Login（refresh_token 换新 musickey）。

use crate::cookies::CookieJar;
use crate::crypto;
use common::{Error, Result};
use rand::Rng;
use reqwest::header::LOCATION;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const QQ_MUSICU_URL: &str = "https://u.y.qq.com/cgi-bin/musicu.fcg";
pub const QQ_MUSICU_FALLBACK_URL: &str = "https://szu.y.qq.com/cgi-bin/musicu.fcg";
const QQ_ANDROID_UA: &str = "QQMusic 14090008(android 12)";
/// 登录接口 keyExpiresIn 默认值（3 天）
pub const QQ_DEFAULT_KEY_TTL_SECS: i64 = 259_200;
/// 剩余有效期不足 24 小时即续期
const QQ_REFRESH_BEFORE_SECS: i64 = 86_400;

const QQ_QR_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
const QQ_QR_APP_ID: &str = "716027609";
const QQ_QR_DAID: &str = "383";
const QQ_QR_CLIENT_ID: &str = "100497308";
const QQ_QR_JS_VER: &str = "26111016";
const QQ_QR_LOGIN_JUMP_URL: &str = "https://graph.qq.com/oauth2.0/login_jump";
const QQ_QR_REDIRECT_URI: &str =
    "https://y.qq.com/portal/wx_redirect.html?login_type=1&surl=https%3A%2F%2Fy.qq.com%2F";
const QQ_QR_SCOPE: &str = "get_user_info,get_app_friends";
const QQ_QR_OPENAPI: &str = "1010_1030";
const QQ_QR_AUTHORIZE_URL: &str = "https://graph.qq.com/oauth2.0/authorize";
const QQ_QR_XLOGIN_URL: &str = "https://xui.ptlogin2.qq.com/cgi-bin/xlogin";
const QQ_QR_PTQR_SHOW_URL: &str = "https://ssl.ptlogin2.qq.com/ptqrshow";
const QQ_QR_PTQR_LOGIN_URL: &str = "https://ssl.ptlogin2.qq.com/ptqrlogin";
const QQ_QR_TTL_SECS: i64 = 120;
const QQ_QR_SESSION_TTL: Duration = Duration::from_secs(10 * 60);
const QQ_HTTP_TIMEOUT: Duration = Duration::from_secs(12);
const QQ_FINISH_TIMEOUT: Duration = Duration::from_secs(10);
const QQ_MAX_REDIRECT_HOPS: usize = 6;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqCredential {
    pub uin: String,
    pub musickey: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub openid: String,
    #[serde(default)]
    pub unionid: String,
    #[serde(default)]
    pub refresh_key: String,
    #[serde(default = "default_login_type")]
    pub login_type: i64,
    #[serde(default)]
    pub key_created_at: i64,
    #[serde(default)]
    pub key_expires_at: i64,
    #[serde(default)]
    pub access_token_expires_at: i64,
}

fn default_login_type() -> i64 {
    2
}

impl QqCredential {
    pub fn is_complete(&self) -> bool {
        !self.uin.is_empty() && !self.musickey.is_empty()
    }

    pub fn effective_login_type(&self) -> i64 {
        if self.login_type > 0 { self.login_type } else { 2 }
    }

    pub fn needs_refresh(&self, now: i64) -> bool {
        if self.refresh_token.is_empty() {
            return false;
        }
        if self.key_expires_at <= 0 {
            return true;
        }
        self.key_expires_at - now < QQ_REFRESH_BEFORE_SECS
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QqEnsureResult {
    pub refreshed: bool,
    pub credential: QqCredential,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QqLoginInfo {
    pub uin: String,
    pub nick: String,
    pub avatar: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QqQrCreateResult {
    /// 不透明会话 key（前端只回传，不含 qrsig）
    pub key: String,
    /// ptqrshow 返回的 PNG（data URL）
    pub image_data_url: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QqQrCheckResult {
    /// expired | waiting | scanned | success | failed
    pub status: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<QqCredential>,
}

/// ptuiCB('code','0','url','0','message','nickname')
#[derive(Debug, Clone, PartialEq)]
pub struct PtuiResult {
    pub code: String,
    pub url: String,
    pub message: String,
    pub nickname: String,
}

struct QqQrSession {
    jar: CookieJar,
    login_sig: String,
    created_at: Instant,
}

static CREDENTIAL: OnceLock<RwLock<Option<QqCredential>>> = OnceLock::new();
static QR_SESSIONS: OnceLock<Mutex<HashMap<String, QqQrSession>>> = OnceLock::new();
static QR_HTTP_CLIENT: OnceLock<Client> = OnceLock::new();

fn credential_lock() -> &'static RwLock<Option<QqCredential>> {
    CREDENTIAL.get_or_init(|| RwLock::new(None))
}

fn qr_sessions() -> &'static Mutex<HashMap<String, QqQrSession>> {
    QR_SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 登录握手不自动跟随重定向：Set-Cookie 与 Location 逐跳自己拿
fn qr_http_client() -> &'static Client {
    QR_HTTP_CLIENT.get_or_init(|| {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(QQ_HTTP_TIMEOUT)
            .build()
            .expect("Failed to create no-redirect HTTP client")
    })
}

pub fn get_stored_credential() -> Option<QqCredential> {
    credential_lock().read().ok().and_then(|g| g.clone())
}

pub fn set_stored_credential(cred: Option<QqCredential>) {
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

/// 鉴权请求使用的 Cookie 头
pub fn cookie_header_for(cred: &QqCredential) -> String {
    format!(
        "uin={}; qqmusic_key={}; qm_keyst={}",
        cred.uin, cred.musickey, cred.musickey
    )
}

/// 解析复制来的网页版 QQ 音乐 Cookie
pub fn parse_cookie(cookie: &str) -> Result<QqCredential> {
    let mut jar: HashMap<&str, &str> = HashMap::new();
    for part in cookie.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            let k = k.trim();
            if !k.is_empty() {
                jar.insert(k, v.trim());
            }
        }
    }
    let pick = |keys: &[&str]| -> String {
        keys.iter()
            .filter_map(|k| jar.get(k))
            .map(|v| v.trim().to_string())
            .find(|v| !v.is_empty())
            .unwrap_or_default()
    };

    let raw_uin = pick(&["uin", "qqmusic_uin", "musicid", "str_musicid"]);
    let uin = match raw_uin.strip_prefix('o') {
        Some(rest) if rest.chars().all(|c| c.is_ascii_digit()) && !rest.is_empty() => rest.to_string(),
        _ => raw_uin,
    };
    if uin.is_empty() || !uin.chars().all(|c| c.is_ascii_digit()) {
        return Err(Error::MusicSource("Cookie 中缺少有效的 uin".to_string()));
    }

    let musickey = pick(&["qqmusic_key", "qm_keyst", "music_key", "psrf_musickey"]);
    if musickey.is_empty() {
        return Err(Error::MusicSource(
            "Cookie 中缺少 qqmusic_key / qm_keyst".to_string(),
        ));
    }

    let login_type = pick(&["tmeLoginType", "login_type"])
        .parse::<i64>()
        .unwrap_or(0);
    let key_created_at = pick(&["psrf_musickey_createtime"])
        .parse::<i64>()
        .unwrap_or(0);
    let key_expires_at = if key_created_at > 0 {
        key_created_at + QQ_DEFAULT_KEY_TTL_SECS
    } else {
        0
    };

    Ok(QqCredential {
        uin,
        musickey,
        refresh_token: pick(&["psrf_qqrefresh_token", "refresh_token"]),
        access_token: pick(&["psrf_qqaccess_token", "access_token"]),
        openid: pick(&["psrf_qqopenid", "openid"]),
        unionid: pick(&["psrf_qqunionid", "unionid"]),
        refresh_key: pick(&["psrf_qqrefresh_key", "refresh_key"]),
        login_type: if login_type > 0 { login_type } else { default_login_type() },
        key_created_at,
        key_expires_at,
        access_token_expires_at: pick(&["psrf_access_token_expiresAt"])
            .parse::<i64>()
            .unwrap_or(0),
    })
}

fn parse_fcg_req(json: &Value) -> (i64, i64, Option<&Value>) {
    let top_code = json.get("code").and_then(Value::as_i64).unwrap_or(-1);
    let req = json.get("req_0");
    let req_code = req
        .and_then(|r| r.get("code"))
        .and_then(Value::as_i64)
        .unwrap_or(-1);
    (top_code, req_code, req.and_then(|r| r.get("data")))
}

/// 用 refresh_token 换新 musickey
pub async fn refresh_credential(client: &Client, cred: &QqCredential) -> Result<QqCredential> {
    if !cred.is_complete() {
        return Err(Error::MusicSource("QQ 音乐凭据不完整".to_string()));
    }
    if cred.refresh_token.is_empty() {
        return Err(Error::MusicSource("缺少 refresh_token，无法续期".to_string()));
    }
    let body = json!({
        "comm": {
            "ct": 11,
            "cv": 14090008,
            "v": 14090008,
            "chid": "10003505",
            "tmeAppID": "qqmusic",
            "qq": cred.uin,
            "authst": cred.musickey,
            "tmeLoginType": cred.effective_login_type(),
        },
        "req_0": {
            "module": "music.login.LoginServer",
            "method": "Login",
            "param": {
                "openid": cred.openid,
                "refresh_token": cred.refresh_token,
                "str_musicid": cred.uin,
                "musickey": cred.musickey,
                "unionid": cred.unionid,
                "refresh_key": cred.refresh_key,
                "loginMode": 2,
            },
        },
    });
    let resp = client
        .post(QQ_MUSICU_URL)
        .header("User-Agent", QQ_ANDROID_UA)
        .header("Cookie", cookie_header_for(cred))
        .json(&body)
        .send()
        .await?;
    let json: Value = resp.json().await?;
    let (top_code, req_code, data) = parse_fcg_req(&json);
    let data = match data {
        Some(d) if top_code == 0 && req_code == 0 => d,
        _ => {
            return Err(Error::MusicSource(format!(
                "QQ 音乐会话续期失败（code={top_code}/{req_code}）"
            )));
        }
    };
    let new_musickey = data
        .get("musickey")
        .and_then(Value::as_str)
        .unwrap_or("");
    if new_musickey.is_empty() {
        return Err(Error::MusicSource(
            "QQ 音乐会话续期失败：响应缺少 musickey".to_string(),
        ));
    }

    let text = |key: &str| -> String {
        data.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let num = |key: &str| -> Option<i64> { data.get(key).and_then(Value::as_i64) };

    let now = now_secs();
    let mut next = cred.clone();
    next.musickey = new_musickey.to_string();
    for (key, field) in [
        ("refresh_token", &mut next.refresh_token),
        ("access_token", &mut next.access_token),
        ("openid", &mut next.openid),
        ("unionid", &mut next.unionid),
        ("refresh_key", &mut next.refresh_key),
    ] {
        let value = text(key);
        if !value.is_empty() {
            *field = value;
        }
    }
    if let Some(login_type) = num("loginType").filter(|v| *v > 0) {
        next.login_type = login_type;
    }
    let created = num("musickeyCreateTime").filter(|v| *v > 0).unwrap_or(now);
    let ttl = num("keyExpiresIn")
        .filter(|v| *v > 0)
        .unwrap_or(QQ_DEFAULT_KEY_TTL_SECS);
    next.key_created_at = created;
    next.key_expires_at = created + ttl;
    Ok(next)
}

/// 需要时续期（用于启动与定时保活）
pub async fn ensure_session(client: &Client) -> Result<QqEnsureResult> {
    let current = get_stored_credential()
        .ok_or_else(|| Error::MusicSource("QQ 音乐未登录".to_string()))?;
    let now = now_secs();
    if current.needs_refresh(now) {
        match refresh_credential(client, &current).await {
            Ok(next) => {
                set_stored_credential(Some(next.clone()));
                return Ok(QqEnsureResult {
                    refreshed: true,
                    credential: next,
                });
            }
            Err(e) => {
                // 旧 key 尚未过期时保留旧凭据，不因一次续期失败阻断播放
                if current.key_expires_at > now {
                    return Ok(QqEnsureResult {
                        refreshed: false,
                        credential: current,
                    });
                }
                return Err(e);
            }
        }
    }
    Ok(QqEnsureResult {
        refreshed: false,
        credential: current,
    })
}

/// 校验登录态并获取用户昵称/头像
pub async fn fetch_login_info(client: &Client, cred: &QqCredential) -> Result<QqLoginInfo> {
    if !cred.is_complete() {
        return Err(Error::MusicSource("QQ 音乐未登录".to_string()));
    }
    let body = json!({
        "comm": {
            "ct": 11,
            "cv": 14090008,
            "v": 14090008,
            "chid": "10003505",
            "tmeAppID": "qqmusic",
            "format": "json",
            "qq": cred.uin,
            "authst": cred.musickey,
            "tmeLoginType": cred.effective_login_type(),
        },
        "req_0": {
            "module": "music.UserInfo.userInfoServer",
            "method": "GetLoginUserInfo",
            "param": {},
        },
    });
    let resp = client
        .post(QQ_MUSICU_URL)
        .header("User-Agent", QQ_ANDROID_UA)
        .header("Cookie", cookie_header_for(cred))
        .json(&body)
        .send()
        .await?;
    let json: Value = resp.json().await?;
    let (top_code, req_code, data) = parse_fcg_req(&json);
    if top_code != 0 || req_code != 0 {
        return Err(Error::MusicSource(format!(
            "QQ 音乐登录校验失败（code={top_code}/{req_code}）"
        )));
    }
    let info = data.and_then(|d| d.get("info"));
    let text = |key: &str| -> String {
        info.and_then(|i| i.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    Ok(QqLoginInfo {
        uin: cred.uin.clone(),
        nick: text("nick"),
        avatar: text("logo"),
    })
}

// ---------------------------------------------------------------------------
// 扫码登录（xlogin → ptqrshow → ptqrlogin → check_sig → OAuth authorize → musicu QQLogin）
// ---------------------------------------------------------------------------

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn random_hex(len: usize) -> String {
    let mut rng = rand::thread_rng();
    (0..len)
        .map(|_| char::from_digit(rng.gen_range(0..16), 16).unwrap_or('0'))
        .collect()
}

fn random_uuid_upper() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{:02x}", b)).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
    .to_uppercase()
}

fn value_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn value_as_i64_opt(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn normalize_uin(raw: &str) -> String {
    let raw = raw.trim();
    match raw.strip_prefix('o') {
        Some(rest) if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) => {
            rest.to_string()
        }
        _ => raw.to_string(),
    }
}

/// ptlogin 的 ptqrtoken 算法：e = e + (e << 5) + ch，取 31 位
pub fn hash33(token: &str) -> i32 {
    let mut e: i32 = 0;
    for unit in token.encode_utf16() {
        e = e.wrapping_add(e.wrapping_shl(5).wrapping_add(unit as i32));
    }
    e & 0x7fff_ffff
}

/// QQ 互联 g_tk（bkn）：初值 5381
pub fn compute_gtk(keyst: &str) -> i32 {
    let mut e: i32 = 5381;
    for unit in keyst.encode_utf16() {
        e = e.wrapping_add(e.wrapping_shl(5).wrapping_add(unit as i32));
    }
    e & 0x7fff_ffff
}

fn pick_gtk_key(jar: &CookieJar) -> String {
    for name in ["qqmusic_key", "p_skey", "skey", "p_lskey", "lskey"] {
        if let Some(v) = jar.get_non_empty(name) {
            return v.to_string();
        }
    }
    String::new()
}

/// graph.qq.com 的 authorize 只认 `p_skey`（官方 qlogin_v2.js: Q.getToken = hash33(p_skey)），
/// 用 musicu 那套优先级会被判未登录跳去 show?which=5
fn graph_gtk(jar: &CookieJar) -> i32 {
    compute_gtk(jar.get_non_empty("p_skey").unwrap_or_default())
}

fn oauth_show_referer() -> String {
    format!(
        "https://graph.qq.com/oauth2.0/show?which=Login&display=pc&response_type=code&client_id={QQ_QR_CLIENT_ID}&redirect_uri={}&scope={}&state=state",
        urlencoding::encode(QQ_QR_REDIRECT_URI),
        urlencoding::encode(QQ_QR_SCOPE)
    )
}

fn xlogin_url() -> String {
    format!(
        "{QQ_QR_XLOGIN_URL}?appid={QQ_QR_APP_ID}&daid={QQ_QR_DAID}&style=33&login_text=%E7%99%BB%E5%BD%95&hide_title_bar=1&hide_border=1&target=self&s_url={}&pt_3rd_aid={QQ_QR_CLIENT_ID}",
        urlencoding::encode(QQ_QR_LOGIN_JUMP_URL)
    )
}

/// ptuiCB(…) 括号内文：第一个 `ptuiCB(` 到全文最后一个 `)`
fn ptui_callback_body(text: &str) -> Option<&str> {
    let open = text.find("ptuiCB(")?;
    let start = open + "ptuiCB(".len();
    let close = text.rfind(')')?;
    if close >= start {
        Some(&text[start..close])
    } else {
        None
    }
}

/// 逐个提取单引号串；串内 `\x` 转义跳过两字节（转义字不能是行终止符），未闭合引号跳过
fn quoted_args(body: &str) -> Vec<String> {
    let bytes = body.as_bytes();
    let mut args = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            let mut j = i + 1;
            let mut closed = None;
            while j < bytes.len() {
                let b = bytes[j];
                if b == b'\'' {
                    closed = Some(j);
                    break;
                }
                if b == b'\\' {
                    if j + 1 < bytes.len() && bytes[j + 1] != b'\n' && bytes[j + 1] != b'\r' {
                        j += 2;
                        continue;
                    }
                    break;
                }
                j += 1;
            }
            if let Some(end) = closed {
                args.push(body[i + 1..end].replace("\\'", "'"));
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    args
}

pub fn parse_ptui_callback(text: &str) -> Option<PtuiResult> {
    let body = ptui_callback_body(text)?;
    let args = quoted_args(body);
    if args.is_empty() {
        return None;
    }
    let get = |idx: usize| args.get(idx).cloned().unwrap_or_default();
    Some(PtuiResult {
        code: get(0),
        url: get(2),
        message: get(4),
        nickname: get(5),
    })
}

fn qr_result(status: &str, message: impl Into<String>) -> QqQrCheckResult {
    QqQrCheckResult {
        status: status.to_string(),
        message: message.into(),
        credential: None,
    }
}

/// 生成 QQ 扫码登录二维码（服务端 PNG 以 data URL 返回）
pub async fn create_qr_login(_client: &Client) -> Result<QqQrCreateResult> {
    let http = qr_http_client();
    let mut jar = CookieJar::new();
    // 1. 尽力拿 pt_login_sig（失败不影响出码）
    if let Ok(resp) = http
        .get(xlogin_url())
        .header("User-Agent", QQ_QR_UA)
        .header("Referer", oauth_show_referer())
        .timeout(QQ_HTTP_TIMEOUT)
        .send()
        .await
    {
        jar.apply_set_cookies(resp.headers());
        let _ = resp.bytes().await;
    }
    let login_sig = jar.get_non_empty("pt_login_sig").unwrap_or("").to_string();

    // 2. 拉取二维码 PNG，qrsig 在 Set-Cookie 中
    let t = format!("{:.3}", (now_millis() as f64) / 1000.0);
    let show_url = format!(
        "{QQ_QR_PTQR_SHOW_URL}?appid={QQ_QR_APP_ID}&e=2&l=M&s=3&d=72&v=4&t={t}&daid={QQ_QR_DAID}&pt_3rd_aid={QQ_QR_CLIENT_ID}&u1={}",
        urlencoding::encode(QQ_QR_LOGIN_JUMP_URL)
    );
    let mut req = http
        .get(&show_url)
        .header("User-Agent", QQ_QR_UA)
        .header("Referer", "https://xui.ptlogin2.qq.com/")
        .timeout(QQ_HTTP_TIMEOUT);
    let existing_cookie = jar.to_header();
    if !existing_cookie.is_empty() {
        req = req.header("Cookie", existing_cookie);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| Error::MusicSource(format!("请求 QQ 登录二维码失败: {e}")))?;
    let status = resp.status();
    jar.apply_set_cookies(resp.headers());
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or("").trim().to_string())
        .filter(|s| s.starts_with("image/"))
        .unwrap_or_else(|| "image/png".to_string());
    let bytes = resp.bytes().await.unwrap_or_default();
    let qrsig = jar.get_non_empty("qrsig").unwrap_or("").to_string();
    if !status.is_success() || bytes.is_empty() || qrsig.is_empty() {
        return Err(Error::MusicSource(format!(
            "QQ 二维码生成失败（HTTP {}）",
            status.as_u16()
        )));
    }
    let image_data_url = format!(
        "data:{content_type};base64,{}",
        crypto::base64_encode(&bytes)
    );
    let key = random_hex(32);
    let mut sessions = qr_sessions()
        .lock()
        .map_err(|_| Error::MusicSource("QQ 扫码会话异常".to_string()))?;
    sessions.retain(|_, s| s.created_at.elapsed() < QQ_QR_SESSION_TTL);
    sessions.insert(
        key.clone(),
        QqQrSession {
            jar,
            login_sig,
            created_at: Instant::now(),
        },
    );
    Ok(QqQrCreateResult {
        key,
        image_data_url,
        expires_at: now_secs() + QQ_QR_TTL_SECS,
    })
}

/// 轮询 QQ 扫码状态；code=0 时完成 check_sig → OAuth → musicu QQLogin 换取凭据
pub async fn check_qr_login(client: &Client, key: &str) -> Result<QqQrCheckResult> {
    let key = key.trim();
    if key.is_empty() {
        return Err(Error::MusicSource("缺少二维码 key".to_string()));
    }
    let session = {
        let mut sessions = qr_sessions()
            .lock()
            .map_err(|_| Error::MusicSource("QQ 扫码会话异常".to_string()))?;
        sessions.retain(|_, s| s.created_at.elapsed() < QQ_QR_SESSION_TTL);
        sessions
            .get(key)
            .map(|s| (s.jar.clone(), s.login_sig.clone()))
    };
    let Some((mut jar, login_sig)) = session else {
        return Ok(qr_result("expired", "二维码已过期，请重新获取"));
    };
    let qrsig = jar.get_non_empty("qrsig").unwrap_or("").to_string();
    if qrsig.is_empty() {
        if let Ok(mut sessions) = qr_sessions().lock() {
            sessions.remove(key);
        }
        return Ok(qr_result("expired", "二维码已过期，请重新获取"));
    }
    let ptqrtoken = hash33(&qrsig);
    let action_ms = now_millis();
    let poll_url = format!(
        "{QQ_QR_PTQR_LOGIN_URL}?u1={}&ptqrtoken={ptqrtoken}&ptredirect=0&h=1&t=1&g=1&from_ui=1&ptlang=2052&action=0-0-{action_ms}&js_ver={QQ_QR_JS_VER}&js_type=1&login_sig={}&pt_uistyle=40&aid={QQ_QR_APP_ID}&daid={QQ_QR_DAID}&pt_3rd_aid={QQ_QR_CLIENT_ID}&has_onekey=1",
        urlencoding::encode(QQ_QR_LOGIN_JUMP_URL),
        urlencoding::encode(&login_sig),
    );
    let cookie_header = jar.to_header();
    let resp = qr_http_client()
        .get(&poll_url)
        .header("User-Agent", QQ_QR_UA)
        .header("Referer", "https://xui.ptlogin2.qq.com/")
        .header("Cookie", cookie_header)
        .timeout(QQ_HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|e| Error::MusicSource(format!("查询 QQ 扫码状态失败: {e}")))?;
    jar.apply_set_cookies(resp.headers());
    let text = resp.text().await.unwrap_or_default();
    let Some(parsed) = parse_ptui_callback(&text) else {
        return Ok(qr_result("failed", "QQ 扫码状态返回异常"));
    };
    // 真机实测序列：66 未扫码 → 67 已扫码待确认 → 0 成功，所以 67 必须保留会话继续轮询，
    // 否则会丢掉随后 code=0 带回的 check_sig 跳转地址；65 才是二维码失效。
    let keep_session = |jar: CookieJar| {
        if let Ok(mut sessions) = qr_sessions().lock() {
            if let Some(s) = sessions.get_mut(key) {
                s.jar = jar;
            }
        }
    };
    match parsed.code.as_str() {
        "66" => {
            keep_session(jar);
            Ok(qr_result("waiting", "等待扫码"))
        }
        "67" => {
            keep_session(jar);
            Ok(qr_result("scanned", "已扫码，请在手机上确认登录"))
        }
        "65" => {
            if let Ok(mut sessions) = qr_sessions().lock() {
                sessions.remove(key);
            }
            Ok(qr_result("expired", "二维码已过期，请重新获取"))
        }
        "0" => {
            if let Ok(mut sessions) = qr_sessions().lock() {
                sessions.remove(key);
            }
            finish_qq_login(client, &parsed.url, jar, &parsed.nickname).await
        }
        _ => {
            keep_session(jar);
            let detail = if parsed.message.is_empty() {
                format!("code={}", parsed.code)
            } else {
                parsed.message
            };
            Ok(qr_result("failed", format!("QQ 扫码失败：{detail}")))
        }
    }
}

/// 按官方域规则挑要发的 cookie：`p_skey` 属于 .graph.qq.com，不该跟着跳到 y.qq.com，
/// 混发反而会让服务端认为是异常会话；解析不出 URL 时退回全量
fn jar_cookie_for(jar: &CookieJar, url: &str) -> String {
    match url::Url::parse(url) {
        Ok(parsed) => match parsed.host_str() {
            Some(host) => jar.header_for(host, parsed.path()),
            None => jar.to_header(),
        },
        Err(_) => jar.to_header(),
    }
}

/// 沿 GET 跳转链找 OAuth 授权码：Location、JS 跳转地址、meta/锚点都跟，
/// 命中 code= 即停；jar 就地累积各跳 Set-Cookie（superkey / p_skey 等）
async fn follow_for_code(
    http: &Client,
    start: &str,
    jar: &mut CookieJar,
    label: &str,
    trace: &mut Vec<String>,
) -> String {
    let mut url = start.to_string();
    let mut code = String::new();
    for step in 0..QQ_MAX_REDIRECT_HOPS {
        if !url.starts_with("https://") && !url.starts_with("http://") {
            trace.push(format!("{label}{step} 非 http 跳转 {}", url_shape(&url)));
            break;
        }
        let mut req = http
            .get(&url)
            .header("User-Agent", QQ_QR_UA)
            .header("Referer", "https://xui.ptlogin2.qq.com/")
            .timeout(QQ_FINISH_TIMEOUT);
        let cookie = jar_cookie_for(jar, &url);
        if !cookie.is_empty() {
            req = req.header("Cookie", cookie);
        }
        let Ok(resp) = req.send().await else {
            trace.push(format!("{label}{step} 请求失败"));
            break;
        };
        let status = resp.status().as_u16();
        jar.apply_set_cookies(resp.headers());
        let location = resp
            .headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let body = resp.text().await.unwrap_or_default();
        trace.push(format!(
            "{label}{step} {status} loc={} body={}B {}{} ck={}",
            location
                .as_deref()
                .map(url_shape)
                .unwrap_or_else(|| "-".to_string()),
            body.len(),
            redact_body(&body),
            form_hints(&body),
            cookie_names(&jar.to_header()),
        ));
        if code.is_empty() {
            code = extract_oauth_code(location.as_deref(), &body);
        }
        if code.is_empty() && body.contains("qclogin_success") {
            // login_jump 只把结果 postMessage 给父页面（graph.qq.com 的 show 页），
            // 页面本身没有后继跳转；登录态已在 cookie 里，交给 authorize POST
            trace.push(format!("{label}{step} qclogin-success 壳页，转 authorize"));
            break;
        }
        let Some(target) = location.or_else(|| js_redirect_target(&body)) else {
            break;
        };
        if code.is_empty() {
            code = extract_oauth_code(Some(&target), "");
        }
        match url::Url::parse(&url).and_then(|base| base.join(&target)) {
            Ok(joined) => url = joined.to_string(),
            Err(_) => {
                trace.push(format!("{label}{step} 跳转地址无法解析"));
                break;
            }
        }
        if !code.is_empty() {
            break;
        }
    }
    if code.is_empty() {
        code = extract_oauth_code(None, &url);
    }
    code
}

/// 换票的 g_tk 只能由「该主机真正收到的 cookie」算出来：
/// graph 域的 p_skey 到了 y.qq.com 并不存在，拿它算 g_tk 会对不上
fn host_gtk(jar: &CookieJar, host: &str, path: &str) -> (i32, String) {
    let cookie = jar.header_for(host, path);
    let visible = CookieJar::from_header(&cookie);
    (compute_gtk(&pick_gtk_key(&visible)), cookie)
}

/// 日志用的响应体摘要：压掉空白、截断，敏感参数值只留长度，不落 code / token 真值
fn redact_body(body: &str) -> String {
    if body.is_empty() {
        return "-".to_string();
    }
    static KV: OnceLock<regex::Regex> = OnceLock::new();
    static BLOB: OnceLock<regex::Regex> = OnceLock::new();
    let kv = KV.get_or_init(|| {
        regex::Regex::new(r#"(?i)(code|access_token|refresh_token|pt4|p_skey|skey|token|sig|passwd)=([^&'"\s<>,;)]+)"#)
            .expect("invalid redact kv regex")
    });
    let blob = BLOB.get_or_init(|| {
        // 不含 . / 的长串基本只可能是令牌；URL 本身要留在日志里才看得懂断在哪
        regex::Regex::new(r"[A-Za-z0-9_+=-]{28,}").expect("invalid redact blob regex")
    });
    let collapsed = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let head: String = collapsed.chars().take(200).collect();
    let masked = kv.replace_all(&head, |caps: &regex::Captures| {
        format!("{}=<t:{}>", &caps[1], caps[2].chars().count())
    });
    let masked = blob.replace_all(&masked, |caps: &regex::Captures| {
        format!("<b:{}>", caps[0].chars().count())
    });
    format!("\"{masked}\"")
}

/// consent / 授权页里的表单形状：只取 action 与字段名，便于判断该 POST 什么
fn form_hints(body: &str) -> String {
    if !body.contains("<form") {
        return String::new();
    }
    static FORM: OnceLock<regex::Regex> = OnceLock::new();
    static FIELD: OnceLock<regex::Regex> = OnceLock::new();
    let form = FORM.get_or_init(|| {
        regex::Regex::new(r#"(?i)<form[^>]*\baction\s*=\s*["']?([^"'\s>]+)"#).expect("invalid form regex")
    });
    let field = FIELD.get_or_init(|| {
        regex::Regex::new(r#"(?i)<(?:input|button|select|textarea)[^>]*\bname\s*=\s*["']?([A-Za-z0-9_]+)"#)
            .expect("invalid field regex")
    });
    let action = form.captures(body).and_then(|c| c.get(1)).map(|m| url_shape(m.as_str())).unwrap_or_else(|| "-".to_string());
    let mut names: Vec<String> = field
        .captures_iter(body)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
        .collect();
    names.dedup();
    format!(" form(action={action} fields={})", names.join(","))
}

async fn finish_qq_login(
    client: &Client,
    check_sig_url: &str,
    mut jar: CookieJar,
    _nickname: &str,
) -> Result<QqQrCheckResult> {
    let check_sig_url = check_sig_url.trim();
    if check_sig_url.is_empty() {
        return Ok(qr_result("failed", "QQ 登录回调缺少跳转地址"));
    }
    let http = qr_http_client();
    let mut trace: Vec<String> = vec![format!("start {}", url_shape(check_sig_url))];

    // 1. 跟 check_sig → login_jump 链拿授权码；跳转既可能是 302 Location，
    //    也可能是 200 页面里的 JS/锚点地址，两种都要跟
    let mut oauth_code = follow_for_code(http, check_sig_url, &mut jar, "sig", &mut trace).await;

    // 2. 用 ptlogin 会话走 graph.qq.com 授权页补取授权码：
    //    show?which=Login 是 ptqrlogin 成功后 y.qq.com 实际使用的地址，
    //    已登录时会 302 到 wx_redirect.html?…&code=…；再退到 authorize GET/POST
    if oauth_code.is_empty() {
        oauth_code =
            follow_for_code(http, &oauth_show_referer(), &mut jar, "show", &mut trace).await;
    }
    let auth_url = format!(
        "{QQ_QR_AUTHORIZE_URL}?response_type=code&client_id={QQ_QR_CLIENT_ID}&redirect_uri={}&state=state&display=pc&scope={}",
        urlencoding::encode(QQ_QR_REDIRECT_URI),
        urlencoding::encode(QQ_QR_SCOPE)
    );
    if oauth_code.is_empty() {
        oauth_code = follow_for_code(http, &auth_url, &mut jar, "auth", &mut trace).await;
    }
    if oauth_code.is_empty() {
        // 官方页面会把 ui 写回 graph.qq.com 的 cookie 再随表单提交，两边保持一致
        let ui = match jar.get_non_empty("ui") {
            Some(v) => v.to_string(),
            None => {
                let v = random_uuid_upper();
                jar.set("ui", &v);
                v
            }
        };
        let gtk = graph_gtk(&jar);
        let form = format!(
            "response_type=code&client_id={QQ_QR_CLIENT_ID}&redirect_uri={}&scope={}&state=state&switch=&from_ptlogin=1&src=1&update_auth=1&openapi={QQ_QR_OPENAPI}&g_tk={gtk}&auth_time={}&ui={ui}",
            urlencoding::encode(QQ_QR_REDIRECT_URI),
            urlencoding::encode(QQ_QR_SCOPE),
            now_millis()
        );
        let mut req = http
            .post(QQ_QR_AUTHORIZE_URL)
            .header("User-Agent", QQ_QR_UA)
            .header("Referer", oauth_show_referer())
            .header("Origin", "https://graph.qq.com")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .timeout(QQ_FINISH_TIMEOUT)
            .body(form);
        let cookie = jar.header_for("graph.qq.com", "/oauth2.0/authorize");
        if !cookie.is_empty() {
            req = req.header("Cookie", cookie);
        }
        match req.send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                jar.apply_set_cookies(resp.headers());
                let location = resp
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                let body = resp.text().await.unwrap_or_default();
                oauth_code = extract_oauth_code(location.as_deref(), &body);
                trace.push(format!(
                    "authPOST {status} pskeyLen={} loc={} body={}B {} code={}",
                    jar.get_non_empty("p_skey")
                        .map(|v| v.chars().count())
                        .unwrap_or(0),
                    location
                        .as_deref()
                        .map(url_shape)
                        .unwrap_or_else(|| "-".to_string()),
                    body.len(),
                    redact_body(&body),
                    !oauth_code.is_empty(),
                ));
            }
            Err(_) => trace.push("authPOST 请求失败".to_string()),
        }
    }
    if oauth_code.is_empty() {
        return Ok(qr_result(
            "failed",
            format!(
                "QQ 授权未返回 code，请刷新二维码重试；跳转链: {}",
                trace.join(" → ")
            ),
        ));
    }

    // 3. musicu QQConnectLogin.LoginServer/QQLogin 换 musickey 等凭据
    jar.merge_header("login_type=1");
    let (gtk, cookie) = host_gtk(&jar, "u.y.qq.com", "/cgi-bin/musicu.fcg");
    match try_qq_login(client, &oauth_code, gtk, &cookie).await {
        Ok(cred) => {
            set_stored_credential(Some(cred.clone()));
            Ok(QqQrCheckResult {
                status: "success".to_string(),
                message: "登录成功".to_string(),
                credential: Some(cred),
            })
        }
        Err(msg) => Ok(qr_result(
            "failed",
            format!("{msg}；跳转链: {}", trace.join(" → ")),
        )),
    }
}

async fn try_qq_login(
    client: &Client,
    oauth_code: &str,
    gtk: i32,
    cookie: &str,
) -> std::result::Result<QqCredential, String> {
    // 官方 wx_redirect.html 只发 param:{code}；多塞 appid/type/loginmode 会直接被拒（code=10006）
    let bodies = [
        json!({
            "comm": {"g_tk": gtk, "platform": "yqq", "ct": 24, "cv": 0},
            "req": {
                "module": "QQConnectLogin.LoginServer",
                "method": "QQLogin",
                "param": {"code": oauth_code},
            },
        }),
        json!({
            "comm": {"ct": 24, "cv": 0},
            "req_0": {
                "module": "QQConnectLogin.LoginServer",
                "method": "QQLogin",
                "param": {"code": oauth_code},
            },
        }),
    ];
    let endpoints = [QQ_MUSICU_URL, QQ_MUSICU_FALLBACK_URL];
    let mut last_err = "QQ 音乐换票失败".to_string();
    for body in &bodies {
        for endpoint in endpoints {
            let mut req = client
                .post(endpoint)
                .header("User-Agent", QQ_QR_UA)
                .header("Referer", "https://y.qq.com/")
                .header("Origin", "https://y.qq.com")
                .timeout(QQ_FINISH_TIMEOUT)
                .json(body);
            if !cookie.is_empty() {
                req = req.header("Cookie", cookie);
            }
            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    last_err = format!("QQ 音乐换票请求失败: {e}");
                    continue;
                }
            };
            if !resp.status().is_success() {
                last_err = format!("QQ 音乐换票返回 HTTP {}", resp.status().as_u16());
                continue;
            }
            let text = resp.text().await.unwrap_or_default();
            let json: Value = match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(_) => {
                    last_err = "QQ 音乐换票响应解析失败".to_string();
                    continue;
                }
            };
            match parse_qq_login_response(&json) {
                Ok(cred) => return Ok(cred),
                Err(e) => last_err = e,
            }
        }
    }
    Err(last_err)
}

fn parse_qq_login_response(json: &Value) -> std::result::Result<QqCredential, String> {
    if let Some(top_code) = json.get("code").and_then(value_as_i64_opt) {
        if top_code != 0 {
            return Err(format!("QQ 音乐换票失败（code={top_code}）"));
        }
    }
    let req = json
        .get("req_0")
        .filter(|v| v.is_object())
        .or_else(|| json.get("req").filter(|v| v.is_object()))
        .ok_or_else(|| "QQ 音乐换票响应缺少 req".to_string())?;
    let req_code = req.get("code").and_then(value_as_i64_opt).unwrap_or(-1);
    if req_code != 0 {
        let msg = value_text(req.get("msg"));
        let detail = if msg.is_empty() {
            String::new()
        } else {
            format!("：{msg}")
        };
        return Err(format!("QQ 音乐换票失败（code={req_code}）{detail}"));
    }
    let data = req
        .get("data")
        .filter(|v| v.is_object())
        .ok_or_else(|| "QQ 音乐换票响应缺少 data".to_string())?;
    let musickey = value_text(data.get("musickey"));
    if musickey.is_empty() {
        return Err("QQ 音乐换票响应缺少 musickey".to_string());
    }
    let str_musicid = value_text(data.get("str_musicid"));
    let raw_uin = if !str_musicid.is_empty() {
        str_musicid
    } else {
        let musicid = value_text(data.get("musicid"));
        if !musicid.is_empty() && musicid != "0" {
            musicid
        } else {
            value_text(data.get("wxuin"))
        }
    };
    let uin = normalize_uin(&raw_uin);
    if uin.is_empty() {
        return Err("QQ 音乐换票响应缺少 uin".to_string());
    }
    let login_type = data
        .get("loginType")
        .and_then(value_as_i64_opt)
        .filter(|v| *v > 0)
        .unwrap_or_else(default_login_type);
    let openid = {
        let v = value_text(data.get("openid"));
        if v.is_empty() {
            value_text(data.get("wxopenid"))
        } else {
            v
        }
    };
    let now = now_secs();
    let created = data
        .get("musickeyCreateTime")
        .and_then(value_as_i64_opt)
        .filter(|v| *v > 0)
        .unwrap_or(now);
    let ttl = data
        .get("keyExpiresIn")
        .and_then(value_as_i64_opt)
        .filter(|v| *v > 0)
        .unwrap_or(QQ_DEFAULT_KEY_TTL_SECS);
    Ok(QqCredential {
        uin,
        musickey,
        refresh_token: value_text(data.get("refresh_token")),
        access_token: value_text(data.get("access_token")),
        openid,
        unionid: value_text(data.get("unionid")),
        refresh_key: value_text(data.get("refresh_key")),
        login_type,
        key_created_at: created,
        key_expires_at: created + ttl,
        access_token_expires_at: data
            .get("expired_at")
            .and_then(value_as_i64_opt)
            .unwrap_or(0),
    })
}

/// 排障用的地址形状：只保留 host/path 与参数名+值长度，绝不落 code / skey 等真实值
fn url_shape(raw: &str) -> String {
    match url::Url::parse(raw) {
        Ok(parsed) => {
            let mut parts: Vec<String> = parsed
                .query_pairs()
                .map(|(k, v)| format!("{k}:{}", v.chars().count()))
                .collect();
            if parts.is_empty() {
                if let Some(fragment) = parsed.fragment() {
                    parts = fragment
                        .split('&')
                        .filter(|s| !s.is_empty())
                        .map(|kv| match kv.split_once('=') {
                            Some((k, v)) => format!("{k}:{}", v.chars().count()),
                            None => kv.to_string(),
                        })
                        .collect();
                }
            }
            let host = parsed.host_str().unwrap_or("");
            let path = parsed.path();
            if parts.is_empty() {
                format!("{host}{path}")
            } else {
                format!("{host}{path}?{}", parts.join(","))
            }
        }
        Err(_) => format!("{}…", raw.chars().take(60).collect::<String>()),
    }
}

/// Cookie 名列表（不含值），用于确认哪一跳拿到了 p_skey / ptwebqq
fn cookie_names(header: &str) -> String {
    if header.is_empty() {
        return "-".to_string();
    }
    let mut names: Vec<&str> = header
        .split("; ")
        .filter_map(|pair| pair.split('=').next())
        .filter(|name| !name.is_empty())
        .collect();
    names.sort_unstable();
    names.join(",")
}

/// check_sig / login_jump 常以 200 + JS（startSSO、location.replace、meta refresh）
/// 给出下一跳而不是 302，因此从响应体里挑出与登录相关的地址
fn js_redirect_target(body: &str) -> Option<String> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        // 只认以 http(s):// 或 / 开头的引号串，否则 JS 里 ');startSSO(' 这段会被当成"引号内文本"吃掉
        regex::Regex::new(r#"['"]((?:https?:|//|/)[^'"]{6,})['"]|(?:href|URL|url)\s*=\s*['"]?([^\s'">]+)"#)
            .expect("invalid js url regex")
    });
    const HINTS: [&str; 6] = [
        "graph.qq.com",
        "ptlogin2",
        "wx_redirect",
        "login_jump",
        "check_sig",
        "oauth2.0",
    ];
    re.captures_iter(body).find_map(|caps| {
        let raw = caps.get(1).or(caps.get(2))?.as_str();
        let candidate = raw.replace("\\/", "/").replace("&amp;", "&");
        HINTS
            .iter()
            .any(|hint| candidate.contains(hint))
            .then_some(candidate)
    })
}

fn extract_code_from_url(url: &str) -> String {
    if let Ok(parsed) = url::Url::parse(url) {
        for (k, v) in parsed.query_pairs() {
            if k.eq_ignore_ascii_case("code") && !v.is_empty() {
                return v.into_owned();
            }
        }
        return String::new();
    }
    // 非完整 URL（如相对 Location）按原始串匹配
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r#"(?:wx_redirect\.html[^"'\s<>]*?[?&]|[?&])code=([^&"'#\s<>]+)"#)
            .expect("invalid oauth code regex")
    });
    re.captures(url)
        .map(|c| percent_decode(&c[1]))
        .unwrap_or_default()
}

fn percent_decode(raw: &str) -> String {
    urlencoding::decode(raw)
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| raw.to_string())
}

fn extract_oauth_code(location: Option<&str>, body: &str) -> String {
    if let Some(loc) = location {
        let code = extract_code_from_url(loc);
        if !code.is_empty() {
            return code;
        }
    }
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r#"(?:wx_redirect\.html[^"'\s<>]*?[?&]|[?&])code=([^&"'#\s<>]+)"#)
            .expect("invalid oauth code regex")
    });
    re.captures(body)
        .map(|c| percent_decode(&c[1]))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_COOKIE: &str = "pgv_pvid=123; uin=o0012345678; qm_keyst=KEY_A; qqmusic_key=KEY_B; psrf_qqrefresh_token=RT; psrf_qqaccess_token=AT; psrf_qqopenid=OID; psrf_qqunionid=UID; psrf_musickey_createtime=1000; psrf_access_token_expiresAt=900000; tmeLoginType=2; login_type=1";

    #[test]
    fn test_parse_cookie() {
        let cred = parse_cookie(SAMPLE_COOKIE).unwrap();
        assert_eq!(cred.uin, "0012345678");
        assert_eq!(cred.musickey, "KEY_B");
        assert_eq!(cred.refresh_token, "RT");
        assert_eq!(cred.openid, "OID");
        assert_eq!(cred.unionid, "UID");
        assert_eq!(cred.login_type, 2);
        assert_eq!(cred.key_created_at, 1000);
        assert_eq!(cred.key_expires_at, 1000 + QQ_DEFAULT_KEY_TTL_SECS);
        assert_eq!(cred.access_token_expires_at, 900000);
    }

    #[test]
    fn test_parse_cookie_missing_fields() {
        assert!(parse_cookie("foo=bar").is_err());
        assert!(parse_cookie("uin=123").is_err());
        assert!(parse_cookie("qqmusic_key=abc").is_err());
        let cred = parse_cookie("uin=123; qm_keyst=abc").unwrap();
        assert_eq!(cred.musickey, "abc");
        assert_eq!(cred.login_type, 2);
        assert_eq!(cred.key_expires_at, 0);
    }

    #[test]
    fn test_needs_refresh() {
        let mut cred = parse_cookie(SAMPLE_COOKIE).unwrap();
        let now = 100_000;
        // key_expires_at = 1000 + 259200 = 260200，距离 now 还有 160200 秒（>1 天）
        assert!(!cred.needs_refresh(now));
        assert!(cred.needs_refresh(200_000));
        // 无 refresh_token 不尝试续期
        cred.refresh_token.clear();
        assert!(!cred.needs_refresh(300_000));
        // 无有效期信息且有 refresh_token → 需要续期
        let mut cred2 = cred.clone();
        cred2.refresh_token = "RT".to_string();
        cred2.key_expires_at = 0;
        assert!(cred2.needs_refresh(now));
    }

    #[test]
    fn test_credential_serde_roundtrip() {
        let cred = parse_cookie(SAMPLE_COOKIE).unwrap();
        let json = serde_json::to_string(&cred).unwrap();
        assert!(json.contains("\"refreshToken\":\"RT\""));
        let back: QqCredential = serde_json::from_str(&json).unwrap();
        assert_eq!(back.uin, cred.uin);
        assert_eq!(back.key_expires_at, cred.key_expires_at);
        // 缺省 loginType 默认 2
        let minimal: QqCredential =
            serde_json::from_str(r#"{"uin":"1","musickey":"k"}"#).unwrap();
        assert_eq!(minimal.login_type, 2);
    }

    #[test]
    fn test_hash33_and_gtk() {
        assert_eq!(hash33("abc"), 108966);
        assert_eq!(compute_gtk("abc"), 193485963);
        assert_eq!(compute_gtk(""), 5381);
    }

    #[test]
    fn test_gtk_uses_domain_scoped_cookies() {
        let mut jar = CookieJar::new();
        jar.apply_set_cookie("p_skey=PS; Domain=.graph.qq.com; Path=/");
        jar.apply_set_cookie("skey=SS; Domain=.y.qq.com; Path=/");
        assert_eq!(graph_gtk(&jar), compute_gtk("PS"));
        // u.y.qq.com 收不到 graph 域的 p_skey，只能按 skey 算
        let (gtk, cookie) = host_gtk(&jar, "u.y.qq.com", "/cgi-bin/musicu.fcg");
        assert_eq!(gtk, compute_gtk("SS"));
        assert_eq!(cookie, "skey=SS");
        assert_eq!(graph_gtk(&jar), compute_gtk("PS"));
        assert_eq!(host_gtk(&jar, "graph.qq.com", "/oauth2.0/authorize").0, compute_gtk("PS"));
    }

    #[test]
    fn test_parse_ptui_callback() {
        let waiting = "ptuiCB('66','0','','0','二维码未失效。','')";
        let r = parse_ptui_callback(waiting).unwrap();
        assert_eq!(r.code, "66");
        assert_eq!(r.url, "");
        assert_eq!(r.message, "二维码未失效。");

        let scanned = "ptuiCB('67','0','','0','二维码认证中。','nick')";
        assert_eq!(parse_ptui_callback(scanned).unwrap().code, "67");

        let success = "ptuiCB('0','0','https://ptlogin2.qq.com/check_sig?pttype=1&uin=123&sig=x','0','登录成功！','小明');";
        let r = parse_ptui_callback(success).unwrap();
        assert_eq!(r.code, "0");
        assert_eq!(
            r.url,
            "https://ptlogin2.qq.com/check_sig?pttype=1&uin=123&sig=x"
        );
        assert_eq!(r.nickname, "小明");

        // 转义引号 / 转义字符 / 逗号在串内
        let escaped = r"ptuiCB('65','0','','0','二维码已失效, \'请重试\' \x20','')";
        let r = parse_ptui_callback(escaped).unwrap();
        assert_eq!(r.code, "65");
        assert_eq!(r.message, "二维码已失效, '请重试' \\x20");

        // 未闭合的引号不应把后续参数吞进去
        let broken = "ptuiCB('66','0','','0','unterminated)";
        let r = parse_ptui_callback(broken).unwrap();
        assert_eq!(r.code, "66");
        assert_eq!(r.message, "");

        assert!(parse_ptui_callback("no callback here").is_none());
    }

    #[test]
    fn test_url_shape_and_cookie_names() {
        let shape = url_shape("https://graph.qq.com/oauth2.0/login_jump?grant_type=authorization_code&code=SECRETVALUE123&msg=ok");
        assert_eq!(
            shape,
            "graph.qq.com/oauth2.0/login_jump?grant_type:18,code:14,msg:2"
        );
        assert!(!shape.contains("SECRETVALUE123"));

        let frag = url_shape("https://y.qq.com/portal/wx_redirect.html#access_token=TOKENVALUE&expires_in=7776000");
        assert_eq!(frag, "y.qq.com/portal/wx_redirect.html?access_token:10,expires_in:7");
        assert!(!frag.contains("TOKENVALUE"));

        assert_eq!(url_shape("not a url at all but long enough to be truncated here"), "not a url at all but long enough to be truncated here…");
        assert_eq!(cookie_names(""), "-");
        assert_eq!(cookie_names("uin=o123; p_skey=abc"), "p_skey,uin");
    }

    #[test]
    fn test_js_redirect_target() {
        let body = r#"<script>parent.parent.onLoginSession(null,null,'0','登录成功','nick','');startSSO('https:\/\/graph.qq.com\/oauth2.0\/login_jump?code=ABC','0','0');</script>"#;
        assert_eq!(
            js_redirect_target(body).unwrap(),
            "https://graph.qq.com/oauth2.0/login_jump?code=ABC"
        );
        assert_eq!(
            js_redirect_target("location.href='https://y.qq.com/portal/wx_redirect.html?code=Z'").unwrap(),
            "https://y.qq.com/portal/wx_redirect.html?code=Z"
        );
        assert!(js_redirect_target("<html>nothing here</html>").is_none());
        // 从 JS 跳出的地址同样能被 extract_oauth_code 认出 code
        let target = js_redirect_target(body).unwrap();
        assert_eq!(extract_oauth_code(Some(&target), ""), "ABC");
    }

    #[test]
    fn test_redact_body_hides_values() {
        let body = "startSSO('https://graph.qq.com/oauth2.0/login_jump?code=SECRET_CODE_VALUE_1234567890&state=x')";
        let out = redact_body(body);
        assert!(!out.contains("SECRET_CODE_VALUE_1234567890"), "{out}");
        assert!(out.contains("graph.qq.com"), "{out}");
        assert!(out.contains("code=<t:28>"), "{out}");
        // 超长无分隔令牌即使不带 key 也不外泄
        let blob = redact_body("token AGLONGALPHANUMERICSECRETVALUEWITHOUTANYSEPARATORS end");
        assert!(!blob.contains("AGLONGALPHANUMERIC"), "{blob}");
        assert_eq!(redact_body(""), "-");
    }

    #[test]
    fn test_normalize_uin_and_cookie_priority() {
        assert_eq!(normalize_uin("o0012345678"), "0012345678");
        assert_eq!(normalize_uin("0012345678"), "0012345678");
        assert_eq!(normalize_uin("oabc"), "oabc");
        assert_eq!(normalize_uin("o"), "o");

        let jar = CookieJar::from_header("p_skey=P; skey=S; qqmusic_key=Q; qm_keyst=K");
        assert_eq!(pick_gtk_key(&jar), "Q");
        let jar = CookieJar::from_header("skey=S; p_skey=P");
        assert_eq!(pick_gtk_key(&jar), "P");
        let jar = CookieJar::new();
        assert_eq!(pick_gtk_key(&jar), "");
    }

    #[test]
    fn test_extract_oauth_code() {
        assert_eq!(
            extract_code_from_url(
                "https://y.qq.com/portal/wx_redirect.html?login_type=1&code=ABC%2F123&state=state"
            ),
            "ABC/123"
        );
        assert_eq!(
            extract_code_from_url("https://example.com/cb?CODE=xyz"),
            "xyz"
        );
        // Location 缺 code 时回退 body 里的 wx_redirect 链接
        let body = r#"<script>window.location.href="https://y.qq.com/portal/wx_redirect.html?login_type=1&surl=https%3A%2F%2Fy.qq.com%2F&code=BODYCODE123&state=state"</script>"#;
        assert_eq!(extract_oauth_code(None, body), "BODYCODE123");
        assert_eq!(extract_oauth_code(Some("https://x.test/?a=1"), ""), "");
    }

    #[test]
    fn test_parse_qq_login_response() {
        let resp = json!({
            "code": 0,
            "req_0": {
                "code": 0,
                "data": {
                    "str_musicid": "o0012345678",
                    "musickey": "MK",
                    "refresh_token": "RT",
                    "access_token": "AT",
                    "openid": "OID",
                    "unionid": "UID",
                    "refresh_key": "RK",
                    "loginType": 1,
                    "musickeyCreateTime": 1700000000,
                    "keyExpiresIn": 7200,
                    "expired_at": 1700003600
                }
            }
        });
        let cred = parse_qq_login_response(&resp).unwrap();
        assert_eq!(cred.uin, "0012345678");
        assert_eq!(cred.musickey, "MK");
        assert_eq!(cred.login_type, 1);
        assert_eq!(cred.key_created_at, 1700000000);
        assert_eq!(cred.key_expires_at, 1700000000 + 7200);
        assert_eq!(cred.access_token_expires_at, 1700003600);
        assert_eq!(cred.openid, "OID");

        // req 变体 + wxopenid 回退 + 缺省 loginType/TTL
        let resp = json!({
            "req": {
                "code": 0,
                "data": {"musicid": 123456, "musickey": "MK2", "wxopenid": "WX"}
            }
        });
        let cred = parse_qq_login_response(&resp).unwrap();
        assert_eq!(cred.uin, "123456");
        assert_eq!(cred.login_type, 2);
        assert_eq!(cred.openid, "WX");
        assert!(cred.key_expires_at > cred.key_created_at);

        // 缺 musickey / req 错误 / 顶层 code 非 0
        assert!(parse_qq_login_response(&json!({"req": {"code": 0, "data": {"musicid": 1}}})).is_err());
        assert!(parse_qq_login_response(&json!({"req": {"code": -1000, "msg": "bad"}})).is_err());
        assert!(parse_qq_login_response(&json!({"code": 1000, "req_0": {"code": 0, "data": {}}})).is_err());
        assert!(parse_qq_login_response(&json!({})).is_err());
    }
}
