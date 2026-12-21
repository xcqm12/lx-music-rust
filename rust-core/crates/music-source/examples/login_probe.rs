//! 登录真机验证台：跑通 QQ / 网易云 / 汽水的扫码全流程与酷我等平台的 Cookie 登录校验。
//! 二维码过期自动续发，直到扫码成功或总时长用尽。
//! 只输出账号昵称与密钥长度，绝不打印 cookie / musickey / MUSIC_U / sessionid 等敏感值。

use base64::Engine;
use music_source::{kw_auth, qishui_auth, qq_auth, wy_auth};
use reqwest::Client;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const ROUND_WAIT: u64 = 200;

/// 轮询间隔：汽水 passport 的 check_qrconnect 有请求数频控，用 QS_POLL_MS 拉长节奏
fn poll_interval() -> Duration {
    env::var("QS_POLL_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_secs(3))
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn http_client() -> Client {
    Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
        .timeout(Duration::from_secs(15))
        .build()
        .expect("build http client")
}

fn artifact(name: &str) -> PathBuf {
    let dir = env::temp_dir().join("lx-login-probe");
    let _ = fs::create_dir_all(&dir);
    dir.join(name)
}

fn decode_data_url(url: &str) -> Option<Vec<u8>> {
    let comma = url.find(',')?;
    if !url[..comma].contains("base64") {
        return None;
    }
    base64::engine::general_purpose::STANDARD.decode(url[comma + 1..].trim()).ok()
}

fn secret(label: &str, value: &str) -> String {
    format!("{label}.len={}", value.chars().count())
}

enum Poll<T> {
    LoggedIn(T),
    Retry,
}

async fn poll<F, T>(tag: &str, wait: u64, mut check: F) -> Poll<T>
where
    F: FnMut() -> std::pin::Pin<Box<dyn std::future::Future<Output = (String, String, Option<T>)> + Send>>,
{
    let started = Instant::now();
    let mut last = String::new();
    // 汽水的 check_qrconnect 只有十几次额度，出码后先等用户扫完再开始轮询能省下大半
    if let Some(delay) = env::var("QS_FIRST_POLL_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_millis)
    {
        println!("[  0s] 首次轮询推迟 {}s，等待扫码", delay.as_secs());
        tokio::time::sleep(delay).await;
    }
    while started.elapsed() < Duration::from_secs(wait) {
        let (status, message, payload) = check().await;
        if status != last {
            println!("[{:>3}s] {tag} status={status} message={message}", started.elapsed().as_secs());
            last = status.clone();
        }
        match status.as_str() {
            "success" => {
                return match payload {
                    Some(v) => Poll::LoggedIn(v),
                    None => Poll::Retry,
                }
            }
            "expired" => return Poll::Retry,
            // failed 也继续轮询：服务端偶发异常码不该丢掉刚扫上的会话
            _ => {}
        }
        tokio::time::sleep(poll_interval()).await;
    }
    Poll::Retry
}

async fn qr_qq(client: &Client) -> bool {
    let created = match qq_auth::create_qr_login(client).await {
        Ok(v) => v,
        Err(err) => {
            println!("QQ 出码失败 {err}");
            return false;
        }
    };
    let png = match decode_data_url(&created.image_data_url) {
        Some(v) => v,
        None => return false,
    };
    let path = artifact("qq_qr.png");
    if let Err(err) = fs::write(&path, &png) {
        println!("QQ 二维码写入失败 {err}");
        return false;
    }
    println!("QQ 二维码 {} 字节 → {}（{}s 内有效）", png.len(), path.display(), created.expires_at - now_secs());

    let key = created.key.clone();
    let cred = match poll("qq", ROUND_WAIT, || {
        let client = client.clone();
        let key = key.clone();
        Box::pin(async move {
            match qq_auth::check_qr_login(&client, &key).await {
                Ok(res) => (res.status, res.message, res.credential),
                Err(err) => ("failed".to_string(), err.to_string(), None),
            }
        })
    })
    .await
    {
        Poll::LoggedIn(v) => v,
        Poll::Retry => return false,
    };
    println!("RESULT qq qr-success {} {}", secret("musickey", &cred.musickey), secret("refresh_token", &cred.refresh_token));
    match qq_auth::fetch_login_info(client, &cred).await {
        Ok(info) => println!("RESULT qq profile-ok {} nickname={}", secret("uin", &info.uin), info.nick),
        Err(err) => println!("RESULT qq profile-failed {err}"),
    }
    true
}

async fn qr_wy(client: &Client) -> bool {
    let created = match wy_auth::create_qr_login(client).await {
        Ok(v) => v,
        Err(err) => {
            println!("网易云出码失败 {err}");
            return false;
        }
    };
    let path = artifact("wy_qr_url.txt");
    if let Err(err) = fs::write(&path, &created.url) {
        println!("网易云二维码写入失败 {err}");
        return false;
    }
    println!("网易云二维码内容 → {}（{}s 内有效）", path.display(), created.expires_at - now_secs());

    let key = created.key.clone();
    let cred = match poll("wy", ROUND_WAIT, || {
        let client = client.clone();
        let key = key.clone();
        Box::pin(async move {
            match wy_auth::check_qr_login(&client, &key).await {
                Ok(res) => (res.status, res.message, res.credential),
                Err(err) => ("failed".to_string(), err.to_string(), None),
            }
        })
    })
    .await
    {
        Poll::LoggedIn(v) => v,
        Poll::Retry => return false,
    };
    println!("RESULT wy qr-success {}", secret("MUSIC_U", &cred.music_u));
    match wy_auth::validate_and_refresh(client, &cred).await {
        Ok(res) => println!(
            "RESULT wy profile-ok {} nickname={} vipType={} {}",
            secret("userid", &res.info.userid),
            res.info.nickname,
            res.info.vip_type,
            secret("cookie", &res.credential.cookie)
        ),
        Err(err) => println!("RESULT wy profile-failed {err}"),
    }
    true
}

async fn qr_qs(client: &Client) -> bool {
    let created = match qishui_auth::create_qr_login(client).await {
        Ok(v) => v,
        Err(err) => {
            println!("汽水出码失败 {err}");
            return false;
        }
    };
    let path = artifact("qs_qr_url.txt");
    if let Err(err) = fs::write(&path, &created.url) {
        println!("汽水二维码写入失败 {err}");
        return false;
    }
    println!("汽水二维码内容 → {}（{}s 内有效）", path.display(), created.expires_at - now_secs());

    let key = created.key.clone();
    let cred = match poll("qs", ROUND_WAIT, || {
        let client = client.clone();
        let key = key.clone();
        Box::pin(async move {
            match qishui_auth::check_qr_login(&client, &key).await {
                Ok(res) => (res.status, res.message, res.credential),
                Err(err) => ("failed".to_string(), err.to_string(), None),
            }
        })
    })
    .await
    {
        Poll::LoggedIn(v) => v,
        Poll::Retry => return false,
    };
    println!("RESULT qs qr-success {}", secret("sessionid", &cred.sessionid));
    match qishui_auth::validate_and_refresh(client, &cred).await {
        Ok(res) => println!(
            "RESULT qs profile-ok {} nickname={} vip={} {}",
            secret("userid", &res.info.userid),
            res.info.nickname,
            res.info.vip,
            secret("cookie", &res.credential.cookie)
        ),
        Err(err) => println!("RESULT qs profile-failed {err}"),
    }
    true
}

async fn qr_watch(platform: &str, budget: u64) {
    let client = http_client();
    let started = Instant::now();
    let mut round = 0usize;
    while started.elapsed() < Duration::from_secs(budget) {
        round += 1;
        println!("--- {platform} 第 {round} 次出码（总剩余 {}s）---", budget - started.elapsed().as_secs());
        let ok = match platform {
            "qq" => qr_qq(&client).await,
            "wy" => qr_wy(&client).await,
            "qs" => qr_qs(&client).await,
            other => {
                println!("未知平台 {other}（支持 qq / wy / qs）");
                return;
            }
        };
        if ok {
            println!("RESULT {platform} login-verified");
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    println!("RESULT {platform} not-scanned（{budget}s 内未完成扫码）");
}

/// 抓汽水扫码确认页的 HTML，列出它加载的 JS，用于还原官方轮询参数
async fn qs_page() {
    let client = http_client();
    let created = match qishui_auth::create_qr_login(&client).await {
        Ok(v) => v,
        Err(err) => return println!("RESULT qs page-create-failed {err}"),
    };
    println!("RESULT qs qr-created urlLen={} tokenLen={}", created.url.chars().count(), created.key.chars().count());
    let resp = match client
        .get(&created.url)
        .header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
        .send()
        .await
    {
        Ok(v) => v,
        Err(err) => return println!("RESULT qs page-fetch-failed {err}"),
    };
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let path = artifact("qs_scan_page.html");
    if let Err(err) = fs::write(&path, &text) {
        println!("RESULT qs page-write-failed {err}");
    }
    println!("RESULT qs page http={status} body={}B → {}", text.len(), path.display());
    let re = regex::Regex::new(r#"["']([^"'<>]*\.js(?:\?[^"']*)?)["']"#).expect("invalid js regex");
    let mut seen: Vec<String> = Vec::new();
    for cap in re.captures_iter(&text) {
        let src = cap[1].to_string();
        if !seen.contains(&src) {
            seen.push(src);
        }
    }
    for src in seen.iter().take(25) {
        println!("JS {src}");
    }
}

async fn cookie_mode(platform: &str, file: &str) {
    let raw = match fs::read_to_string(file) {
        Ok(v) => v,
        Err(err) => return println!("RESULT {platform} cookie-read-failed {err}"),
    };
    let client = http_client();
    match platform {
        "qq" => match qq_auth::parse_cookie(&raw) {
            Err(err) => println!("RESULT qq cookie-parse-failed {err}"),
            Ok(cred) => {
                println!("RESULT qq cookie-parsed {}", secret("musickey", &cred.musickey));
                match qq_auth::fetch_login_info(&client, &cred).await {
                    Ok(info) => println!("RESULT qq profile-ok nickname={} {}", info.nick, secret("uin", &info.uin)),
                    Err(err) => println!("RESULT qq profile-failed {err}"),
                }
            }
        },
        "wy" => match wy_auth::parse_cookie(&raw) {
            Err(err) => println!("RESULT wy cookie-parse-failed {err}"),
            Ok(cred) => {
                println!("RESULT wy cookie-parsed {}", secret("MUSIC_U", &cred.music_u));
                match wy_auth::validate_and_refresh(&client, &cred).await {
                    Ok(res) => println!("RESULT wy profile-ok nickname={} vipType={} {}", res.info.nickname, res.info.vip_type, secret("userid", &res.info.userid)),
                    Err(err) => println!("RESULT wy profile-failed {err}"),
                }
            }
        },
        "qs" => match qishui_auth::parse_cookie(&raw) {
            Err(err) => println!("RESULT qs cookie-parse-failed {err}"),
            Ok(cred) => {
                println!("RESULT qs cookie-parsed {}", secret("sessionid", &cred.sessionid));
                match qishui_auth::validate_and_refresh(&client, &cred).await {
                    Ok(res) => println!("RESULT qs profile-ok nickname={} vip={} {}", res.info.nickname, res.info.vip, secret("userid", &res.info.userid)),
                    Err(err) => println!("RESULT qs profile-failed {err}"),
                }
            }
        },
        "kw" => match kw_auth::parse_cookie(&raw) {
            Err(err) => println!("RESULT kw cookie-parse-failed {err}"),
            Ok(cred) => {
                println!("RESULT kw cookie-parsed {}", secret("userid", &cred.userid));
                match kw_auth::validate_and_refresh(&client, &cred).await {
                    Ok(res) => println!("RESULT kw profile-ok nickname={} {}", res.info.nickname, secret("userid", &res.info.userid)),
                    Err(err) => println!("RESULT kw profile-failed {err}"),
                }
            }
        },
        other => println!("未知平台 {other}（支持 qq / wy / qs / kw）"),
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    match args.first().map(String::as_str) {
        Some("qr") => {
            let platform = args.get(1).map(String::as_str).unwrap_or("").to_string();
            let budget: u64 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(600);
            runtime.block_on(qr_watch(&platform, budget));
        }
        Some("qs-page") => runtime.block_on(qs_page()),
        Some("cookie") => {
            let platform = args.get(1).map(String::as_str).unwrap_or("");
            let file = args.get(2).map(String::as_str).unwrap_or("");
            runtime.block_on(cookie_mode(platform, file));
        }
        _ => println!("用法: login_probe qr <qq|wy|qs> [总秒数] | login_probe cookie <qq|wy|qs|kw> <cookie文件> | login_probe qs-page"),
    }
}
