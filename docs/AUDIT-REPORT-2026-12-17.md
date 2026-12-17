# tsd-healer 审计报告（2026-12-17，v1.4.0 后）

> 审计对象：commit 7bd5618（HEAD）。审查基线 v1.3.0 (73de43c) → HEAD 的
> 完整 diff（实际代码变更集中在 ce64f64 单提交：src/repair.rs 110 行、
> src/main.rs 71 行、src/scan.rs 14 行、src/watch.rs 1 行、
> tests/repair_e2e.rs 100 行；7bd5618 仅日报文档）。
> 上次全仓审计 2026-12-01（v1.2.1 后），本轮补全 v1.3.0/v1.4.0 两轮功能
> 变更 + 全量复查（第 3 节口径：首次全仓）。
> 产出物：本文档。审计本身不改代码；修复按 software-improvement 纪律执行。

---

## 一、code-review 三轴（基线 v1.3.0 → HEAD 完整 diff）

### Standards 轴（仓库规范：最小改动 / 注释同步 / 风格一致）

- diff 范围克制：改动全部围绕豁免废除单一主题，无越界改动 ✓
- 注释同步：枚举、函数 doc、批次打印、游标口径注释全部随代码更新 ✓
- 风格一致：`RepairOpts {}` 空结构体保留（而非删除结构体本身）维持
  API 兼容的最小改动 ✓

**S-1（低）** `src/repair.rs` BatchResult.plain_skipped 注释
「force 模式：磁盘已等于真值的幂等跳过数」——「force 模式」限定语已
失真：v1.4.0 起 git 通道幂等通用，`repair_batch_force` 之外的路径
（单文件 repair 的 AlreadyPlain）不经过此计数，但注释读者会误以为
该字段仍与 force 语义绑定。修法：删「force 模式：」前缀。

**S-2（低）** `docs/HANDOFF.md:3` 头部元信息「最近更新：2026-12-09
21:00（v1.3.0 force-export 轮后同步）| 版本：v1.3.0」与 :23「当前
HEAD | v1.3.0」——12-17 的 v1.4.0 内容已写入正文（:78/:100）但头部
元信息未同步刷新。修法：更新至 v1.4.0 / 2026-12-17。

### Spec 轴（用户需求：2026-12-17「不要豁免，以后全部都要恢复。同步更新 tsd-healer」）

- 需求逐条核对：①豁免废除——单文件 GitShow 通道、批量预过滤、
  scan --repair 循环、watch 循环四条路径的 GitNormalState 分支全部
  删除，无残留 ✓；②全部恢复——存量 842 件实机修复清零（修复 845 /
  锁定 30 / 失败 0），延迟复验抽验 100 件无回加密 ✓；③同步更新——
  CHANGELOG / README / HANDOFF / architecture / plan / automation
  prompt 六处同步 ✓
- untracked 降级路径（GitShow 无真值 → TrustedRelay）语义保留 ✓
- python 门禁：force 态跳过探测（git 真值不依赖 python）与单文件
  repair_via_relay 的样本探测护栏并存，无行为矛盾 ✓

无 Spec 轴发现。

### Interrogate 轴（真实运行取证）

- `git status --porcelain` 工作区干净（仅 GOAL.md 未跟踪，goal-state
  镜像，属预期）✓
- 陈旧引用全仓扫描：src/tests 零残留；docs 残留均为历史记录性质
  （plan.md 的 v1.1.0/v1.3.0 勾选历史、HANDOFF 版本表历史行），合法 ✓
- 测试 40 全绿 + clippy 零警告（v1.4.0 提交时跑过；本轮 round 2 复跑取证）
- automation prompt 已含 v1.4.0 语义（宿主 automation_update 通道，
  改前备份于 automation-backups/）✓

**I-1（中）** `skills_rescan.json`（1,141 行）与 `tools/check_wf_status.py`
变更随 ce64f64 入库，但与豁免废除主题无关：前者是 12-16 一次 skills 目录
扫描的报告产物（meta.started 2026-12-16 12:02），后者是临时核查脚本
（读 daily_report.json 统计 waveform-debug tracked/untracked）。仓库
.gitignore 已有 `*_report*.json` 通配，但 skills_rescan.json 不匹配该
模式而漏网。影响：仓库混入一次性产物，接手者无法判断其地位。修法：
从 git 删除二者（保留本地或直接删），如需保留核查脚本则补 README 说明。

**I-2（低）** `README.md:55` 用法示例仍写「--force-export 逐文件单管线」
——旗标本身在 repair-batch 上仍存在且语义正确，但示例行未带出 v1.4.0
主语义（默认批修已包含 git 通道全量修复），对新读者有误导。修法：
示例改写为默认路径 + force 旗标备注。

## 二、project-audit 七维度（全仓，v1.2.1 后第 4 轮）

### 1. 文档一致性 —— 2 低（S-2 计入此处）

- 主文档五件套与 v1.4.0 代码一致 ✓（S-2 / I-2 除外）
- A-1/A-2/A-3（12-01 轮）已随历史提交修复，抽查确认 ✓

### 2. 文档缺漏 —— 未发现关键缺漏

watch 退出码、备份策略、幂等口径均有覆盖 ✓

### 3. 架构 —— 未发现新问题

- repair.rs 3439/15 文件总行数稳定（v1.2.1 审计的 C-2 拆分建议维持
  「不修，登记备查」结论）；C-1 verify JSON 片段去重已于 v1.2.2 闭环 ✓
- `repair_batch_force` 现语义（逐文件单管线）与 `repair_batch`（python
  批量读）双通道并存，分流清晰 ✓

### 4. 代码写法 —— 1 低

**D-1（低）** `RepairOpts {}` 空结构体 + `repair_one_opts(_opts: &RepairOpts)`
未用参数 + `RepairOpts::default()` 调用链——豁免废除后选项对象已无
字段，属「死接口」。保留它是最小改动（调用方签名不动），但长期看是
无用间接层。处置：本轮不修（改动面 > 收益），登记台账；下个 minor
版本若新增真实选项（如 --timeout）则自然复用，若持续空置可删。

### 5. 测试覆盖率 —— 1 中 1 低

**E-1（中）** v1.4.0 核心行为「tracked & clean 密文修复后 git 视角
仍 clean（工作树不脏）」无断言：现有用例验证磁盘明文与 bak 计数，
但未验证 `git status` 不因修复变脏——而 git 通道 bak 采用 Keep 策略
（备份文件留在仓库目录，若被 git add 会入索引），仓库内运行时 bak
可能污染 status。这是「git 写出密文 → 修复 → 次日 checkout 重写 →
再修」循环的配套保障。修法：`repair_single_tracked_clean_restores_
head_truth` 补一行断言：修复后 `git status --porcelain` 输出不含
bak 文件路径（bak 在 .gitignore 外也会以 untracked 出现，需显式排除
或断言可控）。注：仓库内 bak 未被 .gitignore 覆盖（模式只认
backup-archive/）——一并评估是否补 `.tsd-healer-bak-*` ignore 模式。

**E-2（低）** `repair_batch_force` 通道（force 旗标路径）在
repair_e2e 仅 1 用例（force-batch），untracked-in-force-batch 的
降级断言与默认路径重复覆盖，缺「python 非受信时 force 批不中止」
分支（单测难模拟非受信态，登记不排期，接受现状）。

### 6. 测试严谨性 —— 健康

- 断言内容级（字节比对、bak 计数、退出码、幂等二跑）✓
- 「锁定 1 || 失败 1」双分支断言维持环境依赖双路径（12-01 F-2 既定）✓

### 7. 工程规范 —— 1 低

**G-1（低）** 版本纪律：v1.4.0 tag 已推 ✓、CHANGELOG 同步 ✓；但
ce64f64 单提交混入了非主题文件（I-1 的两件）+ 7 天日报文档（后者
属仓库惯例，合法）。I-1 修复时一并收口。

## 三、发现台账（汇总）

| id | 来源 | 严重度 | 摘要 | 状态 |
|---|---|---|---|---|
| I-1 | Interrogate | 中 | skills_rescan.json + check_wf_status.py 非主题产物入库 | fixed+verified（75a1e5f，git rm + 工作树删除，status 干净） |
| E-1 | 覆盖率 | 中 | 修复后 git status 清洁度无断言；仓库内 bak 无 ignore 模式 | fixed+verified（75a1e5f，断言补入 clean 用例 + .gitignore 模式，测试 40 全绿） |
| S-1 | Standards | 低 | BatchResult.plain_skipped 注释 force 残留 | fixed+verified（75a1e5f） |
| S-2 | Standards | 低 | HANDOFF 头部元信息停在 v1.3.0 | fixed+verified（75a1e5f，头部/当前状态/HEAD 三处刷新） |
| I-2 | Interrogate | 低 | README:55 force-export 示例误导 | fixed+verified（75a1e5f，示例重写为默认全量修复主语义） |
| D-1 | 写法 | 低 | RepairOpts 死接口（登记备查，不修） | waived（最小改动保留 API 兼容；待真实选项出现再议） |
| E-2 | 覆盖率 | 低 | force 批 python 非受信分支无测（登记，接受现状） | waived（python 非受信态不可在单测内模拟） |

## 五、修复后复审（round 3，2026-12-17）

- 75a1e5f 完整 diff 三轴复审：零新发现（断言逻辑核对——
  `?? untracked.bin` 不被 `" tracked.bin"` 前缀空格匹配误伤；bak 行
  显式排除且注明设计内 Keep 策略）
- 验收命令完整重跑：cargo test 40 全绿（27+1+7+5）/ clippy 零警告 /
  git status 0 行 / L3 真实样本抽验 3 件全明文（skills 规则 ×2 +
  TokenTracker package.json）/ skills 仓库 status clean
- 已推送 origin/master（7bd5618..75a1e5f）
- 修复中自纠一次：E-1 首版断言误伤 untracked.bin（ends_with 匹配），
  测试当场抓住后修正为 contains + bak 排除——审查-修复-复验闭环有效

## 六、验收门禁记录（2026-12-17）

- `cargo test`：40 全绿（27 单测 + bak_gc_e2e 1 + repair_e2e 7 +
  scan_e2e 5）——bash 通道取证（修复前后各跑一次）
- `cargo clippy --all-targets -- -D warnings`：零警告（exit 0）
- `git status --porcelain`：0 行（提交推送后干净）
- L3 真实样本抽验：v1.4.0 修复件 3 件全明文（skills 规则 ×2 +
  TokenTracker dashboard/package.json）
- 已知限制：goal-state MCP 的验收会话从 WorkBuddy 安装目录启动
  （原生 exe CWD 不随 cd 变），cargo 无法在该环境定位 Cargo.toml
  （exit 101）——a1/a2 的 goal-state 判定失败属执行环境限制而非
  门禁红；goal.json 因 replan 耗尽锁 BLOCKED，按用户规则 #14 需
  人工清理 `~/.goal-state-mcp/goal.json` 后重设。门禁真实状态以
  本节 bash 通道取证为准

## 四、修复计划（round 2 执行）

一次提交收口全部可修项（I-1 / E-1 / S-1 / S-2 / I-2，全部低风险）：

1. I-1：`git rm --cached skills_rescan.json` + 删工作树件（一次性扫描
   产物无保留价值）；`git rm tools/check_wf_status.py`（临时核查脚本，
   12-17 日报已记录结论）
2. E-1：repair_e2e 的 clean 修复用例补 git status 清洁断言；
   .gitignore 补 `*.tsd-healer-bak-*` 模式（bak 通用防误入索引）
3. S-1：plain_skipped 注释去 force 前缀
4. S-2：HANDOFF 头部元信息刷新 v1.4.0
5. I-2：README:55 示例重写

门禁：cargo test 40+1 全绿 + clippy 零警告 + 提交。D-1/E-2 登记不修
（D-1 待真实选项出现再议；E-2 依赖 python 非受信态不可模拟）。
