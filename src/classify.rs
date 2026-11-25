//! classify.rs —— 分类器：对判定为密文/疑似的文件预判修复通道（A-F）。

use std::path::Path;

use crate::scope::{path_profile, PathProfile};

/// 修复通道（P2 实装，P1 输出预判）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairChannel {
    /// git 管理文件 → git show 真值
    GitShow,
    /// npm 包 → registry tarball + lockfile sha512
    NpmTarball,
    /// pip 包 → dist-info RECORD 哈希
    PipRecord,
    /// 应用数据库/配置 → 受信读 + pwsh 稳定落盘
    TrustedRelay,
    /// 构建产物 → 管道转写 / CI 重建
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
fn in_git_repo(path: &Path) -> bool {
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d.join(".git").exists() {
            return true;
        }
        dir = d.parent();
    }
    false
}
