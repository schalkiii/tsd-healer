//! tests/scan_e2e.rs —— scan 主流程集成测试。
//!
//! 构造临时目录树（明文 / 密文魔数 / .git 假目录 / 子目录），运行二进制
//! scan --no-dual，断言退出码与 JSON summary。L3 双通道在测试环境
//! 无受信通道可用（探测样本缺失自动跳过），走降级路径。

use std::fs;
use std::path::Path;
use std::process::Command;

/// TSD 密文魔数（与 src/scope.rs 保持一致）。
const TSD_MAGIC: &[u8; 16] = b"%TSD-Header-###%";

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tsd-healer"))
}

/// 构造测试目录树，返回 (root, report_path)。
fn make_tree(base: &Path) -> std::path::PathBuf {
    // 普通明文文件
    fs::write(base.join("plain.txt"), b"hello world plain text").unwrap();
    // 明文 JSON（小文件，不触发 L2）
    fs::write(base.join("config.json"), b"{\"key\": \"value\"}").unwrap();
    // 密文实锤（魔数头）
    let mut cipher = vec![0u8; 64];
    cipher[..16].copy_from_slice(TSD_MAGIC);
    fs::write(base.join("cipher.bin"), &cipher).unwrap();
    // 子目录里的密文
    fs::create_dir_all(base.join("sub")).unwrap();
    let mut cipher2 = vec![0u8; 32];
    cipher2[..16].copy_from_slice(TSD_MAGIC);
    fs::write(base.join("sub/cipher2.log"), &cipher2).unwrap();
    // .git 内部文件（应被跳过且不进 findings）
    fs::create_dir_all(base.join(".git/objects/ab")).unwrap();
    fs::write(base.join(".git/objects/ab/cdef"), b"git object bytes").unwrap();
    // 媒体扩展名文件（L0 裁剪）
    fs::write(base.join("photo.png"), b"\x89PNG fake data").unwrap();
    // 工具备份文件（自排除）
    fs::write(base.join("x.tsd-healer-bak-123"), b"backup content").unwrap();
    // 大明文 JSON（>64KB 且低熵，L2 不嫌疑）
    let big = format!("{{\"data\": \"{}\"}}", "a".repeat(100 * 1024));
    fs::write(base.join("big.json"), big.as_bytes()).unwrap();
    // 空文件
    fs::write(base.join("empty.dat"), b"").unwrap();
    base.to_path_buf()
}

#[test]
fn scan_detects_ciphers_and_skips_noise() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_tree(tmp.path());
    let report = tmp.path().join("report.json");

    let out = bin()
        .args([
            "scan",
            root.to_str().unwrap(),
            "--no-dual",
            "--report",
            report.to_str().unwrap(),
        ])
        .output()
        .unwrap();

    assert!(
        out.status.success() || out.status.code() == Some(2),
        "scan 应以 0 或 2 退出（发现密文=2），实际 {:?}\nstdout: {}\nstderr: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&report).unwrap()).unwrap();
    let s = &json["summary"];

    // 两个密文实锤被检出
    assert_eq!(s["confirmed_cipher"].as_u64().unwrap(), 2, "密文实锤数: {s}");
    // 无疑似（明文 JSON 低熵）
    assert_eq!(s["suspect"].as_u64().unwrap(), 0, "suspect: {s}");
    // 扫描数：plain.txt + config.json + cipher.bin + sub/cipher2.log + big.json
    //          + empty.dat = 6（.git/png/bak 被裁剪）
    assert_eq!(s["scanned"].as_u64().unwrap(), 6, "scanned: {s}");
    // 红线跳过数为 0（无 .IPGSD）
    assert_eq!(s["forbidden_skipped"].as_u64().unwrap(), 0);

    // findings 不含 .git 内部与被裁剪文件
    let findings = json["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 2);
    for f in findings {
        let p = f["path"].as_str().unwrap();
        assert!(!p.contains(".git"), ".git 内部文件泄漏进 findings: {p}");
        assert!(!p.contains(".png"), "媒体文件泄漏进 findings: {p}");
        assert!(!p.contains("tsd-healer-bak"), "备份文件泄漏进 findings: {p}");
        assert_eq!(f["verdict"].as_str().unwrap(), "confirmed-cipher");
    }
}

#[test]
fn scan_empty_dir_exits_zero() {
    let tmp = tempfile::tempdir().unwrap();
    let report = tmp.path().join("report.json");
    let out = bin()
        .args([
            "scan",
            tmp.path().to_str().unwrap(),
            "--no-dual",
            "--report",
            report.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "空目录扫描应退出 0");
    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&report).unwrap()).unwrap();
    assert_eq!(json["summary"]["confirmed_cipher"].as_u64().unwrap(), 0);
    assert_eq!(json["summary"]["scanned"].as_u64().unwrap(), 0);
}

#[test]
fn detect_single_cipher_file() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("c.db");
    let mut data = vec![0u8; 64];
    data[..16].copy_from_slice(TSD_MAGIC);
    fs::write(&f, &data).unwrap();

    let out = bin().arg("detect").arg(f.to_str().unwrap()).output().unwrap();
    assert_eq!(out.status.code(), Some(2), "密文 detect 应退出 2");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("CONFIRMED-CIPHER"), "输出应含判定: {stdout}");
}

#[test]
fn detect_ipgsd_forbidden() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path().join(".IPGSD");
    fs::create_dir_all(&d).unwrap();
    let f = d.join("meta.bin");
    fs::write(&f, b"never read").unwrap();

    let out = bin().arg("detect").arg(f.to_str().unwrap()).output().unwrap();
    assert_eq!(out.status.code(), Some(4), ".IPGSD 应退出 4");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("FORBIDDEN"), "输出应含 FORBIDDEN: {stdout}");
}

#[test]
fn scan_skips_symlinks() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("real.txt"), b"plain content").unwrap();

    // 两个符号链接：断链（axi2mem sim/csrc Verilator 形态）+ 相对有效链
    // （home_rc 形态）。Windows 需开发者模式/符号链接权限，不可用时跳过
    let broken = tmp.path().join("broken.so");
    if std::os::windows::fs::symlink_file("no/such/target", &broken).is_err() {
        eprintln!("symlink 创建不可用（权限受限），本用例跳过");
        return;
    }
    std::os::windows::fs::symlink_file("real.txt", tmp.path().join("alias.txt")).unwrap();

    let report = tmp.path().join("report.json");
    let out = bin()
        .args([
            "scan",
            tmp.path().to_str().unwrap(),
            "--no-dual",
            "--report",
            report.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "无密文应退出 0");

    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&report).unwrap()).unwrap();
    let s = &json["summary"];
    // 只扫真实文件；链接被跳过且计数（v1.2.1：断链读必失败，此前污染 unknown）
    assert_eq!(s["scanned"].as_u64().unwrap(), 1, "只扫真实文件: {s}");
    assert_eq!(s["symlinks_skipped"].as_u64().unwrap(), 2, "两个链接应跳过: {s}");
    assert_eq!(s["unknown"].as_u64().unwrap(), 0, "断链不再进 unknown: {s}");
    assert_eq!(s["read_errors"].as_u64().unwrap(), 0, "断链不再计读失败: {s}");
}
