use crate::MusicSourceProvider;
use common::{Error, LyricInfo, MusicInfo, MusicQuality, MusicSource, Result};
use reqwest::Client;
use serde_json::Value;
use std::sync::Arc;

pub struct NeteaseSource {
    client: Arc<Client>,
    base_url: String,
}

impl NeteaseSource {
    pub fn new(client: Arc<Client>) -> Self {
        Self {
            client,
            base_url: "https://music.163.com".to_string(),
        }
    }

    fn build_headers() -> reqwest::header::HeaderMap {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(reqwest::header::REFERER, "https://music.163.com".parse().unwrap());
        headers.insert(
            reqwest::header::USER_AGENT,
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36".parse().unwrap(),
        );
        // 已登录时带上 MUSIC_U，付费/VIP 档位才可能拿到高音质
        if let Some(cred) = crate::wy_auth::get_stored_credential() {
            if cred.is_complete() {
                if let Ok(value) = reqwest::header::HeaderValue::from_str(&crate::wy_auth::cookie_header_for(&cred)) {
                    headers.insert(reqwest::header::COOKIE, value);
                }
            }
        }
        headers
    }

    /// 宿主机上 /weapi/* 与 /api/search/get/web 返回 200 空包，普通 /api/* 接口可用
    async fn api_get(&self, path: &str, params: &[(&str, String)]) -> Result<Value> {
        let resp = self
            .client
            .get(format!("{}{}", self.base_url, path))
            .headers(Self::build_headers())
            .query(params)
            .send()
            .await?;
        Ok(resp.json().await?)
    }
}

#[async_trait::async_trait]
impl MusicSourceProvider for NeteaseSource {
    fn name(&self) -> &str {
        "网易云音乐"
    }

    fn source_id(&self) -> MusicSource {
        MusicSource::Wy
    }

    async fn search(
        &self,
        keyword: &str,
        page: u32,
        limit: u32,
    ) -> Result<Vec<MusicInfo>> {
        let offset = (page.saturating_sub(1) * limit).to_string();
        let json = self
            .api_get(
                "/api/search/get",
                &[
                    ("s", keyword.to_string()),
                    ("type", "1".to_string()),
                    ("limit", limit.to_string()),
                    ("offset", offset),
                ],
            )
            .await?;

        let songs = json
            .get("result")
            .and_then(|r| r.get("songs"))
            .and_then(|s| s.as_array())
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        Ok(songs
            .iter()
            .filter_map(|song| self.parse_music_info(song).ok())
            .collect())
    }

    async fn get_music_url(
        &self,
        music_info: &MusicInfo,
        quality: MusicQuality,
    ) -> Result<String> {
        let br = match quality {
            MusicQuality::Lq => "128000",
            MusicQuality::Mq => "192000",
            MusicQuality::Hq => "320000",
            MusicQuality::Sq | MusicQuality::Hires => "999000",
        };
        let json = self
            .api_get(
                "/api/song/enhance/player/url",
                &[
                    ("ids", format!("[{}]", music_info.id)),
                    ("br", br.to_string()),
                ],
            )
            .await?;

        json.get("data")
            .and_then(|d| d.as_array())
            .and_then(|a| a.first())
            .and_then(|f| f.get("url"))
            .and_then(|u| u.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .ok_or_else(|| Error::MusicSource("Failed to get music URL".to_string()))
    }

    async fn get_lyric(&self, music_info: &MusicInfo) -> Result<LyricInfo> {
        let json = self
            .api_get(
                "/api/song/lyric",
                &[
                    ("id", music_info.id.clone()),
                    ("lv", "-1".to_string()),
                    ("kv", "-1".to_string()),
                    ("tv", "-1".to_string()),
                ],
            )
            .await?;

        let lyric = json
            .get("lrc")
            .and_then(|l| l.get("lyric"))
            .and_then(|l| l.as_str())
            .unwrap_or("")
            .to_string();
        let tlyric = json
            .get("tlyric")
            .and_then(|t| t.get("lyric"))
            .and_then(|l| l.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let lxlyric = json
            .get("klyric")
            .and_then(|k| k.get("lyric"))
            .and_then(|l| l.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());

        Ok(LyricInfo {
            lyric,
            tlyric,
            rlyric: None,
            lxlyric,
        })
    }

    async fn get_pic_url(&self, music_info: &MusicInfo) -> Result<String> {
        let json = self
            .api_get(
                "/api/song/detail",
                &[("ids", format!("[{}]", music_info.id))],
            )
            .await?;
        json.get("songs")
            .and_then(|s| s.as_array())
            .and_then(|a| a.first())
            .and_then(|s| s.get("album"))
            .and_then(|a| a.get("picUrl"))
            .and_then(|p| p.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .ok_or_else(|| Error::MusicSource("Failed to get pic url".to_string()))
    }

    async fn check_available(&self) -> Result<bool> {
        match self.client.get(&self.base_url).send().await {
            Ok(resp) => Ok(resp.status().is_success()),
            Err(_) => Ok(false),
        }
    }
}

impl NeteaseSource {
    fn parse_music_info(&self, item: &Value) -> Result<MusicInfo> {
        let id = item
            .get("id")
            .and_then(|v| v.as_u64())
            .map(|i| i.to_string())
            .ok_or_else(|| Error::ParseFailed("Missing id".to_string()))?;

        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let singer = item
            .get("ar")
            .or_else(|| item.get("artists"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| a.get("name").and_then(|n| n.as_str()).map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        let album_name = item
            .get("al")
            .or_else(|| item.get("album"))
            .and_then(|v| v.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let interval = item
            .get("dt")
            .or_else(|| item.get("duration"))
            .and_then(|v| v.as_u64())
            .map(|d| (d / 1000) as u32)
            .unwrap_or(0);

        let mut quality = std::collections::BTreeMap::new();
        quality.insert(MusicQuality::Lq, id.clone());
        if let Some(h) = item.get("h") {
            if h.get("br").and_then(|b| b.as_u64()).unwrap_or(0) >= 320000 {
                quality.insert(MusicQuality::Hq, id.clone());
            }
        }
        if item.get("sq").is_some() {
            quality.insert(MusicQuality::Sq, id.clone());
        }

        Ok(MusicInfo {
            id,
            name,
            singer,
            album_name,
            interval,
            source: MusicSource::Wy,
            quality,
            pic_url: None,
        })
    }
}