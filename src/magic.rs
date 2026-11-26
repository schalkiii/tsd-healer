//! magic.rs —— L1 魔数探测：16B pread 判定 TSD 密文。

use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::scope::TSD_MAGIC;

/// 头部读取大小。TSD 魔数 16 字节；读 32 字节顺带覆盖常见明文魔数判定。
pub const HEAD_LEN: usize = 32;

/// L1 探测结果。
#[derive(Debug, Clone)]
pub enum MagicVerdict {
    /// 密文实锤：头部就是 %TSD-Header-###%
    Cipher,
    /// 头部正常明文（给出识别出的类型，供 L2 决策与报告）
    Plain { kind: HeadKind },
}

/// 常见明文文件头类型（用于报告可读性 + L2 触发条件）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum HeadKind {
    Sqlite,
    Json,
    Text,
    Binary,
    Empty,
    Unknown,
}

/// 读文件头 HEAD_LEN 字节（栈上缓冲，零堆分配——热路径每文件调用一次）。
/// 返回 (有效长度, 满数组)，调用方按长度切片。失败返回 None（权限/占用等）。
pub fn read_head(path: &Path) -> Option<(usize, [u8; HEAD_LEN])> {
    let mut f = File::open(path).ok()?;
    let mut buf = [0u8; HEAD_LEN];
    let n = f.read(&mut buf).ok()?;
    Some((n, buf))
}

/// L1 判定。
pub fn classify_head(head: &[u8]) -> MagicVerdict {
    if head.len() >= 16 && &head[..16] == TSD_MAGIC.as_slice() {
        return MagicVerdict::Cipher;
    }
    MagicVerdict::Plain { kind: head_kind(head) }
}

pub fn head_kind(head: &[u8]) -> HeadKind {
    if head.is_empty() {
        return HeadKind::Empty;
    }
    if head.starts_with(b"SQLite format 3\0") {
        return HeadKind::Sqlite;
    }
    // JSON 开头（允许 BOM/空白前缀）
    let trimmed = head
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map(|i| &head[i..])
        .unwrap_or(head);
    if !trimmed.is_empty() && (trimmed[0] == b'{' || trimmed[0] == b'[') {
        return HeadKind::Json;
    }
    if head.iter().all(|b| *b == 0x09 || *b == 0x0a || *b == 0x0d || b.is_ascii()) {
        return HeadKind::Text;
    }
    HeadKind::Binary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_tsd_magic() {
        let mut h = vec![0u8; 32];
        h[..16].copy_from_slice(TSD_MAGIC);
        assert!(matches!(classify_head(&h), MagicVerdict::Cipher));
    }

    #[test]
    fn detects_sqlite_and_json() {
        let sqlite = b"SQLite format 3\0\x10\x00";
        assert_eq!(head_kind(sqlite), HeadKind::Sqlite);
        assert_eq!(head_kind(b"  {\"a\":1}"), HeadKind::Json);
        assert_eq!(head_kind(b"fn main() {}"), HeadKind::Text);
    }
}
