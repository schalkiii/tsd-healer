//! report.rs —— JSON 报告 + 控制台摘要。

use serde::Serialize;
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
// Plaintext variant 从不构造（findings 只含非明文判定，明文走 summary 计数），
// 作为报告 schema 词汇表完整性保留
#[allow(dead_code)]
pub enum Verdict {
    /// 密文实锤（头部 %TSD-Header）
    ConfirmedCipher,
    /// 部分密文实锤（双通道哈希分歧）
    ConfirmedPartial,
    /// 疑似（L2 高熵，未确认）
    Suspect,
    /// 明文
    Plaintext,
    /// 无法判定（通道探测失败等）
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub path: String,
    pub verdict: Verdict,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classify: Option<crate::classify::Classification>,
    /// 判定证据（魔数/熵值/双通道哈希）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub scanned: u64,
    pub skipped_scope: u64,
    pub symlinks_skipped: u64,
    pub forbidden_skipped: u64,
    pub read_errors: u64,
    pub confirmed_cipher: u64,
    pub confirmed_partial: u64,
    pub suspect: u64,
    pub plaintext: u64,
    pub unknown: u64,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub meta: Meta,
    pub summary: Summary,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Serialize)]
pub struct Meta {
    pub started: String,
    pub finished: String,
    pub duration_secs: f64,
    pub paths: Vec<String>,
    /// findings 只包含非 plaintext 判定；plaintext 计数在 summary
    pub channel_probe: Option<crate::dual::ChannelProbe>,
}

impl Report {
    pub fn print_console_summary(&self) {
        let s = &self.summary;
        println!("────────────────────────────────────────");
        println!("  扫描文件     : {}", s.scanned);
        println!("  范围裁剪跳过 : {}", s.skipped_scope);
        println!("  符号链接跳过 : {}", s.symlinks_skipped);
        println!("  红线跳过     : {} (.IPGSD)", s.forbidden_skipped);
        println!("  读取失败     : {}", s.read_errors);
        println!("────────────────────────────────────────");
        println!("  密文实锤     : {}  ◀ 需要修复", s.confirmed_cipher);
        println!("  部分密文     : {}  ◀ 需要修复", s.confirmed_partial);
        println!("  疑似(未确认) : {}", s.suspect);
        println!("  明文         : {}", s.plaintext);
        println!("  无法判定     : {}", s.unknown);
        println!("────────────────────────────────────────");
        if let Some(p) = &self.meta.channel_probe {
            println!(
                "  通道探测     : rust受信={} python受信={} L3{}",
                p.rust_trusted,
                p.python_trusted,
                if p.l3_possible() { "可用" } else { "不可用" }
            );
        }
        println!("  耗时         : {:.1}s", self.meta.duration_secs);
        if !self.findings.is_empty() {
            // 明细按「判定 × 顶层目录」分组汇总（全量明细见 JSON 报告）——
            // 全盘扫描 findings 可达 10 万行，逐行打印既是终端渲染负担也淹没摘要
            use std::collections::BTreeMap;
            let mut groups: BTreeMap<(String, String), u64> = BTreeMap::new();
            for f in &self.findings {
                let key = (format!("{:?}", f.verdict), top_group(&f.path));
                *groups.entry(key).or_insert(0) += 1;
            }
            println!("  非明文文件分组（完整明细见 JSON 报告）:");
            for ((verdict, top), n) in &groups {
                println!("   [{verdict}] {n:6} × {top}");
            }
            println!("  样例（前 10）:");
            for f in self.findings.iter().take(10) {
                let ch = f
                    .classify
                    .as_ref()
                    .map(|c| format!("{:?}", c.channel))
                    .unwrap_or_else(|| "-".into());
                println!("   [{:?}] {} ({} bytes, 修复通道 {:?})", f.verdict, f.path, f.size, ch);
            }
        }
    }

    pub fn write_json(&self, path: &Path) -> std::io::Result<()> {
        let mut f = std::fs::File::create(path)?;
        let json = serde_json::to_string_pretty(self)?;
        f.write_all(json.as_bytes())?;
        Ok(())
    }
}

/// 路径归组：盘符前 3 段（如 D:/workspace/repo、C:/Users/<user>）。
/// 不满 3 段用整路径。
fn top_group(path: &str) -> String {
    let norm = path.replace('\\', "/");
    let parts: Vec<&str> = norm.split('/').collect();
    if parts.len() >= 3 {
        parts[..3].join("/")
    } else {
        norm
    }
}
