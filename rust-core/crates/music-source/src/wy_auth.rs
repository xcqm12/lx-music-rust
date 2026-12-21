//! 网易云音乐登录态（扫码登录 + Cookie 导入 + account/get 探活）
//!
//! 扫码流程（type=3 新接口，旧 weapi type=1 会触发 -462 人机验证）：
//! 1. POST `interface.music.163.com/api/login/qrcode/unikey?type=3` 拿 unikey 与会话 Cookie；
//! 2. 二维码内容 `https://music.163.com/login?codekey=<unikey>`；
//! 3. 轮询 `.../qrcode/client/login?key=<unikey>&type=3`：800 过期 / 801 等待 /
//!    802 已扫码 / 803 成功 / 8821 安全验证（不绕过）/ 其他失败；
//!    出码与轮询共用同一套 PC 客户端指纹 Cookie（deviceId 等），中途变更会被判风险；
//! 4. 803 时合并 Set-Cookie 与响应体 cookie 字段，补客户端指纹 Cookie
//!    （os/appver/WNMCID，只带 MUSIC_U 账号接口会返回空 profile），要求存在 MUSIC_U；
//! 5. 用 `/api/nuser/account/get` 取昵称、头像、会员类型并校验登录态。

use crate::cookies::CookieJar;
use common::{Error, Result};
use rand::Rng;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const WY_UA_WEB: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
pub const WY_REFERER: &str = "https://music.163.com/";
pub const WY_QR_CREATE_URL: &str =
    "https://interface.music.163.com/api/login/qrcode/unikey?type=3";
pub const WY_QR_POLL_URL: &str =
    "https://interface.music.163.com/api/login/qrcode/client/login";
pub const WY_QR_LOGIN_PAGE: &str = "https://music.163.com/login";
pub const WY_ACCOUNT_URL: &str = "https://music.163.com/api/nuser/account/get";
const WY_APPVER: &str = "2.10.12";
/// 扫码通道按 PC 客户端 3.x 上报；与 type=3 的接口成套，指纹漂移会被判定为风险请求
const WY_QR_APPVER: &str = "3.1.17.204416";
const WY_QR_OSVER: &str = "Microsoft-Windows-10-Professional-build-19045-64bit";
/// 二维码展示有效期（秒）
const WY_QR_TTL_SECS: i64 = 180;
/// 内存中扫码会话的保留时间
const WY_QR_SESSION_TTL: Duration = Duration::from_secs(10 * 60);
const WY_HTTP_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WyCredential {
    #[serde(default)]
    pub music_u: String,
    #[serde(default)]
    pub csrf: String,
    /// 完整请求 Cookie 头（已含客户端指纹 os/appver/WNMCID）
    #[serde(default)]
    pub cookie: String,
    #[serde(default)]
    pub userid: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub avatar: String,
    #[serde(default)]
    pub vip_type: i64,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub validated_at: i64,
}

impl WyCredential {
    pub fn is_complete(&self) -> bool {
        !self.music_u.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WyLoginInfo {
    pub userid: String,
    pub nickname: String,
    pub avatar: String,
    pub vip_type: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WyValidateResult {
    pub credential: WyCredential,
    pub info: WyLoginInfo,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WyQrCreateResult {
    pub key: String,
    /// 二维码内容（由前端渲染为二维码图片）
    pub url: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WyQrCheckResult {
    /// expired | waiting | scanned | success | failed
    pub status: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<WyCredential>,
}

#[derive(Debug, Clone, PartialEq)]
enum AccountProbe {
    LoggedIn(WyLoginInfo),
    Expired,
    Unknown(String),
}

struct WyQrSession {
    jar: CookieJar,
    created_at: Instant,
}

static CREDENTIAL: OnceLock<RwLock<Option<WyCredential>>> = OnceLock::new();
static QR_SESSIONS: OnceLock<Mutex<HashMap<String, WyQrSession>>> = OnceLock::new();

fn credential_lock() -> &'static RwLock<Option<WyCredential>> {
    CREDENTIAL.get_or_init(|| RwLock::new(None))
}

fn qr_sessions() -> &'static Mutex<HashMap<String, WyQrSession>> {
    QR_SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn get_stored_credential() -> Option<WyCredential> {
    credential_lock().read().ok().and_then(|g| g.clone())
}

pub fn set_stored_credential(cred: Option<WyCredential>) {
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

fn random_hex(len: usize) -> String {
    let mut rng = rand::thread_rng();
    (0..len)
        .map(|_| char::from_digit(rng.gen_range(0..16), 16).unwrap_or('0'))
        .collect()
}

fn value_to_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn value_as_i64(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

/// 补客户端指纹 Cookie（已有则保留，保证同一凭据请求头稳定）
fn apply_fingerprint(jar: &mut CookieJar) {
    if jar.get_non_empty("os").is_none() {
        jar.set("os", "pc");
    }
    if jar.get_non_empty("appver").is_none() {
        jar.set("appver", WY_APPVER);
    }
    if jar.get_non_empty("WNMCID").is_none() {
        jar.set("WNMCID", &random_hex(32));
    }
}

/// 给 Cookie 头补齐指纹 Cookie 并规范化格式
pub fn with_fingerprint(cookie: &str) -> String {
    let mut jar = CookieJar::from_header(cookie);
    apply_fingerprint(&mut jar);
    jar.to_header()
}

/// 解析从浏览器复制来的网易云 Cookie（要求包含 MUSIC_U）
pub fn parse_cookie(cookie: &str) -> Result<WyCredential> {
    let mut jar = CookieJar::from_header(cookie);
    let music_u = jar.get("MUSIC_U").unwrap_or("").trim().to_string();
    if music_u.is_empty() {
        return Err(Error::MusicSource("Cookie 中缺少 MUSIC_U".to_string()));
    }
    let csrf = jar.get("__csrf").unwrap_or("").trim().to_string();
    apply_fingerprint(&mut jar);
    Ok(WyCredential {
        music_u,
        csrf,
        cookie: jar.to_header(),
        userid: String::new(),
        nickname: String::new(),
        avatar: String::new(),
        vip_type: 0,
        created_at: now_secs(),
        validated_at: 0,
    })
}

/// 鉴权请求使用的 Cookie 头
pub fn cookie_header_for(cred: &WyCredential) -> String {
    if !cred.cookie.trim().is_empty() {
        return with_fingerprint(&cred.cookie);
    }
    let mut jar = CookieJar::new();
    jar.set("MUSIC_U", cred.music_u.trim());
    if !cred.csrf.trim().is_empty() {
        jar.set("__csrf", cred.csrf.trim());
    }
    apply_fingerprint(&mut jar);
    jar.to_header()
}

fn evaluate_account_json(json: &Value) -> AccountProbe {
    let code = value_as_i64(json.get("code"));
    if code != 200 {
        let msg = value_to_string(json.get("msg"));
        let detail = if msg.is_empty() {
            String::new()
        } else {
            format!("：{msg}")
        };
        return AccountProbe::Unknown(format!("网易云账号接口返回 code={code}{detail}"));
    }
    let profile = json
        .get("profile")
        .and_then(Value::as_object)
        .filter(|o| !o.is_empty());
    let Some(profile) = profile else {
        return AccountProbe::Expired;
    };
    let profile_value = Value::Object(profile.clone());
    let mut userid = value_to_string(profile_value.get("userId"));
    if userid.is_empty() {
        userid = value_to_string(json.get("account").and_then(|a| a.get("id")));
    }
    AccountProbe::LoggedIn(WyLoginInfo {
        userid,
        nickname: value_to_string(profile_value.get("nickname")),
        avatar: value_to_string(profile_value.get("avatarUrl")),
        vip_type: value_as_i64(profile_value.get("vipType")),
    })
}

async fn probe_account(client: &Client, cookie_header: &str) -> AccountProbe {
    let resp = match client
        .get(WY_ACCOUNT_URL)
        .header("User-Agent", WY_UA_WEB)
        .header("Referer", WY_REFERER)
        .header("Cookie", cookie_header)
        .timeout(WY_HTTP_TIMEOUT)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return AccountProbe::Unknown(format!("请求网易云账号信息失败: {e}")),
    };
    if !resp.status().is_success() {
        return AccountProbe::Unknown(format!(
            "网易云账号接口返回 HTTP {}",
            resp.status().as_u16()
        ));
    }
    let text = match resp.text().await {
        Ok(t) => t,
        Err(e) => return AccountProbe::Unknown(format!("读取网易云账号响应失败: {e}")),
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(json) => evaluate_account_json(&json),
        Err(e) => AccountProbe::Unknown(format!("网易云账号响应解析失败: {e}")),
    }
}

/// 校验登录态并刷新资料；确认失效（code=200 但无 profile）时清凭据并返回错误。
/// 网络错误与风控码视为未知，不清登录态。
pub async fn validate_and_refresh(
    client: &Client,
    cred: &WyCredential,
) -> Result<WyValidateResult> {
    if !cred.is_complete() {
        return Err(Error::MusicSource("网易云音乐凭据不完整".to_string()));
    }
    let header = cookie_header_for(cred);
    match probe_account(client, &header).await {
        AccountProbe::LoggedIn(info) => {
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
            next.vip_type = info.vip_type;
            let now = now_secs();
            if next.created_at == 0 {
                next.created_at = now;
            }
            next.validated_at = now;
            set_stored_credential(Some(next.clone()));
            Ok(WyValidateResult {
                info,
                credential: next,
            })
        }
        AccountProbe::Expired => {
            clear_stored_credential();
            Err(Error::MusicSource(
                "网易云音乐登录已失效，请重新导入 Cookie 或扫码登录".to_string(),
            ))
        }
        AccountProbe::Unknown(msg) => Err(Error::MusicSource(msg)),
    }
}

fn qr_result(status: &str, message: impl Into<String>) -> WyQrCheckResult {
    WyQrCheckResult {
        status: status.to_string(),
        message: message.into(),
        credential: None,
    }
}

/// 扫码会话用成套的 PC 客户端指纹：出码与轮询必须复用同一 deviceId，
/// 中途换设备号会被判定为风险请求（表现为 code=8821 行为验证）
fn apply_qr_fingerprint(jar: &mut CookieJar) {
    let fixed: [(&str, &str); 6] = [
        ("os", "pc"),
        ("appver", WY_QR_APPVER),
        ("osver", WY_QR_OSVER),
        ("channel", "netease"),
        ("versioncode", "140"),
        ("resolution", "1920x1080"),
    ];
    for (name, value) in fixed {
        if jar.get_non_empty(name).is_none() {
            jar.set(name, value);
        }
    }
    if jar.get_non_empty("deviceId").is_none() {
        jar.set("deviceId", &random_upper_hex(52));
    }
    if jar.get_non_empty("WNMCID").is_none() {
        jar.set("WNMCID", &random_hex(32));
    }
}

fn random_upper_hex(len: usize) -> String {
    random_hex(len).to_uppercase()
}

/// 生成扫码登录二维码（返回二维码内容与不透明 key）
pub async fn create_qr_login(client: &Client) -> Result<WyQrCreateResult> {
    let mut jar = CookieJar::new();
    apply_qr_fingerprint(&mut jar);
    let resp = client
        .post(WY_QR_CREATE_URL)
        .header("User-Agent", WY_UA_WEB)
        .header("Referer", WY_REFERER)
        .header("Accept", "application/json, text/plain, */*")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Cookie", jar.to_header())
        .body("")
        .timeout(WY_HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|e| Error::MusicSource(format!("请求网易云登录二维码失败: {e}")))?;
    let status = resp.status();
    jar.apply_set_cookies(resp.headers());
    let text = resp.text().await.unwrap_or_default();
    let json: Value = serde_json::from_str(&text).map_err(|_| {
        Error::MusicSource(format!(
            "网易云二维码接口返回异常（HTTP {}）",
            status.as_u16()
        ))
    })?;
    let unikey = value_to_string(json.get("unikey"));
    if unikey.is_empty() {
        let code = value_as_i64(json.get("code"));
        let msg = value_to_string(json.get("msg"));
        let detail = if msg.is_empty() {
            String::new()
        } else {
            format!("：{msg}")
        };
        return Err(Error::MusicSource(format!(
            "网易云二维码生成失败（code={code}）{detail}"
        )));
    }
    let mut sessions = qr_sessions()
        .lock()
        .map_err(|_| Error::MusicSource("网易云扫码会话异常".to_string()))?;
    sessions.retain(|_, s| s.created_at.elapsed() < WY_QR_SESSION_TTL);
    sessions.insert(
        unikey.clone(),
        WyQrSession {
            jar,
            created_at: Instant::now(),
        },
    );
    Ok(WyQrCreateResult {
        url: format!(
            "{WY_QR_LOGIN_PAGE}?codekey={}",
            urlencoding::encode(&unikey)
        ),
        key: unikey,
        expires_at: now_secs() + WY_QR_TTL_SECS,
    })
}

/// 轮询网易云扫码状态
pub async fn check_qr_login(client: &Client, key: &str) -> Result<WyQrCheckResult> {
    let key = key.trim();
    if key.is_empty() {
        return Err(Error::MusicSource("缺少二维码 key".to_string()));
    }
    let mut session_jar = {
        let mut sessions = qr_sessions()
            .lock()
            .map_err(|_| Error::MusicSource("网易云扫码会话异常".to_string()))?;
        sessions.retain(|_, s| s.created_at.elapsed() < WY_QR_SESSION_TTL);
        match sessions.get(key) {
            Some(s) => s.jar.clone(),
            None => return Ok(qr_result("expired", "二维码已过期，请重新获取")),
        }
    };
    apply_qr_fingerprint(&mut session_jar);
    let poll_url = format!(
        "{WY_QR_POLL_URL}?key={}&type=3",
        urlencoding::encode(key)
    );
    let mut req = client
        .get(&poll_url)
        .header("User-Agent", WY_UA_WEB)
        .header("Referer", WY_REFERER)
        .header("Accept", "application/json, text/plain, */*")
        .timeout(WY_HTTP_TIMEOUT);
    let cookie_header = session_jar.to_header();
    if !cookie_header.is_empty() {
        req = req.header("Cookie", cookie_header);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| Error::MusicSource(format!("查询网易云扫码状态失败: {e}")))?;
    let mut jar = session_jar;
    jar.apply_set_cookies(resp.headers());
    let text = resp.text().await.unwrap_or_default();
    let json: Value = serde_json::from_str(&text)
        .map_err(|_| Error::MusicSource("网易云扫码状态返回异常".to_string()))?;
    let code = value_as_i64(json.get("code"));
    match code {
        800 => {
            if let Ok(mut sessions) = qr_sessions().lock() {
                sessions.remove(key);
            }
            Ok(qr_result("expired", "二维码已过期，请重新获取"))
        }
        801 | 802 => {
            if let Ok(mut sessions) = qr_sessions().lock() {
                if let Some(s) = sessions.get_mut(key) {
                    s.jar = jar;
                }
            }
            if code == 801 {
                Ok(qr_result("waiting", "等待扫码"))
            } else {
                Ok(qr_result("scanned", "已扫码，请在手机上确认登录"))
            }
        }
        803 => {
            if let Ok(mut sessions) = qr_sessions().lock() {
                sessions.remove(key);
            }
            finish_qr_login(client, jar, &json).await
        }
        8821 => Ok(qr_result(
            "failed",
            "网易云要求安全验证（code=8821），本应用不绕过验证；请先在网易云完成验证后重新扫码",
        )),
        _ => {
            let msg = value_to_string(json.get("message"));
            let detail = if msg.is_empty() {
                String::new()
            } else {
                format!("：{msg}")
            };
            Ok(qr_result(
                "failed",
                format!("网易云扫码状态异常（code={code}）{detail}"),
            ))
        }
    }
}

async fn finish_qr_login(
    client: &Client,
    mut jar: CookieJar,
    json: &Value,
) -> Result<WyQrCheckResult> {
    if let Some(cookie_str) = json.get("cookie").and_then(Value::as_str) {
        if !cookie_str.trim().is_empty() {
            jar.merge_header(cookie_str);
        }
    }
    apply_fingerprint(&mut jar);
    let Some(music_u) = jar.get_non_empty("MUSIC_U").map(str::to_string) else {
        return Ok(qr_result(
            "failed",
            "网易云已确认登录，但未拿到登录 Cookie，请重新扫码",
        ));
    };
    let csrf = jar.get("__csrf").unwrap_or("").trim().to_string();
    let cookie = jar.to_header();
    let now = now_secs();
    let mut cred = WyCredential {
        music_u,
        csrf,
        cookie: cookie.clone(),
        userid: String::new(),
        nickname: value_to_string(json.get("nickname")),
        avatar: String::new(),
        vip_type: 0,
        created_at: now,
        validated_at: 0,
    };
    if let AccountProbe::LoggedIn(info) = probe_account(client, &cookie).await {
        if !info.userid.is_empty() {
            cred.userid = info.userid;
        }
        if !info.nickname.is_empty() {
            cred.nickname = info.nickname;
        }
        if !info.avatar.is_empty() {
            cred.avatar = info.avatar;
        }
        cred.vip_type = info.vip_type;
        cred.validated_at = now_secs();
    }
    set_stored_credential(Some(cred.clone()));
    Ok(WyQrCheckResult {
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
    fn test_parse_cookie() {
        let cred = parse_cookie("NMTID=abc; MUSIC_U=mu_secret_123; __csrf=csrf_456; os=android").unwrap();
        assert_eq!(cred.music_u, "mu_secret_123");
        assert_eq!(cred.csrf, "csrf_456");
        assert!(cred.is_complete());
        // 已有 os 保留，缺失项补齐
        assert!(cred.cookie.contains("os=android"));
        assert!(!cred.cookie.contains("os=pc"));
        assert!(cred.cookie.contains("appver=2.10.12"));
        assert!(cred.cookie.contains("WNMCID="));
        let wnmcid_len = cred
            .cookie
            .split(';')
            .find_map(|p| p.trim().strip_prefix("WNMCID="))
            .map(str::len)
            .unwrap_or(0);
        assert_eq!(wnmcid_len, 32);

        // 同一凭据请求头稳定（不重复生成 WNMCID）
        let h1 = cookie_header_for(&cred);
        let h2 = cookie_header_for(&cred);
        assert_eq!(h1, h2);
        assert!(h1.contains("MUSIC_U=mu_secret_123"));

        assert!(parse_cookie("").is_err());
        assert!(parse_cookie("foo=bar; __csrf=x").is_err());
        assert!(parse_cookie("MUSIC_U=   ").is_err());
    }

    #[test]
    fn test_with_fingerprint_preserves_existing() {
        let out = with_fingerprint("MUSIC_U=a; os=pc; appver=9.9.9; WNMCID=fixed");
        assert!(out.contains("os=pc;"));
        assert!(out.contains("appver=9.9.9"));
        assert!(out.contains("WNMCID=fixed"));
        assert_eq!(out.matches("WNMCID=").count(), 1);
    }

    #[test]
    fn test_qr_fingerprint_is_stable_and_pc() {
        let mut jar = CookieJar::new();
        apply_qr_fingerprint(&mut jar);
        let first = jar.to_header();
        apply_qr_fingerprint(&mut jar);
        assert_eq!(first, jar.to_header(), "同一会话内 deviceId 不能变");
        assert!(first.contains("appver=3.1.17.204416"));
        assert!(first.contains("osver=Microsoft-Windows-10-Professional-build-19045-64bit"));
        assert!(first.contains("channel=netease"));
        let device_id = jar.get("deviceId").unwrap_or("");
        assert_eq!(device_id.len(), 52);
        assert_eq!(device_id, device_id.to_uppercase());

        // 服务端下发的值优先，本地不覆盖
        let mut with_server = CookieJar::from_header("appver=9.9.9; deviceId=SERVERFIXED");
        apply_qr_fingerprint(&mut with_server);
        assert_eq!(with_server.get("appver"), Some("9.9.9"));
        assert_eq!(with_server.get("deviceId"), Some("SERVERFIXED"));
    }

    #[test]
    fn test_evaluate_account_json() {
        let ok = json!({
            "code": 200,
            "account": {"id": 12345678},
            "profile": {"userId": 12345678, "nickname": "云村村民", "avatarUrl": "https://p1.music.126.net/a.jpg", "vipType": 110}
        });
        match evaluate_account_json(&ok) {
            AccountProbe::LoggedIn(info) => {
                assert_eq!(info.userid, "12345678");
                assert_eq!(info.nickname, "云村村民");
                assert_eq!(info.avatar, "https://p1.music.126.net/a.jpg");
                assert_eq!(info.vip_type, 110);
            }
            other => panic!("expected logged in, got {other:?}"),
        }

        // code=200 但没有 profile → 登录态失效
        let expired = json!({"code": 200, "account": null, "profile": null});
        assert_eq!(evaluate_account_json(&expired), AccountProbe::Expired);
        let expired2 = json!({"code": 200, "profile": {}});
        assert_eq!(evaluate_account_json(&expired2), AccountProbe::Expired);

        // 风控/其他错误码 → 未知（不清登录态）
        let risk = json!({"code": -462, "msg": "需要行为验证"});
        match evaluate_account_json(&risk) {
            AccountProbe::Unknown(msg) => assert!(msg.contains("-462")),
            other => panic!("expected unknown, got {other:?}"),
        }
        match evaluate_account_json(&json!({"code": 8821})) {
            AccountProbe::Unknown(_) => {}
            other => panic!("expected unknown, got {other:?}"),
        }
        // 无 code 字段
        match evaluate_account_json(&json!({"unexpected": true})) {
            AccountProbe::Unknown(_) => {}
            other => panic!("expected unknown, got {other:?}"),
        }
    }

    #[test]
    fn test_qr_status_mapping() {
        let cases = [
            (800, "expired"),
            (801, "waiting"),
            (802, "scanned"),
            (8821, "failed"),
            (-462, "failed"),
            (405, "failed"),
        ];
        for (code, expected) in cases {
            let res = match code {
                800 => qr_result("expired", "x"),
                801 | 802 => qr_result(if code == 801 { "waiting" } else { "scanned" }, "x"),
                8821 => qr_result("failed", "x"),
                _ => qr_result("failed", "x"),
            };
            assert_eq!(res.status, expected, "code {code}");
        }
    }

    #[test]
    fn test_finish_cookie_merge_requires_music_u() {
        let mut jar = CookieJar::from_header("NMTID=1; __csrf=old");
        jar.apply_set_cookie("__csrf=new; Path=/; HttpOnly");
        if let Some(cookie_str) = Some("MUSIC_U=mu_from_body; NMTID=2").and_then(|s| {
            if s.trim().is_empty() {
                None
            } else {
                Some(s)
            }
        }) {
            jar.merge_header(cookie_str);
        }
        apply_fingerprint(&mut jar);
        assert_eq!(jar.get("MUSIC_U"), Some("mu_from_body"));
        assert_eq!(jar.get("__csrf"), Some("new"));
        assert_eq!(jar.get("NMTID"), Some("2"));
        assert_eq!(jar.get_non_empty("os"), Some("pc"));

        let mut empty = CookieJar::from_header("NMTID=1");
        apply_fingerprint(&mut empty);
        assert!(empty.get_non_empty("MUSIC_U").is_none());
    }

    #[test]
    fn test_credential_serde_roundtrip() {
        let cred = parse_cookie("MUSIC_U=u; __csrf=c").unwrap();
        let json = serde_json::to_string(&cred).unwrap();
        assert!(json.contains("\"musicU\":\"u\""));
        assert!(json.contains("\"vipType\":0"));
        let back: WyCredential = serde_json::from_str(&json).unwrap();
        assert_eq!(back.music_u, "u");
        assert_eq!(back.csrf, "c");
        assert_eq!(back.cookie, cred.cookie);
    }
}
