//! 离线校验器：对一份 APK 运行完整性解析链，或计算挑战-响应签名（与服务端联调）。
//!
//! 用法：
//! ```text
//! # 证书指纹 + bundle / .so 哈希（发布前把后两者登记到服务器 allow_artifacts）
//! cargo run --example verify_apk -- <apk> [bundle_entry]
//!
//! # 以构建期注入的密钥对指定快照签名（E2E 联调脚本使用）
//! cargo run --example verify_apk -- --sign <nonce> <cert_fp> <bundle_sha> <so_sha>
//! ```
//! 与 `apksigner verify --print-certs` 的 `Signer #1 certificate SHA-256 digest` 口径一致，
//! 可直接交叉比对。

use std::fs::File;
use std::process::ExitCode;

use lx_music_core::integrity::{sign_with, snapshot_of, Snapshot};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        None => Err(String::from(
            "usage: verify_apk <apk> [bundle_entry]  |  verify_apk --sign <nonce> <cert_fp> <bundle_sha> <so_sha>",
        )),
        Some("--sign") => sign(&args[1..]),
        Some(path) => verify(path, args.get(1).map(String::as_str)),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

fn verify(path: &str, bundle_entry: Option<&str>) -> Result<(), String> {
    let mut file = File::open(path).map_err(|e| format!("read {path}: {e}"))?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    // 运行时默认条目（assets/index.android.bundle）；显式传入第二个参数可覆盖
    let entry = match bundle_entry {
        Some(custom) => custom,
        None => "assets/index.android.bundle",
    };
    let snap = snapshot_of(&mut file, len, entry);

    println!("certSha256   = {}", or_placeholder(&snap.cert_fp, "<no signing block found>"));
    println!("bundleSha256 = {}", or_placeholder(&snap.bundle_sha, "<bundle entry not found>"));
    println!("soSha256     = {}", or_placeholder(&snap.so_sha, "<liblx_music_core.so entry not found>"));
    // 便于脚本/联调直接取用：下一行是 --sign 所需的快照三元组
    println!("snapshot     = {} {} {}", snap.cert_fp, snap.bundle_sha, snap.so_sha);
    Ok(())
}

/// 空值（对应字段取不到）以占位符显示
fn or_placeholder<'a>(value: &'a str, missing: &'a str) -> &'a str {
    if value.is_empty() {
        missing
    } else {
        value
    }
}

fn sign(args: &[String]) -> Result<(), String> {
    let [nonce, cert_fp, bundle_sha, so_sha] = args else {
        return Err(String::from(
            "usage: verify_apk --sign <nonce> <cert_fp> <bundle_sha> <so_sha>",
        ));
    };
    let snap = Snapshot {
        cert_fp: cert_fp.clone(),
        bundle_sha: bundle_sha.clone(),
        so_sha: so_sha.clone(),
    };
    match sign_with(nonce, &snap) {
        Some(signature) => println!("{signature}"),
        None => println!("<no key configured>"),
    }
    Ok(())
}
