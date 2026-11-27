//! dual.rs —— L3 双通道确认 + 通道受信状态三步探测。
//!
//! 「部分密文」唯一实锤判据：同一文件，受信进程与非受信进程读到的字节不同。
//! - 通道 A（非受信视角）：Rust 自身读全文件 SHA-256
//! - 通道 B（受信视角）：python 子进程读全文件 SHA-256（stdout 回传）
//!
//! python 契约：stdin 每行一个绝对路径；stdout 每行 "OK\t<path>\t<sha256hex>" 或
//! "ERR\t<path>\t<reason>"。脚本内嵌（include_str!），运行时落临时目录执行——
//! 不依赖外部脚本文件（脚本本身可能被 TSD 毒化）。

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

/// 内嵌 python 哈希脚本。
const PY_HASH_SCRIPT: &str = include_str!("dual_hash.py");

/// 通道受信状态探测结果。
#[derive(Debug, Clone, serde::Serialize)]
pub struct ChannelProbe {
    /// Rust 读已知密文样本头部是否为明文（true=Rust 受信——罕见，通常 false）
    pub rust_trusted: bool,
    /// python 读已知密文样本头部是否为明文（true=python 受信，可做通道 B）
    pub python_trusted: bool,
    /// 探测失败原因（如样本缺失）
    pub error: Option<String>,
}

impl ChannelProbe {
    pub fn l3_possible(&self) -> bool {
        // 需要：Rust 非受信（当通道 A）+ python 受信（当通道 B）；
        // 或 Rust 受信（当真值）+ python 非受信（反向验证）。最常见是前者。
        self.error.is_none() && (self.python_trusted != self.rust_trusted)
    }
}

/// 三步探测：用已知密文样本判定两通道的受信状态。
///
/// 已知密文样本 = 头部为 %TSD-Header 的文件（磁盘密文态）。
/// - 若某通道读到明文头（非 %TSD）→ 该通道受信（TSD 透明解密生效）
/// - 若读到 %TSD → 该通道非受信
pub fn probe_channels(cipher_sample: &Path) -> ChannelProbe {
    // 步骤 1：Rust 视角
    let rust_head = crate::magic::read_head(cipher_sample);
    let rust_trusted = match &rust_head {
        Some((n, h)) => !(*n >= 16 && h[..16] == crate::scope::TSD_MAGIC[..]),
        None => {
            return ChannelProbe {
                rust_trusted: false,
                python_trusted: false,
                error: Some(format!("cipher sample unreadable by rust: {}", cipher_sample.display())),
            }
        }
    };

    // 步骤 2：python 视角（单文件哈希通道复用：让 python 报样本的头部 hex）
    let py_head = python_head16(cipher_sample);
    let python_trusted = match py_head {
        Some(h) => h != crate::scope::TSD_MAGIC.as_slice(),
        None => {
            return ChannelProbe {
                rust_trusted,
                python_trusted: false,
                error: Some("python head probe failed".into()),
            }
        }
    };

    ChannelProbe { rust_trusted, python_trusted, error: None }
}

/// 让 python 读文件头 16 字节并回传 hex。None = 调用失败/超时。
/// 路径经 stdin 传递（防 -c 拼接注入：路径含引号/反斜杠时脚本语法被破坏）；
/// 带 15s 超时强杀（样本文件被 DLP 锁时读会挂死——2026-11-25 实测教训）。
fn python_head16(path: &Path) -> Option<[u8; 16]> {
    use std::io::Write as _;
    let code = "import sys\nf=open(sys.stdin.readline().rstrip(chr(10)+chr(13)),'rb')\nh=f.read(16)\nf.close()\nprint(h.hex())";
    let mut child = Command::new("python")
        .arg("-c")
        .arg(code)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    {
        let stdin = child.stdin.as_mut().unwrap();
        let _ = writeln!(stdin, "{}", path.display());
    }
    // stdout 必须由读线程并发排空、等待循环只 try_wait：若先 read_to_string
    // 再等待，python 被 DLP 锁挂死时读侧永久阻塞（无 EOF），超时永不触发
    // ——与 repair.rs run_python_piped 同一纪律（R1 补完，2026-11-27 复查发现）
    let stdout_handle = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        if let Some(mut so) = stdout_handle {
            use std::io::Read;
            let _ = so.read_to_string(&mut out);
        }
        out
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                break;
            }
            Ok(None) => {
                if std::time::Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None; // timed out
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(_) => return None,
        }
    }
    let s = reader.join().unwrap_or_default();
    let s = s.trim().to_string();
    if s.len() != 32 {
        return None;
    }
    let mut bytes = [0u8; 16];
    for i in 0..16 {
        bytes[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

/// Rust 通道全文件 SHA-256。
pub fn rust_sha256(path: &Path) -> std::io::Result<String> {
    let mut f = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

/// python 批量哈希：一次子进程喂全部文件清单。
/// 返回 path -> sha256（读失败的文件不在 map 里）。
pub fn python_sha256_batch(paths: &[PathBuf]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if paths.is_empty() {
        return map;
    }
    // 落临时脚本（脚本内容内嵌，来源可信；落盘只为 python 能执行）
    let tmp_dir = std::env::temp_dir().join("tsd-healer");
    let _ = fs::create_dir_all(&tmp_dir);
    let script_path = tmp_dir.join("dual_hash.py");
    if fs::write(&script_path, PY_HASH_SCRIPT).is_err() {
        return map;
    }

    let mut child = match Command::new("python")
        .arg(&script_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return map,
    };

    // 喂清单
    {
        let stdin = child.stdin.as_mut().unwrap();
        let mut w = std::io::BufWriter::new(stdin);
        for p in paths {
            let _ = writeln!(w, "{}", p.display());
        }
        let _ = w.flush();
        // drop 关闭 stdin → python 读到 EOF 退出
    }

    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => return map,
    };
    let reader = BufReader::new(stdout);
    for line in reader.lines().map_while(Result::ok) {
        let parts: Vec<&str> = line.splitn(3, '\t').collect();
        if parts.len() == 3 && parts[0] == "OK" {
            map.insert(parts[1].to_string(), parts[2].to_string());
        }
    }
    let _ = child.wait();
    let _ = fs::remove_file(&script_path);
    map
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vector() {
        let dir = std::env::temp_dir().join("tsd-healer-test");
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.txt");
        fs::write(&f, b"abc").unwrap();
        let h = rust_sha256(&f).unwrap();
        // SHA-256("abc")
        assert_eq!(
            h,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = fs::remove_file(&f);
    }
}
