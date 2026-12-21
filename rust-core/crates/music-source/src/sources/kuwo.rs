use crate::{MusicSourceProvider, kw_auth, utils};
use common::{Error, LyricInfo, MusicInfo, MusicQuality, MusicSource, Result};
use rand::Rng;
use reqwest::Client;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn json_code(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s
            .trim()
            .parse::<i64>()
            .ok()
            .or_else(|| s.trim().parse::<f64>().ok().map(|f| f as i64)),
        _ => None,
    }
}

pub struct KuwoSource {
    client: Arc<Client>,
    base_url: String,
}

impl KuwoSource {
    pub fn new(client: Arc<Client>) -> Self {
        Self {
            client,
            base_url: "https://www.kuwo.cn".to_string(),
        }
    }
}

#[async_trait::async_trait]
impl MusicSourceProvider for KuwoSource {
    fn name(&self) -> &str {
        "酷我音乐"
    }

    fn source_id(&self) -> MusicSource {
        MusicSource::Kw
    }

    async fn search(
        &self,
        keyword: &str,
        page: u32,
        limit: u32,
    ) -> Result<Vec<MusicInfo>> {
        // 与上游 kw/musicSearch.js 同一免签名接口（www 站搜索接口需要 kw_token，宿主机上被拒绝）
        let url = "https://search.kuwo.cn/r.s";
        let pn = page.saturating_sub(1).to_string();
        let rn = limit.to_string();
        let resp = self
            .client
            .get(url)
            .query(&[
                ("client", "kt"),
                ("all", keyword),
                ("pn", pn.as_str()),
                ("rn", rn.as_str()),
                ("uid", "794762570"),
                ("ver", "kwplayer_ar_9.2.2.1"),
                ("vipver", "1"),
                ("show_copyright_off", "1"),
                ("newver", "1"),
                ("ft", "music"),
                ("cluster", "0"),
                ("strategy", "2012"),
                ("encoding", "utf8"),
                ("rformat", "json"),
                ("vermerge", "1"),
                ("mobi", "1"),
                ("issubtitle", "1"),
            ])
            .send()
            .await?;

        let json: Value = resp.json().await?;
        let list = json
            .get("abslist")
            .and_then(|l| l.as_array())
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        Ok(list.iter().filter_map(Self::parse_music_info).collect())
    }

    async fn get_music_url(
        &self,
        music_info: &MusicInfo,
        quality: MusicQuality,
    ) -> Result<String> {
        let rid = music_info
            .id
            .trim()
            .trim_start_matches("MUSIC_")
            .to_string();
        if rid.is_empty() {
            return Err(Error::MusicSource("无效的酷我歌曲 ID".to_string()));
        }
        // 1. 车载移动接口（免 Cookie，短超时；部分网络有区域限制）
        let mobile_err = match self.get_url_mobile(&rid, quality).await {
            Ok(url) => return Ok(url),
            Err(e) => format!("车载接口: {e}"),
        };
        // 2. 网页 playUrl（Hm Cookie + Secret，已登录时带账号 Cookie）
        match self.get_url_web(&rid, quality).await {
            Ok(url) => Ok(url),
            Err(e) => Err(Error::MusicSource(format!(
                "酷我取链失败：{mobile_err}；网页接口: {e}"
            ))),
        }
    }

    async fn get_lyric(&self, music_info: &MusicInfo) -> Result<LyricInfo> {
        // 上游 1.9.0：mlyric.kuwo.cn 二进制链路（tp=content 头 + inflate + lrcx XOR），
        // 解析/逐字重排见 crate::kw_lyric
        let url = format!(
            "https://mlyric.kuwo.cn/mobi.s?f=web&type=lyric&lrcx=1&rid={}&encode=utf8",
            music_info.id
        );
        let resp = self.client.get(&url).send().await?;
        if !resp.status().is_success() {
            return Err(Error::Lyric("Get lyric failed".to_string()));
        }
        let bytes = resp.bytes().await?;
        let lrc_text = crate::kw_lyric::decode_lyric(&bytes, true)?;
        crate::kw_lyric::get_lyric_info(&lrc_text)
    }

    async fn get_pic_url(&self, music_info: &MusicInfo) -> Result<String> {
        // 与上游 kw/pic.js 同一接口，返回图片直链
        let resp = self
            .client
            .get("https://artistpicserver.kuwo.cn/pic.web")
            .query(&[
                ("corp", "kuwo"),
                ("type", "rid_pic"),
                ("pictype", "500"),
                ("size", "500"),
                ("rid", music_info.id.as_str()),
            ])
            .send()
            .await?;
        let text = resp.text().await?;
        let url = text.trim();
        if url.starts_with("http") {
            Ok(url.to_string())
        } else {
            Err(Error::MusicSource("Failed to get pic url".to_string()))
        }
    }

    async fn check_available(&self) -> Result<bool> {
        match self.client.get(&self.base_url).send().await {
            Ok(resp) => Ok(resp.status().is_success()),
            Err(_) => Ok(false),
        }
    }
}

impl KuwoSource {
    /// 车载移动接口（kuwo-cli 同口径，免 Cookie，5s 超时）
    async fn get_url_mobile(
        &self,
        rid: &str,
        quality: MusicQuality,
    ) -> std::result::Result<String, String> {
        let br = match quality {
            MusicQuality::Lq | MusicQuality::Mq => "128kmp3",
            MusicQuality::Hq => "320kmp3",
            MusicQuality::Sq => "flac",
            MusicQuality::Hires => "2000kflac",
        };
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let rand_suffix: u32 = rand::thread_rng().gen_range(0..1_000_000);
        let user = format!("C_APK_guanwang_{nanos}{rand_suffix}");
        let resp = self
            .client
            .get("https://mobi.kuwo.cn/mobi.s")
            .timeout(Duration::from_secs(5))
            .header("User-Agent", "okhttp/3.10.0")
            .query(&[
                ("f", "web"),
                ("source", "kwplayercar_ar_6.0.0.9_B_jiakong_vh.apk"),
                ("from", "PC"),
                ("type", "convert_url_with_sign"),
                ("br", br),
                ("rid", rid),
                ("user", user.as_str()),
            ])
            .send()
            .await
            .map_err(|e| format!("请求失败: {e}"))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("HTTP {}", status.as_u16()));
        }
        let json: Value = resp
            .json()
            .await
            .map_err(|e| format!("响应解析失败: {e}"))?;
        let code = json.get("code").and_then(json_code).unwrap_or(-1);
        if code != 200 {
            let msg = json.get("msg").and_then(|v| v.as_str()).unwrap_or("");
            return Err(if msg.is_empty() {
                format!("code={code}")
            } else {
                format!("code={code} {msg}")
            });
        }
        let data = json.get("data").ok_or_else(|| "缺少 data".to_string())?;
        let url = data
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if !url.starts_with("http") {
            return Err("未返回播放地址".to_string());
        }
        let typ = data
            .get("type")
            .map(|v| match v {
                Value::String(s) => s.trim().to_string(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        if !typ.is_empty() && typ != "0" {
            return Err(format!("仅返回试听片段（type={typ}）"));
        }
        let format = data
            .get("format")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_lowercase();
        let url_lower = url.to_lowercase();
        if format == "mgg"
            || format == "mflac"
            || url_lower.contains(".mgg")
            || url_lower.contains(".mflac")
        {
            return Err("返回加密格式（需 ekey 解密）".to_string());
        }
        Ok(url.to_string())
    }

    /// 网页 playUrl：Hm_Iuvt_* Cookie + Secret 请求头，已登录时携带账号 Cookie
    async fn get_url_web(
        &self,
        rid: &str,
        quality: MusicQuality,
    ) -> std::result::Result<String, String> {
        let br = match quality {
            MusicQuality::Lq => "128kmp3",
            MusicQuality::Mq => "192kmp3",
            MusicQuality::Hq => "320kmp3",
            MusicQuality::Sq => "2000kflac",
            MusicQuality::Hires => "4000kflac",
        };
        let cred = kw_auth::get_stored_credential().filter(|c| c.is_complete());
        let mut last_err = String::from("未知错误");
        for attempt in 0..2 {
            let hm = match kw_auth::get_hm_cookie(&self.client, cred.as_ref()).await {
                Ok(h) => h,
                Err(e) => {
                    last_err = format!("获取 Hm Cookie 失败: {e}");
                    kw_auth::invalidate_hm_cache();
                    if attempt == 0 {
                        continue;
                    }
                    break;
                }
            };
            let Some(secret) = kw_auth::compute_secret(&hm.value, &hm.name) else {
                last_err = "Secret 计算失败".to_string();
                kw_auth::invalidate_hm_cache();
                if attempt == 0 {
                    continue;
                }
                break;
            };
            let cookie = kw_auth::cookie_with_hm(cred.as_ref(), &hm);
            let cookie_header = match reqwest::header::HeaderValue::from_bytes(cookie.as_bytes()) {
                Ok(v) => v,
                Err(e) => return Err(format!("Cookie 头非法: {e}")),
            };
            let req_id = format!("{:x}", rand::random::<u64>());
            let resp = self
                .client
                .get("https://www.kuwo.cn/api/v1/www/music/playUrl")
                .timeout(Duration::from_secs(12))
                .header("User-Agent", kw_auth::KW_UA_WEB)
                .header("Referer", "https://www.kuwo.cn/")
                .header("plat", "web_www")
                .header("Secret", secret)
                .header(reqwest::header::COOKIE, cookie_header)
                .query(&[
                    ("mid", rid),
                    ("type", "music"),
                    ("httpsStatus", "1"),
                    ("reqId", req_id.as_str()),
                    ("plat", "web_www"),
                    ("br", br),
                ])
                .send()
                .await;
            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    last_err = format!("请求网页接口失败: {e}");
                    kw_auth::invalidate_hm_cache();
                    if attempt == 0 {
                        continue;
                    }
                    break;
                }
            };
            let status = resp.status().as_u16();
            let json: Value = match resp.json().await {
                Ok(j) => j,
                Err(e) => {
                    last_err = format!("响应解析失败（HTTP {status}）: {e}");
                    kw_auth::invalidate_hm_cache();
                    if attempt == 0 {
                        continue;
                    }
                    break;
                }
            };
            let code = json.get("code").and_then(json_code).unwrap_or(-999);
            let msg = json
                .get("msg")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if code == 200 {
                let url = json
                    .get("data")
                    .and_then(|d| d.get("url"))
                    .and_then(|u| u.as_str())
                    .unwrap_or("")
                    .trim();
                if url.starts_with("http") {
                    return Ok(url.to_string());
                }
                last_err = if msg.is_empty() {
                    "接口未返回播放地址".to_string()
                } else {
                    msg
                };
            } else if code == -1 {
                // 付费/版权限制，换 Hm 也无用
                return Err(if msg.is_empty() {
                    "该歌曲无法播放（code=-1）".to_string()
                } else {
                    msg
                });
            } else {
                last_err = if msg.is_empty() {
                    format!("code={code}（HTTP {status}）")
                } else {
                    format!("{msg}（code={code}）")
                };
            }
            kw_auth::invalidate_hm_cache();
        }
        Err(last_err)
    }

    fn parse_music_info(item: &Value) -> Option<MusicInfo> {
        let id = item
            .get("MUSICRID")
            .and_then(|v| v.as_str())?
            .trim_start_matches("MUSIC_")
            .to_string();
        if id.is_empty() {
            return None;
        }

        let name = utils::decode_html_entities(
            item.get("SONGNAME")
                .or_else(|| item.get("NAME"))
                .and_then(|v| v.as_str())
                .unwrap_or(""),
        );
        let singer = utils::decode_html_entities(
            item.get("ARTIST")
                .or_else(|| item.get("FARTIST"))
                .and_then(|v| v.as_str())
                .unwrap_or(""),
        )
        .split(['&', ',', '、', ';', '/', '|'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
        let album_name = utils::decode_html_entities(
            item.get("ALBUM").and_then(|v| v.as_str()).unwrap_or(""),
        );
        let interval = item
            .get("DURATION")
            .and_then(|v| v.as_str())
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0);

        Some(MusicInfo {
            id: id.clone(),
            name,
            singer,
            album_name,
            interval,
            source: MusicSource::Kw,
            quality: Self::parse_qualities(item, &id),
            pic_url: None,
        })
    }

    /// N_MINFO 形如 `level:h,bitrate:320,format:mp3,size:8.03Mb;...`，
    /// 只保留 antiserver 能取到的 mp3/flac 档位
    fn parse_qualities(item: &Value, id: &str) -> std::collections::BTreeMap<MusicQuality, String> {
        let mut quality = std::collections::BTreeMap::new();
        let minfo = item
            .get("N_MINFO")
            .or_else(|| item.get("MINFO"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        for entry in minfo.split(';') {
            let mut bitrate = 0u32;
            let mut format = "";
            for field in entry.split(',') {
                if let Some(v) = field.strip_prefix("bitrate:") {
                    bitrate = v.parse().unwrap_or(0);
                } else if let Some(v) = field.strip_prefix("format:") {
                    format = v;
                }
            }
            let q = if format == "flac" || format == "mflac" {
                if bitrate >= 4000 {
                    Some(MusicQuality::Hires)
                } else if bitrate >= 1000 {
                    Some(MusicQuality::Sq)
                } else {
                    None
                }
            } else if format == "mp3" {
                match bitrate {
                    0..=128 => Some(MusicQuality::Lq),
                    129..=192 => Some(MusicQuality::Mq),
                    _ => Some(MusicQuality::Hq),
                }
            } else {
                None
            };
            if let Some(q) = q {
                quality.entry(q).or_insert_with(|| id.to_string());
            }
        }

        if quality.is_empty() {
            quality.insert(MusicQuality::Lq, id.to_string());
            quality.insert(MusicQuality::Hq, id.to_string());
        }
        quality
    }
}