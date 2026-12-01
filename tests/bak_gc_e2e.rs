//! tests/bak_gc_e2e.rs —— bak-gc CLI 层集成测试（第三轮审计 E-2）。
//!
//! bak_gc.rs 的分诊/删除逻辑已有单测；本文件补 CLI 层：退出码（0=无失败）、
//! --report JSON 落盘与计数、--dry-run 只分诊不删除。全程 tempdir，
//! 无 git 参与（不涉 DLP 对 %TEMP% git 读的拦截面）。

use std::fs;
use std::path::Path;
use std::process::Command;

/// TSD 密文魔数（与 src/scope.rs 保持一致）。
const TSD_MAGIC: &[u8; 16] = b"%TSD-Header-###%";

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tsd-healer"))
}

/// 构造三态 bak 环境，返回 (root, 三个 bak 路径)。
///
/// - a.json + a.json.tsd-healer-bak-*：原文件已明文 → safe 删
/// - orphan.txt.tsd-healer-bak-*：原文件不存在 → orphan 删
/// - c.bin（%TSD 头）+ c.bin.tsd-healer-bak-*：原文件仍密文 → 保留
fn make_tree(base: &Path) -> Vec<std::path::PathBuf> {
    fs::write(base.join("a.json"), b"{\"k\": 1}").unwrap();
    fs::write(base.join("a.json.tsd-healer-bak-1795808246"), b"{\"k\": 1} cipher snapshot").unwrap();
    fs::write(base.join("orphan.txt.tsd-healer-bak-1795808247"), b"orphan cipher").unwrap();
    let mut cipher = vec![0u8; 64];
    cipher[..16].copy_from_slice(TSD_MAGIC);
    fs::write(base.join("c.bin"), &cipher).unwrap();
    fs::write(base.join("c.bin.tsd-healer-bak-1795808248"), &cipher).unwrap();

    vec![
        base.join("a.json.tsd-healer-bak-1795808246"),
        base.join("orphan.txt.tsd-healer-bak-1795808247"),
        base.join("c.bin.tsd-healer-bak-1795808248"),
    ]
}

fn assert_counts(json: &serde_json::Value) {
    let s = json;
    assert_eq!(s["total"].as_u64().unwrap(), 3, "总 bak 数: {s}");
    assert_eq!(s["deleted_safe"].as_u64().unwrap(), 1, "safe: {s}");
    assert_eq!(s["deleted_orphan"].as_u64().unwrap(), 1, "orphan: {s}");
    assert_eq!(s["kept_cipher"].as_u64().unwrap(), 1, "kept_cipher: {s}");
    assert_eq!(s["kept_locked"].as_u64().unwrap(), 0, "kept_locked: {s}");
    assert_eq!(s["failed"].as_u64().unwrap(), 0, "failed: {s}");
}

#[test]
fn bak_gc_cli_dry_run_then_execute() {
    let tmp = tempfile::tempdir().unwrap();
    let baks = make_tree(tmp.path());

    // --dry-run：只分诊不删，报告计数预演
    let dry_report = tmp.path().join("dry.json");
    let out = bin()
        .args([
            "bak-gc",
            tmp.path().to_str().unwrap(),
            "--dry-run",
            "--report",
            dry_report.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "dry-run 无失败应退出 0，实际 {:?}\nstdout: {}\nstderr: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&dry_report).unwrap()).unwrap();
    assert_counts(&json);
    for b in &baks {
        assert!(b.exists(), "dry-run 不应删除: {}", b.display());
    }

    // 实跑：退出码 0，计数同 dry-run，safe/orphan 删、仍密文保留
    let gc_report = tmp.path().join("gc.json");
    let out = bin()
        .args([
            "bak-gc",
            tmp.path().to_str().unwrap(),
            "--report",
            gc_report.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "执行无失败应退出 0，实际 {:?}\nstdout: {}\nstderr: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&gc_report).unwrap()).unwrap();
    assert_counts(&json);

    assert!(!baks[0].exists(), "原文件已明文的 bak 应删除: {}", baks[0].display());
    assert!(!baks[1].exists(), "orphan bak 应删除: {}", baks[1].display());
    assert!(baks[2].exists(), "原文件仍密文的 bak 应保留: {}", baks[2].display());

    // 原文件一个都不动（清理对象只有 bak）
    assert!(tmp.path().join("a.json").exists(), "明文原文件不应被删");
    assert!(tmp.path().join("c.bin").exists(), "密文原文件不应被删");
}
