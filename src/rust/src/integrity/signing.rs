//! APK Signing Block（v2 / v3）解析：提取首个签名者证书的 SHA-256 指纹。
//!
//! 布局（文件尾部）：[ZIP 条目][签名块][中央目录][EOCD]
//! 签名块 = pairs + footer（u64 size + 16 字节 magic），块首还有一个等值的 u64 size
//! （size 覆盖 pairs + footer + magic，不含块首 8 字节自身）。
//!
//! 证书指纹口径与 Kotlin 侧 PackageManager 一致：
//! SHA-256(首个签名者首个 X.509 证书的 DER 编码)，冒号分隔小写十六进制。
//! 本项目不做密钥轮换，多签名者/带轮换的包取首个签名者即可。

use std::fs::File;

use sha2::{Digest, Sha256};

use super::zip::{find_eocd, read_range, EOCD_SCAN_MAX};

const MAGIC: &[u8; 16] = b"APK Sig Block 42";
const ID_V2: u32 = 0x7109_871a;
const ID_V3: u32 = 0xf053_68c0;
/// 签名块大小上限（异常值防御；正常只有几 KB）
const BLOCK_MAX: u64 = 16 * 1024 * 1024;

fn read_u32(b: &[u8], off: usize) -> Option<u32> {
    let raw = b.get(off..off + 4)?;
    Some(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn read_u64(b: &[u8], off: usize) -> Option<u64> {
    let raw = b.get(off..off + 8)?;
    let mut buf = [0u8; 8];
    buf.copy_from_slice(raw);
    Some(u64::from_le_bytes(buf))
}

/// 字节 → "aa:bb:…" 冒号分隔小写十六进制（与 Kotlin 侧格式一致）
pub fn format_fingerprint(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

/// 定位签名块 pairs 区间 [start, end)：footer 紧贴在中央目录之前。
/// 没有签名块（仅 v1 签名或未签名）时返回 None。
fn signing_block_range(file: &mut File, cd_offset: u64) -> Option<(u64, u64)> {
    let footer = cd_offset.checked_sub(24)?;
    let footer_bytes = read_range(file, footer, 24)?;
    if footer_bytes[8..24] != MAGIC[..] {
        return None;
    }
    let size_of_block = read_u64(&footer_bytes, 0)?;
    if size_of_block > BLOCK_MAX {
        return None;
    }
    let block_start = cd_offset.checked_sub(size_of_block)?.checked_sub(8)?;
    let head = read_range(file, block_start, 8)?;
    if read_u64(&head, 0)? != size_of_block {
        return None;
    }
    let pairs_start = block_start + 8;
    (pairs_start <= footer).then_some((pairs_start, footer))
}

/// 在 pairs 中取目标 id 的 value
fn block_value(pairs: &[u8], target: u32) -> Option<&[u8]> {
    let mut p = 0usize;
    while p + 12 <= pairs.len() {
        let pair_size = usize::try_from(read_u64(pairs, p)?).ok()?;
        let value_end = p.checked_add(8)?.checked_add(pair_size)?;
        if pair_size < 4 || value_end > pairs.len() {
            return None;
        }
        if read_u32(pairs, p + 8)? == target {
            return Some(&pairs[p + 12..value_end]);
        }
        p = value_end;
    }
    None
}

/// signers 序列 = [u32 总长][u32 signer 长][signer …]，取首个 signer
fn first_signer(signers: &[u8]) -> Option<&[u8]> {
    let total = read_u32(signers, 0)? as usize;
    let signer_len = read_u32(signers, 4)? as usize;
    let signer_end = 8 + signer_len;
    if signer_len == 0 || signer_end > 4 + total || signer_end > signers.len() {
        return None;
    }
    Some(&signers[8..signer_end])
}

/// signer = [u32 len][signed_data][签名…]
/// signed_data = [u32 len][digests][certificates][…]，取首个证书的 DER
fn first_certificate(signer: &[u8]) -> Option<&[u8]> {
    let signed_len = read_u32(signer, 0)? as usize;
    let signed = signer.get(4..4 + signed_len)?;

    let digests_len = read_u32(signed, 0)? as usize;
    let certs_len_pos = 4 + digests_len;
    let certs_len = read_u32(signed, certs_len_pos)? as usize;
    let certs = signed.get(certs_len_pos + 4..certs_len_pos + 4 + certs_len)?;

    let cert_len = read_u32(certs, 0)? as usize;
    certs.get(4..4 + cert_len)
}

/// 从签名块 pairs 缓冲区提取首个签名者证书指纹。
/// v3 优先于 v2，与系统取最强签名方案的口径一致。
fn fingerprint_from_pairs(pairs: &[u8]) -> Option<String> {
    let certificate = block_value(pairs, ID_V3)
        .and_then(first_signer)
        .or_else(|| block_value(pairs, ID_V2).and_then(first_signer))
        .and_then(first_certificate)?;
    let mut hasher = Sha256::new();
    hasher.update(certificate);
    Some(format_fingerprint(&hasher.finalize()))
}

/// 只读 APK 尾部与签名块，提取证书指纹（不把整个 APK 读进内存）
pub fn cert_fingerprint_from_file(file: &mut File, file_len: u64) -> Option<String> {
    let tail_start = file_len.saturating_sub(EOCD_SCAN_MAX);
    let tail = read_range(file, tail_start, file_len - tail_start)?;
    let (cd_offset, _) = find_eocd(&tail, tail_start)?;
    let (pairs_start, pairs_end) = signing_block_range(file, cd_offset)?;
    let pairs = read_range(file, pairs_start, pairs_end - pairs_start)?;
    fingerprint_from_pairs(&pairs)
}

/// 整包已在内存时提取证书指纹（测试与签名块解析的自检用）
pub fn cert_fingerprint_from_apk(data: &[u8]) -> Option<String> {
    let (cd_offset, _) = find_eocd(data, 0)?;
    let cd_offset = usize::try_from(cd_offset).ok()?;
    let footer = cd_offset.checked_sub(24)?;
    if data[footer + 8..footer + 24] != MAGIC[..] {
        return None;
    }
    let size_of_block = usize::try_from(read_u64(data, footer)?).ok()?;
    let block_start = cd_offset.checked_sub(size_of_block)?.checked_sub(8)?;
    if read_u64(data, block_start)? as usize != size_of_block {
        return None;
    }
    fingerprint_from_pairs(&data[block_start + 8..footer])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16le(v: u16) -> Vec<u8> { v.to_le_bytes().to_vec() }
    fn u32le(v: u32) -> Vec<u8> { v.to_le_bytes().to_vec() }
    fn u64le(v: u64) -> Vec<u8> { v.to_le_bytes().to_vec() }
    /// u32 长度前缀
    fn lp(payload: &[u8]) -> Vec<u8> {
        let mut v = u32le(payload.len() as u32);
        v.extend_from_slice(payload);
        v
    }

    /// 构造单 signer 的签名块（v2 或 v3），结构按官方规范逐层长度前缀
    fn signing_block(cert_der: &[u8], v3: bool) -> Vec<u8> {
        // signed_data = digests + certificates + (v3: min/max sdk) + additional attributes
        let digests = lp(&lp(&u32le(0x0103)));
        let certificates = lp(&lp(cert_der));
        let mut signed_data = digests;
        signed_data.extend_from_slice(&certificates);
        if v3 {
            signed_data.extend_from_slice(&u32le(28));
            signed_data.extend_from_slice(&u32le(36));
        }
        signed_data.extend_from_slice(&lp(&[]));
        // signer = signed_data + (v3: min/max sdk) + signatures + public key
        let mut signer = lp(&signed_data);
        if v3 {
            signer.extend_from_slice(&u32le(28));
            signer.extend_from_slice(&u32le(36));
        }
        let mut signature = u32le(0x0103);
        signature.extend_from_slice(&[0xEE; 32]);
        signer.extend_from_slice(&lp(&lp(&signature)));
        signer.extend_from_slice(&lp(&[0x55; 32]));
        let signers = lp(&lp(&signer));

        // pair = u64 len + u32 id + value
        let mut pair = u64le(signers.len() as u64 + 4);
        pair.extend_from_slice(&u32le(if v3 { ID_V3 } else { ID_V2 }));
        pair.extend_from_slice(&signers);
        // size_of_block 覆盖 pairs + footer + magic，不含块首 u64 自身
        let size_of_block = pair.len() as u64 + 24;
        let mut block = u64le(size_of_block);
        block.extend_from_slice(&pair);
        block.extend_from_slice(&u64le(size_of_block));
        block.extend_from_slice(MAGIC);
        block
    }

    /// [ZIP 内容][签名块][中央目录占位][EOCD]
    fn apk_with_block(block: &[u8]) -> Vec<u8> {
        apk_with_prefix(64, block)
    }

    /// 同上，ZIP 内容部分为 `prefix_len` 字节
    fn apk_with_prefix(prefix_len: usize, block: &[u8]) -> Vec<u8> {
        let mut apk = vec![0u8; prefix_len];
        apk.extend_from_slice(block);
        let cd_offset = apk.len() as u32;
        apk.extend_from_slice(&[0xEE; 8]);
        apk.extend_from_slice(&u32le(0x0605_4b50));
        apk.extend_from_slice(&u16le(0));
        apk.extend_from_slice(&u16le(0));
        apk.extend_from_slice(&u16le(0));
        apk.extend_from_slice(&u16le(0));
        apk.extend_from_slice(&u32le(8)); // cd size
        apk.extend_from_slice(&cd_offset.to_le_bytes());
        apk.extend_from_slice(&u16le(0)); // comment len
        apk
    }

    fn expected_fp(cert: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(cert);
        format_fingerprint(&h.finalize())
    }

    fn temp_apk(tag: &str, data: &[u8]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("lx-integrity-signing-{}-{tag}.apk", std::process::id()));
        std::fs::write(&path, data).unwrap();
        path
    }

    #[test]
    fn extracts_v2_cert_fingerprint() {
        let cert = vec![0x30u8, 0x82, 1, 2, 3, 4, 5, 6, 7, 8];
        let apk = apk_with_block(&signing_block(&cert, false));
        assert_eq!(cert_fingerprint_from_apk(&apk).unwrap(), expected_fp(&cert));
    }

    #[test]
    fn extracts_v3_cert_fingerprint() {
        let cert = vec![0xAAu8; 24];
        let apk = apk_with_block(&signing_block(&cert, true));
        assert_eq!(cert_fingerprint_from_apk(&apk).unwrap(), expected_fp(&cert));
    }

    #[test]
    fn v3_takes_priority_over_v2() {
        let v2_cert = vec![0x11u8; 16];
        let v3_cert = vec![0x22u8; 16];
        // 同一签名块内同时带 v2 与 v3 两对 pair（apksigner 的实际产物形态）
        let mut pairs = Vec::new();
        for (cert, id) in [(&v2_cert, ID_V2), (&v3_cert, ID_V3)] {
            let mut signed_data = lp(&lp(&u32le(0x0103)));
            signed_data.extend_from_slice(&lp(&lp(cert)));
            signed_data.extend_from_slice(&lp(&[]));
            let signers = lp(&lp(&lp(&signed_data)));
            let mut pair = u64le(signers.len() as u64 + 4);
            pair.extend_from_slice(&u32le(id));
            pair.extend_from_slice(&signers);
            pairs.extend_from_slice(&pair);
        }
        let size_of_block = pairs.len() as u64 + 24;
        let mut block = u64le(size_of_block);
        block.extend_from_slice(&pairs);
        block.extend_from_slice(&u64le(size_of_block));
        block.extend_from_slice(MAGIC);
        let apk = apk_with_block(&block);
        assert_eq!(cert_fingerprint_from_apk(&apk).unwrap(), expected_fp(&v3_cert));
    }

    #[test]
    fn apk_without_block_is_none() {
        assert!(cert_fingerprint_from_apk(&apk_with_block(&[0u8; 64])).is_none());
    }

    #[test]
    fn corrupted_block_size_is_none() {
        let cert = vec![0x33u8; 12];
        let mut block = signing_block(&cert, false);
        // 把块首 size 改得与 footer 不一致
        block[0..8].copy_from_slice(&u64le(1));
        assert!(cert_fingerprint_from_apk(&apk_with_block(&block)).is_none());
    }

    #[test]
    fn file_api_matches_in_memory() {
        let cert = vec![0x44u8; 20];
        let apk = apk_with_block(&signing_block(&cert, true));
        let path = temp_apk("file-api", &apk);
        let mut file = File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        assert_eq!(cert_fingerprint_from_file(&mut file, len).unwrap(), expected_fp(&cert));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn file_api_handles_large_apk() {
        // 签名块位于大文件尾部：解析只依赖尾部，前面塞 3MB 内容结果不变
        let cert = vec![0x66u8; 16];
        let apk = apk_with_prefix(3 * 1024 * 1024, &signing_block(&cert, false));
        let path = temp_apk("big", &apk);
        let mut file = File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        assert_eq!(cert_fingerprint_from_file(&mut file, len).unwrap(), expected_fp(&cert));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn fingerprint_format_matches_kotlin() {
        assert_eq!(format_fingerprint(&[0x00, 0x0f, 0xa0, 0xff]), "00:0f:a0:ff");
    }
}
