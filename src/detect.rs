//! detect.rs —— detect 子命令：单文件三级漏斗诊断。

use std::path::Path;

use crate::classify;
use crate::dual::{self, rust_sha256};
use crate::entropy;
use crate::magic::{self, MagicVerdict};
use crate::report::Verdict;
use crate::scan::DEFAULT_CIPHER_SAMPLE;

pub fn run(file: &Path, cipher_sample: Option<std::path::PathBuf>) -> i32 {
    println!("目标: {}", file.display());
    let size = match std::fs::metadata(file) {
        Ok(m) => m.len(),
        Err(e) => {
            eprintln!("读取元数据失败: {e}");
            return 3;
        }
    };
    println!("大小 : {size} bytes");

    if crate::scope::is_forbidden(file) {
        println!("判定 : FORBIDDEN（.IPGSD 红线，拒绝读取）");
        return 4;
    }

    // ── L1 ──
    let (head_len, head_buf) = match magic::read_head(file) {
        Some(h) => h,
        None => {
            println!("判定 : UNKNOWN（头部读取失败——权限/占用/DLP）");
            return 3;
        }
    };
    let head = &head_buf[..head_len];
    let head_hex = dual::hex(head);
    println!("头部 : {head_hex}");

    let verdict = match magic::classify_head(head) {
        MagicVerdict::Cipher => Verdict::ConfirmedCipher,
        MagicVerdict::Plain { kind } => {
            println!("头类型: {kind:?}（明文魔数）");
            // ── L2 ──
            let structured = matches!(
                kind,
                magic::HeadKind::Sqlite | magic::HeadKind::Json | magic::HeadKind::Binary
            );
            if size >= entropy::L2_MIN_SIZE && structured {
                if let Some(s) = entropy::sample(file, size) {
                    println!(
                        "L2 熵抽验: max_entropy={:.3} printable={:.3} zero={:.3}",
                        s.max_entropy, s.max_printable_ratio, s.max_zero_ratio
                    );
                    if !s.is_suspect() {
                        println!("判定 : PLAINTEXT（L2 无密文特征）");
                        return 0;
                    }
                }
            } else {
                println!("判定 : PLAINTEXT（小文件或文本类型，无部分密文风险特征）");
                return 0;
            }
            Verdict::Suspect
        }
    };

    if verdict == Verdict::ConfirmedCipher {
        println!("判定 : CONFIRMED-CIPHER（%TSD-Header 魔数实锤）");
        let c = classify::classify(file);
        println!("修复通道预判: {:?}（{}）", c.channel, c.reason);
        return 2;
    }

    // ── L3 ── suspect → 双通道确认
    let sample = cipher_sample.unwrap_or_else(|| std::path::PathBuf::from(DEFAULT_CIPHER_SAMPLE));
    let probe = dual::probe_channels(&sample);
    println!(
        "通道探测: rust受信={} python受信={}",
        probe.rust_trusted, probe.python_trusted
    );
    if !probe.l3_possible() {
        println!("判定 : SUSPECT（L3 不可用——两通道受信状态相同，无法比对）");
        return 1;
    }

    // python 单文件哈希（路径经 stdin 传递，防 -c 拼接注入）
    let code = "import hashlib,sys\np=sys.stdin.readline().rstrip(chr(10)+chr(13))\nh=hashlib.sha256()\nwith open(p,'rb') as f:\n while True:\n  b=f.read(1<<20)\n  if not b: break\n  h.update(b)\nprint(h.hexdigest())";
    let py: Option<String> = {
        use std::io::Write as _;
        use std::process::{Command, Stdio};
        match Command::new("python")
            .arg("-c")
            .arg(code)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                {
                    let stdin = child.stdin.as_mut().unwrap();
                    let _ = writeln!(stdin, "{}", file.display());
                }
                match child.wait_with_output() {
                    Ok(o) if o.status.success() => normalize(
                        String::from_utf8_lossy(&o.stdout).trim().to_string(),
                    ),
                    _ => None,
                }
            }
            Err(_) => None,
        }
    };
    match (rust_sha256(file), py) {
        (Ok(rh), Some(ph)) if rh != ph => {
            println!("rust   sha256: {rh}");
            println!("python sha256: {ph}");
            println!("判定 : CONFIRMED-PARTIAL（双通道哈希分歧——部分密文实锤）");
            let c = classify::classify(file);
            println!("修复通道预判: {:?}（{}）", c.channel, c.reason);
            2
        }
        (Ok(rh), Some(_)) => {
            println!("双通道哈希一致: {rh}");
            println!("判定 : PLAINTEXT（高熵来自内容本身，非密文）");
            0
        }
        (rh, py) => {
            println!("判定 : UNKNOWN（rust={:?} python={}）", rh.is_ok(), py.is_some());
            3
        }
    }
}

/// 哈希规范化：非空且 64 位 hex 才视为有效 SHA-256。
fn normalize(s: String) -> Option<String> {
    if s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(s)
    } else {
        None
    }
}
