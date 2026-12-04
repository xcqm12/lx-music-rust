//! 从 /proc/self 定位自身安装信息（APK 路径、原生库、包名、数据目录）。
//!
//! Android 应用主进程的进程名即包名；已安装 APK（base.apk）与原生库都会出现在
//! 进程的地址空间映射里，由映射路径即可拿到真实文件路径，
//! 全程不经过 PackageManager / Java 层，Java 侧 hook 对此无效。

use std::fs;

const SO_NAME: &str = "liblx_music_core.so";

/// maps 中文件名等于 `name` 的首个映射路径
fn mapped_path(name: &str) -> Option<String> {
    let maps = fs::read_to_string("/proc/self/maps").ok()?;
    // 每行格式：address perms offset dev inode pathname（pathname 可缺省）
    maps.lines().find_map(|line| {
        let path = line.rsplit_once(' ')?.1.trim();
        (path.starts_with('/') && path.rsplit_once('/')?.1 == name).then(|| path.to_string())
    })
}

/// 已安装的 base.apk 路径
pub(super) fn base_apk() -> Option<String> {
    mapped_path("base.apk")
}

/// 自身原生库在 APK 内的候选条目（按命中优先级）：
/// 1. 已解压到文件系统加载（extractNativeLibs=true）时，由映射路径里的 lib/<abi>/ 段确定 ABI；
/// 2. 否则（直接从 APK 内加载，映射名是 base.apk）先试与进程位宽一致的 ABI，
///    再试其余 ABI。运行时只有位宽一致的库可能被加载，多出的候选只在
///    离线校验工具分析别的位宽的 APK 时才会命中。
pub(super) fn self_so_entries() -> Vec<String> {
    let mut entries = Vec::new();
    if let Some(loaded) = mapped_path(SO_NAME) {
        if let Some((_, abi)) = loaded.rsplit_once('/').and_then(|(dir, _)| dir.rsplit_once("lib/")) {
            entries.push(format!("lib/{abi}/{SO_NAME}"));
        }
    }
    let (same_width, other_width): (&[&str], &[&str]) = if std::mem::size_of::<usize>() == 8 {
        (&["arm64-v8a", "x86_64"], &["armeabi-v7a", "x86"])
    } else {
        (&["armeabi-v7a", "x86"], &["arm64-v8a", "x86_64"])
    };
    for abi in same_width.iter().chain(other_width) {
        let entry = format!("lib/{abi}/{SO_NAME}");
        if !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    entries
}

/// 进程名（Android 应用主进程即包名）
pub(super) fn package_name() -> Option<String> {
    let raw = fs::read("/proc/self/cmdline").ok()?;
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let name = String::from_utf8_lossy(&raw[..end]).trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// 应用数据目录候选。Android 应用 UID = userId * 100000 + appId，
/// 由此换算出所属用户（兼容多用户/车机分身），另加 /data/data 兜底。
pub(super) fn data_dirs() -> Vec<String> {
    let mut dirs = Vec::new();
    if let Some(pkg) = package_name() {
        if let Some(user) = user_id() {
            dirs.push(format!("/data/user/{user}/{pkg}"));
        }
        dirs.push(format!("/data/data/{pkg}"));
    }
    dirs
}

/// /proc/self/status 的 Uid 行：真实 UID / 有效 UID / 保存 UID / 文件系统 UID
fn user_id() -> Option<u32> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let uid_line = status.lines().find(|l| l.starts_with("Uid:"))?;
    let uid: u32 = uid_line.split_whitespace().nth(1)?.parse().ok()?;
    Some(uid / 100_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_so_entries_are_well_formed_and_ordered() {
        let entries = self_so_entries();
        assert!(entries.iter().all(|e| e.starts_with("lib/") && e.ends_with(SO_NAME)));
        // 开发机 / CI 上没有 liblx_music_core.so 的映射提示：候选恰为四个 ABI，
        // 与进程位宽一致的排前面
        if mapped_path(SO_NAME).is_none() {
            let first = if std::mem::size_of::<usize>() == 8 { "arm64-v8a" } else { "armeabi-v7a" };
            assert_eq!(entries[0], format!("lib/{first}/{SO_NAME}"));
            assert_eq!(entries.len(), 4);
        }
        // 任何情况下都互不重复
        let mut unique = entries.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), entries.len());
    }

    #[test]
    fn proc_files_missing_is_not_an_error() {
        // 非 Android 环境（开发机/CI）没有这些映射，只要求不 panic 且不放行成篡改
        let _ = base_apk();
        let _ = package_name();
        let _ = data_dirs();
    }
}
