//! tsd-healer —— TSD 透明加密密文文件检测与修复工具（仅限本机）。
//!
//! 架构：L0 范围裁剪 → L1 魔数初筛 → L2 熵抽验 → L3 双通道确认。
//! 详见 docs/architecture.md。

mod bak_gc;
mod classify;
mod detect;
mod dual;
mod entropy;
mod magic;
mod repair;
mod report;
mod scan;
mod scope;
mod verify;
mod walk;
mod watch;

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
        /// 强制 git 明文导出写回：绕过 git 正常态豁免（tracked & clean 也
        /// 导出 HEAD/暂存区真值落盘），python 非受信期可用；幂等（磁盘已
        /// 等于真值则跳过）；备份保留
        #[arg(long)]
        force_export: bool,
    },
    /// 增量监控（mtime 轮询：checkpoint 后新写入的文件做 L1 检测，密文即告警）
    Watch {
        /// 监控根路径（可多个）
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// 轮询间隔秒数
        #[arg(long, default_value_t = 300)]
        interval: u64,
        /// 发现密文自动修复（含 git 正常态豁免）
        #[arg(long)]
        repair: bool,
    },
    /// 批量修复（从扫描报告读密文清单，python 批量受信读 + rust 批量写入，
    /// 单文件通道的 50~100 倍吞吐；git 豁免与验头护栏不变）
    RepairBatch {
        /// 扫描报告 JSON（findings 里的 confirmed-cipher/confirmed-partial）
        report: PathBuf,
        /// 只修该通道（trusted_relay/npm_tarball/pip_record/build_rewrite/git_show）
        #[arg(long)]
        channel: Option<String>,
        /// 路径包含该子串才修
        #[arg(long)]
        repo: Option<String>,
        /// 本批数量上限（默认 2000）
        #[arg(long, default_value_t = 2000)]
        limit: usize,
        /// 跳过前 N 个（分批续修）
        #[arg(long, default_value_t = 0)]
        offset: usize,
        /// 修复完成后延迟 20s 抽验（默认开）
        #[arg(long)]
        no_delay_check: bool,
        /// 强制 git 明文导出写回（v1.3.0）：git 正常态件不再剔除出批，逐文件
        /// 导出真值落盘；python 非受信不中止（git 通道不受影响）
        #[arg(long)]
        force_export: bool,
    },
    /// 备份件分诊清理：*.tsd-healer-bak-* 按原文件状态分诊
    /// （已明文/orphan → 删；仍密文/读不出 → 保留），python 兜底 DLP 拦截
    BakGc {
        /// 清理根路径（可多个）
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// 只分诊报告，不删除
        #[arg(long)]
        dry_run: bool,
        /// 结果 JSON 输出路径（可选）
        #[arg(long)]
        report: Option<PathBuf>,
    },
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.command {
        Command::Scan { paths, report, cipher_sample, no_dual, repair } => {
            scan::run(&paths, &report, cipher_sample, no_dual, repair)
        }
        Command::Detect { file, cipher_sample } => detect::run(&file, cipher_sample),
        Command::Probe { sample } => probe_cmd(sample),
        Command::Repair { files, no_delay_check, force_export } => {
            repair_cmd(files, no_delay_check, force_export)
        }
        Command::Watch { paths, interval, repair } => watch::run(&paths, interval, repair),
        Command::RepairBatch { report, channel, repo, limit, offset, no_delay_check, force_export } => {
            repair_batch_cmd(&report, channel.as_deref(), repo.as_deref(), limit, offset, no_delay_check, force_export)
        }
        Command::BakGc { paths, dry_run, report } => bak_gc_cmd(paths, dry_run, report),
    };
    std::process::exit(code);
}

fn probe_cmd(sample: PathBuf) -> i32 {
    let p = dual::probe_channels(&sample);
    println!(
        "rust 受信: {}  |  python 受信: {}  |  error: {:?}",
        p.rust_trusted, p.python_trusted, p.error
    );
    println!("L3 双通道可用: {}", p.l3_possible());
    0
}

fn repair_cmd(files: Vec<PathBuf>, no_delay_check: bool, force_export: bool) -> i32 {
    if force_export {
        println!(
            "修复 {} 个文件（force-export：绕过 git 正常态豁免，导出 git 真值落盘；幂等，备份保留）",
            files.len()
        );
    } else {
        println!("修复 {} 个文件", files.len());
    }
    let opts = repair::RepairOpts { force_export };
    let mut results = Vec::new();
    for f in &files {
        let channel = classify::classify(f).channel;
        println!("[repair] {} → 通道 {:?}", f.display(), channel);
        let r = repair::repair_one_opts(f, channel, &opts);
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

    // git 正常态豁免不是失败（文件无需修复），幂等跳过同理，均不计入退出码失败数
    let failed = results
        .iter()
        .filter(|r| !matches!(
            r.outcome,
            repair::RepairOutcome::Repaired
                | repair::RepairOutcome::GitNormalState
                | repair::RepairOutcome::AlreadyPlain
        ))
        .count();
    if failed == 0 { 0 } else { 1 }
}

/// 批量幂等预检：目标当前头 16 字节仍是 %TSD 魔数才需要进批修复。
/// 头读不出（锁定/权限）返回 true 保守保留，由批量通道分诊为锁定。
fn head_is_cipher(path: &std::path::Path) -> bool {
    match magic::read_head(path) {
        Some((n, h)) => n >= 16 && h[..16] == crate::scope::TSD_MAGIC[..],
        None => true,
    }
}

fn repair_batch_cmd(
    report: &std::path::Path,
    channel: Option<&str>,
    repo: Option<&str>,
    limit: usize,
    offset: usize,
    no_delay_check: bool,
    force_export: bool,
) -> i32 {
    use std::path::PathBuf;

    // 读报告（rust 写出的明文 JSON）
    let Ok(raw) = std::fs::read(report) else {
        eprintln!("读报告失败: {}", report.display());
        return 1;
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&raw) else {
        eprintln!("报告 JSON 解析失败");
        return 1;
    };
    let Some(findings) = v["findings"].as_array() else {
        eprintln!("报告无 findings");
        return 1;
    };

    // 提取目标：confirmed-cipher / confirmed-partial，过滤通道与仓库
    // （保留 classify 通道信息——git 正常态豁免只对 git_show 类目标做判定；
    //   保留部分密文标记——其头部可能本就是明文，幂等过滤不适用）
    let mut targets: Vec<(PathBuf, Option<String>, bool)> = Vec::new();
    for f in findings {
        let verdict = f["verdict"].as_str().unwrap_or_default();
        if verdict != "confirmed-cipher" && verdict != "confirmed-partial" {
            continue;
        }
        let classify_channel = f["classify"]["channel"].as_str().map(|s| s.to_string());
        if let Some(ch) = channel {
            if classify_channel.as_deref() != Some(ch) {
                continue;
            }
        }
        let Some(p) = f["path"].as_str() else { continue };
        if let Some(r) = repo {
            if !p.contains(r) {
                continue;
            }
        }
        targets.push((
            PathBuf::from(p.replace('/', std::path::MAIN_SEPARATOR_STR)),
            classify_channel,
            verdict == "confirmed-partial",
        ));
    }
    let total = targets.len();
    let taken: Vec<(PathBuf, Option<String>, bool)> =
        targets.into_iter().skip(offset).take(limit).collect();

    // git 正常态豁免（与单文件通道同一判据）：tracked & clean 的密文是受信
    // git 写出的常态，批量转写只会制造无意义的备份累积（git 每次写文件落盘
    // 密文 → 每日批次转写 → bak 无限累积），剔除出本批
    //
    // 幂等过滤（仅整文件密文）：报告是扫描快照，重跑同一份报告（人工重试/
    // 断点续跑）时目标可能已修复成明文——rust 侧读头 16 字节无 %TSD 魔数
    // 即跳过，不再无谓转写（2026-11-27 实测：同报告二跑无谓重写 ~2950 件、
    // 双份 bak）。头读不出的（锁定/权限）保守保留，交批量通道分诊
    let mut git_exempt = 0usize;
    let mut already_plain = 0usize;
    let batch: Vec<PathBuf> = taken
        .into_iter()
        .filter_map(|(p, ch, partial)| {
            // force 模式（v1.3.0）：git 正常态件不再剔除——它们正是强制导出
            // 的目标（豁免保证的是 git 自读正常，force 要的是磁盘明文可读）
            if !force_export
                && ch.as_deref() == Some("git_show")
                && repair::is_git_normal_state(&p)
            {
                git_exempt += 1;
                return None;
            }
            if !partial && !head_is_cipher(&p) {
                already_plain += 1;
                return None;
            }
            Some(p)
        })
        .collect();
    println!(
        "[batch] 候选 {total}（offset {offset}），本批 {}（git 正常态豁免 {git_exempt}，已明文跳过 {already_plain}）{}",
        batch.len(),
        if force_export { "［force-export：git 正常态件进批强制导出］" } else { "" }
    );
    if batch.is_empty() {
        return 0;
    }

    // 前提：python 受信探测（批量读的可靠性保证）。
    // force 模式不依赖 python 批量读（git 真值 + rust 直写），降级为提示——
    // relay 候选会逐件失败并给出原因，不中止整批。
    let sample = std::path::PathBuf::from(scan::DEFAULT_CIPHER_SAMPLE);
    if sample.exists() {
        let probe = dual::probe_channels(&sample);
        if !probe.python_trusted {
            if force_export {
                eprintln!("[batch] python 通道当前非受信（force 模式：git 通道不受影响，relay 候选将逐件失败）");
            } else {
                eprintln!("[batch] python 通道当前非受信，中止（密文读不出真值）");
                return 2;
            }
        }
    }

    // 分片执行（每片 2000，防单次 python 内存/传输超限）
    let mut total_ok = 0usize;
    let mut total_fail = 0usize;
    let mut total_locked = 0usize;
    let mut total_plain = 0usize;
    let mut repaired_sample: Vec<String> = Vec::new();
    for chunk in batch.chunks(2000) {
        let t0 = std::time::Instant::now();
        let r = if force_export {
            repair::repair_batch_force(chunk)
        } else {
            repair::repair_batch(chunk)
        };
        println!(
            "[batch] 片 {} 文件: 修复 {} / 锁定 {} / 失败 {}{}（{:.1}s）",
            chunk.len(),
            r.repaired,
            r.locked,
            r.failed,
            if r.plain_skipped > 0 {
                format!(" / 幂等跳过 {}", r.plain_skipped)
            } else {
                String::new()
            },
            t0.elapsed().as_secs_f64()
        );
        total_ok += r.repaired;
        total_locked += r.locked;
        total_fail += r.failed;
        total_plain += r.plain_skipped;
        repaired_sample.extend(r.repaired_paths);
        for (p, reason) in r.failures.iter().take(10) {
            eprintln!("   ✗ {p}: {reason}");
        }
        if r.failures.len() > 10 {
            eprintln!("   … 其余 {} 条略", r.failures.len() - 10);
        }
    }

    println!("[batch] 总计: 修复 {total_ok} / 锁定 {total_locked} / 失败 {total_fail} / 幂等跳过 {total_plain}");
    // 续修游标 = 本批全部消费量（修复 + 锁定 + 失败 + git 豁免 + 已明文跳过 +
    // force 幂等跳过），豁免/跳过件已处理不再进下批
    let next = offset + total_ok + total_fail + total_locked + git_exempt + already_plain + total_plain;
    if next < total {
        println!("[batch] 续修: --offset {next} --limit {limit}");
    }

    // 延迟复验（抽验前 100 个修复件）——只查修复成功的文件：锁定/失败件的
    // 头仍是密文，按批次顺序抽样会把它们误报成「疑似回加密」
    if !no_delay_check && total_ok > 0 {
        println!("[batch] 20s 延迟复验（抽验修复件头部）…");
        std::thread::sleep(std::time::Duration::from_secs(20));
        let mut bad = 0;
        let sample_n = total_ok.min(100);
        let mut checked = 0;
        for p in repaired_sample.iter().take(sample_n) {
            let path = PathBuf::from(p);
            if let Some((n, h)) = magic::read_head(&path) {
                checked += 1;
                if n >= 16 && h[..16] == crate::scope::TSD_MAGIC[..] {
                    bad += 1;
                    eprintln!("   ⚠ 疑似回加密: {p}");
                }
            }
        }
        if bad == 0 {
            println!("[batch] 延迟复验通过（抽验 {checked} 个，无回加密）");
        } else {
            eprintln!("[batch] ⚠ {bad} 个疑似回加密，需人工检查");
        }
    }

    if total_fail == 0 { 0 } else { 1 }
}

fn bak_gc_cmd(paths: Vec<PathBuf>, dry_run: bool, report: Option<PathBuf>) -> i32 {
    let mode = if dry_run { "dry-run（只分诊不删除）" } else { "执行（删除无用备份）" };
    println!("[bak-gc] {mode}，根: {}", paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" "));
    let res = bak_gc::run(&paths, dry_run);
    println!(
        "[bak-gc] 总 {total}：删-已明文 {safe} / 删-orphan {orphan} / 保留-仍密文 {kc} / 保留-读不出 {kl} / 失败 {fail}",
        total = res.total,
        safe = res.deleted_safe,
        orphan = res.deleted_orphan,
        kc = res.kept_cipher,
        kl = res.kept_locked,
        fail = res.failed,
    );
    for (p, reason) in res.kept.iter().take(10) {
        println!("   保留: {p} ({reason})");
    }
    if res.kept.len() > 10 {
        println!("   … 其余 {} 条略", res.kept.len() - 10);
    }
    for (p, reason) in res.failures.iter().take(10) {
        eprintln!("   ✗ {p}: {reason}");
    }
    if let Some(rp) = report {
        match serde_json::to_string_pretty(&res) {
            Ok(j) => {
                if let Err(e) = std::fs::write(&rp, j) {
                    eprintln!("[bak-gc] 报告写出失败: {e}");
                }
            }
            Err(e) => eprintln!("[bak-gc] 报告序列化失败: {e}"),
        }
    }
    if res.failed == 0 { 0 } else { 1 }
}
