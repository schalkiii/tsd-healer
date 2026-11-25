//! tsd-healer —— TSD 透明加密密文文件检测与修复工具（仅限本机）。
//!
//! 架构：L0 范围裁剪 → L1 魔数初筛 → L2 熵抽验 → L3 双通道确认。
//! 详见 docs/architecture.md。

mod classify;
mod detect;
mod dual;
mod entropy;
mod magic;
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
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.command {
        Command::Scan { paths, report, cipher_sample, no_dual } => {
            scan::run(&paths, &report, cipher_sample, no_dual)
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
    };
    std::process::exit(code);
}
