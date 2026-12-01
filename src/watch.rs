//! watch.rs —— P3 增量监控。
//!
//! 原计划 NTFS USN Change Journal，实测需管理员权限（fsutil 拒绝访问），
//! 降级为 mtime 增量轮询：密文的诞生必然伴随一次受信进程写入（mtime 更新），
//! 因此「checkpoint 之后的 mtime」是密文文件的充分代理信号。
//!
//! 结构：
//! - 状态文件 .tsd-healer-state.json 记录上次扫描完成时刻（epoch secs）
//! - 每轮：walk（复用 L0 剪枝）→ 过滤 mtime > checkpoint 的文件 → L1 魔数
//!   → 密文即告警（--repair 时自动修复）
//! - 轮询间隔默认 300s，Ctrl-C 退出（状态已持久化，重启续接）

use crate::classify;
use crate::magic;
use crate::repair::{self, RepairOutcome};
use crate::scope::TSD_MAGIC;
use crate::walk;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const STATE_FILE_NAME: &str = ".tsd-healer-state.json";

/// 状态文件绝对路径：与二进制同目录（current_exe），失败回退 temp_dir。
/// 固定位置保证不同 CWD 启动的 watch 共享同一 checkpoint（增量连续性前提）。
fn state_file_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .map(|p| p.parent().map(|d| d.to_path_buf()).unwrap_or_else(|| p.clone()))
        .unwrap_or_else(std::env::temp_dir)
        .join(STATE_FILE_NAME)
}

#[derive(Serialize, Deserialize, Default)]
struct WatchState {
    /// 上轮扫描覆盖到的文件 mtime 上界（epoch secs）
    checkpoint: u64,
    /// 已完成的轮次
    rounds: u64,
}

/// watch 主循环。永不返回：loop 无退出分支，Ctrl-C 是进程硬终止而非
/// 优雅退出（退出码语义见 README 退出码表）；checkpoint 每轮落盘，
/// 重启后自动续接，硬终止不丢增量。
pub fn run(paths: &[PathBuf], interval_secs: u64, do_repair: bool) -> i32 {
    let state_path = state_file_path();
    let mut state = load_state(&state_path);
    if state.checkpoint == 0 {
        // 首轮：checkpoint = now，跳过历史文件（历史由 scan 全盘负责）
        state.checkpoint = now_secs();
        save_state(&state_path, &state);
        println!(
            "[watch] 首轮初始化：checkpoint = {}（历史密文请用 scan 全盘检测）",
            state.checkpoint
        );
    }

    println!(
        "[watch] 监控 {:?}，间隔 {}s，修复 {}",
        paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
        interval_secs,
        if do_repair { "开" } else { "关" }
    );

    loop {
        let round_start = now_secs();
        state.rounds += 1;
        let found = scan_round(paths, state.checkpoint, do_repair);
        // checkpoint 推进到本轮开始时刻（容忍轮内完成的写入）
        state.checkpoint = round_start;
        save_state(&state_path, &state);
        println!(
            "[watch] 第 {} 轮完成：新增密文 {} 个（checkpoint → {}）",
            state.rounds, found, state.checkpoint
        );
        std::thread::sleep(Duration::from_secs(interval_secs));
    }
}

/// 一轮增量检测：只查 mtime > checkpoint 的文件。
/// 返回本轮发现的密文数。
fn scan_round(paths: &[PathBuf], checkpoint: u64, do_repair: bool) -> usize {
    let (files, _stats) = walk::walk_filtered(paths);
    let mut found = 0usize;
    for (path, _size) in &files {
        // mtime 过滤（stat 便宜，先于 open）
        let Ok(meta) = std::fs::metadata(path) else { continue };
        let Ok(mt) = meta.modified() else { continue };
        let mtime = mt
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if mtime <= checkpoint {
            continue;
        }
        // L1：魔数判定
        let Some((n, head)) = magic::read_head(path) else { continue };
        if n >= 16 && head[..16] == TSD_MAGIC[..] {
            found += 1;
            println!("[watch] ⚠ 新密文: {}", path.display());
            if do_repair {
                let channel = classify::classify(path).channel;
                let r = repair::repair_one(path, channel);
                match r.outcome {
                    RepairOutcome::Repaired => println!("[watch]   已修复（{}）", r.channel),
                    RepairOutcome::GitNormalState => println!("[watch]   git 正常态豁免"),
                    _ => eprintln!("[watch]   修复失败: {:?} {:?}", r.outcome, r.detail),
                }
            }
        }
    }
    found
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load_state(p: &Path) -> WatchState {
    std::fs::read(p)
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

fn save_state(p: &Path, s: &WatchState) {
    if let Ok(json) = serde_json::to_vec_pretty(s) {
        let _ = std::fs::write(p, json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_roundtrip() {
        let s = WatchState { checkpoint: 12345, rounds: 7 };
        let json = serde_json::to_vec(&s).unwrap();
        let back: WatchState = serde_json::from_slice(&json).unwrap();
        assert_eq!(back.checkpoint, 12345);
        assert_eq!(back.rounds, 7);
    }

    /// scan_round 的 mtime 增量过滤两边界 + 密文命中（第三轮审计 E-1：
    /// 此前 watch 功能零测试）。do_repair=false，全程只读。
    #[test]
    fn scan_round_filters_by_mtime_and_alerts_cipher() {
        let tmp = tempfile::tempdir().unwrap();
        // 明文件：无论 checkpoint 取值都不告警（头不是 %TSD 魔数）
        std::fs::write(tmp.path().join("plain.txt"), b"hello plain text").unwrap();
        // 密文假件：16B 魔数头 + 载荷
        let mut cipher = TSD_MAGIC.to_vec();
        cipher.extend_from_slice(b"cipher payload");
        std::fs::write(tmp.path().join("cipher.bin"), &cipher).unwrap();

        let roots = [tmp.path().to_path_buf()];

        // 边界一：checkpoint 在未来 → 所有文件 mtime <= checkpoint，全跳过
        let future = now_secs() + 3600;
        assert_eq!(
            scan_round(&roots, future, false),
            0,
            "未来 checkpoint 不应命中任何文件"
        );

        // 边界二：checkpoint 在过去 → 只密文假件命中（明文件头不匹配）
        let past = now_secs() - 3600;
        assert_eq!(
            scan_round(&roots, past, false),
            1,
            "过去 checkpoint 应只命中密文假件"
        );

        // do_repair=false：只读，密文件原样未动、无 bak 产生
        assert_eq!(std::fs::read(tmp.path().join("cipher.bin")).unwrap(), cipher);
        let leftovers: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("tsd-healer-bak"))
            .collect();
        assert!(leftovers.is_empty(), "只读轮不应产生 bak: {leftovers:?}");
    }
}
