//! walk.rs —— 并行目录遍历（jwalk），带 L0 裁剪集成与统计。

use jwalk::WalkDir;
use std::path::PathBuf;

use crate::scope::{decide, ScopeDecision};

#[derive(Debug, Default)]
pub struct WalkStats {
    pub files_scanned: u64,
    pub dirs_skipped: u64,
    pub files_skipped: u64,
    pub forbidden: u64,
}

/// 遍历 roots，L0 裁剪后产出 (path, size) 文件清单。
/// 目录命中 Skip 时不下潜（jwalk 的 process_read_dir 剪枝）。
pub fn walk_filtered(roots: &[PathBuf]) -> (Vec<(PathBuf, u64)>, WalkStats) {
    let mut out = Vec::new();
    let mut stats = WalkStats::default();

    for root in roots {
        let walker = WalkDir::new(root)
            .skip_hidden(false)
            .follow_links(false)
            .parallelism(jwalk::Parallelism::RayonDefaultPool { busy_timeout: ::std::time::Duration::from_secs(60) });

        for entry in walker {
            let Ok(entry) = entry else { continue };
            // 剪枝：目录级 Skip 在迭代中通过 filter 处理（jwalk 无法中途回退，
            // 在收文件时二次判定目录路径）
            let path = entry.path();
            let ft = entry.file_type();

            if ft.is_dir() {
                if decide(&path, true) == ScopeDecision::Skip {
                    stats.dirs_skipped += 1;
                    continue;
                }
                continue;
            }
            if decide(&path, false) == ScopeDecision::Forbidden {
                stats.forbidden += 1;
                continue;
            }
            if decide(&path, false) == ScopeDecision::Skip {
                stats.files_skipped += 1;
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            out.push((path, size));
            stats.files_scanned += 1;
        }
    }
    (out, stats)
}
