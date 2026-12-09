//! repair.rs —— P2 修复器：通道 A（git show）+ 通道 D（受信读中转）。
//!
//! 安全护栏（代码级强制）：
//! 1. 写入前先改名原文件为备份（.tsd-healer-bak-<ts>），写入失败回滚
//! 2. 通道差异化备份策略（v1.2.0）：relay/batch 通道真值=原文件全字节受信读
//!    转写，修复成功即明文已重建，密文态 bak 无可兑现价值 → 成功即删；
//!    git 通道真值来自 HEAD/暂存区（可能比磁盘版本旧）→ 保留 bak
//! 3. 写入前在内存验头，%TSD 直接拦截（真值来源本身密文 → 报错不动手）
//! 4. 写入后立即双通道复验（rust 非受信读 + 受信读比对）
//! 5. 延迟复验（默认 20s 抽查）防 TSD 异步回加密
//! 6. 目标文件被锁定 → 跳过报告，不强解锁
//! 7. P2 只在 --repair 时写文件，默认 scan 仍然只读

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

/// python 受信读的超时秒数（DLP 锁挂起保护）。
const PYTHON_READ_TIMEOUT_SECS: u64 = 15;

/// 供 verify.rs / detect.rs 复用的带 stdin python 执行入口
/// （路径经 stdin 传递防注入 + 超时强杀 + stdout 读线程防管道死锁）。
pub fn run_python_stdin_public(code: &str, stdin_data: &str, timeout_secs: u64) -> Option<String> {
    run_python_piped(code, stdin_data, timeout_secs)
}

// ── P3 批量修复（性能通道）──────────────────────────────────────────
// 单文件修复 ~3.7s（每文件一次 python 探测 + 一次 python 读 + 两次 git 调用），
// 88K 文件不可行。批量模式：一次 python 子进程处理整批（受信读 + base64
// 回传清单），rust 侧统一写入与复验，只保留每文件的备份与验头护栏。

/// 批量修复结果（与 RepairResult 兼容的轻量统计）。
#[derive(Debug, Default, serde::Serialize)]
pub struct BatchResult {
    pub repaired: usize,
    pub failed: usize,
    pub locked: usize,
    /// force 模式：磁盘已等于真值的幂等跳过数（含豁免语义跳过，v1.3.0）
    pub plain_skipped: usize,
    /// 修复成功的文件路径（延迟复验只查这些——锁定/失败件头仍是密文，
    /// 混入抽样会误报「疑似回加密」）
    pub repaired_paths: Vec<String>,
    /// 失败明细（路径 → 原因），最多记录 50 条防刷屏
    pub failures: Vec<(String, String)>,
}

/// 带超时的 python 执行（stdin 喂数据，stdout 收结果）。
/// stdout 用读线程并发排空——否则大输出填满管道缓冲（64KB）会死锁
/// （python 阻塞在 write，rust 等待进程退出，2026-11-26 批量试点实测卡死 7 分钟）。
fn run_python_piped(code: &str, stdin_data: &str, timeout_secs: u64) -> Option<String> {
    use std::io::Write;
    let mut child = Command::new("python")
        .arg("-c")
        .arg(code)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    // stdout 读线程：进程退出前后持续排空管道
    let stdout_handle = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        if let Some(mut so) = stdout_handle {
            use std::io::Read;
            let _ = so.read_to_string(&mut out);
        }
        out
    });

    // stdin 喂数据（子进程读不完就退出时忽略 BrokenPipe）
    if let Some(mut si) = child.stdin.take() {
        let _ = si.write_all(stdin_data.as_bytes());
    }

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
    let status = child.wait().ok()?;
    let out = reader.join().unwrap_or_default();
    if status.success() {
        Some(out.trim().to_string())
    } else {
        None
    }
}

/// 批量强制 git 导出（--force-export，v1.3.0）：逐文件走单文件管线——
/// git 通道绕过豁免导出 HEAD/暂存区真值，**不依赖 python 受信态**（真值
/// 来自 git show，写入是 rust 非受信直写）；其余通道按各自语义分诊
/// （relay 在 python 非受信时逐件失败并给出原因，不中止整批）。
/// 护栏与单文件完全一致：锁定跳过、验头拦截、备份保留、写入后复验。
pub fn repair_batch_force(paths: &[PathBuf]) -> BatchResult {
    let mut res = BatchResult::default();
    let opts = RepairOpts { force_export: true };
    for p in paths {
        let channel = crate::classify::classify(p).channel;
        let r = repair_one_opts(p, channel, &opts);
        match r.outcome {
            RepairOutcome::Repaired => {
                res.repaired += 1;
                res.repaired_paths.push(r.path.clone());
            }
            RepairOutcome::Locked => res.locked += 1,
            // force 幂等跳过 / 豁免语义跳过：均计入游标消费量
            RepairOutcome::AlreadyPlain | RepairOutcome::GitNormalState => res.plain_skipped += 1,
            _ => {
                res.failed += 1;
                if res.failures.len() < 50 {
                    res.failures.push((r.path, r.detail.unwrap_or_else(|| "unknown".into())));
                }
            }
        }
    }
    res
}

/// 批量受信读转写修复。前提：调用方已确认 python 受信（probe 一次）。
/// 每批建议 ≤ 2000 文件（python 内存读 + stdout 传输量控制）。
pub fn repair_batch(paths: &[PathBuf]) -> BatchResult {
    let mut res = BatchResult::default();

    if paths.is_empty() {
        return res;
    }

    // 1) python 批量受信读：manifest JSON 经 stdin 传入（防注入），
    //    输出 base64(JSON{path: b64content})
    let manifest = serde_json::to_string(
        &paths.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>(),
    )
    .unwrap_or_default();
    let code = r#"
import base64, json, sys
manifest = json.load(sys.stdin)
out = {}
for p in manifest:
    try:
        with open(p, 'rb') as f:
            out[p] = base64.b64encode(f.read()).decode()
    except Exception as e:
        out[p] = 'ERR:' + str(e)
sys.stdout.write(base64.b64encode(json.dumps(out).encode()).decode())
"#;
    let Some(b64) = run_python_piped(code, &manifest, 600) else {
        res.failed = paths.len();
        res.failures.push(("batch".into(), "python batch read failed/timed out".into()));
        return res;
    };
    let decoded = match b64_decode(&b64) {
        Some(d) => d,
        None => {
            res.failed = paths.len();
            res.failures.push(("batch".into(), "base64 decode failed".into()));
            return res;
        }
    };
    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(&decoded) else {
        res.failed = paths.len();
        res.failures.push(("batch".into(), "payload json parse failed".into()));
        return res;
    };

    // 2) rust 侧逐文件写入 + 验头 + 备份（护栏与单文件通道完全一致）
    for path in paths {
        let key = path.to_string_lossy().to_string();
        let Some(v) = payload.get(&key).and_then(|v| v.as_str()) else {
            res.failed += 1;
            if res.failures.len() < 50 {
                res.failures.push((key, "missing in payload".into()));
            }
            continue;
        };
        if let Some(e) = v.strip_prefix("ERR:") {
            res.locked += 1; // python 读失败 = 锁/DLP
            if res.failures.len() < 50 {
                res.failures.push((key, e.to_string()));
            }
            continue;
        }
        let Some(truth) = b64_decode(v) else {
            res.failed += 1;
            if res.failures.len() < 50 {
                res.failures.push((key, "per-file b64 decode failed".into()));
            }
            continue;
        };
        // 护栏：验头
        if !is_plaintext_head(&truth) {
            res.failed += 1;
            if res.failures.len() < 50 {
                res.failures.push((key, "truth is cipher (channel flipped)".into()));
            }
            continue;
        }
        // 锁检测 + 备份 + 写入 + 复验（复用单文件管线）
        if is_locked(path) {
            res.locked += 1;
            if res.failures.len() < 50 {
                res.failures.push((key, "locked".into()));
            }
            continue;
        }
        let r = RepairResult {
            path: key.clone(),
            channel: "BatchRelay".into(),
            outcome: RepairOutcome::Unsupported,
            backup: None,
            detail: None,
        };
        let done = write_with_backup(path, truth, r, BackupPolicy::DeleteOnSuccess);
        if done.outcome == RepairOutcome::Repaired {
            res.repaired += 1;
            res.repaired_paths.push(key);
        } else if done.outcome == RepairOutcome::Locked {
            // v1.2.1：rename/write 共享冲突（如 db-wal 被占用）归锁定，
            // 不再虚增每日「真实失败」
            res.locked += 1;
            if res.failures.len() < 50 {
                res.failures.push((key, done.detail.unwrap_or_else(|| "locked".into())));
            }
        } else {
            res.failed += 1;
            if res.failures.len() < 50 {
                res.failures.push((key, done.detail.unwrap_or_default()));
            }
        }
    }
    res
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
    /// git 正常态密文：tracked & clean（受信 git 写出的常态），豁免不修
    /// （2026-11-26 用户决策：git 自读正常，仅磁盘态密文，无需处理）
    GitNormalState,
    /// 磁盘字节已等于真值（force-export 幂等跳过，v1.3.0）
    AlreadyPlain,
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

/// 修复行为选项（v1.3.0）。
#[derive(Default, Clone, Copy)]
pub struct RepairOpts {
    /// 强制 git 明文导出写回（--force-export）：绕过 git 正常态豁免，
    /// tracked & clean 件也导出 HEAD/暂存区真值落盘。动机：目标是磁盘
    /// 明文可读性（非受信进程也要读），而豁免只保证 git 自读正常。
    /// 真值来自 git show（不依赖 python 受信态），写入是 rust 非受信
    /// 直写 = 稳定明文。仅影响 git 通道，relay 通道语义不变。
    pub force_export: bool,
}

/// 统一修复入口（默认选项）：按通道分发。
pub fn repair_one(path: &Path, channel: RepairChannel) -> RepairResult {
    repair_one_opts(path, channel, &RepairOpts::default())
}

/// 统一修复入口（带选项）：按通道分发。
pub fn repair_one_opts(path: &Path, channel: RepairChannel, opts: &RepairOpts) -> RepairResult {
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
            let r = repair_via_git(path, base, opts.force_export);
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
        // P3（2026-11-26）：npm/pip/build 三类真值同源——文件本体可受信读出
        // 明文（node_modules/site-packages/构建产物都不在 git 管辖内，但磁盘
        // 上的密文本体经受信读即为真值），统一走受信读转写管线。
        // npm tarball 重装法与 pip 重装法成本高且会覆盖本地 patch，转写是
        // 最小侵入手段。
        RepairChannel::NpmTarball | RepairChannel::PipRecord | RepairChannel::BuildRewrite => {
            let r = RepairResult {
                channel: format!("{channel:?}→TrustedRelay"),
                ..base
            };
            repair_via_relay(path, r)
        }
        RepairChannel::TrustedRelay => repair_via_relay(path, base),
        RepairChannel::ReportOnly => base, // 无真值来源，只报告不动手
    }
}

/// 验头：buffer 是否为明文（非 %TSD 魔数开头）。
fn is_plaintext_head(buf: &[u8]) -> bool {
    !(buf.len() >= 16 && &buf[..16] == TSD_MAGIC.as_slice())
}

/// tracked & clean 判定（git 正常态豁免核心判据）。
/// 判据：`git ls-files --error-unmatch` 成功（tracked）且
/// `git status --porcelain -- <file>` 输出为空（clean）。
/// 豁免只对 tracked 文件生效（untracked 的本来就走降级通道）。
fn tracked_and_clean(root: &Path, rel: &str) -> bool {
    let ls = Command::new("git")
        .args(["-C", &root.to_string_lossy(), "ls-files", "--error-unmatch", rel])
        .output();
    let tracked = matches!(ls, Ok(o) if o.status.success());
    if !tracked {
        return false;
    }
    let st = Command::new("git")
        .args(["-C", &root.to_string_lossy(), "status", "--porcelain", "--", rel])
        .output();
    matches!(st, Ok(o) if o.status.success() && o.stdout.is_empty())
}

/// git 正常态判定（供批量通道豁免）：文件在 git 仓库内且 tracked & clean。
/// 磁盘密文是受信 git 写出的常态（git 自读透明），转写只会制造无意义的
/// 备份累积，批量修复前应剔除。非 git 仓库 / untracked / 有改动 → false。
pub fn is_git_normal_state(path: &Path) -> bool {
    let parent = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| path.to_path_buf());
    let repo_root = Command::new("git")
        .args(["-C", &parent.to_string_lossy(), "rev-parse", "--show-toplevel"])
        .output();
    let Ok(o) = repo_root else { return false };
    if !o.status.success() {
        return false;
    }
    let root = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim().to_string());
    let Ok(rel) = path.strip_prefix(&root) else { return false };
    tracked_and_clean(&root, &rel.to_string_lossy().replace('\\', "/"))
}

/// 通道 A：git show 真值修复。
/// 优先 HEAD（已提交），其次暂存区（git show :file，覆盖改动未提交场景）。
/// force_export=true（v1.3.0）时绕过 git 正常态豁免并启用字节级幂等。
fn repair_via_git(path: &Path, r: RepairResult, force_export: bool) -> RepairResult {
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

    // ── git 正常态豁免（2026-11-26 用户决策）──
    // tracked 且不在 git status 改动集 → git 自读正常，磁盘密文是受信 git
    // 写出的常态，无需修复（豁免只对 tracked 文件生效，untracked 走降级通道）。
    // --force-export（v1.3.0）绕过豁免：目标从「git 自读正常」切换为
    // 「磁盘明文可读」（非受信进程如 python/IDE 也要读），真值照常导出。
    if !force_export && tracked_and_clean(&root, &rel) {
        return RepairResult {
            outcome: RepairOutcome::GitNormalState,
            detail: Some("tracked & clean - git reads fine, on-disk cipher is normal state".into()),
            ..r
        };
    }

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

    // force 幂等（v1.3.0）：磁盘字节已等于真值 → 跳过写回（重跑不产生
    // 无谓 bak）。读失败（锁定/权限）不跳过，交写入路径分诊。
    if force_export {
        if let Ok(cur) = std::fs::read(path) {
            if cur == truth {
                return RepairResult {
                    outcome: RepairOutcome::AlreadyPlain,
                    detail: Some("disk bytes already equal git truth (force idempotent skip)".into()),
                    ..r
                };
            }
        }
    }

    write_with_backup(path, truth, r, BackupPolicy::Keep)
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

    // python 受信读全文，base64 回传；路径经 stdin 传递（防 -c 拼接注入：
    // 文件名含单引号会破坏脚本语法），带超时（DLP 锁会挂死读——
    // 2026-11-25 bucket-00326 实测挂 20 分钟，必须防护）
    let code = "import base64,sys\np=sys.stdin.readline().rstrip(chr(10)+chr(13))\nf=open(p,'rb')\nd=f.read()\nf.close()\nsys.stdout.write(base64.b64encode(d).decode())";
    let b64 = match run_python_piped(code, &format!("{}\n", path.display()), PYTHON_READ_TIMEOUT_SECS) {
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

    write_with_backup(path, truth, r, BackupPolicy::DeleteOnSuccess)
}

/// 备份策略（v1.2.0 通道差异化，2026-11-30 用户决策）。
/// DeleteOnSuccess：relay/batch 真值=全字节受信读转写，修复成功即明文已
/// 完整重建，密文态 bak 无法再解密出信息，成功后立即删（防 4000+ 堆积）。
/// Keep：git 通道真值来自 HEAD/暂存区，可能比磁盘版本旧（未提交改动场景），
/// 修复失败/回滚时 bak 是唯一恢复手段 → 保留。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupPolicy {
    /// 修复成功后删除备份（relay/batch 通道）
    DeleteOnSuccess,
    /// 备份保留（git 通道 + 所有失败路径）
    Keep,
}

/// 备份 + 写入 + 复验 的公共管线。
fn write_with_backup(path: &Path, truth: Vec<u8>, mut r: RepairResult, policy: BackupPolicy) -> RepairResult {
    // 备份（改名，不删除）
    let bak = backup_path(path);
    if let Err(e) = std::fs::rename(path, &bak) {
        return RepairResult {
            outcome: if is_sharing_violation(&e) {
                RepairOutcome::Locked
            } else {
                RepairOutcome::Failed
            },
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
            outcome: if is_sharing_violation(&e) {
                RepairOutcome::Locked
            } else {
                RepairOutcome::Failed
            },
            detail: Some(format!("write failed: {e}")),
            ..r
        };
    }

    // 复验：非受信读头部应为明文
    match magic::read_head(path) {
        Some((n, h)) if is_plaintext_head(&h[..n]) => {
            // P3：格式级回归验证（SQLite integrity_check / JSON 解析 / pyc magic）。
            // Failed 时与备份件比对兜底：备份件同样失败 → 源文件固有格式问题
            //（如 trailing comma），转写内容保真即算通过（2026-11-26 批量实测
            //.eslintrc/tsconfig.json 误报教训）。
            let (v, detail) = crate::verify::verify(path);
            match v {
                crate::verify::VerifyOutcome::Failed => {
                    if backup_same_failure(r.backup.as_deref()) {
                        r.outcome = RepairOutcome::Repaired;
                        r.detail = Some(format!(
                            "{} bytes restored, head verified (source-inherent format quirk, backup matches)",
                            truth.len()
                        ));
                        maybe_delete_backup(&mut r, policy);
                        r
                    } else {
                        RepairResult {
                            outcome: RepairOutcome::Failed,
                            detail: detail.map(|d| format!("format verify failed: {d} - kept backup")),
                            ..r
                        }
                    }
                }
                _ => {
                    r.outcome = RepairOutcome::Repaired;
                    r.detail = Some(match detail {
                        Some(d) => format!("{} bytes restored, head verified, {d}", truth.len()),
                        None => format!("{} bytes restored, head verified", truth.len()),
                    });
                    maybe_delete_backup(&mut r, policy);
                    r
                }
            }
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

/// 按策略在修复成功后删备份。DLP 拦 rust unlink 时不影响修复结果
/// （明文本体已落盘），只记入 detail；残余 bak 由 bak-gc 常规轮次兜底。
fn maybe_delete_backup(r: &mut RepairResult, policy: BackupPolicy) {
    if policy != BackupPolicy::DeleteOnSuccess {
        return;
    }
    if let Some(b) = r.backup.take() {
        match std::fs::remove_file(&b) {
            Ok(()) => {
                r.detail = Some(format!(
                    "{}, backup auto-removed",
                    r.detail.take().unwrap_or_default()
                ));
            }
            Err(_) => {
                r.detail = Some(format!(
                    "{}, backup removal deferred (DLP?) - bak-gc will collect",
                    r.detail.take().unwrap_or_default()
                ));
            }
        }
    }
}

/// 兜底比对：备份件（修复前原件，密文态）做同样的格式验证，同样失败 →
/// 源文件固有格式问题（如 trailing comma），转写内容保真即通过。
/// 转写保真由验头 + 字节数还原（detail 中的 N bytes restored）保证。
/// v1.2.1：bak 是密文态，rust 非受信读头被 %TSD 魔数短路成 Skipped、
/// python 永不执行 → 此前恒 false（安全网失效，11-28 批次 34 个 JSONC
/// 件误报 format-verify 失败）。改经 python 受信读做同一套检查。
fn backup_same_failure(backup: Option<&str>) -> bool {
    let Some(b) = backup else { return false };
    let bp = PathBuf::from(b);
    if !bp.exists() {
        return false;
    }
    crate::verify::backup_format_also_fails(&bp).unwrap_or(false)
}

/// Windows 共享冲突（ERROR_SHARING_VIOLATION=32 / ERROR_LOCK_VIOLATION=33）：
/// 文件被其他进程占用（如 SQLite db-wal 被 edge-sync 持有）。此前计入
/// 真实失败，每日日报「被占用」件虚增失败率（2026-12-01 复盘）——归锁定。
fn is_sharing_violation(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(32) | Some(33))
}

/// base64 解码（无第三方依赖，标准字母表 + padding）。
/// 公开给 bak_gc.rs 复用（python 兜底通道的结果解析）。
pub fn b64_decode_public(s: &str) -> Option<Vec<u8>> {
    b64_decode(s)
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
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

    #[test]
    fn b64_known_vectors() {
        // 硬编码标准 base64 基准（与 python base64.b64encode 输出一致），
        // 防止 encode/decode 对称性 bug 自证通过
        assert_eq!(b64_decode("aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
        assert_eq!(b64_decode("aGVsbG8=").unwrap(), b"hello");
        // python 侧对密文魔数的标准编码
        use crate::scope::TSD_MAGIC;
        let py_enc = {
            const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = String::new();
            for chunk in TSD_MAGIC.as_slice().chunks(3) {
                let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
                out.push(T[(b[0] >> 2) as usize] as char);
                out.push(T[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
                out.push(if chunk.len() > 1 { T[(((b[1] & 0x0F) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
                out.push(if chunk.len() > 2 { T[(b[2] & 0x3F) as usize] as char } else { '=' });
            }
            out
        };
        assert_eq!(b64_decode(&py_enc).unwrap(), TSD_MAGIC.as_slice());
        // 带换行/空白（stdout 回传可能被终端污染）
        assert_eq!(b64_decode("aGVs\r\nbG8=\n").unwrap(), b"hello");
        // 非法字符拒绝
        assert!(b64_decode("aGVs!bG8=").is_none());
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
