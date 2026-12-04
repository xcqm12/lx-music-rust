//! 最小 ZIP 读取器：从已安装的 base.apk 里读出单个条目（JS bundle / 原生库）。
//!
//! 只读文件尾部（EOCD）、中央目录和目标条目本身，**不把整个 APK 读进内存**
//! （车机应用堆低至 128MB，整包读入会触发低内存查杀）。条目数据偏移与长度
//! 以中央目录记录为准（流式写入的本地头大小字段可能为 0）。
//! 支持 STORED 与 DEFLATED；不处理 ZIP64 / 加密条目（APK 用不到）。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const EOCD_SIG: u32 = 0x0605_4b50;
const CD_SIG: u32 = 0x0201_4b50;
const LFH_SIG: u32 = 0x0403_4b50;
/// EOCD 固定头 22 字节 + 注释上限 65535 字节
pub(super) const EOCD_SCAN_MAX: u64 = 22 + 65_535;
/// 中央目录大小上限（异常值防御；一万两千条目约 1MB）
const CD_MAX: u64 = 64 * 1024 * 1024;
/// 单个条目解压后的上限（JS bundle / .so 远小于此），防解压炸弹
const ENTRY_MAX: usize = 256 * 1024 * 1024;

fn read_u16(b: &[u8], off: usize) -> Option<u16> {
    let raw = b.get(off..off + 2)?;
    Some(u16::from_le_bytes([raw[0], raw[1]]))
}

fn read_u32(b: &[u8], off: usize) -> Option<u32> {
    let raw = b.get(off..off + 4)?;
    Some(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

/// 读取文件的一段字节（不足即视为损坏）
pub(super) fn read_range(file: &mut File, start: u64, len: u64) -> Option<Vec<u8>> {
    let len = usize::try_from(len).ok()?;
    let mut buf = Vec::new();
    file.seek(SeekFrom::Start(start)).ok()?;
    // take 限定读取量：遇到提前 EOF 时得到的是短缓冲而不是无限等待
    file.take(len as u64).read_to_end(&mut buf).ok()?;
    (buf.len() == len).then_some(buf)
}

/// 在文件尾部缓冲中定位 EOCD，返回 (中央目录偏移, 中央目录大小)。
/// `tail_start` 为 tail[0] 对应的文件偏移。
pub(super) fn find_eocd(tail: &[u8], tail_start: u64) -> Option<(u64, u32)> {
    if tail.len() < 22 {
        return None;
    }
    let mut i = tail.len() - 22;
    loop {
        if read_u32(tail, i) == Some(EOCD_SIG) {
            // 注释长度必须恰好延伸到文件末尾，排除注释内容里出现的伪签名
            let comment_len = read_u16(tail, i + 20)? as usize;
            let cd_size = read_u32(tail, i + 12)?;
            let cd_offset = read_u32(tail, i + 16)?;
            let eocd_pos = tail_start + i as u64;
            if comment_len == tail.len() - i - 22
                && cd_offset as u64 + cd_size as u64 <= eocd_pos
            {
                return Some((cd_offset as u64, cd_size));
            }
        }
        if i == 0 {
            return None;
        }
        i -= 1;
    }
}

/// 遍历中央目录记录，定位条目：(压缩方法, 压缩大小, 本地头偏移)
fn find_entry_in_cd(cd: &[u8], wanted: &str) -> Option<(u16, u32, u32)> {
    let mut p = 0usize;
    while p + 46 <= cd.len() {
        if read_u32(cd, p)? != CD_SIG {
            return None;
        }
        let method = read_u16(cd, p + 10)?;
        let comp_size = read_u32(cd, p + 20)?;
        let name_len = read_u16(cd, p + 28)? as usize;
        let extra_len = read_u16(cd, p + 30)? as usize;
        let comment_len = read_u16(cd, p + 32)? as usize;
        let lfh_offset = read_u32(cd, p + 42)?;
        let name_start = p + 46;
        let name_end = name_start.checked_add(name_len)?;
        let next = name_end.checked_add(extra_len)?.checked_add(comment_len)?;
        if next > cd.len() {
            return None;
        }
        if &cd[name_start..name_end] == wanted.as_bytes() {
            return Some((method, comp_size, lfh_offset));
        }
        p = next;
    }
    None
}

/// 解析本地文件头，得到条目数据的起始偏移
/// （extra 字段长度以本地头为准，可能与中央目录记录里的不同）
fn entry_data_start(file: &mut File, file_len: u64, lfh_offset: u32, comp_size: u32) -> Option<u64> {
    let header = read_range(file, lfh_offset as u64, 30)?;
    if read_u32(&header, 0)? != LFH_SIG {
        return None;
    }
    let start = lfh_offset as u64 + 30
        + read_u16(&header, 26)? as u64
        + read_u16(&header, 28)? as u64;
    (start + comp_size as u64 <= file_len).then_some(start)
}

/// 条目解压：STORED 原样返回，DEFLATED 用纯 Rust 的 miniz_oxide 解压。
/// 超过 ENTRY_MAX 或数据损坏时返回 None，避免被构造的条目撑爆内存。
fn decompress(method: u16, raw: &[u8]) -> Option<Vec<u8>> {
    match method {
        0 => Some(raw.to_vec()),
        8 => miniz_oxide::inflate::decompress_to_vec_with_limit(raw, ENTRY_MAX).ok(),
        _ => None,
    }
}

/// 定位条目：返回 (压缩方法, 压缩大小, 数据起始偏移)
fn locate_entry(file: &mut File, file_len: u64, wanted: &str) -> Option<(u16, u32, u64)> {
    let tail_start = file_len.saturating_sub(EOCD_SCAN_MAX);
    let tail = read_range(file, tail_start, file_len - tail_start)?;
    let (cd_offset, cd_size) = find_eocd(&tail, tail_start)?;
    if cd_size as u64 > CD_MAX {
        return None;
    }
    let cd = read_range(file, cd_offset, cd_size as u64)?;
    let (method, comp_size, lfh_offset) = find_entry_in_cd(&cd, wanted)?;
    let data_start = entry_data_start(file, file_len, lfh_offset, comp_size)?;
    Some((method, comp_size, data_start))
}

/// 从文件中读取单个条目（只读尾部、中央目录与条目本身）
pub fn read_entry_from_file(file: &mut File, file_len: u64, wanted: &str) -> Option<Vec<u8>> {
    let (method, comp_size, data_start) = locate_entry(file, file_len, wanted)?;
    let raw = read_range(file, data_start, comp_size as u64)?;
    decompress(method, &raw)
}

/// 读取条目原始字节（整包已在内存时使用；测试与签名块解析用）
pub fn read_entry(data: &[u8], wanted: &str) -> Option<Vec<u8>> {
    let (cd_offset, cd_size) = find_eocd(data, 0)?;
    let cd = data.get(cd_offset as usize..cd_offset as usize + cd_size as usize)?;
    let (method, comp_size, lfh_offset) = find_entry_in_cd(cd, wanted)?;
    let lfh = lfh_offset as usize;
    let header = data.get(lfh..lfh + 30)?;
    if read_u32(header, 0)? != LFH_SIG {
        return None;
    }
    let start = lfh + 30 + read_u16(header, 26)? as usize + read_u16(header, 28)? as usize;
    decompress(method, data.get(start..start + comp_size as usize)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// 手工构造仅含一个条目的最小 ZIP（STORED，可选 DEFLATED）
    fn build_zip(name: &str, content: &[u8], method: u16, payload: &[u8]) -> Vec<u8> {
        fn u16le(v: u16) -> [u8; 2] { v.to_le_bytes() }
        fn u32le(v: u32) -> [u8; 4] { v.to_le_bytes() }
        let mut out = Vec::new();
        // 本地文件头
        out.extend_from_slice(&LFH_SIG.to_le_bytes());
        out.extend_from_slice(&u16le(20)); // version
        out.extend_from_slice(&u16le(0)); // flags
        out.extend_from_slice(&u16le(method));
        out.extend_from_slice(&u16le(0)); // time
        out.extend_from_slice(&u16le(0)); // date
        out.extend_from_slice(&u32le(0)); // crc
        out.extend_from_slice(&u32le(payload.len() as u32));
        out.extend_from_slice(&u32le(content.len() as u32));
        out.extend_from_slice(&u16le(name.len() as u16));
        out.extend_from_slice(&u16le(0)); // extra len
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(payload);
        // 中央目录
        let cd_offset = out.len() as u32;
        out.extend_from_slice(&CD_SIG.to_le_bytes());
        out.extend_from_slice(&u16le(20)); // version made by
        out.extend_from_slice(&u16le(20)); // version needed
        out.extend_from_slice(&u16le(0)); // flags
        out.extend_from_slice(&u16le(method));
        out.extend_from_slice(&u16le(0)); // time
        out.extend_from_slice(&u16le(0)); // date
        out.extend_from_slice(&u32le(0)); // crc
        out.extend_from_slice(&u32le(payload.len() as u32));
        out.extend_from_slice(&u32le(content.len() as u32));
        out.extend_from_slice(&u16le(name.len() as u16));
        out.extend_from_slice(&u16le(0)); // extra
        out.extend_from_slice(&u16le(0)); // comment
        out.extend_from_slice(&u16le(0)); // disk
        out.extend_from_slice(&u16le(0)); // internal attrs
        out.extend_from_slice(&u32le(0)); // external attrs
        out.extend_from_slice(&u32le(0)); // 本地头偏移（唯一的条目位于文件开头）
        out.extend_from_slice(name.as_bytes());
        let cd_size = out.len() as u32 - cd_offset;
        // EOCD
        out.extend_from_slice(&EOCD_SIG.to_le_bytes());
        out.extend_from_slice(&u16le(0)); // disk
        out.extend_from_slice(&u16le(0)); // cd disk
        out.extend_from_slice(&u16le(1)); // entries on disk
        out.extend_from_slice(&u16le(1)); // entries total
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&u16le(0)); // comment len
        out
    }

    fn stored(name: &str, content: &[u8]) -> Vec<u8> {
        build_zip(name, content, 0, content)
    }

    fn temp_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("lx-integrity-zip-{}-{tag}.zip", std::process::id()))
    }

    #[test]
    fn reads_stored_entry() {
        let zip = stored("assets/hello.bin", b"hello integrity");
        assert_eq!(read_entry(&zip, "assets/hello.bin").unwrap(), b"hello integrity");
    }

    #[test]
    fn missing_entry_returns_none() {
        let zip = stored("assets/hello.bin", b"hello");
        assert!(read_entry(&zip, "assets/other.bin").is_none());
    }

    #[test]
    fn reads_deflated_entry() {
        let content = vec![7u8; 4096];
        let deflated = miniz_oxide::deflate::compress_to_vec(&content, 6);
        let zip = build_zip("assets/x.bin", &content, 8, &deflated);
        assert_eq!(read_entry(&zip, "assets/x.bin").unwrap(), content);
    }

    #[test]
    fn rejects_unknown_compression_method() {
        let zip = build_zip("assets/x.bin", b"abc", 99, b"abc");
        assert!(read_entry(&zip, "assets/x.bin").is_none());
    }

    #[test]
    fn rejects_truncated_entry_data() {
        let mut zip = stored("assets/hello.bin", b"hello integrity");
        let eocd = zip.len() - 22;
        let cd_offset = u32::from_le_bytes(zip[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
        // 中央目录里的压缩大小（偏移 +20）声明得比文件实际长度还大
        let size_pos = cd_offset + 20;
        zip[size_pos..size_pos + 4].copy_from_slice(&500u32.to_le_bytes());
        assert!(read_entry(&zip, "assets/hello.bin").is_none());
    }

    #[test]
    fn eocd_with_well_formed_comment_is_found() {
        let mut zip = stored("assets/a.txt", b"abc");
        let comment = [0xABu8; 128];
        let eocd = zip.len() - 22;
        zip[eocd + 20..eocd + 22].copy_from_slice(&(comment.len() as u16).to_le_bytes());
        zip.extend_from_slice(&comment);
        assert_eq!(read_entry(&zip, "assets/a.txt").unwrap(), b"abc");
    }

    #[test]
    fn rejects_garbage_after_eocd() {
        // EOCD 之后多出未声明长度的字节：不是合法 ZIP，不能把其中的伪签名当成 EOCD
        let mut zip = stored("assets/a.txt", b"abc");
        zip.extend_from_slice(&[0xABu8; 64]);
        assert!(read_entry(&zip, "assets/a.txt").is_none());
    }

    #[test]
    fn file_api_matches_in_memory() {
        let content = vec![9u8; 8192];
        let deflated = miniz_oxide::deflate::compress_to_vec(&content, 6);
        let zip = build_zip("assets/index.android.bundle", &content, 8, &deflated);
        let path = temp_path("file-api");
        std::fs::write(&path, &zip).unwrap();
        let mut file = File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        assert_eq!(read_entry_from_file(&mut file, len, "assets/index.android.bundle").unwrap(), content);
        assert!(read_entry_from_file(&mut file, len, "assets/missing").is_none());
        // 损坏：长度声明超出文件
        let mut file = File::create(&path).unwrap();
        file.write_all(&zip[..zip.len() - 10]).unwrap();
        drop(file);
        let mut file = File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        assert!(read_entry_from_file(&mut file, len, "assets/index.android.bundle").is_none());
        std::fs::remove_file(&path).unwrap();
    }
}
