//! 酷狗音乐登录态与保活
//!
//! 酷狗网页 Cookie 携带的 token 在网关侧会被拒绝（20017/20018/20010），
//! 因此登录必须走 App 扫码（出码 appid=1001，轮询 appid=1005，srcappid=2919）。
//! 登录态与设备指纹（guid/mid/dfid）绑定，退出登录时只清 token/userid/vip，
//! 保留设备身份。酷狗没有可靠的主动续期接口，保活方式是定期调用
//! get_my_userinfo 探活：撞到 20017/20018 时清登录态并提示重新扫码；
//! 20028（安全验证）/1002（限流）属于临时风控，不清登录态。

use crate::crypto;
use common::{Error, Result};
use num_bigint::BigUint;
use num_traits::Num;
use rand::Rng;
use reqwest::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const KG_WEB_SALT: &str = "NVPh5oo715z5DIWAeQlhMDsWXXQV4hwt";
pub const KG_AND_SALT: &str = "OIlwieks28dk2k092lksi2UIkp";
const KG_TRACK_KEY_SALT_V5: &str = "57ae12eb6890223e355ccfcb74edf70d";
const KG_TRACK_KEY_SALT_V6: &str = "185672dd44712f60bb1736df5a377e82";
pub const KG_UA_ANDROID: &str = "Android15-1070-11083-46-0-DiscoveryDRADProtocol-wifi";
pub const KG_UA_WEB: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36";
const KG_APPID: i64 = 1005;
const KG_CLIENTVER: i64 = 20489;
const KG_SRCAPPID: &str = "2919";
const KG_GATEWAY_RF: &str = "B9EDA08A64250DEFFBCADDEE00F8F25F";
const KG_RSA_N: &str = "c8006ed03842d2628209bd314984ca5ed6cfe06e30c95f9d4704d9c49791d7a935ba950ecb0bc8ebf5f5994f0bac927a7eb151b3c1de343303fa539c83136eccfd7d7e511e2dbce18eaa9f784c9b50d443e75865979e0a5e216e46c684066a8d6b998580bbaa22d73f5790286bb14742e83244e44db6d707ffe162c5c7002d45";
const KG_RSA_E: u32 = 65537;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KgCredential {
    #[serde(default)]
    pub guid: String,
    #[serde(default)]
    pub mid: String,
    #[serde(default)]
    pub dfid: String,
    /// 服务端注册成功后置 true（服务端下发的 dfid 也可能是大写 hex，不能靠格式区分）
    #[serde(default)]
    pub dfid_registered: bool,
    #[serde(default)]
    pub dev: String,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub userid: String,
    #[serde(default)]
    pub vip_type: String,
    #[serde(default)]
    pub vip_token: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub avatar: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub validated_at: i64,
}

impl KgCredential {
    pub fn has_device(&self) -> bool {
        !self.mid.is_empty() && self.mid.chars().all(|c| c.is_ascii_digit())
    }

    /// 已由服务端注册下发，或外部导入的非临时 dfid（24 位大写 hex 的 md5 临时指纹除外）
    pub fn has_real_dfid(&self) -> bool {
        let dfid = self.dfid.as_str();
        if dfid.is_empty() || dfid == "-" || dfid.len() < 20 {
            return false;
        }
        if self.dfid_registered {
            return true;
        }
        let looks_temp = dfid.len() == 24
            && dfid
                .chars()
                .all(|c| c.is_ascii_digit() || ('A'..='F').contains(&c));
        !looks_temp
    }

    pub fn is_logged_in(&self) -> bool {
        self.has_device() && !self.token.is_empty() && !self.userid.is_empty()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KgQrCreateResult {
    pub key: String,
    pub image_data_url: String,
    pub url: String,
    pub expires_at: i64,
    pub credential: KgCredential,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KgQrCheckResult {
    /// expired | waiting | scanned | success | unknown
    pub status: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<KgCredential>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KgUserInfo {
    pub userid: String,
    pub nickname: String,
    pub pic: String,
    pub signature: String,
    pub username: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KgSessionState {
    pub credential: KgCredential,
    pub info: KgUserInfo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KgAuthState {
    Ok,
    AuthDead,
    RiskControl,
    RateLimited,
    Other,
}

#[derive(Debug, Clone)]
pub struct KgApiError {
    pub message: String,
    pub state: KgAuthState,
    pub code: i64,
}

impl KgApiError {
    fn network(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            state: KgAuthState::Other,
            code: 0,
        }
    }

    fn other(message: impl Into<String>, code: i64) -> Self {
        Self {
            message: message.into(),
            state: KgAuthState::Other,
            code,
        }
    }
}

impl std::fmt::Display for KgApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

static CREDENTIAL: OnceLock<RwLock<Option<KgCredential>>> = OnceLock::new();

fn credential_lock() -> &'static RwLock<Option<KgCredential>> {
    CREDENTIAL.get_or_init(|| RwLock::new(None))
}

pub fn get_stored_credential() -> Option<KgCredential> {
    credential_lock().read().ok().and_then(|g| g.clone())
}

pub fn set_stored_credential(cred: Option<KgCredential>) {
    if let Ok(mut guard) = credential_lock().write() {
        *guard = cred;
    }
}

pub fn clear_stored_credential() {
    set_stored_credential(None);
}

/// 登录态失效：只清登录字段，保留设备指纹
pub fn invalidate_login() {
    if let Ok(mut guard) = credential_lock().write() {
        if let Some(cred) = guard.as_mut() {
            cred.token.clear();
            cred.userid.clear();
            cred.vip_type.clear();
            cred.vip_token.clear();
            cred.nickname.clear();
            cred.avatar.clear();
            cred.validated_at = 0;
        }
    }
}

/// 退出登录：返回仅保留设备信息的凭据（原先没有凭据时返回 None）
pub fn logout() -> Option<KgCredential> {
    let mut guard = credential_lock().write().ok()?;
    let cred = guard.as_mut()?;
    cred.token.clear();
    cred.userid.clear();
    cred.vip_type.clear();
    cred.vip_token.clear();
    cred.nickname.clear();
    cred.avatar.clear();
    cred.validated_at = 0;
    Some(cred.clone())
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn value_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

pub fn value_as_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s
            .trim()
            .parse::<i64>()
            .ok()
            .or_else(|| s.trim().parse::<f64>().ok().map(|f| f as i64)),
        _ => None,
    }
}

fn set_param(params: &mut Vec<(String, String)>, key: &str, value: &str) {
    if let Some(slot) = params.iter_mut().find(|(k, _)| k == key) {
        slot.1 = value.to_string();
    } else {
        params.push((key.to_string(), value.to_string()));
    }
}

/// 网页接口签名：按 `k=v` 字符串排序拼接后前后各拼 WEB_SALT 取 md5
pub fn sign_web_params(params: &[(String, String)]) -> String {
    let mut arr: Vec<String> = params
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    arr.sort();
    let joined = arr.concat();
    crypto::md5(&format!("{KG_WEB_SALT}{joined}{KG_WEB_SALT}"))
}

/// Android 网关签名：按 (key, value) 字典序拼接后前后各拼 AND_SALT，body 参与签名
pub fn sign_android_params(params: &[(String, String)], body: &str) -> String {
    let mut arr: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    arr.sort();
    let joined: String = arr
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    crypto::md5(&format!("{KG_AND_SALT}{joined}{body}{KG_AND_SALT}"))
}

pub fn track_sign_key(hash: &str, mid: &str, userid: &str, v6: bool) -> String {
    let salt = if v6 {
        KG_TRACK_KEY_SALT_V6
    } else {
        KG_TRACK_KEY_SALT_V5
    };
    let uid_num = userid.trim().parse::<u64>().unwrap_or(0);
    crypto::md5(&format!(
        "{}{}{}{}{}",
        hash.to_lowercase(),
        salt,
        KG_APPID,
        mid,
        uid_num
    ))
}

pub fn sign_params_key(clienttime_ms: i64) -> String {
    crypto::md5(&format!(
        "{KG_APPID}{KG_AND_SALT}{KG_CLIENTVER}{clienttime_ms}"
    ))
}

pub fn encode_query(params: &[(String, String)]) -> String {
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in params {
        ser.append_pair(k, v);
    }
    ser.finish()
}

pub fn compute_mid(guid: &str) -> String {
    let digest = md5::compute(guid.as_bytes());
    BigUint::from_bytes_be(&digest.0).to_str_radix(10)
}

pub fn random_uuid_v4() -> String {
    let mut b = [0u8; 16];
    rand::thread_rng().fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = crypto::hex_encode(&b);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

pub struct KgDeviceIdentity {
    pub guid: String,
    pub mid: String,
    pub dfid: String,
}

pub fn create_device_identity() -> KgDeviceIdentity {
    let guid = random_uuid_v4();
    let mid = compute_mid(&guid);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp_dfid = crypto::md5_upper(&format!("{nanos}dsh"));
    let dfid = temp_dfid.chars().take(24).collect();
    KgDeviceIdentity { guid, mid, dfid }
}

fn random_seed() -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::thread_rng();
    (0..6)
        .map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char)
        .collect()
}

/// 酷狗设备注册的请求体封装：随机 6 位 seed -> md5 -> 前 16/后 16 位分别作 key/iv
pub fn kx_aes_seal(plaintext: &[u8]) -> (String, String) {
    let seed = random_seed();
    let digest = crypto::md5(&seed);
    let key = &digest.as_bytes()[..16];
    let iv = &digest.as_bytes()[16..32];
    let ct = crypto::aes_cbc_encrypt(plaintext, key, iv);
    (seed, crypto::base64_encode(&ct))
}

pub fn kx_aes_unseal(data: &[u8], seed: &str) -> std::result::Result<Vec<u8>, String> {
    if data.is_empty() || data.len() % 16 != 0 {
        return Err(format!("密文长度非法: {}", data.len()));
    }
    let digest = crypto::md5(seed);
    let key = &digest.as_bytes()[..16];
    let iv = &digest.as_bytes()[16..32];
    let out = crypto::aes_cbc_decrypt(data, key, iv);
    if out.is_empty() {
        return Err("解密结果为空".to_string());
    }
    Ok(out)
}

pub fn rsa_pkcs1_encrypt(
    plaintext: &[u8],
    modulus_hex: &str,
    exponent: u32,
) -> std::result::Result<Vec<u8>, String> {
    let n = BigUint::from_str_radix(modulus_hex, 16).map_err(|e| e.to_string())?;
    let k = modulus_hex.len() / 2;
    if plaintext.len() + 11 > k {
        return Err("明文过长".to_string());
    }
    let ps_len = k - 3 - plaintext.len();
    let mut rng = rand::thread_rng();
    let mut em = Vec::with_capacity(k);
    em.push(0x00);
    em.push(0x02);
    for _ in 0..ps_len {
        em.push(rng.gen_range(1..=255u8));
    }
    em.push(0x00);
    em.extend_from_slice(plaintext);
    let m = BigUint::from_bytes_be(&em);
    let c = m.modpow(&BigUint::from(exponent), &n);
    let c_bytes = c.to_bytes_be();
    if c_bytes.len() > k {
        return Err("RSA 输出超长".to_string());
    }
    let mut out = vec![0u8; k - c_bytes.len()];
    out.extend_from_slice(&c_bytes);
    Ok(out)
}

pub fn kg_rsa_wrap(payload: &Value) -> Result<String> {
    let text = serde_json::to_string(payload)
        .map_err(|e| Error::MusicSource(format!("RSA 载荷序列化失败: {e}")))?;
    let bytes = rsa_pkcs1_encrypt(text.as_bytes(), KG_RSA_N, KG_RSA_E)
        .map_err(|e| Error::MusicSource(format!("RSA 加密失败: {e}")))?;
    Ok(crypto::hex_encode(&bytes).to_uppercase())
}

pub fn gateway_defaults(cred: &KgCredential, clienttime_secs: i64) -> Vec<(String, String)> {
    let dfid = if cred.dfid.is_empty() {
        "-".to_string()
    } else {
        cred.dfid.clone()
    };
    let mut params = vec![
        ("dfid".to_string(), dfid),
        ("mid".to_string(), cred.mid.clone()),
        ("uuid".to_string(), "-".to_string()),
        ("appid".to_string(), KG_APPID.to_string()),
        ("clientver".to_string(), KG_CLIENTVER.to_string()),
        ("clienttime".to_string(), clienttime_secs.to_string()),
    ];
    if !cred.token.is_empty() {
        params.push(("token".to_string(), cred.token.clone()));
    }
    if !cred.userid.is_empty() && cred.userid != "0" {
        params.push(("userid".to_string(), cred.userid.clone()));
    }
    params
}

pub fn apply_gateway_headers(
    req: RequestBuilder,
    cred: &KgCredential,
    clienttime: &str,
) -> RequestBuilder {
    let dfid = if cred.dfid.is_empty() {
        "-".to_string()
    } else {
        cred.dfid.clone()
    };
    req.header("User-Agent", KG_UA_ANDROID)
        .header("dfid", dfid)
        .header("clienttime", clienttime)
        .header("mid", cred.mid.clone())
        .header("kg-rc", "1")
        .header("kg-thash", "5d816a0")
        .header("kg-rec", "1")
        .header("kg-rf", KG_GATEWAY_RF)
}

pub fn explain_kg_error(json: Option<&Value>, http_status: u16) -> (String, KgAuthState) {
    let code = json
        .and_then(|j| {
            j.get("error_code")
                .or_else(|| j.get("errcode"))
                .or_else(|| j.get("err_code"))
        })
        .and_then(value_as_i64)
        .unwrap_or(0);
    let msg = json
        .map(|j| {
            ["error", "errmsg", "error_msg", "msg", "message"]
                .iter()
                .find_map(|k| j.get(*k).map(value_to_string).filter(|s| !s.is_empty()))
                .unwrap_or_default()
        })
        .unwrap_or_default();
    let state = classify_kg_code(code, &msg);
    let message = match state {
        KgAuthState::AuthDead => format!("登录态与设备不匹配（{code}），请退出登录后重新扫码"),
        KgAuthState::RiskControl => {
            "触发酷狗安全验证，请稍后重试；若持续出现请重新扫码登录".to_string()
        }
        KgAuthState::RateLimited => "操作过于频繁（风控限流），请稍后再试".to_string(),
        _ => {
            if !msg.is_empty() {
                format!("{msg}（HTTP {http_status}）")
            } else {
                format!("error_code={code}（HTTP {http_status}）")
            }
        }
    };
    (message, state)
}

pub fn classify_kg_code(code: i64, msg: &str) -> KgAuthState {
    if matches!(code, 20017 | 20018) || msg.contains("设备不匹配") {
        KgAuthState::AuthDead
    } else if code == 20028 || msg.contains("需要验证") {
        KgAuthState::RiskControl
    } else if code == 1002 {
        KgAuthState::RateLimited
    } else {
        KgAuthState::Other
    }
}

/// 注册设备（v2）：返回真实的 24 位 dfid
pub async fn register_device(client: &Client, cred: &KgCredential) -> Result<String> {
    let data_map = json!({
        "availableRamSize": 4983533568u64,
        "availableRomSize": 48114719u64,
        "availableSDSize": 48114717u64,
        "basebandVer": "",
        "batteryLevel": 100,
        "batteryStatus": 3,
        "brand": "Redmi",
        "buildSerial": "unknown",
        "device": "marble",
        "imei": cred.guid,
        "imsi": "",
        "manufacturer": "Xiaomi",
        "uuid": cred.guid,
        "accelerometer": false,
        "accelerometerValue": "",
        "gravity": false,
        "gravityValue": "",
        "gyroscope": false,
        "gyroscopeValue": "",
        "light": false,
        "lightValue": "",
        "magnetic": false,
        "magneticValue": "",
        "orientation": false,
        "orientationValue": "",
        "pressure": false,
        "pressureValue": "",
        "step_counter": false,
        "step_counterValue": "",
        "temperature": false,
        "temperatureValue": "",
    });
    let plain = serde_json::to_string(&data_map)
        .map_err(|e| Error::MusicSource(format!("设备信息序列化失败: {e}")))?;
    let (seed, sealed) = kx_aes_seal(plain.as_bytes());
    let payload = json!({
        "aes": seed,
        "uid": cred.userid,
        "token": cred.token,
    });
    let p = kg_rsa_wrap(&payload)?;
    let clienttime = now_secs();
    let mut params = gateway_defaults(cred, clienttime);
    params.push(("part".to_string(), "1".to_string()));
    params.push(("platid".to_string(), "1".to_string()));
    params.push(("p".to_string(), p));
    let signature = sign_android_params(&params, &sealed);
    params.push(("signature".to_string(), signature));
    let url = format!(
        "https://userservice.kugou.com/risk/v2/r_register_dev?{}",
        encode_query(&params)
    );
    let req = client
        .post(url)
        .timeout(Duration::from_secs(10))
        .header("Content-Type", "text/plain")
        .body(sealed);
    let req = apply_gateway_headers(req, cred, &clienttime.to_string());
    let resp = req
        .send()
        .await
        .map_err(|e| Error::MusicSource(format!("酷狗设备注册请求失败: {e}")))?;
    let status = resp.status();
    let bytes = resp.bytes().await?;
    let plain = kx_aes_unseal(&bytes, &seed)
        .map_err(|e| Error::MusicSource(format!("酷狗设备注册响应解密失败: {e}")))?;
    let json: Value = serde_json::from_slice(&plain)
        .map_err(|e| Error::MusicSource(format!("酷狗设备注册响应解析失败: {e}")))?;
    let ok = json.get("status").and_then(value_as_i64).unwrap_or(0) == 1;
    let dfid = json
        .get("data")
        .and_then(|d| d.get("dfid"))
        .map(value_to_string)
        .unwrap_or_default();
    if ok && !dfid.is_empty() {
        Ok(dfid)
    } else {
        let (message, _) = explain_kg_error(Some(&json), status.as_u16());
        Err(Error::MusicSource(format!("酷狗设备注册失败: {message}")))
    }
}

/// 确保存在设备身份（guid/mid/dfid）；无真实 dfid 时尝试注册，失败则带 warning 继续
pub async fn ensure_device(client: &Client) -> Result<(KgCredential, Option<String>)> {
    let mut cred = get_stored_credential().unwrap_or_default();
    if cred.has_device() && cred.has_real_dfid() {
        return Ok((cred, None));
    }
    if !cred.has_device() {
        let id = create_device_identity();
        cred.guid = id.guid;
        cred.mid = id.mid;
        cred.dfid = id.dfid;
    }
    let mut warning = None;
    match register_device(client, &cred).await {
        Ok(dfid) => {
            cred.dfid = dfid;
            cred.dfid_registered = true;
        }
        Err(e) => {
            warning = Some(format!("设备注册失败，暂用临时设备指纹: {e}"));
            if cred.dfid.is_empty() {
                cred.dfid = "-".to_string();
            }
        }
    }
    if cred.created_at == 0 {
        cred.created_at = now_secs();
    }
    set_stored_credential(Some(cred.clone()));
    Ok((cred, warning))
}

/// 生成扫码登录二维码
pub async fn create_qr_login(client: &Client) -> Result<KgQrCreateResult> {
    let (cred, warning) = ensure_device(client).await?;
    let clienttime = now_secs();
    let dfid = if cred.dfid.is_empty() {
        "-".to_string()
    } else {
        cred.dfid.clone()
    };
    let params = vec![
        ("appid".to_string(), "1001".to_string()),
        ("type".to_string(), "1".to_string()),
        ("plat".to_string(), "4".to_string()),
        (
            "qrcode_txt".to_string(),
            "https://h5.kugou.com/apps/loginQRCode/html/index.html?appid=1005&".to_string(),
        ),
        ("srcappid".to_string(), KG_SRCAPPID.to_string()),
        ("dfid".to_string(), dfid),
        ("mid".to_string(), cred.mid.clone()),
        ("uuid".to_string(), "-".to_string()),
        ("clienttime".to_string(), clienttime.to_string()),
        ("clientver".to_string(), KG_CLIENTVER.to_string()),
    ];
    let signature = sign_web_params(&params);
    let mut all = params;
    all.push(("signature".to_string(), signature));
    let url = format!(
        "https://login-user.kugou.com/v2/qrcode?{}",
        encode_query(&all)
    );
    let resp = client
        .get(url)
        .timeout(Duration::from_secs(10))
        .header("User-Agent", KG_UA_WEB)
        .send()
        .await
        .map_err(|e| Error::MusicSource(format!("获取酷狗登录二维码失败: {e}")))?;
    let http_status = resp.status().as_u16();
    let json: Value = resp
        .json()
        .await
        .map_err(|e| Error::MusicSource(format!("酷狗登录二维码响应解析失败: {e}")))?;
    let key = json
        .get("data")
        .and_then(|d| d.get("qrcode"))
        .map(value_to_string)
        .unwrap_or_default();
    if key.is_empty() {
        let (message, _) = explain_kg_error(Some(&json), http_status);
        return Err(Error::MusicSource(format!("获取酷狗登录二维码失败: {message}")));
    }
    let image_data_url = json
        .get("data")
        .and_then(|d| d.get("qrcode_img"))
        .map(value_to_string)
        .unwrap_or_default();
    let scan_url = format!(
        "https://h5.kugou.com/apps/loginQRCode/html/index.html?qrcode={}",
        urlencoding::encode(&key)
    );
    Ok(KgQrCreateResult {
        key,
        image_data_url,
        url: scan_url,
        expires_at: now_millis() + 4 * 60 * 1000,
        credential: cred,
        warning,
    })
}

/// 轮询扫码状态；status=4 时保存登录态并尽力获取昵称/头像
pub async fn check_qr_login(client: &Client, key: &str) -> Result<KgQrCheckResult> {
    let key = key.trim();
    if key.is_empty() {
        return Err(Error::MusicSource("缺少二维码 key".to_string()));
    }
    let cred = get_stored_credential().unwrap_or_default();
    let clienttime = now_secs();
    let dfid = if cred.dfid.is_empty() {
        "-".to_string()
    } else {
        cred.dfid.clone()
    };
    let params = vec![
        ("plat".to_string(), "4".to_string()),
        ("appid".to_string(), "1005".to_string()),
        ("srcappid".to_string(), KG_SRCAPPID.to_string()),
        ("qrcode".to_string(), key.to_string()),
        ("dev".to_string(), cred.dev.clone()),
        ("dfid".to_string(), dfid),
        ("mid".to_string(), cred.mid.clone()),
        ("uuid".to_string(), "-".to_string()),
        ("clienttime".to_string(), clienttime.to_string()),
        ("clientver".to_string(), KG_CLIENTVER.to_string()),
    ];
    let signature = sign_web_params(&params);
    let mut all = params;
    all.push(("signature".to_string(), signature));
    let url = format!(
        "https://login-user.kugou.com/v2/get_userinfo_qrcode?{}",
        encode_query(&all)
    );
    let resp = client
        .get(url)
        .timeout(Duration::from_secs(10))
        .header("User-Agent", KG_UA_WEB)
        .send()
        .await
        .map_err(|e| Error::MusicSource(format!("轮询酷狗扫码状态失败: {e}")))?;
    let http_status = resp.status().as_u16();
    let json: Value = resp
        .json()
        .await
        .map_err(|e| Error::MusicSource(format!("酷狗扫码状态响应解析失败: {e}")))?;
    let data = json.get("data");
    let status_code = data
        .and_then(|d| d.get("status"))
        .and_then(value_as_i64);

    let (status, message) = match status_code {
        Some(0) => ("expired", "二维码已过期".to_string()),
        Some(1) => ("waiting", "等待扫码中".to_string()),
        Some(2) => ("scanned", "已扫码，请在酷狗 App 中确认".to_string()),
        Some(4) => ("success", "登录成功".to_string()),
        _ => {
            let err = ["error", "errmsg", "error_msg", "msg", "message"]
                .iter()
                .find_map(|k| {
                    json.get(*k)
                        .map(value_to_string)
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or_else(|| {
                    if status_code.is_none() {
                        let (m, _) = explain_kg_error(Some(&json), http_status);
                        m
                    } else {
                        "状态未知".to_string()
                    }
                });
            ("unknown", err)
        }
    };
    if status != "success" {
        return Ok(KgQrCheckResult {
            status: status.to_string(),
            message,
            credential: None,
        });
    }

    let data = data.unwrap_or(&Value::Null);
    let token = data.get("token").map(value_to_string).unwrap_or_default();
    let userid = data.get("userid").map(value_to_string).unwrap_or_default();
    if token.is_empty() || userid.is_empty() {
        return Err(Error::MusicSource(
            "酷狗扫码登录响应缺少 token 或 userid".to_string(),
        ));
    }
    let vip_type = data
        .get("vip_type")
        .or_else(|| data.get("vipType"))
        .map(value_to_string)
        .unwrap_or_default();
    let vip_token = data
        .get("vip_token")
        .or_else(|| data.get("vipToken"))
        .map(value_to_string)
        .unwrap_or_default();

    let mut updated = cred;
    if !updated.has_device() {
        let id = create_device_identity();
        updated.guid = id.guid;
        updated.mid = id.mid;
        if updated.dfid.is_empty() {
            updated.dfid = id.dfid;
        }
    }
    updated.token = token;
    updated.userid = userid;
    updated.vip_type = vip_type;
    updated.vip_token = vip_token;
    updated.validated_at = now_secs();
    if updated.created_at == 0 {
        updated.created_at = now_secs();
    }
    if let Ok(info) = fetch_user_info(client, &updated).await {
        if !info.nickname.is_empty() {
            updated.nickname = info.nickname.clone();
        }
        if !info.pic.is_empty() {
            updated.avatar = info.pic.clone();
        }
        if !info.userid.is_empty() {
            updated.userid = info.userid;
        }
    }
    set_stored_credential(Some(updated.clone()));
    Ok(KgQrCheckResult {
        status: "success".to_string(),
        message,
        credential: Some(updated),
    })
}

fn json_error_code(json: &Value) -> i64 {
    json.get("error_code")
        .or_else(|| json.get("errcode"))
        .or_else(|| json.get("err_code"))
        .and_then(value_as_i64)
        .unwrap_or(0)
}

/// 获取当前登录用户信息（同时用作探活）
pub async fn fetch_user_info(
    client: &Client,
    cred: &KgCredential,
) -> std::result::Result<KgUserInfo, KgApiError> {
    let clienttime_ms = now_millis();
    let p = kg_rsa_wrap(&json!({
        "clienttime": clienttime_ms,
        "token": cred.token,
    }))
    .map_err(|e| KgApiError::other(e.to_string(), 0))?;
    let key = sign_params_key(clienttime_ms);
    let uid_num = cred.userid.trim().parse::<u64>().unwrap_or(0);
    let body = json!({
        "p": p,
        "appid": KG_APPID,
        "mid": cred.mid,
        "clientver": KG_CLIENTVER,
        "source": 0,
        "clienttime": clienttime_ms,
        "uuid": "-",
        "userid": uid_num,
        "key": key,
    });
    let body_text = serde_json::to_string(&body)
        .map_err(|e| KgApiError::other(format!("用户信息请求体序列化失败: {e}"), 0))?;
    let clienttime = now_secs();
    let mut params = gateway_defaults(cred, clienttime);
    let signature = sign_android_params(&params, &body_text);
    params.push(("signature".to_string(), signature));
    let url = format!(
        "http://relation.user.kugou.com/v1/get_my_userinfo?{}",
        encode_query(&params)
    );
    let req = client
        .post(url)
        .timeout(Duration::from_secs(10))
        .header("Content-Type", "application/json")
        .header("Host", "relation.user.kugou.com")
        .body(body_text);
    let req = apply_gateway_headers(req, cred, &clienttime.to_string());
    let resp = req
        .send()
        .await
        .map_err(|e| KgApiError::network(format!("请求酷狗用户信息失败: {e}")))?;
    let http_status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let json: Value = serde_json::from_str(&text)
        .map_err(|_| KgApiError::other(format!("酷狗用户信息响应解析失败（HTTP {http_status}）"), 0))?;
    let ok = json.get("status").and_then(value_as_i64).unwrap_or(0) == 1;
    if !ok {
        let (message, state) = explain_kg_error(Some(&json), http_status);
        return Err(KgApiError {
            message,
            state,
            code: json_error_code(&json),
        });
    }
    let Some(data) = json.get("data").filter(|d| d.is_object()) else {
        return Err(KgApiError::other("酷狗用户信息响应缺少 data", 0));
    };
    let text_of = |key: &str| -> String {
        data.get(key).map(value_to_string).unwrap_or_default()
    };
    Ok(KgUserInfo {
        userid: text_of("userid"),
        nickname: text_of("nickname"),
        pic: text_of("pic"),
        signature: text_of("signature"),
        username: text_of("username"),
    })
}

/// 探活：成功则刷新昵称/头像；登录失效（20017/20018）清登录态并提示重新扫码；
/// 临时风控/网络错误不清登录态。
pub async fn validate_session(client: &Client) -> Result<KgSessionState> {
    let current = get_stored_credential()
        .filter(|c| c.is_logged_in())
        .ok_or_else(|| Error::MusicSource("酷狗音乐未登录".to_string()))?;
    match fetch_user_info(client, &current).await {
        Ok(info) => {
            let mut next = current;
            if !info.nickname.is_empty() {
                next.nickname = info.nickname.clone();
            }
            if !info.pic.is_empty() {
                next.avatar = info.pic.clone();
            }
            if !info.userid.is_empty() {
                next.userid = info.userid.clone();
            }
            next.validated_at = now_secs();
            set_stored_credential(Some(next.clone()));
            Ok(KgSessionState {
                credential: next,
                info,
            })
        }
        Err(e) => {
            if e.state == KgAuthState::AuthDead {
                invalidate_login();
                return Err(Error::MusicSource(format!(
                    "酷狗音乐登录已失效：{}",
                    e.message
                )));
            }
            Err(Error::MusicSource(e.message))
        }
    }
}

fn pick_from_object(src: &Value) -> Option<String> {
    let pick_str = |v: &Value| -> Option<String> {
        match v {
            Value::String(s) => Some(s.clone()),
            Value::Array(arr) => arr.iter().find_map(|x| x.as_str().map(|s| s.to_string())),
            _ => None,
        }
    };
    let normalize = |s: &str| -> Option<String> {
        let s = s.trim();
        if s.starts_with("http://") || s.starts_with("https://") {
            Some(s.to_string())
        } else if s.starts_with("//") {
            Some(format!("https:{s}"))
        } else {
            None
        }
    };
    for key in ["url", "play_url", "backupUrl", "backup_url"] {
        if let Some(v) = src.get(key) {
            if let Some(u) = pick_str(v).and_then(|s| normalize(&s)) {
                return Some(u);
            }
        }
    }
    None
}

/// 从网关响应中挑第一个可用流地址：先 data（数组逐项 / 对象），再顶层
pub fn pick_stream_url(json: &Value) -> Option<String> {
    if let Some(data) = json.get("data") {
        match data {
            Value::Array(arr) => {
                for item in arr {
                    if let Some(u) = pick_from_object(item) {
                        return Some(u);
                    }
                }
            }
            Value::Object(_) => {
                if let Some(u) = pick_from_object(data) {
                    return Some(u);
                }
            }
            _ => {}
        }
    }
    pick_from_object(json)
}

/// v5/url 主路取链（album_id/album_audio_id 固定 0 避免播错歌，靠 hash 定位）
pub async fn fetch_play_url_v5(
    client: &Client,
    cred: &KgCredential,
    hash: &str,
    quality: &str,
) -> std::result::Result<String, KgApiError> {
    let clienttime = now_secs();
    let mut params = gateway_defaults(cred, clienttime);
    set_param(&mut params, "clientver", "11430");
    for (k, v) in [
        ("area_code", "1"),
        ("behavior", "play"),
        ("cmd", "26"),
        ("pid", "2"),
        ("pidversion", "3001"),
        ("hash", hash),
        ("album_id", "0"),
        ("album_audio_id", "0"),
        ("quality", quality),
        ("ssa_flag", "is_fromtrack"),
        ("version", "11430"),
        ("page_id", "151369488"),
        ("ppage_id", "463467626,350369493,788954147"),
        ("IsFreePart", "0"),
        ("cdnBackup", "1"),
        ("module", ""),
    ] {
        set_param(&mut params, k, v);
    }
    let track_key = track_sign_key(hash, &cred.mid, &cred.userid, false);
    set_param(&mut params, "key", &track_key);
    let signature = sign_android_params(&params, "");
    params.push(("signature".to_string(), signature));
    let url = format!(
        "https://gateway.kugou.com/v5/url?{}",
        encode_query(&params)
    );
    let req = client
        .get(url)
        .timeout(Duration::from_secs(8))
        .header("x-router", "trackercdn.kugou.com");
    let req = apply_gateway_headers(req, cred, &clienttime.to_string());
    let resp = req
        .send()
        .await
        .map_err(|e| KgApiError::network(format!("v5/url 请求失败: {e}")))?;
    let http_status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let json: Value = serde_json::from_str(&text).map_err(|_| {
        KgApiError::other(format!("v5/url 响应解析失败（HTTP {http_status}）"), 0)
    })?;
    let status = json.get("status").and_then(value_as_i64).unwrap_or(0);
    if status == 1 {
        if let Some(u) = pick_stream_url(&json) {
            return Ok(u);
        }
        return Err(KgApiError::other(
            format!("v5/url 未返回播放地址（quality={quality}）"),
            0,
        ));
    }
    let (message, state) = explain_kg_error(Some(&json), http_status);
    Err(KgApiError {
        message,
        state,
        code: json_error_code(&json),
    })
}

/// v6/priv_url 兜底取链（body 字符串参与签名）
pub async fn fetch_play_url_v6(
    client: &Client,
    cred: &KgCredential,
    primary_hash: &str,
) -> std::result::Result<String, KgApiError> {
    let now_ms = now_millis();
    let vip = cred.vip_type.trim().parse::<i64>().unwrap_or(0);
    let body = json!({
        "area_code": "1",
        "behavior": "play",
        "qualities": ["flac", "320", "128", "high"],
        "resource": {
            "album_audio_id": 0,
            "collect_list_id": "3",
            "collect_time": now_ms,
            "hash": primary_hash,
            "id": 0,
            "page_id": 1,
            "type": "audio"
        },
        "token": cred.token,
        "tracker_param": {
            "all_m": 1,
            "auth": "",
            "is_free_part": 0,
            "key": track_sign_key(primary_hash, &cred.mid, &cred.userid, true),
            "module_id": 0,
            "need_climax": 1,
            "need_xcdn": 1,
            "open_time": "",
            "pid": "411",
            "pidversion": "3001",
            "priv_vip_type": "6",
            "viptoken": cred.vip_token
        },
        "userid": cred.userid,
        "vip": vip
    });
    let body_text = serde_json::to_string(&body)
        .map_err(|e| KgApiError::other(format!("v6 请求体序列化失败: {e}"), 0))?;
    let clienttime = now_secs();
    let mut params = gateway_defaults(cred, clienttime);
    let signature = sign_android_params(&params, &body_text);
    params.push(("signature".to_string(), signature));
    let query = encode_query(&params);

    let mut last_transport_err: Option<String> = None;
    for (idx, base) in [
        "https://tracker.kugou.com/v6/priv_url",
        "http://tracker.kugou.com/v6/priv_url",
    ]
    .iter()
    .enumerate()
    {
        let url = format!("{base}?{query}");
        let req = client
            .post(url)
            .timeout(Duration::from_secs(8))
            .header("Content-Type", "application/json")
            .body(body_text.clone());
        let req = apply_gateway_headers(req, cred, &clienttime.to_string());
        match req.send().await {
            Ok(resp) => {
                let http_status = resp.status().as_u16();
                let text = resp.text().await.unwrap_or_default();
                let json: Value = serde_json::from_str(&text).map_err(|_| {
                    KgApiError::other(
                        format!("v6/priv_url 响应解析失败（HTTP {http_status}）"),
                        0,
                    )
                })?;
                let status = json.get("status").and_then(value_as_i64).unwrap_or(0);
                if status == 1 {
                    if let Some(u) = pick_stream_url(&json) {
                        return Ok(u);
                    }
                    return Err(KgApiError::other("v6/priv_url 未返回播放地址", 0));
                }
                let (message, state) = explain_kg_error(Some(&json), http_status);
                return Err(KgApiError {
                    message,
                    state,
                    code: json_error_code(&json),
                });
            }
            Err(e) => {
                last_transport_err = Some(format!("v6/priv_url 请求失败: {e}"));
                if idx == 1 {
                    break;
                }
            }
        }
    }
    Err(KgApiError::network(
        last_transport_err.unwrap_or_else(|| "v6/priv_url 请求失败".to_string()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use num_bigint::BigUint;
    use num_traits::Num;

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn test_sign_web_params() {
        let p = pairs(&[
            ("appid", "1001"),
            ("type", "1"),
            ("plat", "4"),
            ("dfid", "-"),
            ("mid", "1234567890"),
            ("uuid", "-"),
            ("clienttime", "1700000000"),
            ("clientver", "20489"),
        ]);
        assert_eq!(sign_web_params(&p), "c681f73011b5b46424b0d612948353f0");
    }

    #[test]
    fn test_sign_android_params() {
        let p = pairs(&[
            ("dfid", "-"),
            ("mid", "123"),
            ("uuid", "-"),
            ("appid", "1005"),
            ("clientver", "20489"),
            ("clienttime", "1700000000"),
            ("area_code", "1"),
            ("behavior", "play"),
            ("cmd", "26"),
            ("module", ""),
            ("ppage_id", "463467626,350369493,788954147"),
        ]);
        assert_eq!(
            sign_android_params(&p, "{\"a\":1}"),
            "f315778ae1c066b007d9c27a7d58eefb"
        );
    }

    #[test]
    fn test_track_sign_key() {
        let hash = "B3A52A7A958BF0AED0EBFBA2E9A818B7";
        let mid = "123456789012345678901234567890123456789";
        let uid = "1230098215";
        assert_eq!(
            track_sign_key(hash, mid, uid, false),
            "53ac1cc251df3175eb4673805158560a"
        );
        assert_eq!(
            track_sign_key(hash, mid, uid, true),
            "bdcd7a4362e83c5284e32db80c521ab3"
        );
        // 空 userid 按 0 处理
        assert_eq!(
            track_sign_key(hash, mid, "", false),
            crypto::md5(&format!(
                "{}{}{}{}{}",
                hash.to_lowercase(),
                KG_TRACK_KEY_SALT_V5,
                KG_APPID,
                mid,
                0
            ))
        );
    }

    #[test]
    fn test_sign_params_key() {
        assert_eq!(
            sign_params_key(1700000000123),
            "e3e86865c059fdec1dd020b6d640b8a5"
        );
    }

    #[test]
    fn test_compute_mid() {
        assert_eq!(
            compute_mid("550e8400-e29b-41d4-a716-446655440000"),
            "308741372901437977228425563242293240765"
        );
        // 非十六进制 md5 前缀时十进制长度可能为 38 位
        assert!(compute_mid("test").chars().all(|c| c.is_ascii_digit()));
        assert_eq!(
            compute_mid("test"),
            BigUint::from_bytes_be(&md5::compute(b"test").0).to_str_radix(10)
        );
    }

    #[test]
    fn test_kx_aes_roundtrip() {
        let plain = b"{\"hello\":\"world\",\"n\":123,\"zh\":\"\xe6\xb5\x8b\xe8\xaf\x95\"}";
        let (seed, sealed) = kx_aes_seal(plain);
        assert_eq!(seed.len(), 6);
        let bytes = crypto::base64_decode(&sealed).unwrap();
        let out = kx_aes_unseal(&bytes, &seed).unwrap();
        assert_eq!(out, plain);
        // 非 16 倍数长度不 panic
        assert!(kx_aes_unseal(b"short", &seed).is_err());
        assert!(kx_aes_unseal(&[0u8; 16], "other1").is_err());
    }

    #[test]
    fn test_rsa_pkcs1_encrypt_roundtrip() {
        // 测试专用 1024 位密钥对，仅用于校验 PKCS#1 v1.5 结构与加解密往返
        let n_hex = "c8bd6c95591fcf14cd739db2cfada1fb649d6c0e32dcf99df4bf99d0bf61887a9bf67e26938f46ac0b696d2348fac2a6e0e2882490ccc927f0aa5b833ff32abc594a72db9db96b6ddc258df9223dca9de038116191784f4bb7b3e6e982617cf2d1b07ee28ae8cf251558e2a1609544c796d3168ab7a85b9013f7baabe8cd983d";
        let e_hex = "010001";
        let d_hex = "9b6c3e842beb3af48a5638055852c195d9432184a4d0fedbd3c1fd9fe86de5b3b8c9d2c69f7d5164a7b94aed04f6527bcea6d66e2946c5808d0ff9a6d77eb8d8979b4be0b9524e9852698069fefd7d96505e2a9fe2b432ea1edd4e58d54a486d48d32eab7f52c2bc462947415473be8e2e9d4c643e99ff56f5daca68e9262401";
        assert_eq!(e_hex, format!("{:06x}", 65537u32));
        let msg = br#"{"aes":"abc123","uid":"","token":""}"#;
        let ct = rsa_pkcs1_encrypt(msg, n_hex, 65537).unwrap();
        assert_eq!(ct.len(), 128);
        // 用私钥解密
        let n = BigUint::from_str_radix(n_hex, 16).unwrap();
        let d = BigUint::from_str_radix(d_hex, 16).unwrap();
        let c = BigUint::from_bytes_be(&ct);
        let m = c.modpow(&d, &n);
        let em = m.to_bytes_be();
        let padded = {
            let mut v = vec![0u8; 128 - em.len()];
            v.extend_from_slice(&em);
            v
        };
        assert_eq!(padded[0], 0x00);
        assert_eq!(padded[1], 0x02);
        let sep = padded[2..].iter().position(|b| *b == 0).unwrap() + 2;
        assert!(sep >= 10, "PS length must be >= 8");
        assert!(padded[2..sep].iter().all(|b| *b != 0));
        assert_eq!(&padded[sep + 1..], msg);
    }

    #[test]
    fn test_explain_kg_error() {
        let j = json!({"status": 0, "error_code": 20017, "error": "设备不匹配"});
        let (msg, state) = explain_kg_error(Some(&j), 200);
        assert_eq!(state, KgAuthState::AuthDead);
        assert!(msg.contains("重新扫码"));

        let j = json!({"error_code": 20028});
        let (msg, state) = explain_kg_error(Some(&j), 200);
        assert_eq!(state, KgAuthState::RiskControl);
        assert!(msg.contains("安全验证"));

        let j = json!({"errcode": 1002, "errmsg": "too frequent"});
        let (msg, state) = explain_kg_error(Some(&j), 200);
        assert_eq!(state, KgAuthState::RateLimited);
        assert!(msg.contains("限流"));

        let j = json!({"status": 0, "error_code": 30001, "error": "无权限"});
        let (msg, state) = explain_kg_error(Some(&j), 403);
        assert_eq!(state, KgAuthState::Other);
        assert_eq!(msg, "无权限（HTTP 403）");
    }

    #[test]
    fn test_pick_stream_url() {
        let j = json!({"status": 1, "data": [{"url": "", "backup_url": ["//cdn.example.com/a.mp3"]}]});
        assert_eq!(
            pick_stream_url(&j).as_deref(),
            Some("https://cdn.example.com/a.mp3")
        );
        let j = json!({"status": 1, "data": {"play_url": "http://x/y.flac", "url": "https://z"}});
        assert_eq!(pick_stream_url(&j).as_deref(), Some("https://z"));
        let j = json!({"status": 1, "play_url": "https://top/only.mp3"});
        assert_eq!(pick_stream_url(&j).as_deref(), Some("https://top/only.mp3"));
        assert_eq!(pick_stream_url(&json!({"status": 1, "data": {}})), None);
    }

    #[test]
    fn test_credential_serde_and_flags() {
        let cred: KgCredential = serde_json::from_str(
            r#"{"guid":"g","mid":"123","dfid":"4XUjox0nXV5804FwYR46y43n","token":"t","userid":"42","vipType":"6"}"#,
        )
        .unwrap();
        assert!(cred.has_device());
        assert!(cred.has_real_dfid());
        assert!(cred.is_logged_in());
        let json = serde_json::to_string(&cred).unwrap();
        assert!(json.contains("\"vipType\":\"6\""));
        let empty = KgCredential::default();
        assert!(!empty.has_device());
        assert!(!empty.has_real_dfid());
        assert!(!empty.is_logged_in());
        // 临时 dfid（24 位大写 hex）不算真实 dfid
        let mut temp = KgCredential {
            dfid: crypto::md5_upper("123dsh").chars().take(24).collect(),
            ..Default::default()
        };
        assert!(!temp.has_real_dfid());
        // 服务端注册返回的大写 hex 形态 dfid，靠显式标记识别
        temp.dfid_registered = true;
        assert!(temp.has_real_dfid());
    }
}
