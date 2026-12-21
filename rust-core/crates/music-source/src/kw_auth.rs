//! 酷我音乐登录态与校验
//!
//! 酷我网页端没有独立的用户信息接口，登录态通过带 Cookie 请求首页并从
//! SSR 的 `window.__NUXT__` 中解析 userInfo 判定：
//! `sid == websid && !sid.is_empty() && !userid.is_empty()` 即视为已登录。
//! 网页取链需要首页下发的 `Hm_Iuvt_*` Cookie 与据此计算的 `Secret` 请求头。

use common::{Error, Result};
use rand::Rng;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const KW_UA_WEB: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KwCredential {
    #[serde(default)]
    pub userid: String,
    #[serde(default)]
    pub websid: String,
    #[serde(default)]
    pub t3kwid: String,
    #[serde(default)]
    pub t3: String,
    #[serde(default)]
    pub uname3: String,
    #[serde(default)]
    pub pic3: String,
    #[serde(default)]
    pub cookie: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub validated_at: i64,
}

impl KwCredential {
    pub fn is_complete(&self) -> bool {
        !self.userid.trim().is_empty() && !self.websid.trim().is_empty()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KwLoginInfo {
    pub userid: String,
    pub nickname: String,
    pub avatar: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KwValidateResult {
    pub credential: KwCredential,
    pub info: KwLoginInfo,
}

#[derive(Debug, Clone, Default)]
pub struct KwSsrUserInfo {
    pub logintype: String,
    pub pic3: String,
    pub sid: String,
    pub t3: String,
    pub t3kwid: String,
    pub uname3: String,
    pub userid: String,
    pub username: String,
    pub websid: String,
}

impl KwSsrUserInfo {
    pub fn is_logged_in(&self) -> bool {
        !self.sid.is_empty() && self.sid == self.websid && !self.userid.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct KwHmCookie {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct KwHomeResponse {
    pub hm: Option<KwHmCookie>,
    pub user_info: Option<KwSsrUserInfo>,
}

static CREDENTIAL: OnceLock<RwLock<Option<KwCredential>>> = OnceLock::new();

fn credential_lock() -> &'static RwLock<Option<KwCredential>> {
    CREDENTIAL.get_or_init(|| RwLock::new(None))
}

pub fn get_stored_credential() -> Option<KwCredential> {
    credential_lock().read().ok().and_then(|g| g.clone())
}

pub fn set_stored_credential(cred: Option<KwCredential>) {
    if let Ok(mut guard) = credential_lock().write() {
        *guard = cred;
    }
}

pub fn clear_stored_credential() {
    set_stored_credential(None);
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

struct HmCacheEntry {
    key: String,
    hm: KwHmCookie,
    fetched_at: Instant,
}

const HM_TTL_SECS: u64 = 20 * 60;
static HM_CACHE: OnceLock<RwLock<Option<HmCacheEntry>>> = OnceLock::new();

fn hm_lock() -> &'static RwLock<Option<HmCacheEntry>> {
    HM_CACHE.get_or_init(|| RwLock::new(None))
}

pub fn get_hm_cache(key: &str) -> Option<KwHmCookie> {
    let guard = hm_lock().read().ok()?;
    let entry = guard.as_ref()?;
    if entry.key == key && entry.fetched_at.elapsed() < Duration::from_secs(HM_TTL_SECS) {
        Some(entry.hm.clone())
    } else {
        None
    }
}

pub fn store_hm_cache(key: &str, hm: &KwHmCookie) {
    if let Ok(mut guard) = hm_lock().write() {
        *guard = Some(HmCacheEntry {
            key: key.to_string(),
            hm: hm.clone(),
            fetched_at: Instant::now(),
        });
    }
}

pub fn invalidate_hm_cache() {
    if let Ok(mut guard) = hm_lock().write() {
        *guard = None;
    }
}

/// 解析从浏览器复制来的酷我 Cookie
pub fn parse_cookie(cookie: &str) -> Result<KwCredential> {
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
    let userid = pick(&["userid"]);
    let websid = pick(&["websid"]);
    if userid.is_empty() && pick(&["t3kwid"]).is_empty() {
        return Err(Error::MusicSource("Cookie 中缺少 userid".to_string()));
    }
    if websid.is_empty() {
        return Err(Error::MusicSource("Cookie 中缺少 websid".to_string()));
    }
    let userid = if userid.is_empty() { pick(&["t3kwid"]) } else { userid };
    let t3kwid = {
        let v = pick(&["t3kwid"]);
        if v.is_empty() { userid.clone() } else { v }
    };
    Ok(KwCredential {
        userid,
        websid,
        t3kwid,
        t3: pick(&["t3"]),
        uname3: pick(&["uname3"]),
        pic3: pick(&["pic3"]),
        cookie: cookie.trim().to_string(),
        created_at: now_secs(),
        validated_at: 0,
    })
}

/// 基础 Cookie 头（不含 Hm_Iuvt_*）
pub fn cookie_header_for(cred: &KwCredential) -> String {
    let mut parts = Vec::new();
    for (k, v) in [
        ("userid", &cred.userid),
        ("websid", &cred.websid),
        ("t3kwid", &cred.t3kwid),
        ("t3", &cred.t3),
        ("uname3", &cred.uname3),
        ("pic3", &cred.pic3),
    ] {
        let v = v.trim();
        if !v.is_empty() {
            parts.push(format!("{k}={v}"));
        }
    }
    parts.join("; ")
}

pub fn cookie_with_hm(cred: Option<&KwCredential>, hm: &KwHmCookie) -> String {
    let mut parts = Vec::new();
    if let Some(c) = cred {
        let base = cookie_header_for(c);
        if !base.is_empty() {
            parts.push(base);
        }
    }
    parts.push(format!("{}={}", hm.name, hm.value));
    parts.join("; ")
}

/// 带 Cookie 访问酷我首页，提取 Hm_Iuvt_* Cookie 与 SSR userInfo
pub async fn fetch_home(client: &Client, cookie: Option<&str>) -> Result<KwHomeResponse> {
    let mut req = client
        .get("https://www.kuwo.cn/")
        .timeout(Duration::from_secs(12))
        .header("User-Agent", KW_UA_WEB);
    if let Some(c) = cookie {
        if !c.is_empty() {
            let value = reqwest::header::HeaderValue::from_bytes(c.as_bytes())
                .map_err(|e| Error::MusicSource(format!("Cookie 头非法: {e}")))?;
            req = req.header(reqwest::header::COOKIE, value);
        }
    }
    let resp = req
        .send()
        .await
        .map_err(|e| Error::MusicSource(format!("请求酷我首页失败: {e}")))?;
    if !resp.status().is_success() {
        return Err(Error::MusicSource(format!(
            "酷我首页返回 HTTP {}",
            resp.status().as_u16()
        )));
    }
    let mut hm = None;
    for v in resp.headers().get_all(reqwest::header::SET_COOKIE).iter() {
        if let Ok(s) = v.to_str() {
            let first = s.split(';').next().unwrap_or("");
            if let Some((name, value)) = first.split_once('=') {
                let name = name.trim();
                let value = value.trim();
                if name.starts_with("Hm_Iuvt_") && !value.is_empty() {
                    hm = Some(KwHmCookie {
                        name: name.to_string(),
                        value: value.to_string(),
                    });
                    break;
                }
            }
        }
    }
    let html = resp.text().await.unwrap_or_default();
    let user_info = parse_nuxt_user_info(&html);
    Ok(KwHomeResponse { hm, user_info })
}

/// 获取 Hm_Iuvt_*（带 20 分钟内存缓存；key 按账号区分）
pub async fn get_hm_cookie(client: &Client, cred: Option<&KwCredential>) -> Result<KwHmCookie> {
    let key = cred.map(|c| c.userid.as_str()).unwrap_or("");
    if let Some(hm) = get_hm_cache(key) {
        return Ok(hm);
    }
    let header = cred.map(cookie_header_for);
    let home = fetch_home(client, header.as_deref()).await?;
    match home.hm {
        Some(hm) => {
            store_hm_cache(key, &hm);
            Ok(hm)
        }
        None => Err(Error::MusicSource("获取酷我 Hm Cookie 失败".to_string())),
    }
}

pub async fn validate_and_refresh(
    client: &Client,
    cred: &KwCredential,
) -> Result<KwValidateResult> {
    if !cred.is_complete() {
        return Err(Error::MusicSource("酷我音乐凭据不完整".to_string()));
    }
    let header = cookie_header_for(cred);
    let home = fetch_home(client, Some(&header)).await?;
    if let Some(hm) = &home.hm {
        store_hm_cache(&cred.userid, hm);
    }
    let Some(info) = home.user_info else {
        return Err(Error::MusicSource(
            "酷我音乐登录校验失败：未能在首页解析用户信息".to_string(),
        ));
    };
    if !info.is_logged_in() {
        clear_stored_credential();
        return Err(Error::MusicSource(
            "酷我音乐登录已失效，请重新导入 Cookie".to_string(),
        ));
    }
    let mut next = cred.clone();
    if !info.userid.is_empty() {
        next.userid = info.userid.clone();
    }
    if !info.t3kwid.is_empty() {
        next.t3kwid = info.t3kwid.clone();
    }
    if !info.t3.is_empty() {
        next.t3 = info.t3.clone();
    }
    if !info.uname3.is_empty() {
        next.uname3 = info.uname3.clone();
    }
    if !info.pic3.is_empty() {
        next.pic3 = info.pic3.clone();
    }
    if !info.websid.is_empty() {
        next.websid = info.websid.clone();
    }
    if next.created_at == 0 {
        next.created_at = now_secs();
    }
    next.validated_at = now_secs();
    set_stored_credential(Some(next.clone()));
    Ok(KwValidateResult {
        info: KwLoginInfo {
            userid: next.userid.clone(),
            nickname: next.uname3.clone(),
            avatar: next.pic3.clone(),
        },
        credential: next,
    })
}

// ---------------------------------------------------------------------------
// 网页版 Secret 计算（v8 double 语义）
// ---------------------------------------------------------------------------

/// 与 JS Number.prototype.toString 一致的 f64 -> 字符串（最短往返数字 + ECMAScript 排版）
pub fn js_number_to_string(x: f64) -> String {
    if x == 0.0 {
        return "0".to_string();
    }
    if x.is_nan() {
        return "NaN".to_string();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    let neg = x < 0.0;
    let ax = x.abs();
    let sci = format!("{:e}", ax);
    let (mant, exp_str) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let exp: i32 = exp_str.parse().unwrap_or(0);
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp + 1;
    let mut out = if k <= n && n <= 21 {
        let mut s = digits.clone();
        s.push_str(&"0".repeat((n - k) as usize));
        s
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{}", "0".repeat((-n) as usize), digits)
    } else {
        let m = if k == 1 {
            digits.clone()
        } else {
            format!("{}.{}", &digits[..1], &digits[1..])
        };
        let e = n - 1;
        if e >= 0 {
            format!("{m}e+{e}")
        } else {
            format!("{m}e{e}")
        }
    };
    if neg {
        out.insert(0, '-');
    }
    out
}

/// JS parseInt(s)（十进制）：跳过前导空白/符号，取连续数字前缀，正确舍入为 f64
fn js_parse_int(s: &str) -> f64 {
    let s = s.trim_start();
    let (neg, rest) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return f64::NAN;
    }
    let v: f64 = digits.parse().unwrap_or(f64::NAN);
    if neg {
        -v
    } else {
        v
    }
}

/// JS Number(s)：完整数字串解析（含指数形式）
fn js_string_to_number(s: &str) -> f64 {
    let t = s.trim();
    if t.is_empty() {
        return 0.0;
    }
    if let Ok(v) = t.parse::<f64>() {
        return v;
    }
    let fixed = t.replace("e+", "e").replace("E+", "e");
    fixed.parse::<f64>().unwrap_or(f64::NAN)
}

/// 给定随机尾数 d（0..1e8）计算 Secret；算法复刻酷我网页 LCG 混淆：
/// 中间 `n` 的十进制规约在 JS 中依赖 double 的正确舍入与 Number::toString 输出，
/// 这里用 f64 + js_number_to_string 精确模拟。
pub fn compute_secret_with_nonce(t: &str, e: &str, d: u32) -> Option<String> {
    if e.is_empty() || t.is_empty() {
        return None;
    }
    let mut n: String = String::new();
    let mut e_len = 0usize;
    for unit in e.encode_utf16() {
        n.push_str(&unit.to_string());
        e_len += 1;
    }
    let len = n.len();
    let o = len / 5;
    let nb = n.as_bytes();
    let digit = |idx: usize| -> Option<char> { nb.get(idx).map(|b| *b as char) };
    let r_str: String = [o, 2 * o, 3 * o, 4 * o, 5 * o]
        .iter()
        .filter_map(|&idx| digit(idx))
        .collect();
    let r = r_str.parse::<i64>().ok()?;
    if r < 2 {
        return None;
    }
    // 注意：c 取 cookie 名长度 e.length，而非数字串长度
    let c = (e_len + 1) / 2;

    n.push_str(&d.to_string());
    let mut guard = 0;
    while n.len() > 10 && guard < 64 {
        let a = js_parse_int(&n[..10]);
        let b = js_parse_int(&n[10..]);
        n = js_number_to_string(a + b);
        guard += 1;
    }
    if guard >= 64 {
        return None;
    }

    let n0 = js_string_to_number(&n);
    let r_f = r as f64;
    let l_f = 2147483647.0f64;
    let mut nv = ((r_f * n0 + c as f64) % l_f).trunc();
    let mut out = String::new();
    for unit in t.encode_utf16() {
        let f = (unit as u32) ^ ((nv / l_f * 255.0).floor() as u32);
        out.push_str(&format!("{:02x}", f));
        nv = ((r_f * nv + c as f64) % l_f).trunc();
    }
    out.push_str(&format!("{:08x}", d));
    Some(out)
}

pub fn compute_secret(t: &str, e: &str) -> Option<String> {
    let d: u32 = rand::thread_rng().gen_range(0..100_000_000u32);
    compute_secret_with_nonce(t, e, d)
}

// ---------------------------------------------------------------------------
// window.__NUXT__ 解析
// ---------------------------------------------------------------------------

const NUXT_MARKER: &str = "window.__NUXT__=(";

fn skip_string(bytes: &[u8], mut i: usize, quote: u8) -> usize {
    i += 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i += 2;
            continue;
        }
        if b == quote {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

/// 从 bytes[start]（'{'）开始扫描到配对的 '}' 之后，返回结束位置
fn scan_balanced(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'{') {
        return None;
    }
    let mut depth = 0usize;
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'"' | b'\'' | b'`' => {
                i = skip_string(bytes, i, b);
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// 找到 open_idx 处 '(' 对应的 ')' 并返回括号内部切片
fn find_call_args(s: &str, open_idx: usize) -> Option<&str> {
    let b = s.as_bytes();
    if b.get(open_idx) != Some(&b'(') {
        return None;
    }
    let mut depth = 0i32;
    let mut i = open_idx;
    while i < b.len() {
        let c = b[i];
        match c {
            b'"' | b'\'' | b'`' => {
                i = skip_string(b, i, c);
                continue;
            }
            b'(' | b'{' | b'[' => depth += 1,
            b')' | b'}' | b']' => {
                depth -= 1;
                if depth == 0 && c == b')' {
                    return Some(&s[open_idx + 1..i]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// 顶层逗号分割（跳过字符串与嵌套括号）
fn split_top_level(s: &str, sep: u8) -> Vec<String> {
    let b = s.as_bytes();
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        match c {
            b'"' | b'\'' | b'`' => {
                let end = skip_string(b, i, c);
                cur.push_str(&s[i..end]);
                i = end;
                continue;
            }
            b'(' | b'{' | b'[' => depth += 1,
            b')' | b'}' | b']' => depth -= 1,
            _ if c == sep && depth == 0 => {
                parts.push(cur.trim().to_string());
                cur.clear();
                i += 1;
                continue;
            }
            _ => {}
        }
        let ch = s[i..].chars().next().unwrap();
        cur.push(ch);
        i += ch.len_utf8();
    }
    parts.push(cur.trim().to_string());
    parts
}

fn decode_js_string(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    if bytes.len() < 2 {
        return None;
    }
    let q = bytes[0];
    if q != b'"' && q != b'\'' {
        return None;
    }
    if bytes[bytes.len() - 1] != q {
        return None;
    }
    let inner = &raw[1..raw.len() - 1];
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(esc) = chars.next() else {
            break;
        };
        match esc {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'b' => out.push('\u{0008}'),
            'f' => out.push('\u{000c}'),
            'v' => out.push('\u{000b}'),
            '0' => out.push('\0'),
            'x' => {
                let hex: String = chars.by_ref().take(2).collect();
                if let Ok(v) = u32::from_str_radix(&hex, 16) {
                    if let Some(ch) = char::from_u32(v) {
                        out.push(ch);
                    }
                }
            }
            'u' => {
                let hex: String = chars.by_ref().take(4).collect();
                if let Ok(v) = u32::from_str_radix(&hex, 16) {
                    if (0xD800..=0xDBFF).contains(&v) {
                        let mut clone = chars.clone();
                        if clone.next() == Some('\\') && clone.next() == Some('u') {
                            let low_hex: String = clone.by_ref().take(4).collect();
                            if let Ok(low) = u32::from_str_radix(&low_hex, 16) {
                                if (0xDC00..=0xDFFF).contains(&low) {
                                    let cp = 0x10000 + ((v - 0xD800) << 10) + (low - 0xDC00);
                                    if let Some(ch) = char::from_u32(cp) {
                                        out.push(ch);
                                        chars = clone;
                                        continue;
                                    }
                                }
                            }
                        }
                        out.push('\u{FFFD}');
                    } else if let Some(ch) = char::from_u32(v) {
                        out.push(ch);
                    }
                }
            }
            other => out.push(other),
        }
    }
    Some(out)
}

fn resolve_js_value(raw: &str, vars: &HashMap<String, String>, depth: u8) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    if raw.starts_with('"') || raw.starts_with('\'') {
        return decode_js_string(raw).unwrap_or_default();
    }
    if raw == "void 0" || raw == "null" || raw == "undefined" {
        return String::new();
    }
    if let Some(arg) = vars.get(raw) {
        if depth < 4 {
            return resolve_js_value(arg, vars, depth + 1);
        }
    }
    raw.to_string()
}

/// 从酷我首页 SSR HTML 中解析 `window.__NUXT__` 内嵌的 userInfo
pub fn parse_nuxt_user_info(html: &str) -> Option<KwSsrUserInfo> {
    let start = html.find(NUXT_MARKER)?;
    let bytes = html.as_bytes();
    let mut i = start + NUXT_MARKER.len();
    if !html[i..].starts_with("function(") {
        return None;
    }
    i += "function(".len();
    let p_end = html[i..].find(')')? + i;
    let params: Vec<String> = html[i..p_end]
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let ret_rel = html[p_end..].find("return {")?;
    let obj_start = p_end + ret_rel + "return ".len();
    let obj_end = scan_balanced(bytes, obj_start)?;
    let obj_text = &html[obj_start..obj_end];

    let mut vars: HashMap<String, String> = HashMap::new();
    // 函数体闭合 '}' 紧跟在 return 对象之后，再之后才是调用实参 '('
    let call_idx = if bytes.get(obj_end) == Some(&b'}') {
        obj_end + 1
    } else {
        obj_end
    };
    if bytes.get(call_idx) == Some(&b'(') {
        if let Some(args_text) = find_call_args(html, call_idx) {
            let args = split_top_level(args_text, b',');
            for (idx, p) in params.iter().enumerate() {
                if let Some(a) = args.get(idx) {
                    vars.insert(p.clone(), a.clone());
                }
            }
        }
    }

    let outer_idx = obj_text.find("userInfo:{ip:")?;
    let search_from = outer_idx + "userInfo:{".len();
    let inner_rel = obj_text[search_from..].find("userInfo:{")? + search_from;
    let inner_start = inner_rel + "userInfo:".len();
    let inner_end = scan_balanced(obj_text.as_bytes(), inner_start)?;
    if inner_end <= inner_start + 1 {
        return None;
    }
    let inner = &obj_text[inner_start + 1..inner_end - 1];

    let mut fields: HashMap<String, String> = HashMap::new();
    for part in split_top_level(inner, b',') {
        let Some(colon) = part.find(':') else {
            continue;
        };
        let key_raw = part[..colon].trim();
        let key = if key_raw.starts_with('"') || key_raw.starts_with('\'') {
            decode_js_string(key_raw).unwrap_or_default()
        } else {
            key_raw.to_string()
        };
        let val_raw = part[colon + 1..].trim();
        fields.insert(key, resolve_js_value(val_raw, &vars, 0));
    }
    let get = |k: &str| fields.get(k).cloned().unwrap_or_default();
    Some(KwSsrUserInfo {
        logintype: get("logintype"),
        pic3: get("pic3"),
        sid: get("sid"),
        t3: get("t3"),
        t3kwid: get("t3kwid"),
        uname3: get("uname3"),
        userid: get("userid"),
        username: get("username"),
        websid: get("websid"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HM_NAME: &str = "Hm_Iuvt_cdb524f42f23cer9b268564v7y735ewrq2324";

    #[test]
    fn test_parse_cookie() {
        let raw = "userid=585068615; websid=926011383; t3kwid=585068615; t3=qq; uname3=我一生的小公主; pic3=http://img.example.com/a.jpg; Hm_Iuvt_cdb524f42f23cer9b268564v7y735ewrq2324=abc==";
        let cred = parse_cookie(raw).unwrap();
        assert_eq!(cred.userid, "585068615");
        assert_eq!(cred.websid, "926011383");
        assert_eq!(cred.t3kwid, "585068615");
        assert_eq!(cred.t3, "qq");
        assert_eq!(cred.uname3, "我一生的小公主");
        assert_eq!(cred.pic3, "http://img.example.com/a.jpg");
        assert!(cred.is_complete());
        let header = cookie_header_for(&cred);
        assert!(header.contains("userid=585068615"));
        assert!(header.contains("uname3=我一生的小公主"));
        assert!(!header.contains("Hm_Iuvt_"));

        assert!(parse_cookie("foo=bar").is_err());
        assert!(parse_cookie("userid=1").is_err());
        assert!(parse_cookie("websid=2").is_err());
        // 仅 t3kwid 时回退 userid
        let cred2 = parse_cookie("t3kwid=9; websid=8").unwrap();
        assert_eq!(cred2.userid, "9");
    }

    #[test]
    fn test_compute_secret_vectors() {
        let e = HM_NAME;
        assert_eq!(
            compute_secret_with_nonce("abc123XYZ_-testvalue", e, 12345678).as_deref(),
            Some("4232e89323143072847a8de52ec9c55b69a384b200bc614e")
        );
        assert_eq!(
            compute_secret_with_nonce("A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6", e, 12345678).as_deref(),
            Some("6261e99052140c1f9b10c6a70c8dd91541f69be77ccbf03544b315adc9b315ba00bc614e")
        );
        let cases: &[(&str, &str, u32, &str)] = &[
            ("jfF6f8C9EDisCBVLT1D4egxx", "Hm_Iuvt_cdb524f42f23cer9b268564v7y735ewrq2324", 98127629, "4936cd94771f2b129b61c9e208f8e7615cfeb5e3529de47f05d94f0d"),
            ("d1vBISKK8yxMx3TmLfxCRgxx", "Hm_Iuvt_cdb524f42f23cer9b268564v7y735ewrq2324", 62337738, "4761fde058742360e65cd8dc3389e54044a98994659de47f03b732ca"),
            ("YXQNIrujSN8l0zhePKqmxgxx", "Hm_Iuvt_cdb524f42f23cer9b268564v7y735ewrq2324", 9791737, "7a1ef3aa3d0b013b9644f4a633a570777e18573674e798db009568f9"),
            ("gojj6JdyCFpxUGWkfOkjDgxx", "Hm_Iuvt_abcdefghijklmnopqrstuvwxyz0123456789", 69627096, "a0ce35715b396fe9d6edb1be59c5d2281f05ea86f8c1f41c04266cd8"),
            ("wgtLJxlfPbeiExfaElxxRAxx", "Hm_Iuvt_abcdefghijklmnopqrstuvwxyz0123456789", 59861018, "b0c62b57270b67f6c5c9a4af49fae3223c26f994eee7f41c0391681a"),
            ("Fre0i0xBFOJpYz2xv25ifwxx", "Hm_Iuvt_abcdefghijklmnopqrstuvwxyz0123456789", 92715844, "81d33a2b044373d2d3e48bb655f8b73b0f78b485dad1f41c0586bb44"),
            ("i4V75ASy0xLbPzziWxWuvgxx", "Hm_Iuvt_0123456789abcdefghijklmnopqrstuvwxyz", 12071340, "55ae0fa60df453190a6329876dbac7182c0d8a303aeca96c00b831ac"),
            ("xEBTfONW7eStezgMXSrcJgxx", "Hm_Iuvt_0123456789abcdefghijklmnopqrstuvwxyz", 1885640, "44df1bc55efa4e370d7e369158bada3c2326af2606eca96c001cc5c8"),
            ("YspQzRyBxFbKxZ4o6rkdWwxx", "Hm_Iuvt_0123456789abcdefghijklmnopqrstuvwxyz", 41249709, "65e929c042e77922425d07ae459a891e4d07b6211bfca96c02756bad"),
        ];
        for (t, e, d, expected) in cases {
            assert_eq!(
                compute_secret_with_nonce(t, e, *d).as_deref(),
                Some(*expected),
                "secret mismatch for t={t} e={e} d={d}"
            );
        }
        assert!(compute_secret_with_nonce("", HM_NAME, 1).is_none());
        assert!(compute_secret_with_nonce("abc", "", 1).is_none());
    }

    #[test]
    fn test_js_number_to_string() {
        assert_eq!(js_number_to_string(0.0), "0");
        assert_eq!(js_number_to_string(100.0), "100");
        assert_eq!(js_number_to_string(123.45), "123.45");
        assert_eq!(js_number_to_string(0.0001), "0.0001");
        assert_eq!(js_number_to_string(0.000001), "0.000001");
        assert_eq!(js_number_to_string(1e-7), "1e-7");
        assert_eq!(js_number_to_string(1e21), "1e+21");
        assert_eq!(js_number_to_string(1.7118116959910099e102), "1.7118116959910099e+102");
        assert_eq!(js_number_to_string(59910100.0), "59910100");
        // 与 JS Number(x).toString() 抽样对照
        assert_eq!(js_number_to_string(1.5), "1.5");
        assert_eq!(js_number_to_string(-42.0), "-42");
        assert_eq!(js_number_to_string(1.234e20), "123400000000000000000");
    }

    #[test]
    fn test_parse_nuxt_user_info() {
        let html = r#"<!doctype html><html><body><script>window.__NUXT__=(function(a,b,c,d,e,f,g,h,i){return {layout:"default",data:[{userInfo:{ip:"www.kuwo.cn",userInfo:{logintype:i,pic3:g,sid:f,t3:"qq",t3kwid:h,uname3:e,userid:h,username:i,websid:f},vip:!0}}],state:{a:1}}}(0,"1",2,3,"我一生的小公主",4,"http://pic.example.com/1.jpg",5,""));</script></body></html>"#;
        let info = parse_nuxt_user_info(html).unwrap();
        assert_eq!(info.sid, "4");
        assert_eq!(info.websid, "4");
        assert_eq!(info.userid, "5");
        assert_eq!(info.t3kwid, "5");
        assert_eq!(info.uname3, "我一生的小公主");
        assert_eq!(info.pic3, "http://pic.example.com/1.jpg");
        assert_eq!(info.username, "");
        assert_eq!(info.t3, "qq");
        assert!(info.is_logged_in());

        // 匿名：sid/websid/userid 均为空
        let anon = r#"<script>window.__NUXT__=(function(a,b){return {data:[{userInfo:{ip:"www.kuwo.cn",userInfo:{logintype:a,pic3:"",sid:a,t3:"",t3kwid:b,uname3:"",userid:b,username:a,websid:a}}}]}}(void 0,""));</script>"#;
        let info2 = parse_nuxt_user_info(anon).unwrap();
        assert!(!info2.is_logged_in());
        assert_eq!(info2.sid, "");

        // 含 \u 转义与嵌套字面量
        let escaped = r#"<script>window.__NUXT__=(function(a){return {userInfo:{ip:"www.kuwo.cn",userInfo:{logintype:"",pic3:"http:\/\/p\/a.jpg",sid:"77",t3:"qq",t3kwid:"88",uname3:"\u6211\u4e00\u751f",userid:"88",username:"",websid:"77"}},x:[1,2,3]}}(0));</script>"#;
        let info3 = parse_nuxt_user_info(escaped).unwrap();
        assert_eq!(info3.sid, "77");
        assert_eq!(info3.uname3, "我一生");
        assert_eq!(info3.pic3, "http://p/a.jpg");
        assert!(info3.is_logged_in());

        assert!(parse_nuxt_user_info("<html>no nuxt</html>").is_none());
    }

    #[test]
    fn test_credential_serde() {
        let cred = parse_cookie("userid=1; websid=2; t3kwid=1; t3=qq").unwrap();
        let json = serde_json::to_string(&cred).unwrap();
        assert!(json.contains("\"websid\":\"2\""));
        assert!(json.contains("\"validatedAt\":0"));
        let back: KwCredential = serde_json::from_str(&json).unwrap();
        assert_eq!(back.userid, "1");
    }
}
