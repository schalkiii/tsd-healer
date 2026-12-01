//! classify.rs —— 分类器：对判定为密文/疑似的文件预判修复通道（A-F）。

use std::path::{Path, PathBuf};

use crate::scope::{path_profile, PathProfile};

/// 修复通道（P2 实装，P1 输出预判）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairChannel {
    /// git 管理文件 → git show 真值（HEAD/暂存区可能比磁盘旧）
    GitShow,
    /// npm 包 → 受信读转写（P3 统一管线；tarball/lockfile 重装法已弃用——
    /// 成本高且覆盖本地 patch）
    NpmTarball,
    /// pip 包 → 受信读转写（P3 统一管线；RECORD 重装法已弃用，同上）
    PipRecord,
    /// 应用数据库/配置 → 受信读 + Rust 直写稳定落盘（早期 pwsh 方案
    /// 2026-11-25 弃用）
    TrustedRelay,
    /// 构建产物 → 受信读转写（P3 统一管线）
    BuildRewrite,
    /// 孤立密文 → 只报告（无真值来源）
    ReportOnly,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Classification {
    pub channel: RepairChannel,
    pub reason: String,
}

/// 预判修复通道。
pub fn classify(path: &Path) -> Classification {
    let profile = path_profile(path);
    match profile {
        PathProfile::NpmPackage => Classification {
            channel: RepairChannel::NpmTarball,
            reason: "inside node_modules".into(),
        },
        PathProfile::PipPackage => Classification {
            channel: RepairChannel::PipRecord,
            reason: "inside site-packages".into(),
        },
        PathProfile::BuildArtifact => Classification {
            channel: RepairChannel::BuildRewrite,
            reason: "build output dir".into(),
        },
        PathProfile::AppData => Classification {
            channel: RepairChannel::TrustedRelay,
            reason: "app data dir (trusted-read + stable write)".into(),
        },
        PathProfile::Other => {
            // 工作区普通文件：看是否在 git 仓库内（存在 .git 即预判 A，P2 会
            // 再验证是否被 track）
            if in_git_repo(path) {
                Classification {
                    channel: RepairChannel::GitShow,
                    reason: "inside a git repository (verify tracked in P2)".into(),
                }
            } else {
                Classification {
                    channel: RepairChannel::ReportOnly,
                    reason: "no truth source identified".into(),
                }
            }
        }
    }
}

/// 向上查找 .git 目录（只判断目录存在性，不做 git 命令调用——保持只读轻量）。
/// 结果按父目录做线程本地缓存：同仓库的批量文件只查找一次
/// （全盘扫描 90K findings 时避免 ~50 万次逐级 stat）。
fn in_git_repo(path: &Path) -> bool {
    use std::cell::RefCell;
    thread_local! {
        static CACHE: RefCell<std::collections::HashMap<PathBuf, bool>> =
            RefCell::new(std::collections::HashMap::new());
    }
    let Some(start) = path.parent() else { return false };
    CACHE.with(|c| {
        if let Some(hit) = c.borrow().get(start) {
            return *hit;
        }
        // 逐级向上查找（缓存项之间的祖先链不共享，避免失效复杂度）
        let mut found = false;
        let mut dir = Some(start);
        while let Some(d) = dir {
            if d.join(".git").exists() {
                found = true;
                break;
            }
            dir = d.parent();
        }
        c.borrow_mut().insert(start.to_path_buf(), found);
        found
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_npm_and_pip_paths() {
        assert!(matches!(
            classify(Path::new("D:/w/p/node_modules/x/y.js")).channel,
            RepairChannel::NpmTarball
        ));
        assert!(matches!(
            classify(Path::new("C:/py/lib/site-packages/pkg/m.py")).channel,
            RepairChannel::PipRecord
        ));
    }

    #[test]
    fn classify_app_data_paths() {
        assert!(matches!(
            classify(Path::new("C:/Users/q/.zcode/cli/db/db.sqlite")).channel,
            RepairChannel::TrustedRelay
        ));
    }
}
