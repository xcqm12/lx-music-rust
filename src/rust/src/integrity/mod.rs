//! 防重打包校验（纯 native）：判定逻辑全部位于 .so 内部，Java/smali 层没有可摘除的校验点。
//!
//! 三层能力（对应 README「防重打包自毁」）：
//! 1. **本地校验**：直接读自身安装的 base.apk，解析 APK Signing Block 提取证书指纹，
//!    与构建期（build.rs 环境变量 `LX_INTEGRITY_CERT_SHA256`）注入的预期值比对；
//! 2. **产物自检**：计算 APK 内 JS bundle 与 liblx_music_core.so 的 SHA-256，
//!    供服务器比对发布物白名单；
//! 3. **挑战-响应签名**：以构建期注入的密钥（`LX_INTEGRITY_HMAC_KEY`）对
//!    `nonce|cert|bundle|so` 计算 HMAC-SHA256，重打包的客户端无法伪造。
//!
//! 失效策略（多点延迟）：[`enforce`] 埋在引擎初始化 / 播放 / 搜索等热路径上，
//! 判定被篡改后随机延迟、二次确认再自毁，patch 掉单一调用点无法完全绕过。
//!
//! fail-open：构建期未注入预期值、取不到 APK 或解析失败时一律视为「未配置」，
//! 由 Kotlin 侧回退旧校验；只有「明确取到指纹且与预期不一致」才判篡改——绝不误伤正常安装。

// JNI 调用方只在 Android 目标上编译；其余目标仅用于测试与离线工具
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

pub mod signing;
pub mod zip;

mod maps;

include!(concat!(env!("OUT_DIR"), "/integrity_config.rs"));

use std::fs::File;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use hmac::Mac;
use rand::Rng;
use sha2::{Digest, Sha256};

/// JNI 结果码：证书指纹与构建期注入值一致
pub const CODE_PASS: i32 = 0;
/// JNI 结果码：证书指纹与预期不一致（被第三方重签名）
pub const CODE_TAMPERED: i32 = 1;
/// JNI 结果码：原生层未注入预期值，或取不到 APK / 解析失败（调用方回退 Kotlin 旧校验）
pub const CODE_UNCONFIGURED: i32 = 2;

/// 判定篡改后的自毁延迟区间（毫秒）：随机化，令失效时刻无法定位到触发调用栈
const ENFORCE_DELAY_MIN_MS: u64 = 60_000;
const ENFORCE_DELAY_MAX_MS: u64 = 300_000;

type HmacSha256 = hmac::Hmac<sha2::Sha256>;

/// 运行时快照：取不到的字段为空串（调用方按 fail-open 处理）
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// base.apk 签名证书 SHA-256（冒号分隔小写十六进制，与 Kotlin 侧格式一致）
    pub cert_fp: String,
    /// APK 内 JS bundle 的 SHA-256（无冒号小写十六进制）
    pub bundle_sha: String,
    /// APK 内 liblx_music_core.so 的 SHA-256（无冒号小写十六进制）
    pub so_sha: String,
}

impl Snapshot {
    /// 供 JNI 层直接返回的紧凑 JSON（值均为十六进制串，无转义风险）
    pub fn to_json(&self) -> String {
        format!(
            "{{\"certSha256\":\"{}\",\"bundleSha256\":\"{}\",\"soSha256\":\"{}\"}}",
            self.cert_fp, self.bundle_sha, self.so_sha
        )
    }

    /// `denied`（已归一化：无冒号小写）是否指向本快照里的某一项实测值
    pub fn matches(&self, denied: &str) -> bool {
        !denied.is_empty()
            && (normalize(&self.cert_fp) == denied
                || self.bundle_sha == denied
                || self.so_sha == denied)
    }
}

/// 十六进制串归一化：去冒号、转小写
pub fn normalize(value: &str) -> String {
    value.replace(':', "").trim().to_lowercase()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    /// 配置齐全且指纹比对通过
    Pass,
    /// 未注入预期值或取不到指纹（fail-open）
    Unconfigured,
    /// 实测指纹与预期不一致 —— 被重签名
    Tampered,
}

static CERT_VERDICT: OnceLock<Verdict> = OnceLock::new();
static SNAPSHOT: OnceLock<Snapshot> = OnceLock::new();
static SCHEDULED: AtomicBool = AtomicBool::new(false);

/// JNI 结果码（见 [`CODE_PASS`] / [`CODE_TAMPERED`] / [`CODE_UNCONFIGURED`]）
pub fn verdict_code() -> i32 {
    match verify_cert_only() {
        Verdict::Pass => CODE_PASS,
        Verdict::Tampered => CODE_TAMPERED,
        Verdict::Unconfigured => CODE_UNCONFIGURED,
    }
}

/// 轻量本地校验：只比对证书指纹（仅读 APK 尾部与签名块，几十 KB 内）。
/// 进程内缓存，重复调用开销为一次原子读。
pub fn verify_cert_only() -> Verdict {
    *CERT_VERDICT.get_or_init(compute_cert_verdict)
}

fn compute_cert_verdict() -> Verdict {
    let Some(expected) = EXPECTED_CERT_FP else {
        return Verdict::Unconfigured;
    };
    let actual = with_apk(|file, len| signing::cert_fingerprint_from_file(file, len)).flatten();
    match actual {
        Some(fp) if !fp.is_empty() => {
            if fp.replace(':', "").eq_ignore_ascii_case(expected) {
                Verdict::Pass
            } else {
                log::warn!("integrity: signing cert mismatch (repackaged build)");
                Verdict::Tampered
            }
        }
        _ => Verdict::Unconfigured,
    }
}

/// 运行时快照（首次调用时计算并缓存）。需要读取 bundle 与 .so（几十毫秒），
/// 由服务器校验流程在启动后按需触发，不放在启动路径上。
pub fn snapshot() -> &'static Snapshot {
    SNAPSHOT.get_or_init(|| with_apk(|file, len| snapshot_of(file, len, BUNDLE_ENTRY)).unwrap_or_default())
}

/// 对一个 APK 文件计算快照：证书指纹 + JS bundle 哈希 + .so 哈希。
/// 运行时与离线校验工具共用；.so 候选条目按顺序取第一个存在者。
pub fn snapshot_of(file: &mut File, file_len: u64, bundle_entry: &str) -> Snapshot {
    let mut snap = Snapshot {
        cert_fp: signing::cert_fingerprint_from_file(file, file_len).unwrap_or_default(),
        ..Snapshot::default()
    };
    for entry in maps::self_so_entries() {
        if let Some(bytes) = zip::read_entry_from_file(file, file_len, &entry) {
            snap.so_sha = sha256_hex(&bytes);
            break;
        }
    }
    if let Some(bytes) = zip::read_entry_from_file(file, file_len, bundle_entry) {
        snap.bundle_sha = sha256_hex(&bytes);
    }
    snap
}

/// 供 JNI 层直接返回的快照 JSON
pub fn snapshot_json() -> String {
    snapshot().to_json()
}

/// 挑战-响应签名：HMAC-SHA256(key, "lx-integrity-v2|cert|bundle|so|nonce")。
/// 返回 None 表示构建期未注入密钥（调用方回退为不签名的历史协议）。
pub fn sign(nonce: &str) -> Option<String> {
    sign_with(nonce, snapshot())
}

/// 同 [`sign`]，对指定快照签名（离线联调用）
pub fn sign_with(nonce: &str, snap: &Snapshot) -> Option<String> {
    if HMAC_KEY_XOR.is_empty() {
        return None;
    }
    let key: Vec<u8> = HMAC_KEY_XOR.iter().map(|b| b ^ HMAC_KEY_MASK).collect();
    let message = format!(
        "lx-integrity-v2|{}|{}|{}|{}",
        snap.cert_fp.replace(':', ""),
        snap.bundle_sha,
        snap.so_sha,
        nonce
    );
    Some(hmac_hex(&key, &message))
}

/// 自毁流程的触发来源；均需「随机延迟 + 复核仍成立」才执行
enum Trigger {
    /// 本地证书指纹与构建期注入值不一致
    Repackaged,
    /// 服务器明确否认了本地快照中的某一项（证书指纹 / bundle / .so 哈希）
    ServerDenied(String),
}

/// 热路径巡检：在引擎初始化 / 播放 / 搜索等入口调用。
/// 正常安装下仅为一次缓存的原子读。
pub fn enforce() {
    if verify_cert_only() == Verdict::Tampered {
        schedule(Trigger::Repackaged);
    }
}

/// 服务器判负后的本地复核（TS 层只传话，不决定自毁）：`denied` 为服务器否认的条目
/// （十六进制，冒号可选）。它与本地快照一致时排程自毁；服务器误配置
/// （否认的是别的条目）不会触发。返回是否已受理。
pub fn accept_verdict(denied: &str) -> bool {
    let denied = normalize(denied);
    if !snapshot().matches(&denied) {
        return false;
    }
    schedule(Trigger::ServerDenied(denied));
    true
}

/// 排程自毁：进程内只排程一次，先到者决定复核方式。
/// 随机延迟让篡改者难以把失效时刻定位到具体调用栈。
fn schedule(trigger: Trigger) {
    if SCHEDULED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new().name("integrity-watch".into()).spawn(move || {
        let delay = rand::thread_rng().gen_range(ENFORCE_DELAY_MIN_MS..ENFORCE_DELAY_MAX_MS);
        std::thread::sleep(Duration::from_millis(delay));
        // 复核一律绕过缓存重新读取 APK，排除瞬时误判
        let confirmed = match trigger {
            Trigger::Repackaged => compute_cert_verdict() == Verdict::Tampered,
            Trigger::ServerDenied(denied) => with_apk(|file, len| snapshot_of(file, len, BUNDLE_ENTRY))
                .map_or(false, |snap| snap.matches(&denied)),
        };
        if confirmed {
            log::warn!("integrity: confirmed tampered build, self-destructing");
            wipe_and_exit();
        }
    });
}

/// 打开已安装的 base.apk；取不到时返回 None（fail-open）
fn with_apk<T>(f: impl FnOnce(&mut File, u64) -> T) -> Option<T> {
    let mut file = File::open(maps::base_apk()?).ok()?;
    let len = file.metadata().ok()?.len();
    Some(f(&mut file, len))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn hmac_hex(key: &[u8], message: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(message.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// 自毁：清空应用数据目录后退出。目录由 /proc/self 换算，不经 Java 层提供。
/// 清理失败不阻断退出——退出本身即达成目的。
fn wipe_and_exit() {
    for dir in maps::data_dirs() {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let _ = if path.is_dir() {
                    std::fs::remove_dir_all(&path)
                } else {
                    std::fs::remove_file(&path)
                };
            }
        }
    }
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_json_shape() {
        let s = Snapshot {
            cert_fp: "aa:bb".into(),
            bundle_sha: "cc".into(),
            so_sha: "dd".into(),
        };
        assert_eq!(
            s.to_json(),
            "{\"certSha256\":\"aa:bb\",\"bundleSha256\":\"cc\",\"soSha256\":\"dd\"}"
        );
    }

    #[test]
    fn hmac_matches_independent_implementation() {
        // 期望值由 Python 标准库独立计算（2026-12-04 联调时生成）：
        // hmac.new(bytes.fromhex('aa'*32), msg.encode(), hashlib.sha256).hexdigest()
        let key = [0xAAu8; 32];
        let msg = "lx-integrity-v2|e65cbbd902448aac152365d604d028febb7dcf5de5229abe620053d7029e7ccc|325922d80f095dc0cc09ac1635ca453bd156e144d2d5228417fdfcfcdc09cef7||TESTNONCE";
        assert_eq!(
            hmac_hex(&key, msg),
            "504553df3bfa4d0c877986327e2b191dd33b54001fb748381718c5a4d75ecddf"
        );
    }

    #[test]
    fn hmac_binds_every_signed_field() {
        let key = [0x01u8; 32];
        let base = hmac_hex(&key, "lx-integrity-v2|aa|bb|cc|nonce");
        // 任一字段变化都必须改变签名：证书、bundle、so、nonce
        for other in [
            "lx-integrity-v2|ax|bb|cc|nonce",
            "lx-integrity-v2|aa|bx|cc|nonce",
            "lx-integrity-v2|aa|bb|cx|nonce",
            "lx-integrity-v2|aa|bb|cc|noncx",
        ] {
            assert_ne!(base, hmac_hex(&key, other));
        }
        // 字段间挪动一个字符（总量不变）同样是另一条消息
        assert_ne!(base, hmac_hex(&key, "lx-integrity-v2|aa|b|b|cc|nonce"));
    }

    #[test]
    fn snapshot_match_requires_a_real_local_value() {
        let snap = Snapshot {
            cert_fp: "AA:BB".into(),
            bundle_sha: "cc".into(),
            so_sha: "dd".into(),
        };
        // 服务器否认的条目必须与本地实测一致：三种字段、带冒号/大小写差异均可归一化命中
        assert!(snap.matches(&normalize("aa:bb")));
        assert!(snap.matches(&normalize("CC")));
        assert!(snap.matches("dd"));
        // 别的条目、空值、空字段都不能触发
        assert!(!snap.matches("ee"));
        assert!(!snap.matches(""));
        assert!(!Snapshot::default().matches("cc"));

        // 冒号格式与无冒号格式的证书指纹归一化后相同（与签名、服务端口径一致）
        assert_eq!(normalize("AA:BB:CC"), "aabbcc");
    }

    #[test]
    fn sign_without_key_is_none() {
        // 未注入密钥的构建（CI / 本地开发）必须明确返回 None，以触发历史协议回退
        if HMAC_KEY_XOR.is_empty() {
            assert!(sign_with("nonce", &Snapshot::default()).is_none());
        }
    }

    #[test]
    fn host_verify_fails_open() {
        // 非 Android 环境没有 base.apk 映射：绝不判 Tampered
        assert_ne!(verify_cert_only(), Verdict::Tampered);
        // 未注入预期值时结果码必须是「未配置」，Kotlin 据此回退旧校验
        if EXPECTED_CERT_FP.is_none() {
            assert_eq!(verdict_code(), CODE_UNCONFIGURED);
        }
    }
}
