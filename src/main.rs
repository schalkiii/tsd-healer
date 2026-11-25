//! tsd-healer —— TSD 透明加密密文文件检测与修复工具（仅限本机）。
//!
//! 架构：L0 范围裁剪 → L1 魔数初筛 → L2 熵抽验 → L3 双通道确认。
//! 详见 docs/architecture.md。

mod classify;
mod detect;
mod dual;
mod entropy;
mod magic;
mod repair;
mod report;
mod scan;
mod scope;
mod walk;

use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "tsd-healer",
    version,
    about = "TSD transparent-encryption cipher detector & healer (local machine only)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 全量扫描（只读，三级漏斗 + 双通道确认）
    Scan {
        /// 扫描根路径（可多个）
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// JSON 报告输出路径
        #[arg(long, default_value = "tsd_report.json")]
        report: PathBuf,
        /// 已知密文样本（L3 通道探测用；缺省用 zcode 密文备份件，存在才探测）
        #[arg(long)]
        cipher_sample: Option<PathBuf>,
        /// 跳过 L3 双通道确认（只做 L1+L2，快但可能有未确认的 suspect）
        #[arg(long)]
        no_dual: bool,
        /// 扫描后自动修复密文实锤/部分密文文件（备份 + 验头 + 延迟复验）
        #[arg(long)]
        repair: bool,
    },
    /// 单文件诊断：三级漏斗全走一遍，输出判定与证据
    Detect {
        file: PathBuf,
        #[arg(long)]
        cipher_sample: Option<PathBuf>,
    },
    /// 探测 rust/python 通道当前受信状态
    Probe {
        sample: PathBuf,
    },
    /// 修复指定文件（自动按分类选通道；只支持 git show / trusted-relay）
    Repair {
        /// 要修复的文件（可多个）
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// 跳过延迟复验（默认修复后延迟 20s 抽查防异步回加密）
        #[arg(long)]
        no_delay_check: bool,
    },
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.command {
        Command::Scan { paths, report, cipher_sample, no_dual, repair } => {
            scan::run(&paths, &report, cipher_sample, no_dual, repair)
        }
        Command::Detect { file, cipher_sample } => detect::run(&file, cipher_sample),
        Command::Probe { sample } => {
            let p = dual::probe_channels(&sample);
            println!(
                "rust 受信: {}  |  python 受信: {}  |  error: {:?}",
                p.rust_trusted, p.python_trusted, p.error
            );
            println!("L3 双通道可用: {}", p.l3_possible());
            0
        }
        Command::Repair { files, no_delay_check } => repair_cmd(files, no_delay_check),
    };
    std::process::exit(code);
}

fn repair_cmd(files: Vec<PathBuf>, no_delay_check: bool) -> i32 {
    println!("修复 {} 个文件", files.len());
    let mut results = Vec::new();
    for f in &files {
        let channel = classify::classify(f).channel;
        println!("[repair] {} → 通道 {:?}", f.display(), channel);
        let r = repair::repair_one(f, channel);
        println!("  结果: {:?}{}", r.outcome, r.detail.as_ref().map(|d| format!(" ({d})")).unwrap_or_default());
        results.push(r);
    }

    // 延迟复验
    if !no_delay_check {
        let repaired = results.iter().filter(|r| r.outcome == repair::RepairOutcome::Repaired).count();
        if repaired > 0 {
            println!("[delay] 等待 20s 后复验 {} 个已修复文件（防异步回加密）…", repaired);
            std::thread::sleep(std::time::Duration::from_secs(20));
            let checks = repair::delayed_recheck(&results);
            let bad = checks.iter().filter(|(_, ok)| !*ok).count();
            if bad == 0 {
                println!("[delay] 全部 {} 个文件复验通过，仍为明文", checks.len());
            } else {
                eprintln!("[delay] ⚠ {bad} 个文件疑似被回加密：");
                for (p, _ok) in checks.iter().filter(|(_, ok)| !*ok) {
                    eprintln!("   RE-ENCRYPTED: {p}");
                }
            }
        }
    }

    let failed = results.iter().filter(|r| r.outcome != repair::RepairOutcome::Repaired).count();
    if failed == 0 { 0 } else { 1 }
}
