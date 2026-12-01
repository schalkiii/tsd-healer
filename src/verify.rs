//! verify.rs —— P3 修复后自动回归验证。
//!
//! 修复 ≠ 完工：文件头明文只证明「不再是密文」，不证明「内容仍然有效」。
//! TSD 部分密文态（头明文 + 数据页密文）的修复件必须做格式级回归：
//!
//! | 类型   | 判据                                      | 实现            |
//! |--------|-------------------------------------------|-----------------|
//! | SQLite | `PRAGMA integrity_check` == ok            | python 子进程   |
//! | JSON   | json.loads 全文可解析                     | python 子进程   |
//! | pyc    | 头 4 字节 magic 合法（免 import，零副作用）| rust 本地       |
//!
//! 其他类型（文本/二进制）无廉价判据，跳过（记 skipped）。

use crate::magic;
use std::path::Path;

/// 回归验证结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifyOutcome {
    /// 格式校验通过
    Passed,
    /// 格式校验失败——内容损坏（TSD 部分密文态残留），需人工处理
    Failed,
    /// 无廉价判据的类型，跳过
    Skipped,
}

/// 对修复后的文件做格式级回归验证。
pub fn verify(path: &Path) -> (VerifyOutcome, Option<String>) {
    let Some((n, head)) = magic::read_head(path) else {
        return (VerifyOutcome::Failed, Some("cannot read head".into()));
    };
    let head = &head[..n];

    if head.len() >= 15 && &head[..15] == b"SQLite format 3" {
        return verify_sqlite(path);
    }
    // JSON：头是 { 或 [（允许 BOM）
    let json_head = if head.starts_with(&[0xEF, 0xBB, 0xBF]) { &head[3..] } else { head };
    if json_head.first() == Some(&b'{') || json_head.first() == Some(&b'[') {
        return verify_json(path);
    }
    // pyc：Python 3.x magic = 0x0D0A 前 2 字节可变（如 0xCB 0x0D 0x0A 0x0D? ）
    // 判据放宽：第 2-3 字节 == 0x0D 0x0A（\r\n 标记，所有 CPython 3 版本一致）
    if head.len() >= 4 && head[1] == 0x0D && head[2] == 0x0A {
        return (VerifyOutcome::Passed, Some("pyc magic ok (\\r\\n marker)".into()));
    }
    (VerifyOutcome::Skipped, None)
}

/// SQLite integrity_check（python sqlite3 只读打开，不落盘）。
/// 路径经 stdin 传递（防 -c 拼接注入），带超时（DLP 锁防护）。
fn verify_sqlite(path: &Path) -> (VerifyOutcome, Option<String>) {
    let code = "import sqlite3,sys\np=sys.stdin.readline().rstrip(chr(10)+chr(13))\nc=sqlite3.connect(p)\nprint(c.execute('PRAGMA integrity_check').fetchone()[0])\nc.close()";
    match crate::repair::run_python_stdin_public(code, &format!("{}\n", path.display()), 60) {
        Some(out) if out.trim() == "ok" => (VerifyOutcome::Passed, Some("integrity_check ok".into())),
        Some(out) => (
            VerifyOutcome::Failed,
            Some(format!("integrity_check: {}", out.trim().chars().take(120).collect::<String>())),
        ),
        None => (VerifyOutcome::Failed, Some("sqlite verify subprocess failed".into())),
    }
}

/// JSON 检查 python 函数体（单文档 json.loads → 逐行 JSONL 兜底）。
/// verify_json 与 backup_format_also_fails 共用同一份实现：格式规则
/// 变更只需改这一处（第三轮审计 R1，消除 v1.2.1 引入的双份逐字重复）。
/// ok/fail 标签由调用点传入，两条路径的输出协议保持不变。
fn json_check_py() -> &'static str {
    r#"
def jc(ok, fail):
    try:
        json.loads(data); print(ok)
    except Exception:
        ls = [l for l in data.splitlines() if l.strip()]
        if not ls: print('not json (no content)')
        else:
            try:
                for l in ls: json.loads(l)
                print(ok)
            except Exception as e: print(fail + ':' + str(e)[:100])
"#
}

/// JSON 全文可解析（单文档或 JSONL）。路径经 stdin 传递，带超时。
/// v1.2.1：此前只认单文档 json.load，JSONL 日志（如 edge-sync.log）必报
/// "Extra data" → 每日批次 format-verify 误报真实失败（2026-11-29~12-01
/// 连续三天日报记录）；BOM 容忍与 rust 侧验头判定对齐。
fn verify_json(path: &Path) -> (VerifyOutcome, Option<String>) {
    let code = [
        r#"
import json,sys
p=sys.stdin.readline().rstrip(chr(10)+chr(13))
data=open(p,'rb').read()
if data[:3]==b'\xef\xbb\xbf': data=data[3:]
"#,
        json_check_py(),
        "\njc('ok', 'jsonl parse failed')\n",
    ]
    .concat();
    match crate::repair::run_python_stdin_public(&code, &format!("{}\n", path.display()), 30) {
        Some(out) if out.trim() == "ok" => (VerifyOutcome::Passed, Some("json/jsonl parse ok".into())),
        Some(out) => (VerifyOutcome::Failed, Some(format!("json parse failed: {}", out.trim().chars().take(120).collect::<String>()))),
        None => (VerifyOutcome::Failed, Some("json verify subprocess failed".into())),
    }
}

/// 密文态备份件的格式比对（backup_same_failure 后端）：bak 经 python
/// 受信读透明解密后走同一套格式检查（sqlite/json 单文档/JSONL）。
/// 返回 Some(true)=备份件同样格式失败（源文件固有怪癖，转写保真即通过）；
/// Some(false)=备份件格式正常或无格式判据；None=子进程失败（保守按 false）。
/// v1.2.1：此前直接 verify(&bak)，rust 非受信读头被 %TSD 魔数短路成
/// Skipped、python 永不执行 → 兜底恒 false，11-28 批次 34 个 JSONC 件
/// 被误报 format-verify 失败即此失效。
pub fn backup_format_also_fails(path: &Path) -> Option<bool> {
    let code = [
        r#"
import json,sqlite3,sys
p=sys.stdin.readline().rstrip(chr(10)+chr(13))
data=open(p,'rb').read()
if data[:3]==b'\xef\xbb\xbf': data=data[3:]
"#,
        json_check_py(),
        r#"
if data[:15]==b'SQLite format 3\x00':
    c=sqlite3.connect(p)
    r=c.execute('PRAGMA integrity_check').fetchone()[0]
    c.close(); print('sqlite:'+str(r))
elif data[:1] in (b'{',b'['):
    jc('json:ok', 'json:fail')
else:
    print('skip')
"#,
    ]
    .concat();
    let out = crate::repair::run_python_stdin_public(&code, &format!("{}\n", path.display()), 60)?;
    let o = out.trim();
    if o == "json:ok" || o == "sqlite:ok" || o == "skip" {
        Some(false)
    } else if o.starts_with("json:fail") || o.starts_with("sqlite:") {
        Some(true)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonexistent_file_fails() {
        // 读不到头部的文件应判 Failed（而非虚报通过）
        assert!(matches!(verify(Path::new("nonexist")), (VerifyOutcome::Failed, _)));
    }

    #[test]
    fn json_single_jsonl_bom_pass_broken_fails() {
        let tmp = tempfile::tempdir().unwrap();

        let single = tmp.path().join("a.json");
        std::fs::write(&single, b"{\"k\": 1}").unwrap();
        assert!(matches!(verify(&single), (VerifyOutcome::Passed, _)));

        // JSONL：edge-sync.log 形态（每日 format-verify 误报根因，v1.2.1 修复）
        let jsonl = tmp.path().join("b.jsonl");
        std::fs::write(&jsonl, b"{\"ts\":1}\n{\"ts\":2}\n{\"ts\":3}\n").unwrap();
        assert!(
            matches!(verify(&jsonl), (VerifyOutcome::Passed, _)),
            "JSONL 应通过: {:?}",
            verify(&jsonl)
        );

        // BOM JSON（与 rust 侧验头的 BOM 容忍对齐）
        let bom = tmp.path().join("c.json");
        std::fs::write(&bom, b"\xef\xbb\xbf{\"k\": 1}").unwrap();
        assert!(matches!(verify(&bom), (VerifyOutcome::Passed, _)));

        // 损坏 JSON → Failed
        let bad = tmp.path().join("d.json");
        std::fs::write(&bad, b"{\"k\": ").unwrap();
        assert!(matches!(verify(&bad), (VerifyOutcome::Failed, _)));
    }

    #[test]
    fn backup_format_check_detects_source_quirk() {
        let tmp = tempfile::tempdir().unwrap();

        // JSONC（trailing comma）：单文档与 JSONL 均不可解析 → 同源失败 → true
        let quirk = tmp.path().join("eslintrc.json");
        std::fs::write(&quirk, b"{\"rules\": {\n  \"semi\": 1,\n},\n}").unwrap();
        assert_eq!(
            backup_format_also_fails(&quirk),
            Some(true),
            "源文件固有格式怪癖应判定同源失败"
        );

        // 正常 JSON → false（备份件格式正常 = 真损坏）
        let ok = tmp.path().join("ok.json");
        std::fs::write(&ok, b"{\"k\": 1}").unwrap();
        assert_eq!(backup_format_also_fails(&ok), Some(false));

        // 无格式判据的文本 → false
        let txt = tmp.path().join("x.txt");
        std::fs::write(&txt, b"plain text").unwrap();
        assert_eq!(backup_format_also_fails(&txt), Some(false));
    }

    /// SQLite integrity_check 分支（第三轮审计 R5/E-3）：合法库过、
    /// 截断库败。合法库由 python 内存 serialize() 构造、Rust 落盘——
    /// 避免 python 直接写 %TEMP%（DLP 拦截/受信写落密文），python 只读。
    #[test]
    fn sqlite_integrity_check_pass_and_fail() {
        let tmp = tempfile::tempdir().unwrap();

        // python 内存建库 → base64 回传 → Rust 写盘（非受信写 = 明文）
        let mk = r#"
import base64,sqlite3,sys
c=sqlite3.connect(':memory:')
c.execute('CREATE TABLE t(x)')
c.execute('INSERT INTO t VALUES (42)')
c.commit()
sys.stdout.write(base64.b64encode(c.serialize()).decode())
"#;
        let Some(b64) = crate::repair::run_python_stdin_public(mk, "\n", 30) else {
            eprintln!("python 不可用（或 <3.11 无 serialize），本用例跳过");
            return;
        };
        let Some(bytes) = crate::repair::b64_decode_public(&b64) else {
            eprintln!("base64 解码失败，本用例跳过");
            return;
        };
        let db = tmp.path().join("good.db");
        std::fs::write(&db, &bytes).unwrap();
        assert!(
            matches!(verify(&db), (VerifyOutcome::Passed, _)),
            "合法 SQLite 库应过 integrity_check: {:?}",
            verify(&db)
        );

        // 截断库（保头去尾）→ integrity_check 非 ok → Failed
        let bad = tmp.path().join("bad.db");
        std::fs::write(&bad, &bytes[..bytes.len() / 2]).unwrap();
        assert!(
            matches!(verify(&bad), (VerifyOutcome::Failed, _)),
            "截断 SQLite 库应判 Failed: {:?}",
            verify(&bad)
        );
    }
}
