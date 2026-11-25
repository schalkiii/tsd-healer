//! report.rs —— JSON 报告 + 控制台摘要。

use serde::Serialize;
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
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
            println!("  非明文文件明细:");
            for f in &self.findings {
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
