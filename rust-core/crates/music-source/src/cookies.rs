//! 网页登录握手用的轻量 Cookie 容器
//!
//! crate 内 reqwest 未启用 cookies feature，扫码/跳转握手需要手动维护
//! Cookie：解析 `k=v; k=v` 请求头、按 RFC 6265 的 (domain, path, name) 三元组
//! 合并 Set-Cookie。删除只对同域同路径生效——ptlogin2 会在同一个响应里先给
//! `.graph.qq.com` 下发 `p_skey`，再用 `p_skey=; Domain=.qq.com` 清理别的域，
//! 只按 name 存会把刚拿到的 `p_skey` 一起抹掉，导致 authorize 被判未登录。

use reqwest::header::{HeaderMap, SET_COOKIE};

#[derive(Debug, Clone)]
struct Entry {
    name: String,
    value: String,
    /// 归一化后的域（去掉前导点、小写）；空串表示来源不带域，随任意请求发送
    domain: String,
    /// 归一化后的路径，缺省 `/`（即不限路径）
    path: String,
}

#[derive(Debug, Clone, Default)]
pub struct CookieJar {
    entries: Vec<Entry>,
}

fn norm_domain(raw: &str) -> String {
    raw.trim().trim_start_matches('.').to_ascii_lowercase()
}

fn norm_path(raw: &str) -> String {
    let p = raw.trim();
    if p.is_empty() {
        "/".to_string()
    } else if p.starts_with('/') {
        p.to_string()
    } else {
        format!("/{p}")
    }
}

/// 去掉 Domain 属性的 Cookie 是 host-only，与带 Domain 的同名 Cookie 是不同条目，
/// 因此不能互相覆盖或删除
fn key_matches(entry: &Entry, domain: &str, path: &str) -> bool {
    entry.domain == domain && entry.path == path
}

fn domain_allows(entry_domain: &str, host: &str) -> bool {
    if entry_domain.is_empty() {
        return true;
    }
    let host = host.to_ascii_lowercase();
    host == entry_domain || host.ends_with(&format!(".{entry_domain}"))
}

fn path_allows(entry_path: &str, req_path: &str) -> bool {
    if entry_path == "/" {
        return true;
    }
    let prefix = entry_path.trim_end_matches('/');
    let target = if req_path.is_empty() { "/" } else { req_path };
    target == prefix || target.starts_with(&format!("{prefix}/"))
}

/// `Expires=Thu, 01 Jan 1970 00:00:00 GMT` 之类的过去时间是删除指令；
/// 真实下发的过期时间不会早于 2000 年，所以只比年份
fn expires_is_past(raw: &str) -> bool {
    let text = raw.trim();
    let digits = |c: char| c.is_ascii_digit();
    text.split_whitespace()
        .flat_map(|tok| tok.split(|c| !digits(c)))
        .filter(|tok| tok.len() == 4)
        .filter_map(|tok| tok.parse::<u32>().ok())
        .any(|year| year < 2000)
}

impl CookieJar {
    pub fn new() -> Self {
        Self::default()
    }

    /// 解析 `a=1; b=2`；同名后者覆盖
    pub fn from_header(header: &str) -> Self {
        let mut jar = Self::new();
        jar.merge_header(header);
        jar
    }

    /// 把 `a=1; b=2` 合并进当前容器（同名覆盖）
    pub fn merge_header(&mut self, header: &str) {
        for part in header.split(';') {
            if let Some((k, v)) = part.split_once('=') {
                let k = k.trim();
                if !k.is_empty() {
                    self.set(k, v.trim());
                }
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|e| e.name == name && !e.value.is_empty())
            .or_else(|| self.entries.iter().find(|e| e.name == name))
            .map(|e| e.value.as_str())
    }

    pub fn get_non_empty(&self, name: &str) -> Option<&str> {
        self.get(name).filter(|v| !v.is_empty())
    }

    pub fn set(&mut self, name: &str, value: &str) {
        self.put(name, value, "", "/");
    }

    fn put(&mut self, name: &str, value: &str, domain: &str, path: &str) {
        if let Some(slot) = self
            .entries
            .iter_mut()
            .find(|e| e.name == name && key_matches(e, domain, path))
        {
            slot.value = value.to_string();
        } else {
            self.entries.push(Entry {
                name: name.to_string(),
                value: value.to_string(),
                domain: domain.to_string(),
                path: path.to_string(),
            });
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.entries.retain(|e| e.name != name);
    }

    /// 合并一条 Set-Cookie 头，按 (domain, path, name) 覆盖或删除
    pub fn apply_set_cookie(&mut self, header: &str) {
        let mut segments = header.split(';');
        let Some(first) = segments.next() else {
            return;
        };
        let Some((name, value)) = first.split_once('=') else {
            return;
        };
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let value = value.trim();
        let mut domain = String::new();
        let mut path = "/".to_string();
        let mut deleted = value.is_empty() || value.eq_ignore_ascii_case("deleted");
        for attr in segments {
            let Some((k, v)) = attr.split_once('=') else {
                continue;
            };
            let k = k.trim();
            if k.eq_ignore_ascii_case("domain") {
                domain = norm_domain(v);
            } else if k.eq_ignore_ascii_case("path") {
                path = norm_path(v);
            } else if k.eq_ignore_ascii_case("max-age") {
                let v = v.trim();
                if v == "0" || v.parse::<i64>().map(|n| n <= 0).unwrap_or(false) {
                    deleted = true;
                }
            } else if k.eq_ignore_ascii_case("expires") && expires_is_past(v) {
                deleted = true;
            }
        }
        if deleted {
            self.entries
                .retain(|e| !(e.name == name && key_matches(e, &domain, &path)));
        } else {
            self.put(name, value, &domain, &path);
        }
    }

    /// 合并响应里的全部 Set-Cookie
    pub fn apply_set_cookies(&mut self, headers: &HeaderMap) {
        for value in headers.get_all(SET_COOKIE).iter() {
            if let Ok(text) = value.to_str() {
                self.apply_set_cookie(text);
            }
        }
    }

    /// 近似 `CookieHeaders.merge(null, setCookieHeaders)`：空容器 + Set-Cookie 列表
    pub fn from_set_cookies<'a, I: IntoIterator<Item = &'a str>>(headers: I) -> Self {
        let mut jar = Self::new();
        for header in headers {
            jar.apply_set_cookie(header);
        }
        jar
    }

    pub fn is_empty(&self) -> bool {
        self.entries.iter().all(|e| e.value.is_empty())
    }

    pub fn to_header(&self) -> String {
        self.pick(None, None)
    }

    /// 只挑该主机真正会带的 Cookie（域后缀 + 路径前缀匹配），同名取域最具体的一条
    pub fn header_for(&self, host: &str, req_path: &str) -> String {
        self.pick(Some(host), Some(req_path))
    }

    fn pick(&self, host: Option<&str>, req_path: Option<&str>) -> String {
        // (name, value, 该条目的域长度)：同名取域最具体的一条
        let mut out: Vec<(String, String, usize)> = Vec::new();
        for e in &self.entries {
            if e.value.is_empty() {
                continue;
            }
            if let (Some(host), Some(path)) = (host, req_path) {
                if !domain_allows(&e.domain, host) || !path_allows(&e.path, path) {
                    continue;
                }
            }
            match out.iter_mut().find(|(n, _, _)| *n == e.name) {
                Some(slot) if e.domain.len() > slot.2 => {
                    slot.1 = e.value.clone();
                    slot.2 = e.domain.len();
                }
                Some(_) => {}
                None => out.push((e.name.clone(), e.value.clone(), e.domain.len())),
            }
        }
        out.into_iter()
            .map(|(k, v, _)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_and_format() {
        let jar = CookieJar::from_header(" a=1 ; b = 2; c=x=y; =skip; novalue ");
        assert_eq!(jar.get("a"), Some("1"));
        assert_eq!(jar.get("b"), Some("2"));
        assert_eq!(jar.get("c"), Some("x=y"));
        assert_eq!(jar.to_header(), "a=1; b=2; c=x=y");
    }

    #[test]
    fn test_duplicate_later_wins() {
        let jar = CookieJar::from_header("a=1; b=2; a=3");
        assert_eq!(jar.get("a"), Some("3"));
        assert_eq!(jar.to_header(), "a=3; b=2");
    }

    #[test]
    fn test_set_cookie_merge() {
        let mut jar = CookieJar::from_header("keep=1; old=2");
        jar.apply_set_cookie("new=3; Path=/; HttpOnly");
        jar.apply_set_cookie("old=deleted; Max-Age=0; Path=/");
        jar.apply_set_cookie("keep=; expires=Thu, 01 Jan 1970 00:00:00 GMT");
        jar.apply_set_cookie("flag=on; max-age=3600");
        jar.apply_set_cookie("zero=1; max-age=0");
        jar.apply_set_cookie("noequals");
        assert_eq!(jar.get("new"), Some("3"));
        assert_eq!(jar.get("old"), None);
        assert_eq!(jar.get("keep"), None);
        assert_eq!(jar.get("zero"), None);
        assert_eq!(jar.get("flag"), Some("on"));
        assert_eq!(jar.to_header(), "new=3; flag=on");
    }

    #[test]
    fn test_cross_domain_delete_keeps_value() {
        // ptlogin2 的真实序列：先下发 graph 域 p_skey，再删 .qq.com 域同名 cookie
        let mut jar = CookieJar::new();
        jar.apply_set_cookie("p_skey=GRAPHLONGVALUE; Domain=.graph.qq.com; Path=/");
        jar.apply_set_cookie("p_skey=; expires=Thu, 01 Jan 1970 00:00:00 GMT; domain=.qq.com; path=/");
        assert_eq!(jar.get_non_empty("p_skey"), Some("GRAPHLONGVALUE"));
        assert_eq!(jar.header_for("graph.qq.com", "/oauth2.0/authorize"), "p_skey=GRAPHLONGVALUE");
        assert_eq!(jar.header_for("y.qq.com", "/"), "");
    }

    #[test]
    fn test_same_domain_delete_removes_only_that_scope() {
        let mut jar = CookieJar::new();
        jar.apply_set_cookie("skey=QQCOM; Domain=.qq.com; Path=/");
        jar.apply_set_cookie("skey=GRAPH; Domain=.graph.qq.com; Path=/");
        jar.apply_set_cookie("skey=; Expires=Wed, 21 Oct 2015 07:28:00 GMT; Domain=.qq.com; Path=/");
        assert_eq!(jar.get_non_empty("skey"), Some("GRAPH"));
        assert_eq!(jar.header_for("graph.qq.com", "/x"), "skey=GRAPH");
        assert_eq!(jar.header_for("qq.com", "/x"), "");
    }

    #[test]
    fn test_header_for_respects_path_and_host_only() {
        let mut jar = CookieJar::new();
        jar.apply_set_cookie("root=r; Path=/");
        jar.apply_set_cookie("portal=p; Path=/portal; Domain=y.qq.com");
        jar.set("manual", "m");
        assert_eq!(jar.header_for("y.qq.com", "/portal/wx_redirect.html"), "root=r; portal=p; manual=m");
        assert_eq!(jar.header_for("y.qq.com", "/"), "root=r; manual=m");
        assert_eq!(jar.header_for("x.qq.com", "/"), "root=r; manual=m");
    }
}
