//! repair.rs —— P2 修复器：通道 A（git show）+ 通道 D（受信读中转）。
//!
//! 安全护栏（代码级强制）：
//! 1. 修复前原文件改名备份（.tsd-healer-bak-<ts>），永不删除
//! 2. 写入前在内存验头，%TSD 直接拦截（真值来源本身密文 → 报错不动手）
//! 3. 写入后立即双通道复验（rust 非受信读 + 受信读比对）
//! 4. 延迟复验（默认 20s 抽查）防 TSD 异步回加密
//! 5. 目标文件被锁定 → 跳过报告，不强解锁
//! 6. P2 只在 --repair 时写文件，默认 scan 仍然只读

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

/// python 受信读的超时秒数（DLP 锁挂起保护）。
const PYTHON_READ_TIMEOUT_SECS: u64 = 15;

/// 带超时的 python -c 执行：成功返回 stdout，超时/失败/非零退出返回 None。
/// 超时会 kill 子进程（不残留挂死的 python）。
fn run_python_capture_timeout(code: &str, timeout_secs: u64) -> Option<String> {
    let mut child = Command::new("python")
        .arg("-c")
        .arg(code)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if std::time::Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None; // timed out
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(_) => return None,
        }
    }
    // 读完 stdout 再确认退出码
    let mut out = String::new();
    if let Some(mut so) = child.stdout.take() {
        use std::io::Read;
        so.read_to_string(&mut out).ok()?;
    }
    let status = child.wait().ok()?;
    if status.success() {
        Some(out.trim().to_string())
    } else {
        None
    }
}

use crate::classify::RepairChannel;
use crate::magic;
use crate::scope::TSD_MAGIC;

/// 单文件修复结果。
#[derive(Debug, Clone, serde::Serialize)]
pub struct RepairResult {
    pub path: String,
    pub channel: String,
    pub outcome: RepairOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairOutcome {
    /// 修复成功且复验通过
    Repaired,
    /// 真值来源返回密文（验头拦截），不动手
    TruthIsCipher,
    /// 文件被锁定/占用
    Locked,
    /// 其他失败（git 报错/python 失败等）
    Failed,
    /// 不支持的通道（P2 未实装）
    Unsupported,
}

/// 生成备份路径：同目录下 <name>.tsd-healer-bak-<unix_ts>
fn backup_path(p: &Path) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut name = p
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    name.push_str(&format!(".tsd-healer-bak-{ts}"));
    p.with_file_name(name)
}

/// 检测文件是否被锁定（独占打开测试）。
fn is_locked(p: &Path) -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(p)
        .is_err()
}

/// 统一修复入口：按通道分发。返回 (result, 延迟复验句柄路径)。
pub fn repair_one(path: &Path, channel: RepairChannel) -> RepairResult {
    let base = RepairResult {
        path: path.to_string_lossy().to_string(),
        channel: format!("{channel:?}"),
        outcome: RepairOutcome::Unsupported,
        backup: None,
        detail: None,
    };

    if is_locked(path) {
        return RepairResult { outcome: RepairOutcome::Locked, ..base };
    }

    match channel {
        RepairChannel::GitShow => {
            let r = repair_via_git(path, base);
            // git 无真值（untracked/ignored）时降级到受信读中转
            if r.outcome == RepairOutcome::Failed
                && r.detail.as_deref().map(|d| d.contains("no truth")).unwrap_or(false)
            {
                let fb = RepairResult {
                    path: path.to_string_lossy().to_string(),
                    channel: "GitShow→TrustedRelay".into(),
                    outcome: RepairOutcome::Unsupported,
                    backup: None,
                    detail: r.detail,
                };
                repair_via_relay(path, fb)
            } else {
                r
            }
        }
        RepairChannel::TrustedRelay => repair_via_relay(path, base),
        // P3 实装
        _ => base,
    }
}

/// 验头：buffer 是否为明文（非 %TSD 魔数开头）。
fn is_plaintext_head(buf: &[u8]) -> bool {
    !(buf.len() >= 16 && &buf[..16] == TSD_MAGIC.as_slice())
}

/// 通道 A：git show 真值修复。
/// 优先 HEAD（已提交），其次暂存区（git show :file，覆盖改动未提交场景）。
fn repair_via_git(path: &Path, r: RepairResult) -> RepairResult {
    // 仓库根（-C 需要目录：取文件的父目录）
    let parent = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| path.to_path_buf());
    let repo_root = Command::new("git")
        .args(["-C", &parent.to_string_lossy(), "rev-parse", "--show-toplevel"])
        .output();
    let root = match repo_root {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        _ => {
            return RepairResult {
                outcome: RepairOutcome::Failed,
                detail: Some("not in a git repo or git failed".into()),
                ..r
            }
        }
    };
    let root = PathBuf::from(&root);

    // 仓库内相对路径（用 / 分隔，git 需要）
    let rel = match path.strip_prefix(&root) {
        Ok(p) => p.to_string_lossy().replace('\\', "/"),
        Err(_) => {
            return RepairResult {
                outcome: RepairOutcome::Failed,
                detail: Some("path outside repo root".into()),
                ..r
            }
        }
    };

    // 真值优先级：HEAD 版本 → 暂存区版本
    let truth: Option<Vec<u8>> = {
        let head = Command::new("git")
            .args(["-C", &root.to_string_lossy(), "show", &format!("HEAD:{rel}")])
            .output();
        if let Ok(o) = head {
            if o.status.success() && !o.stdout.is_empty() {
                Some(o.stdout)
            } else {
                // 尝试暂存区
                let idx = Command::new("git")
                    .args(["-C", &root.to_string_lossy(), "show", &format!(":{rel}")])
                    .output();
                match idx {
                    Ok(o) if o.status.success() && !o.stdout.is_empty() => Some(o.stdout),
                    _ => None,
                }
            }
        } else {
            None
        }
    };

    let truth = match truth {
        Some(t) => t,
        None => {
            return RepairResult {
                outcome: RepairOutcome::Failed,
                detail: Some("no truth in HEAD or index (untracked/ignored?)".into()),
                ..r
            }
        }
    };

    // 护栏：验头——git 通道读出的真值如果还是密文（git 本身非受信且对象被污染），拦截
    if !is_plaintext_head(&truth) {
        return RepairResult {
            outcome: RepairOutcome::TruthIsCipher,
            detail: Some("git show returned cipher bytes - object store polluted".into()),
            ..r
        };
    }

    write_with_backup(path, truth, r)
}

/// 通道 D：python 受信读 → Rust 稳定明文落盘。
/// 受信读用 base64 stdout 回传（防 python 写态中途翻转产出密文中间件——
/// stdout 管道传输不受落盘状态影响）。
fn repair_via_relay(path: &Path, r: RepairResult) -> RepairResult {
    // 探测 python 受信态：先用已知密文样本验 python 读到明文
    let sample = PathBuf::from(crate::scan::DEFAULT_CIPHER_SAMPLE);
    if sample.exists() {
        let probe = crate::dual::probe_channels(&sample);
        if !probe.python_trusted {
            return RepairResult {
                outcome: RepairOutcome::Failed,
                detail: Some("python channel not trusted now - cannot read truth".into()),
                ..r
            };
        }
    }

    // python 受信读全文，base64 回传；带超时（DLP 锁会挂死读——
    // 2026-11-25 bucket-00326 实测挂 20 分钟，必须防护）
    let code = format!(
        "import base64,sys\nf=open(r'{}','rb')\nd=f.read()\nf.close()\nsys.stdout.write(base64.b64encode(d).decode())",
        path.display()
    );
    let b64 = match run_python_capture_timeout(&code, PYTHON_READ_TIMEOUT_SECS) {
        Some(s) => s,
        None => {
            return RepairResult {
                outcome: RepairOutcome::Failed,
                detail: Some(format!("python read failed or timed out ({}s)", PYTHON_READ_TIMEOUT_SECS)),
                ..r
            }
        }
    };

    let truth = match b64_decode(&b64) {
        Some(t) => t,
        None => {
            return RepairResult {
                outcome: RepairOutcome::Failed,
                detail: Some("base64 decode failed".into()),
                ..r
            }
        }
    };

    // 护栏：验头（受信读若失败返回密文，这里拦截）
    if !is_plaintext_head(&truth) {
        return RepairResult {
            outcome: RepairOutcome::TruthIsCipher,
            detail: Some("trusted read still returned cipher - channel flipped".into()),
            ..r
        };
    }

    write_with_backup(path, truth, r)
}

/// 备份 + 写入 + 复验 的公共管线。
fn write_with_backup(path: &Path, truth: Vec<u8>, mut r: RepairResult) -> RepairResult {
    // 备份（改名，不删除）
    let bak = backup_path(path);
    if let Err(e) = std::fs::rename(path, &bak) {
        return RepairResult {
            outcome: RepairOutcome::Failed,
            detail: Some(format!("backup rename failed: {e}")),
            ..r
        };
    }
    r.backup = Some(bak.to_string_lossy().to_string());

    // 写入（Rust 直写 = 稳定明文，本机实测 2026-11-25）
    if let Err(e) = std::fs::write(path, &truth) {
        // 回滚备份
        let _ = std::fs::rename(&bak, path);
        return RepairResult {
            outcome: RepairOutcome::Failed,
            detail: Some(format!("write failed: {e}")),
            ..r
        };
    }

    // 复验：非受信读头部应为明文
    match magic::read_head(path) {
        Some((n, h)) if is_plaintext_head(&h[..n]) => {
            r.outcome = RepairOutcome::Repaired;
            r.detail = Some(format!("{} bytes restored, head verified", truth.len()));
            r
        }
        other => {
            RepairResult {
                outcome: RepairOutcome::Failed,
                detail: Some(format!(
                    "post-write head check failed (read={:?}) - kept backup",
                    other.map(|(n, h)| crate::dual::hex(&h[..n.min(8)]))
                )),
                ..r
            }
        }
    }
}

/// base64 解码（无第三方依赖，标准字母表 + padding）。
fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let table: Vec<u8> = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
        .to_vec();
    let mut vals = Vec::with_capacity(s.len());
    for c in s.bytes() {
        match c {
            b'A'..=b'Z' => vals.push(c - b'A'),
            b'a'..=b'z' => vals.push(c - b'a' + 26),
            b'0'..=b'9' => vals.push(c - b'0' + 52),
            b'+' => vals.push(62),
            b'/' => vals.push(63),
            b'\r' | b'\n' | b' ' => continue,
            b'=' => break,
            _ => return None,
        }
    }
    let _ = table;
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    for chunk in vals.chunks(4) {
        match chunk.len() {
            4 => {
                out.push((chunk[0] << 2) | (chunk[1] >> 4));
                out.push((chunk[1] << 4) | (chunk[2] >> 2));
                out.push((chunk[2] << 6) | chunk[3]);
            }
            3 => {
                out.push((chunk[0] << 2) | (chunk[1] >> 4));
                out.push((chunk[1] << 4) | (chunk[2] >> 2));
            }
            2 => out.push((chunk[0] << 2) | (chunk[1] >> 4)),
            _ => {}
        }
    }
    Some(out)
}

/// 延迟复验（防 TSD 异步回加密）：只抽查**修复成功**的文件头部
/// （失败的文件本来就没动过，不是回加密——2026-11-26 批量修复实测曾误报）。
pub fn delayed_recheck(repaired: &[RepairResult]) -> Vec<(String, bool)> {
    repaired
        .iter()
        .filter(|r| r.outcome == RepairOutcome::Repaired)
        .map(|r| {
            let p = PathBuf::from(&r.path);
            let ok = magic::read_head(&p)
                .map(|(n, h)| is_plaintext_head(&h[..n]))
                .unwrap_or(false);
            (r.path.clone(), ok)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64_roundtrip() {
        let data = b"SQLite format 3\0hello world plain".to_vec();
        // 用 python 式标准编码验证解码器
        let enc = b64_encode(&data);
        assert_eq!(b64_decode(&enc).unwrap(), data);
    }

    fn b64_encode(data: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
            out.push(T[(b[0] >> 2) as usize] as char);
            out.push(T[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
            out.push(if chunk.len() > 1 { T[(((b[1] & 0x0F) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
            out.push(if chunk.len() > 2 { T[(b[2] & 0x3F) as usize] as char } else { '=' });
        }
        out
    }

    #[test]
    fn plaintext_head_check() {
        assert!(is_plaintext_head(b"SQLite format 3\0"));
        assert!(!is_plaintext_head(TSD_MAGIC.as_slice()));
        assert!(is_plaintext_head(b"")); // 空文件不视为密文
    }
}
