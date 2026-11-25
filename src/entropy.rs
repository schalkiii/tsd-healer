//! entropy.rs —— L2 熵抽验：头明文的大文件抽中段 3 个偏移，识别「部分密文态」。
//!
//! 背景：2026-11-25 zcode db.sqlite 实测——头部是正常 SQLite 明文，数据页全密文。
//! L1 会漏掉这类文件，L2 用「中段高熵 + 无结构」做疑似判定，L3 双通道实锤。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// 进入 L2 的最小文件大小：小于它的文件双通道读也便宜，不值得采样。
pub const L2_MIN_SIZE: u64 = 64 * 1024;

/// 每个采样窗口大小。
const WINDOW: u64 = 4096;

/// 采样相对偏移（文件大小的百分比位置）。
const OFFSETS: &[f64] = &[0.25, 0.5, 0.75];

/// L2 结果。
#[derive(Debug, Clone)]
pub struct EntropySample {
    pub max_entropy: f64,
    pub max_printable_ratio: f64,
    pub max_zero_ratio: f64,
}

/// 对头明文的大文件做 3×4KB 采样。返回 None 表示读失败。
pub fn sample(path: &Path, size: u64) -> Option<EntropySample> {
    let mut f = File::open(path).ok()?;
    let mut max_e = 0.0f64;
    let mut max_p = 0.0f64;
    let mut max_z = 0.0f64;
    let mut buf = vec![0u8; WINDOW as usize];

    for &off in OFFSETS {
        let abs = ((size as f64) * off) as u64;
        let abs = abs.saturating_sub(WINDOW / 2).min(size.saturating_sub(WINDOW));
        if f.seek(SeekFrom::Start(abs)).is_err() {
            continue;
        }
        let mut filled = 0usize;
        while filled < buf.len() {
            match f.read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(_) => return None,
            }
        }
        if filled == 0 {
            continue;
        }
        let s = &buf[..filled];
        max_e = max_e.max(shannon_entropy(s));
        max_p = max_p.max(s.iter().filter(|b| b.is_ascii_graphic() || **b == b' ').count() as f64 / filled as f64);
        max_z = max_z.max(s.iter().filter(|b| **b == 0).count() as f64 / filled as f64);
    }
    Some(EntropySample { max_entropy: max_e, max_printable_ratio: max_p, max_zero_ratio: max_z })
}

/// Shannon 熵（bits/byte，0..8）。
pub fn shannon_entropy(data: &[u8]) -> f64 {
    let mut freq = [0usize; 256];
    for &b in data {
        freq[b as usize] += 1;
    }
    let n = data.len() as f64;
    let mut e = 0.0f64;
    for &c in freq.iter() {
        if c > 0 {
            let p = c as f64 / n;
            e -= p * p.log2();
        }
    }
    e
}

impl EntropySample {
    /// 疑似密文：高熵 + 不可打印（压缩/媒体文件已在 L0 被裁剪，这里主要防
    /// 少量漏网压缩格式；最终由 L3 实锤，不误下定论）。
    pub fn is_suspect(&self) -> bool {
        self.max_entropy > 7.2 && self.max_printable_ratio < 0.05 && self.max_zero_ratio < 0.10
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entropy_of_plain_text_is_low() {
        let text = b"hello world, this is plain text with structure".repeat(50);
        assert!(shannon_entropy(&text) < 5.0);
    }

    #[test]
    fn entropy_of_pseudorandom_is_high() {
        // xorshift 伪随机字节
        let mut x: u64 = 0x9E3779B97F4A7C15;
        let data: Vec<u8> = (0..4096)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect();
        assert!(shannon_entropy(&data) > 7.5);
    }

    #[test]
    fn suspect_rule() {
        let s = EntropySample { max_entropy: 7.9, max_printable_ratio: 0.01, max_zero_ratio: 0.01 };
        assert!(s.is_suspect());
        let t = EntropySample { max_entropy: 6.0, max_printable_ratio: 0.9, max_zero_ratio: 0.0 };
        assert!(!t.is_suspect());
    }
}
