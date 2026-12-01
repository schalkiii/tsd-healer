# tsd-healer 七维审计报告（2026-12-01，v1.2.1 后）

> 审计对象：commit def51ba（v1.2.1 + 文档梳理后）。
> 前两轮报告（AUDIT-REPORT-2026-11-26 / 2026-11-27）的 R1-R7、R1-R5 均已闭环，
> 本轮聚焦 v1.2.0/v1.2.1 新增面 + 全量复查。
> 产出物：本文档。审计本身不改代码；修复建议按 `software-improvement` 纪律执行。

---

## 一、现状描述

- **规模**：单 crate Rust CLI，15 个源文件 3,303 行 + 2 个 E2E 测试文件 483 行
  （合计 3,786）；最大模块 repair.rs 758 行、main.rs 388、scan.rs 378、
  bak_gc.rs 298、dual.rs 228。内嵌 python 脚本 6 处（dual.rs ×2、repair.rs ×2、
  verify.rs ×2、bak_gc.rs ×1——按脚本体计 7 段）。
- **结构**：检测链 scope→walk→magic→entropy→dual→scan/report/detect；
  修复链 classify→repair（4 通道 + BackupPolicy）→verify→bak_gc；watch 独立。
- **质量水平**：v1.2.1，26 commits，35 测试（25 单测 + 10 E2E）全绿，
  clippy -D warnings 零警告；五份文档（README/architecture/plan/CHANGELOG/
  HANDOFF）+ 两份历史审计报告；每日 03:30 automation（scan + repair-batch +
  bak-gc + 周日健康检查）稳定运行 5 天，汇报落点本仓库 .workbuddy/memory/。
  全盘可修密文常态清零（余 30~50 为会话活跃/占用常态）。

## 二、七维排查结论

### 1. 文档一致性 —— 3 低

主文档（README/architecture/CHANGELOG/HANDOFF/plan）本轮已梳理同步 ✓。
残留不一致均在**代码内注释**：

| # | 位置 | 问题 | 严重 |
|---|---|---|---|
| A-1 | src/watch.rs:42 | doc 注释「返回退出码（Ctrl-C 优雅退出 = 0）」与实现矛盾：`run` 的 loop 无 break，Ctrl-C 是硬终止非优雅退出；README 退出码表已写「无优雅退出码」，注释是错的 | 低 |
| A-2 | src/classify.rs:13-19 | RepairChannel 枚举注释仍描述旧机制：NpmTarball「registry tarball + lockfile sha512」、PipRecord「dist-info RECORD 哈希」、TrustedRelay「受信读 + pwsh 稳定落盘」——P3 起三者统一走受信读转写（repair_one 305-307 实况），pwsh 方案 2026-11-25 已弃用 | 低 |
| A-3 | README 判定分级表 | plaintext 行「双通道哈希一致 + 头部魔数正常」以偏概全：`--no-dual` 模式（automation 实际用法）只验头部无哈希 | 低 |

### 2. 文档缺漏 —— 未发现关键缺漏

使用方式（含 bak-gc/退出码/state 文件位置）、机制、约束、运行记录齐备；
开发交接由 HANDOFF 承担。**本维度未发现问题。**

### 3. 架构优化点 —— 1 中 2 低

| # | 位置 | 问题 | 严重 |
|---|---|---|---|
| C-1 | src/verify.rs | **JSON 解析 python 片段双份重复**：verify_json 与 backup_format_also_fails 各自内嵌「BOM 剥离 + 单文档 + JSONL 逐行」逐字相同的逻辑（v1.2.1 引入）——下次格式规则变更需两处同步，已具备漂移条件 | 中 |
| C-2 | src/repair.rs | 758 行承载 5 类职责（python 执行器/单文件修复/批量/备份策略/通道实现），可拆子模块；但单人 + agent 项目、测试覆盖充分，拆分风险大于收益 | 低（不修，登记备查） |
| C-3 | src/bak_gc.rs:64-105 | collect_baks 与 walk.rs 平行实现 jwalk 遍历（剪枝规则不同：is_forbidden+.git vs scope::decide）——语义确实不同，平行合理 | 低（不修，登记备查） |

### 4. 代码写法 —— 1 低（其余健康）

| # | 位置 | 问题 | 严重 |
|---|---|---|---|
| D-1 | src/bak_gc.rs:184-185 | python 兜底删除成功的计数一律归 `deleted_orphan`（注释自认「简化口径」）——被 DLP 拦的也可能是「原文件已明文」类，日报统计失真（12-01 的 orphan 22 即含此误差） | 低 |
| D-2 | src/main.rs:128-136 | probe 分支内联在 main()（其余子命令均已抽 `_cmd` 函数），风格不一致 | 低（可并入任一提交顺手修，不单列） |

无 unwrap 滥用（仅测试内）、无 TODO/FIXME 残留、命名一致 ✓。

### 5. 测试覆盖率 —— 2 中 1 低

| # | 位置 | 缺口 | 严重 |
|---|---|---|---|
| E-1 | src/watch.rs | **watch 功能零测试**（仅 state 序列化 roundtrip）——scan_round 的 mtime 增量过滤、密文告警、--repair 路由无任何用例；watch 是常驻入口，v1.1.1 后无人触碰，回归无网 | 中 |
| E-2 | bak-gc CLI 层 | bak_gc.rs 逻辑有 3 组单测 ✓，但 CLI 层（退出码 0/1、--report 落盘、--dry-run 输出）无 E2E | 中 |
| E-3 | src/verify.rs | verify 的 SQLite integrity_check 分支无测试（JSON/pyc 已有）——可用 python sqlite3 在单测内造库/造损坏库覆盖 | 低 |

### 6. 测试严谨性 —— 健康（2 低备注）

断言普遍做到内容级（字节数据比对、bak 计数、退出码、报告字段）✓。

- F-1（低备注）：scan_skips_symlinks 在无符号链接权限的环境静默跳过（空转）——本机开发者模式可用，注释已声明，可接受。
- F-2（低备注）：repair_e2e 的「锁定 1 || 失败 1」双分支断言源于 DLP 环境依赖双路径——历史既定，收敛后再收紧。

### 7. 工程规范 —— 健康

版本/tag/CHANGELOG 纪律完整（v1.2.1 tag 已推）✓；gitignore 覆盖报告类产物 ✓；
.e2e-scratch 自清理 ✓；无 CI 属本机私有项目既定决策（门禁由 HANDOFF §2 固化）✓。
**本维度未发现问题。**

## 三、问题清单汇总

| 编号 | 严重 | 摘要 | 影响范围 |
|---|---|---|---|
| C-1 | 中 | verify.rs JSON python 片段双份重复，漂移风险 | 修复验证两路径行为不一致的潜在风险 |
| E-1 | 中 | watch 功能零测试 | 常驻入口回归无网 |
| E-2 | 中 | bak-gc CLI 层无 E2E | 退出码/报告落盘回归无网 |
| A-1 | 低 | watch.rs 注释与实现矛盾（Ctrl-C 语义） | 接手者误解 |
| A-2 | 低 | classify.rs 通道注释描述已弃用机制 | 同上 |
| A-3 | 低 | README plaintext 判定描述以偏概全 | 轻微误导 |
| D-1 | 低 | bak_gc python 兜底计数口径失真 | 日报统计精度 |
| D-2 | 低 | probe 分支未抽函数 | 风格 |

无高危项（v1.2.1 刚修复了上一轮全部中危；本轮无功能错误级发现）。

## 四、改进建议（含验证方式与 affected_files）

### R1（中，对应 C-1）：verify.rs 抽公共 JSON 检查 python 片段

- **做法**：新增 `fn json_check_body() -> &'static str` 返回 BOM 剥离 + 单文档
  `json.loads` + JSONL 逐行解析的公共 python 片段；verify_json 与
  backup_format_also_fails 的 code 改为拼接（前者输出 `ok`，后者外层再包
  sqlite 分支与 `json:` 前缀——具体拼接方式实现时定，保证两路径行为逐字节等价）。
- **文件**：src/verify.rs
- **验证**：既有 5 个 verify 单测（JSON/JSONL/BOM/损坏/怪癖比对）全绿不改断言；
  手工 `cargo run --release -- repair <11-29 的 edge-sync.log>` 仍 Repaired。

### R2（中，对应 E-1）：watch scan_round 单测

- **做法**：`scan_round` 改 `pub(crate)`（或加 `#[cfg(test)]` 可见性），补单测
  `watch_incremental_filter`：tempdir 造「旧 mtime 明文 + 新 mtime 明文 + 新 mtime
  密文假件」三文件（旧 mtime 用 `filetime` 不可用——std 无设 mtime API，改用
  checkpoint = now+ 大值 / now- 大值 双向构造：checkpoint 设为未来时刻全跳过、
  设为过去时刻只密文告警），断言返回密文数与不修复时文件不变。
- **文件**：src/watch.rs
- **验证**：`cargo test watch` 全绿；断言覆盖 mtime 过滤两边界 + 密文命中。

### R3（中，对应 E-2）：bak-gc CLI E2E

- **做法**：tests/ 新增（并入 scan_e2e.rs 或独立 bak_gc_e2e.rs）：tempdir 造
  三态 bak（原文件明文/orphan/原文件密文假件），驱动二进制 `bak-gc <dir>`，
  断言退出码 0、`--report` JSON 落盘且计数正确、保留件存在/删除件不存在；
  再跑 `bak-gc --dry-run` 断言不删除。
- **文件**：tests/scan_e2e.rs（追加用例）
- **验证**：`cargo test --test scan_e2e` 全绿。

### R4（低，A-1/A-2/A-3/D-1/D-2 合并）：注释/统计口径杂项修正

- **做法**：① watch.rs:42 注释改为「Ctrl-C 硬终止（loop 无优雅退出），README
  退出码表为准」；② classify.rs 枚举注释统一改「受信读转写（P3 统一管线，
  tarball/RECORD 重装法已弃用；pwsh 方案 2026-11-25 弃用）」；③ README
  plaintext 行补「（--no-dual 模式仅验头部）」；④ bak_gc python 兜底改按
  triage 重分（兜底前记录 triage 结果，成功后按其归类 safe/orphan）；⑤
  probe 分支抽 `probe_cmd`。
- **文件**：src/watch.rs、src/classify.rs、src/bak_gc.rs、src/main.rs、README.md
- **验证**：cargo test + clippy 全绿；bak_gc 既有单测断言不变。

### R5（低，E-3，可选不排期）：verify SQLite 分支单测

- python sqlite3 造合法库与截断库，断言 Passed/Failed。涉及 src/verify.rs
  tests 模块。价值中等、依赖 python 环境，可下轮。
- **✅ 已于同日补齐**（v1.2.2 后追加，`sqlite_integrity_check_pass_and_fail`）：
  合法库经 python 内存 `serialize()` 构造、Rust 落盘（避开 python 写 %TEMP%
  的 DLP 拦截面），截断库走 integrity_check 非 ok 断言 Failed；python 不可用
  （<3.11 无 serialize）时用例优雅跳过。至此 R1-R5 全部闭环。

## 五、优先级与并行性

| 顺序 | 建议 | 优先级 | 并行性 | affected_files |
|---|---|---|---|---|
| 1 | R1 verify 片段去重 | 中 | 可并行（与 R2/R3 无文件交集） | src/verify.rs |
| 2 | R2 watch 单测 | 中 | 可并行 | src/watch.rs |
| 3 | R3 bak-gc CLI E2E | 中 | 可并行（与 R4 的 tests 归属错开：R4 不动 tests/） | tests/scan_e2e.rs |
| 4 | R4 注释/口径杂项 | 低 | 需在 R1 后串行（verify.rs 若同轮改以 R1 为准；R4 本身不动 verify.rs 则可并行——按 R4 清单执行即可并行） | src/watch.rs、src/classify.rs、src/bak_gc.rs、src/main.rs、README.md |
| 5 | R5 sqlite 测试 | 低 | 可选不排期 | src/verify.rs |

> R2 与 R4 均涉及 src/watch.rs：R2 改可见性+加测试，R4 改 42 行注释——
> **同文件则串行**（R2 先行，R4 后至），或合并为一次提交执行。

门禁（全部修复后统一过）：`cargo test`（预期 35+新增全绿）+
`cargo clippy --release -- -D warnings` 零警告 + 真实样本回归（probe/detect
对 db.sqlite.agentctx-bak-20261125-crypt）。
