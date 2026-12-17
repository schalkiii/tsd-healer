//! tests/repair_e2e.rs —— 修复管线集成测试（git 通道修复 + 护栏）。
//!
//! 构造临时 git 仓库与三种态的文件（tracked & clean / tracked & dirty /
//! untracked），驱动二进制跑 repair 与 repair-batch，断言 git show 真值
//! 修复与护栏行为（v1.4.0 起 tracked & clean 密文同样进修复通道，不再豁免）。
//! 密文样本为程序构造的 %TSD 头假件（非真加密）：受信进程读它会被 DLP 拒
//! （TSD 篡改防御，2026-11-27 实测），非受信读原样返回假密文字节——正好
//! 覆盖「验头护栏」与「锁定」两条不动手路径。
//!
//! 暂存目录选址约束（均为本机实测约束）：
//! - 不用 %TEMP%：DLP/safe-delete 守卫拦 git 对 %TEMP% 内文件的读（Permission denied）
//! - 不用 target/：路径段 target 触发 BuildArtifact 分类，走不到 git 通道
//! - 用 <repo-root>/.e2e-scratch/（已 gitignore，路径段不命中任何画像关键词）

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// TSD 密文魔数（与 src/scope.rs 保持一致）。
const TSD_MAGIC: &[u8; 16] = b"%TSD-Header-###%";

/// git show 真值基准内容（tracked & clean / dirty 用例的 HEAD 版本）。
const TRUTH_V1: &[u8] = b"e2e plaintext truth v1";

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tsd-healer"))
}

/// .e2e-scratch/ 下的暂存目录（Drop 时尽力清理；残留也被 gitignore 覆盖）。
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(tag: &str) -> ScratchDir {
        let dir = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(".e2e-scratch")
            .join(format!(
                "{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
        fs::create_dir_all(&dir).expect("创建 .e2e-scratch 暂存目录");
        ScratchDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("git 可执行");
    assert!(
        out.status.success(),
        "git {args:?} 失败: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// 构造密文假件（%TSD 头 + 填充）。
fn fake_cipher(fill: u8) -> Vec<u8> {
    let mut v = vec![fill; 64];
    v[..16].copy_from_slice(TSD_MAGIC);
    v
}

/// 临时 git 仓库：tracked.bin 已提交 TRUTH_V1（tracked & clean），
/// untracked.bin 为未跟踪的密文假件。
/// 注意 tracked.bin 提交的是明文（git add 密文假件会被 DLP 拒——受信进程
/// 读非受信进程写出的 %TSD 头文件 = 篡改防御，2026-11-27 实测）。
fn make_repo(base: &Path) -> PathBuf {
    let repo = base.join("repo");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init"]);
    git(&repo, &["config", "user.email", "e2e@test.local"]);
    git(&repo, &["config", "user.name", "e2e"]);
    fs::write(repo.join("tracked.bin"), TRUTH_V1).unwrap();
    git(&repo, &["add", "tracked.bin"]);
    git(&repo, &["commit", "-m", "init"]);
    fs::write(repo.join("untracked.bin"), fake_cipher(0xBB)).unwrap();
    repo
}

/// 目录内 tsd-healer 备份文件计数（护栏/幂等生效时应为 0）。
fn bak_count(dir: &Path) -> usize {
    fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .contains(".tsd-healer-bak-")
                })
                .count()
        })
        .unwrap_or(0)
}

#[test]
fn repair_single_tracked_clean_restores_head_truth() {
    let tmp = ScratchDir::new("clean");
    let repo = make_repo(tmp.path());
    let target = repo.join("tracked.bin");

    // tracked & clean（磁盘密文 + git 视角 clean）→ 同样进修复通道：
    // git show 取 HEAD 真值（TRUTH_V1 明文）→ 验头通过 → 备份 + 落盘 → Repaired
    // （v1.4.0 起不再豁免：磁盘明文可读性优先于 git 自读正常）
    fs::write(&target, fake_cipher(0xCC)).unwrap();
    git(&repo, &["update-index", "--assume-unchanged", "tracked.bin"]);

    let out = bin()
        .arg("repair")
        .arg(&target)
        .arg("--no-delay-check")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);

    assert!(stdout.contains("Repaired"), "tracked & clean 应被修复: {stdout}");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        fs::read(&target).unwrap(),
        TRUTH_V1,
        "修复后应为 HEAD 真值内容"
    );
    assert_eq!(bak_count(&repo), 1, "修复应产生 1 个备份");

    // 修复后 git 视角工作树保持清洁：tracked.bin 字节已等于 HEAD 真值。
    // 解除 assume-unchanged 让 git 真正比对——若修复写出的是别的字节，
    // 这里会以 M 状态暴露（幂等跳过语义的配套保障：git checkout 重写
    // 密文 → 修复 → 次日复发再修的循环不应让 status 变脏）。
    // bak 在测试仓库（无 ignore 规则，等同外部仓库实况）以 untracked
    // 出现属设计内：git 通道 Keep 策略保留回滚手段，由 bak-gc 回收。
    git(&repo, &["update-index", "--no-assume-unchanged", "tracked.bin"]);
    let st = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    let status = String::from_utf8_lossy(&st.stdout);
    assert!(
        !status
            .lines()
            .any(|l| l.contains(" tracked.bin") && !l.contains("tsd-healer-bak")),
        "修复后 tracked.bin 应等于 HEAD 真值（不出现在 status）: {status}"
    );
}

#[test]
fn repair_single_tracked_dirty_restores_head_truth() {
    let tmp = ScratchDir::new("dirty");
    let repo = make_repo(tmp.path());
    let target = repo.join("tracked.bin");

    // 提交后改动（dirty）→ git show 取 HEAD 真值（TRUTH_V1 明文）
    // → 验头通过 → 备份 + 落盘 + 复验 → Repaired
    fs::write(&target, fake_cipher(0xCC)).unwrap();

    let out = bin()
        .arg("repair")
        .arg(&target)
        .arg("--no-delay-check")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);

    assert!(stdout.contains("Repaired"), "通道 A 应修复成功: {stdout}");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        fs::read(&target).unwrap(),
        TRUTH_V1,
        "修复后应为 HEAD 真值内容"
    );
    assert_eq!(bak_count(&repo), 1, "修复应产生 1 个备份");
}

/// git 通道幂等：磁盘字节已等于 git 真值 → AlreadyPlain 跳过，不新增备份。
/// 用 --assume-unchanged 模拟 git 视角 clean 的密文态修复后再跑一遍。
#[test]
fn repair_single_git_truth_idempotent() {
    let tmp = ScratchDir::new("idem");
    let repo = make_repo(tmp.path());
    let target = repo.join("tracked.bin");

    // 第一轮：密文态修复为 HEAD 真值
    fs::write(&target, fake_cipher(0xCC)).unwrap();
    git(&repo, &["update-index", "--assume-unchanged", "tracked.bin"]);
    let out1 = bin()
        .arg("repair")
        .arg(&target)
        .arg("--no-delay-check")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out1.stdout).contains("Repaired"));
    assert_eq!(fs::read(&target).unwrap(), TRUTH_V1);

    // 第二轮：磁盘字节已等于真值 → 幂等跳过，不新增备份
    let out2 = bin()
        .arg("repair")
        .arg(&target)
        .arg("--no-delay-check")
        .output()
        .unwrap();
    let stdout2 = String::from_utf8_lossy(&out2.stdout);
    assert!(stdout2.contains("AlreadyPlain"), "二跑应幂等跳过: {stdout2}");
    assert_eq!(out2.status.code(), Some(0), "幂等跳过不是失败");
    assert_eq!(bak_count(&repo), 1, "幂等跳过不应新增备份");
}

/// 批量 force 模式：逐文件走单文件管线（git 通道 git show 真值 + rust
/// 直写，不依赖 python）；untracked 件维持「无真值 → 降级 relay →
/// 锁定/失败不动手」双路径。
#[test]
fn repair_batch_force_exports_git_normal_state() {
    let tmp = ScratchDir::new("force-batch");
    let repo = make_repo(tmp.path());
    let tracked = repo.join("tracked.bin");
    let untracked = repo.join("untracked.bin");

    // tracked & clean 密文态：git 通道批修的主目标
    fs::write(&tracked, fake_cipher(0xCC)).unwrap();
    git(&repo, &["update-index", "--assume-unchanged", "tracked.bin"]);

    let fwd = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let report = serde_json::json!({
        "findings": [
            { "path": fwd(&tracked), "verdict": "confirmed-cipher",
              "classify": { "channel": "git_show" } },
            { "path": fwd(&untracked), "verdict": "confirmed-cipher",
              "classify": { "channel": "git_show" } },
        ]
    });
    let report_path = tmp.path().join("report.json");
    fs::write(&report_path, serde_json::to_string(&report).unwrap()).unwrap();

    let out = bin()
        .arg("repair-batch")
        .arg(&report_path)
        .arg("--force-export")
        .arg("--no-delay-check")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);

    // tracked & clean 进批并被导出
    assert!(
        stdout.contains("修复 1"),
        "tracked & clean 应被 git 真值导出: {stdout}"
    );
    assert_eq!(fs::read(&tracked).unwrap(), TRUTH_V1, "磁盘应为 HEAD 真值明文");
    assert_eq!(bak_count(&repo), 1, "force 导出应保留备份");

    // untracked：git 无真值 → 降级 relay → 锁定/失败（环境双路径），不动手
    assert!(
        stdout.contains("锁定 1") || stdout.contains("失败 1"),
        "untracked 假件应为锁定或失败: {stdout}"
    );
    assert_eq!(
        fs::read(&untracked).unwrap(),
        fake_cipher(0xBB),
        "失败件不应被改写"
    );
    assert!(
        out.status.code() == Some(0) || out.status.code() == Some(1),
        "锁定=0 / 失败=1，均合法: {:?}",
        out.status.code()
    );
}

#[test]
fn repair_single_untracked_falls_to_relay_guard() {
    let tmp = ScratchDir::new("untracked");
    let repo = make_repo(tmp.path());
    let target = repo.join("untracked.bin");
    let before = fs::read(&target).unwrap();

    // untracked → git 无真值 → 降级受信读中转 → python 读密文假件被 DLP 拒
    // （或读到假密文字节被验头拦）→ 两种路径都不动手
    let out = bin()
        .arg("repair")
        .arg(&target)
        .arg("--no-delay-check")
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    assert_eq!(fs::read(&target).unwrap(), before, "不应改写文件");
    assert_eq!(bak_count(&repo), 0, "不应产生备份");
}

#[test]
fn repair_batch_git_channel_and_head_guard() {
    let tmp = ScratchDir::new("batch");
    let repo = make_repo(tmp.path());
    let tracked = repo.join("tracked.bin");
    let untracked = repo.join("untracked.bin");
    let before_untracked = fs::read(&untracked).unwrap();

    // 构造扫描报告：两个密文实锤，classify 通道均为 git_show（仓库内文件）
    let fwd = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let report = serde_json::json!({
        "findings": [
            { "path": fwd(&tracked), "verdict": "confirmed-cipher",
              "classify": { "channel": "git_show" } },
            { "path": fwd(&untracked), "verdict": "confirmed-cipher",
              "classify": { "channel": "git_show" } },
        ]
    });
    let report_path = tmp.path().join("report.json");
    fs::write(&report_path, serde_json::to_string(&report).unwrap()).unwrap();

    let out = bin()
        .arg("repair-batch")
        .arg(&report_path)
        .arg("--no-delay-check")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);

    // tracked & clean（磁盘 TRUTH_V1 头明文）被幂等跳过不转写；
    // untracked 进入批次但不可修复：python 读被 DLP 拒 → 锁定，
    // 或读到假密文字节 → 验头护栏 → 失败。两条路径都不动手。
    assert!(
        stdout.contains("已明文跳过 1"),
        "tracked & clean 明文态应被幂等跳过: {stdout}"
    );
    assert!(
        stdout.contains("修复 0"),
        "untracked 假件不应被修复: {stdout}"
    );
    assert!(
        stdout.contains("锁定 1") || stdout.contains("失败 1"),
        "untracked 假件应为锁定或失败: {stdout}"
    );
    assert!(
        out.status.code() == Some(0) || out.status.code() == Some(1),
        "锁定=0 / 失败=1，均合法: {:?}",
        out.status.code()
    );
    assert_eq!(
        fs::read(&tracked).unwrap(),
        TRUTH_V1,
        "已明文件不应被改写"
    );
    assert_eq!(fs::read(&untracked).unwrap(), before_untracked, "失败件不应被改写");
    assert_eq!(bak_count(&repo), 0, "全批不应产生备份");
}

#[test]
fn repair_batch_skips_already_plaintext_targets() {
    let tmp = ScratchDir::new("plain-skip");
    // 非 git 目录两个目标，报告均为 confirmed-cipher：
    // - plain.bin 头部明文 = 报告过期态（扫描后已修复/重跑同一份报告）
    // - cipher.bin 仍是 %TSD 头假件，应留在批次走原分诊（锁定/失败）
    let dir = tmp.path().join("data");
    fs::create_dir_all(&dir).unwrap();
    let plain = dir.join("plain.bin");
    let cipher = dir.join("cipher.bin");
    fs::write(&plain, TRUTH_V1).unwrap();
    fs::write(&cipher, fake_cipher(0xDD)).unwrap();

    let fwd = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let report = serde_json::json!({
        "findings": [
            { "path": fwd(&plain), "verdict": "confirmed-cipher",
              "classify": { "channel": "trusted_relay" } },
            { "path": fwd(&cipher), "verdict": "confirmed-cipher",
              "classify": { "channel": "trusted_relay" } },
        ]
    });
    let report_path = tmp.path().join("report.json");
    fs::write(&report_path, serde_json::to_string(&report).unwrap()).unwrap();

    let out = bin()
        .arg("repair-batch")
        .arg(&report_path)
        .arg("--no-delay-check")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);

    // 幂等过滤：已明文件跳过转写（不进批、不产生 bak、内容不变）
    assert!(
        stdout.contains("候选 2"),
        "应读到全部候选: {stdout}"
    );
    assert!(
        stdout.contains("已明文跳过 1"),
        "已明文目标应被跳过: {stdout}"
    );
    assert!(
        stdout.contains("修复 0"),
        "已明文目标不应被转写: {stdout}"
    );
    // 假密文件留在批次：python 读被 DLP 拒 → 锁定，或假密文字节 → 验头拦 → 失败
    assert!(
        stdout.contains("锁定 1") || stdout.contains("失败 1"),
        "密文假件应为锁定或失败: {stdout}"
    );
    assert!(
        out.status.code() == Some(0) || out.status.code() == Some(1),
        "锁定=0 / 失败=1，均合法: {:?}",
        out.status.code()
    );
    assert_eq!(fs::read(&plain).unwrap(), TRUTH_V1, "已明文件不应被改写");
    assert_eq!(bak_count(&dir), 0, "全批不应产生备份");
}
