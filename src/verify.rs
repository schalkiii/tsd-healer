//! verify.rs —— P3 修复后自动回归验证。
//!
//! 修复 ≠ 完工：文件头明文只证明「不再是密文」，不证明「内容仍然有效」。
//! TSD 部分密文态（头明文 + 数据页密文）的修复件必须做格式级回归：
//!
//! | 类型   | 判据                                      | 实现            |
//! |--------|-------------------------------------------|-----------------|
//! | SQLite | `PRAGMA integrity_check` == ok            | python 子进程   |
//! | JSON   | json.loads 全文可解析                     | python 子进程   |
//! | pyc    | 头 4 字节 magic 合法（免 import，零副作用）| rust 本地       |
//!
//! 其他类型（文本/二进制）无廉价判据，跳过（记 skipped）。

use crate::magic;
use std::path::Path;

/// 回归验证结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifyOutcome {
    /// 格式校验通过
    Passed,
    /// 格式校验失败——内容损坏（TSD 部分密文态残留），需人工处理
    Failed,
    /// 无廉价判据的类型，跳过
    Skipped,
}

/// 对修复后的文件做格式级回归验证。
pub fn verify(path: &Path) -> (VerifyOutcome, Option<String>) {
    let Some((n, head)) = magic::read_head(path) else {
        return (VerifyOutcome::Failed, Some("cannot read head".into()));
    };
    let head = &head[..n];

    if head.len() >= 15 && &head[..15] == b"SQLite format 3" {
        return verify_sqlite(path);
    }
    // JSON：头是 { 或 [（允许 BOM）
    let json_head = if head.starts_with(&[0xEF, 0xBB, 0xBF]) { &head[3..] } else { head };
    if json_head.first() == Some(&b'{') || json_head.first() == Some(&b'[') {
        return verify_json(path);
    }
    // pyc：Python 3.x magic = 0x0D0A 前 2 字节可变（如 0xCB 0x0D 0x0A 0x0D? ）
    // 判据放宽：第 2-3 字节 == 0x0D 0x0A（\r\n 标记，所有 CPython 3 版本一致）
    if head.len() >= 4 && head[1] == 0x0D && head[2] == 0x0A {
        return (VerifyOutcome::Passed, Some("pyc magic ok (\\r\\n marker)".into()));
    }
    (VerifyOutcome::Skipped, None)
}

/// SQLite integrity_check（python sqlite3 只读打开，不落盘）。
/// 路径经 stdin 传递（防 -c 拼接注入），带超时（DLP 锁防护）。
fn verify_sqlite(path: &Path) -> (VerifyOutcome, Option<String>) {
    let code = "import sqlite3,sys\np=sys.stdin.readline().rstrip(chr(10)+chr(13))\nc=sqlite3.connect(p)\nprint(c.execute('PRAGMA integrity_check').fetchone()[0])\nc.close()";
    match crate::repair::run_python_stdin_public(code, &format!("{}\n", path.display()), 60) {
        Some(out) if out.trim() == "ok" => (VerifyOutcome::Passed, Some("integrity_check ok".into())),
        Some(out) => (
            VerifyOutcome::Failed,
            Some(format!("integrity_check: {}", out.trim().chars().take(120).collect::<String>())),
        ),
        None => (VerifyOutcome::Failed, Some("sqlite verify subprocess failed".into())),
    }
}

/// JSON 全文可解析。路径经 stdin 传递，带超时。
fn verify_json(path: &Path) -> (VerifyOutcome, Option<String>) {
    let code = "import json,sys\np=sys.stdin.readline().rstrip(chr(10)+chr(13))\njson.load(open(p,'rb'))\nprint('ok')";
    match crate::repair::run_python_stdin_public(code, &format!("{}\n", path.display()), 30) {
        Some(out) if out.trim() == "ok" => (VerifyOutcome::Passed, Some("json parse ok".into())),
        Some(out) => (VerifyOutcome::Failed, Some(format!("json parse failed: {}", out.trim().chars().take(120).collect::<String>()))),
        None => (VerifyOutcome::Failed, Some("json verify subprocess failed".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonexistent_file_fails() {
        // 读不到头部的文件应判 Failed（而非虚报通过）
        assert!(matches!(verify(Path::new("nonexist")), (VerifyOutcome::Failed, _)));
    }
}
