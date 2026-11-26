//! scan.rs —— scan 子命令：三级漏斗全流程编排。

use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;

use crate::classify;
use crate::dual::{self, python_sha256_batch, rust_sha256, ChannelProbe};
use crate::entropy;
use crate::magic::{self, MagicVerdict};
use crate::report::{Finding, Meta, Report, Summary, Verdict};
use crate::scope::{self, PathProfile};
use crate::walk;

/// 默认密文样本：zcode 密文备份件（2026-11-25 修复时留的回滚保险）。
pub const DEFAULT_CIPHER_SAMPLE: &str =
    r"C:\Users\qi.shao\.zcode\cli\db\db.sqlite.agentctx-bak-20261125-crypt";

pub fn run(
    paths: &[PathBuf],
    report_path: &Path,
    cipher_sample: Option<PathBuf>,
    no_dual: bool,
    repair: bool,
) -> i32 {
    let started = Instant::now();
    let sample = cipher_sample.unwrap_or_else(|| PathBuf::from(DEFAULT_CIPHER_SAMPLE));

    println!("[L0] 遍历与范围裁剪 …");
    let (files, walk_stats) = walk::walk_filtered(paths);
    println!(
        "[L0] 完成：候选 {} 个文件（跳过目录 {} / 文件 {} / 红线 {}）",
        walk_stats.files_scanned, walk_stats.dirs_skipped, walk_stats.files_skipped, walk_stats.forbidden
    );

    // ── 通道探测（L3 前置）──
    let probe: Option<ChannelProbe> = if no_dual {
        None
    } else {
        let p = dual::probe_channels(&sample);
        println!(
            "[probe] rust受信={} python受信={} → L3 {}",
            p.rust_trusted,
            p.python_trusted,
            if p.l3_possible() { "可用" } else { "不可用（跳过双通道确认）" }
        );
        // 无论 L3 是否可用都记录探测结果（报告 meta 用）
        Some(p)
    };
    let l3_possible = probe.as_ref().map(|p| p.l3_possible()).unwrap_or(false);

    // ── L1 + L2（并行漏斗）──
    println!("[L1/L2] 魔数初筛 + 熵抽验（rayon 并行）…");
    struct Intermediate {
        path: PathBuf,
        size: u64,
        verdict: Verdict,
        evidence: Option<serde_json::Value>,
        needs_l3: bool,
    }

    // L1 出口三态：Plain（明文，不进 findings）/ NotPlain（密文/疑似，进漏斗）
    //             / ReadFail（打开或读头失败，进 unknown）——不能用 filter_map，
    //             明文与读失败都会返回 None 导致差分误标
    enum L1Exit {
        Plain,
        NotPlain(Intermediate),
        ReadFail,
    }

    let l1_results: Vec<L1Exit> = files
        .par_iter()
        .map(|(path, size)| {
            // L1
            let Some((head_len, head_buf)) = magic::read_head(path) else {
                return L1Exit::ReadFail; // 权限/DLP 锁——必须可见，不能虚报明文
            };
            let head = &head_buf[..head_len];
            let v1 = magic::classify_head(head);
            match v1 {
                MagicVerdict::Cipher => L1Exit::NotPlain(Intermediate {
                    path: path.clone(),
                    size: *size,
                    verdict: Verdict::ConfirmedCipher,
                    evidence: Some(serde_json::json!({
                        "magic_offset0": "%TSD-Header-###%"
                    })),
                    needs_l3: false,
                }),
                MagicVerdict::Plain { kind } => {
                    // L2：大文件且属于「结构化明文类型」才抽验
                    let structured = matches!(
                        kind,
                        magic::HeadKind::Sqlite | magic::HeadKind::Json | magic::HeadKind::Binary
                    );
                    if *size >= entropy::L2_MIN_SIZE && structured {
                        if let Some(s) = entropy::sample(path, *size) {
                            if s.is_suspect() {
                                return L1Exit::NotPlain(Intermediate {
                                    path: path.clone(),
                                    size: *size,
                                    verdict: Verdict::Suspect,
                                    evidence: Some(serde_json::json!({
                                        "head_kind": format!("{:?}", kind),
                                        "max_entropy": s.max_entropy,
                                        "max_printable_ratio": s.max_printable_ratio,
                                        "max_zero_ratio": s.max_zero_ratio
                                    })),
                                    needs_l3: true,
                                });
                            }
                        }
                    }
                    L1Exit::Plain // 明文，不进 findings
                }
            }
        })
        .collect();

    // 读失败文件路径清单（与候选清单按下标对齐，无需哈希差分）
    let read_failed: Vec<(PathBuf, u64)> = l1_results
        .iter()
        .enumerate()
        .filter(|(_, r)| matches!(r, L1Exit::ReadFail))
        .map(|(i, _)| (files[i].0.clone(), files[i].1))
        .collect();
    let intermediates: Vec<Intermediate> = l1_results
        .into_iter()
        .filter_map(|r| match r {
            L1Exit::NotPlain(i) => Some(i),
            _ => None,
        })
        .collect();

    let n_cipher = intermediates.iter().filter(|i| i.verdict == Verdict::ConfirmedCipher).count();
    let n_suspect = intermediates.iter().filter(|i| i.verdict == Verdict::Suspect).count();
    println!(
        "[L1/L2] 密文实锤 {}，疑似待确认 {}，读失败 {}",
        n_cipher, n_suspect, read_failed.len()
    );

    // ── L3 双通道确认（suspect + 抽样 plaintext 交叉验证）──
    let mut findings: Vec<Finding> = Vec::new();
    let mut confirmed_partial = 0u64;
    let mut unknown = 0u64;
    let mut plaintext_total = 0u64;

    let l3_targets: Vec<&Intermediate> =
        intermediates.iter().filter(|i| i.needs_l3).collect();

    if !l3_targets.is_empty() && l3_possible && !no_dual {
        println!("[L3] 双通道确认 {} 个疑似文件（python 批量受信读）…", l3_targets.len());
        let paths: Vec<PathBuf> = l3_targets.iter().map(|i| i.path.clone()).collect();
        let py_hashes = python_sha256_batch(&paths);
        // 通道 A（rust 非受信读）与 python 批量受信读并行执行：
        // rust 侧全文件哈希走 rayon，通道 B 保持单 python 进程串行
        // （受信状态是进程属性，串行单进程语义最可控）
        let rust_hashes: Vec<std::io::Result<String>> =
            paths.par_iter().map(|p| rust_sha256(p)).collect();
        for (it, rh) in l3_targets.iter().zip(rust_hashes) {
            let key = it.path.to_string_lossy().to_string();
            match (rh, py_hashes.get(&key)) {
                (Ok(rh), Some(ph)) => {
                    if rh != *ph {
                        confirmed_partial += 1;
                        findings.push(Finding {
                            path: key.clone(),
                            verdict: Verdict::ConfirmedPartial,
                            size: it.size,
                            classify: Some(classify::classify(&it.path)),
                            evidence: Some(serde_json::json!({
                                "rust_sha256": rh,
                                "python_sha256": ph
                            })),
                        });
                    } else {
                        plaintext_total += 1; // 双通道一致 → 明文（熵高是内容本身）
                    }
                }
                _ => {
                    unknown += 1;
                    findings.push(Finding {
                        path: key.clone(),
                        verdict: Verdict::Unknown,
                        size: it.size,
                        classify: Some(classify::classify(&it.path)),
                        evidence: it.evidence.clone(),
                    });
                }
            }
        }
    } else if !l3_targets.is_empty() {
        // L3 不可用或被跳过：suspect 原样进报告
        for it in &l3_targets {
            findings.push(Finding {
                path: it.path.to_string_lossy().to_string(),
                verdict: Verdict::Suspect,
                size: it.size,
                classify: Some(classify::classify(&it.path)),
                evidence: it.evidence.clone(),
            });
        }
    }

    // 密文实锤直接进 findings（带修复通道预判）
    for it in intermediates.iter().filter(|i| i.verdict == Verdict::ConfirmedCipher) {
        findings.push(Finding {
            path: it.path.to_string_lossy().to_string(),
            verdict: Verdict::ConfirmedCipher,
            size: it.size,
            classify: Some(classify::classify(&it.path)),
            evidence: it.evidence.clone(),
        });
    }

    // 读失败文件以 Unknown 进 findings（evidence 标注原因）——DLP 锁/权限
    // 挡住的文件必须可见，不能虚报成明文
    for (p, s) in &read_failed {
        unknown += 1;
        findings.push(Finding {
            path: p.to_string_lossy().to_string(),
            verdict: Verdict::Unknown,
            size: *s,
            classify: Some(classify::classify(p)),
            evidence: Some(serde_json::json!({ "reason": "head_read_failed" })),
        });
    }

    // plaintext 总数 = 候选 - 全部非明文判定（含读失败/unknown，精确口径）
    let non_plain = findings.len() as u64;
    let plaintext_total =
        plaintext_total + walk_stats.files_scanned.saturating_sub(non_plain);

    // ── 修复阶段（--repair）：对密文实锤/部分密文逐个修复（在 report 构建
    //    之前执行，借用而非移动 findings）──
    let mut repair_stats: Option<(usize, usize)> = None;
    if repair {
        let targets: Vec<&Finding> = findings
            .iter()
            .filter(|f| {
                f.verdict == Verdict::ConfirmedCipher || f.verdict == Verdict::ConfirmedPartial
            })
            .collect();
        if targets.is_empty() {
            println!("[repair] 无需修复的文件");
            repair_stats = Some((0, 0));
        } else {
            println!("[repair] 开始修复 {} 个密文文件 …", targets.len());
            let mut repaired = 0usize;
            let mut failed = 0usize;
            let mut git_exempt = 0usize;
            let mut repaired_paths: Vec<String> = Vec::new();
            for f in &targets {
                let p = PathBuf::from(&f.path);
                let ch = f.classify.as_ref().map(|c| c.channel).unwrap_or(crate::classify::RepairChannel::ReportOnly);
                let r = crate::repair::repair_one(&p, ch);
                match r.outcome {
                    crate::repair::RepairOutcome::Repaired => {
                        repaired += 1;
                        repaired_paths.push(f.path.clone());
                    }
                    crate::repair::RepairOutcome::GitNormalState => {
                        git_exempt += 1; // git 自读正常，豁免不修
                    }
                    crate::repair::RepairOutcome::Unsupported => {} // P3 通道跳过不计失败
                    _ => {
                        failed += 1;
                        eprintln!("  ✗ {}: {:?} {}", f.path, r.outcome, r.detail.unwrap_or_default());
                    }
                }
            }
            println!(
                "[repair] 完成：修复 {} / 豁免(git正常态) {} / 失败 {}",
                repaired, git_exempt, failed
            );

            // 延迟复验（只查修复成功的；失败的文件未动，非回加密）
            if !repaired_paths.is_empty() {
                println!("[repair] 20s 延迟复验 {} 个已修复文件 …", repaired_paths.len());
                std::thread::sleep(std::time::Duration::from_secs(20));
                let mut bad = 0;
                for path in &repaired_paths {
                    let p = PathBuf::from(path);
                    if crate::magic::read_head(&p)
                        .map(|(n, h)| n >= 16 && h[..16] == crate::scope::TSD_MAGIC[..])
                        .unwrap_or(false)
                    {
                        bad += 1;
                        eprintln!("  ⚠ 疑似被回加密: {path}");
                    }
                }
                if bad == 0 {
                    println!("[repair] 延迟复验全部通过，无回加密");
                } else {
                    eprintln!("[repair] ⚠ {bad} 个文件疑似被回加密，需人工检查");
                }
            }
            repair_stats = Some((repaired, failed + git_exempt));
        }
    }

    let report = Report {
        meta: Meta {
            started: human_now(started),
            finished: human_now(Instant::now()),
            duration_secs: started.elapsed().as_secs_f64(),
            paths: paths.iter().map(|p| p.display().to_string()).collect(),
            channel_probe: probe,
        },
        summary: Summary {
            scanned: walk_stats.files_scanned,
            skipped_scope: walk_stats.files_skipped + walk_stats.dirs_skipped,
            forbidden_skipped: walk_stats.forbidden,
            read_errors: read_failed.len() as u64,
            confirmed_cipher: n_cipher as u64,
            confirmed_partial,
            suspect: findings.iter().filter(|f| f.verdict == Verdict::Suspect).count() as u64,
            plaintext: plaintext_total,
            unknown,
        },
        findings,
    };

    report.print_console_summary();
    if let Some((repaired, other)) = repair_stats {
        println!("  修复统计     : 成功 {repaired} / 豁免+失败 {other}");
    }
    match report.write_json(report_path) {
        Ok(_) => println!("\nJSON 报告: {}", report_path.display()),
        Err(e) => eprintln!("写报告失败: {e}"),
    }

    if report.summary.confirmed_cipher > 0 || report.summary.confirmed_partial > 0 {
        2 // 发现需要修复的密文
    } else if report.summary.suspect > 0 {
        1 // 有未确认疑似
    } else {
        0
    }
}

fn human_now(t: Instant) -> String {
    // 用相对起点换算的本地时间字符串（报告可读性用，非精确时钟）
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = t;
    format_unix(now)
}

fn format_unix(secs: u64) -> String {
    // 简易 UTC+8 格式化，避免引入 chrono
    let days = secs / 86400;
    let rem = secs % 86400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // 1970-01-01 起算
    let (y, mo, d) = civil_from_days(days as i64);
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}+08:00", y, mo, d, h, m, s)
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// 引用 scope 避免未使用告警（PathProfile 在 classify 中使用）
#[allow(dead_code)]
fn _touch(p: &Path) -> PathProfile {
    scope::path_profile(p)
}
