//! walk.rs —— 并行目录遍历（jwalk），L0 裁剪在 process_read_dir 回调内真剪枝。
//!
//! 剪枝语义：目录级 Skip/Forbidden 的 entry 从 children 中移除——既不产出、
//! 也不下潜（jwalk 只对被产出且 read_children_path=Some 的目录排队读子项，
//! 移除即剪枝，见 jwalk 0.8.1 lib.rs process_read_dir 文档）。
//! 统计经原子计数器跨 rayon 线程回收。

use jwalk::WalkDir;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::scope::{decide, ScopeDecision};

#[derive(Debug, Default)]
pub struct WalkStats {
    pub files_scanned: u64,
    pub dirs_skipped: u64,
    pub files_skipped: u64,
    pub symlinks_skipped: u64,
    pub forbidden: u64,
}

/// 遍历 roots，L0 裁剪后产出 (path, size) 文件清单。
pub fn walk_filtered(roots: &[PathBuf]) -> (Vec<(PathBuf, u64)>, WalkStats) {
    let mut out = Vec::new();
    let dirs_skipped = Arc::new(AtomicU64::new(0));
    let files_skipped = Arc::new(AtomicU64::new(0));
    let symlinks_skipped = Arc::new(AtomicU64::new(0));
    let forbidden = Arc::new(AtomicU64::new(0));

    // 根路径规范化：components() 收集可消除重复分隔符（如 shell 转义传入
    // "C://Users//x"），保证报告中的路径格式跨轮次一致、可 diff 对账
    let normalized_roots: Vec<PathBuf> = roots
        .iter()
        .map(|r| r.components().collect::<PathBuf>())
        .collect();

    for root in &normalized_roots {
        let dskip = Arc::clone(&dirs_skipped);
        let fskip = Arc::clone(&files_skipped);
        let forb = Arc::clone(&forbidden);

        let walker = WalkDir::new(root)
            .skip_hidden(false)
            .follow_links(false)
            .parallelism(jwalk::Parallelism::RayonDefaultPool { busy_timeout: ::std::time::Duration::from_secs(60) })
            .process_read_dir(move |_depth, _parent, _state, children| {
                children.retain(|entry| {
                    // 读取失败的 entry 保留，由主循环忽略（与旧版一致）
                    let Ok(e) = entry else { return true };
                    let path = e.path();
                    let is_dir = e.file_type.is_dir();
                    match decide(&path, is_dir) {
                        ScopeDecision::Scan => true,
                        ScopeDecision::Skip => {
                            if is_dir {
                                dskip.fetch_add(1, Ordering::Relaxed);
                            } else {
                                fskip.fetch_add(1, Ordering::Relaxed);
                            }
                            false
                        }
                        ScopeDecision::Forbidden => {
                            forb.fetch_add(1, Ordering::Relaxed);
                            false
                        }
                    }
                });
            });

        for entry in walker {
            let Ok(entry) = entry else { continue };
            // 符号链接一律跳过（v1.2.1）：断链读必失败——每日报告 unknown
            // 噪声 22/38 的根因（axi2mem sim/csrc 的 Verilator 断链 .so、
            // home_rc 相对链、binaries 版本标记链指向目录，2026-12-01 复盘）；
            // 有效链真值在目标文件（目标自身在扫描范围内会被扫到），链接
            // 本身无修复语义
            if entry.file_type.is_symlink() {
                symlinks_skipped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            // 根 entry（depth 0）不经过回调，需单独补 L0 判定；
            // 目录一律不产出（旧版语义：只收文件）
            if entry.depth == 0 && !entry.file_type.is_dir() {
                let p = entry.path();
                match decide(&p, false) {
                    ScopeDecision::Scan => {}
                    ScopeDecision::Skip => {
                        files_skipped.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    ScopeDecision::Forbidden => {
                        forbidden.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                }
            }
            if entry.file_type.is_dir() {
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            out.push((entry.path(), size));
        }
    }

    let stats = WalkStats {
        files_scanned: out.len() as u64,
        dirs_skipped: dirs_skipped.load(Ordering::Relaxed),
        files_skipped: files_skipped.load(Ordering::Relaxed),
        symlinks_skipped: symlinks_skipped.load(Ordering::Relaxed),
        forbidden: forbidden.load(Ordering::Relaxed),
    };
    (out, stats)
}
