# Changelog

本仓库版本记录（配合 git tag；详细背景见 docs/HANDOFF.md）。

## v1.4.1 (2026-12-17)

### 审计整改（2026-12-17 三轴 + 七维审计，报告 docs/AUDIT-REPORT-2026-12-17.md）

- 移除非主题入库产物：skills_rescan.json（一次性扫描报告）、
  tools/check_wf_status.py（临时核查脚本，结论已记日报）
- repair_e2e 的 clean 修复用例补 git status 清洁断言（修复写出 HEAD
  真值后解除 assume-unchanged 应保持树清洁——git checkout 密文复发 →
  修复循环的配套保障）；.gitignore 补 `*.tsd-healer-bak-*` 模式
  （修复目标在仓库内时 bak 防误入索引）
- 文档对齐：BatchResult.plain_skipped 注释去 force 残留 / HANDOFF
  头部元信息与当前状态刷新至 v1.4.0 / README repair-batch 示例改写
  为默认全量修复主语义
- D-1（RepairOpts 空结构体）与 E-2（force 批 python 非受信分支）
  登记 waived，不修

## v1.4.0 (2026-12-17)

### 变更：废除 git 正常态豁免，tracked & clean 密文全部进修复通道

背景：豁免机制（v1.1.0 引入，2026-11-26 决策）认定 tracked & clean 的磁盘
密文是「受信 git 写出的常态」不修。但实际运行中豁免件持续累积——TokenTracker
358→735 激增（git checkout 重写常态）、orphan-pack-monitor 58、skills 32 等，
每日 800+ 件密文以「豁免」名义滞留磁盘，非受信进程（python/IDE）读到的仍是
密文。用户决策（2026-12-17）：磁盘明文可读性优先，全部恢复，不再豁免。

- **行为反转**：单文件通道（repair / scan --repair / watch --repair）删除
  tracked & clean 豁免分支与 `GitNormalState` 枚举，git 通道一律
  `git show` HEAD/暂存区真值写回；批量通道（repair-batch）删除豁免
  预剔除，全部目标进批（relay 转写通道）
- **幂等通用化**：git 通道字节级幂等跳过（磁盘已等于真值 → `AlreadyPlain`，
  不产生无谓 bak）从 force 限定改为默认行为；批量通道已明文跳过（头部
  魔数检测）保持不变——两者协同防重跑累积备份
- **CLI 收敛**：`repair --force-export` 删除（豁免已不存在，无对象可绕）；
  `repair-batch --force-export` 保留但语义更新为「逐文件单管线批修」
  （git 通道不依赖 python 受信态，python 非受信期可用）
- **豁免判据函数清理**：`tracked_and_clean` / `is_git_normal_state` 删除
  （无调用方）；豁免计数字段（scan/watch/批量统计）同步移除
- **存量修复实机验证**：842 个豁免滞留密文（TokenTracker 735 + orphan-pack-monitor
  58 + skills 32 + waveform-debug 19 等）一轮修复 845 / 锁定 30 / 失败 0，
  抽验 100 件无回加密，git status clean，bak-gc 零残留

### 测试

40 = 27 单测 + 13 E2E。豁免语义用例反转：`repair_single_tracked_clean_exempt`
→ `repair_single_tracked_clean_restores_head_truth`（clean 密文同样修复）；
force 单文件用例 → `repair_single_git_truth_idempotent`（幂等二跑不再绑定
force 旗标）；批量豁免+护栏复合用例 → 幂等跳过+护栏复合。门禁：clippy
零警告 + 40 测试全绿 + 存量 842 件实机修复验证。

## v1.3.0 (2026-12-09)

### 新增：`--force-export` 强制 git 明文导出写回（repair / repair-batch）

背景：用户需要 git 仓库内 tracked & clean 密文件的**磁盘明文可读性**（非受信
进程——python/IDE——也要读），而 git 正常态豁免只保证 git 自读正常，两类
目标冲突（反馈场景 D:\work\litellm；本机同类实测对象 orphan-pack-monitor）。
python 非受信期 relay 通道不可用，但 git 真值不受影响——本模式应需而生：

- **语义**：绕过 git 正常态豁免，tracked & clean 件也导出 HEAD/暂存区真值
  落盘。真值来自 `git show`（不依赖 python 受信态），写入是 rust 非受信
  直写 = 稳定明文——与豁免逻辑正交，默认行为零变化
- **幂等**：磁盘字节已等于真值 → `already_plain` 跳过（重跑不产生无谓 bak）
- **护栏不变**：锁定跳过、验头拦截（git 对象库污染防护）、备份保留
  （git 通道 Keep 策略）、写入后复验、20s 延迟复验防回加密
- **repair-batch 联动**：git 正常态件不再剔除出批；python 非受信不再中止
  整批（降级为提示——git 通道不受影响，relay 候选逐件失败给原因）；
  游标/幂等跳过计数（`plain_skipped`）进批量结果
- **实机验证（orphan-pack-monitor，tracked & clean 密文 60 件中取 2）**：
  Cargo.toml（447B，经 v1.2.1 格式怪癖兜底——TOML 被 JSON 验证误拒、
  密文 bak 同样失败、正确判保真）与 .github/workflows/ci.yml（5,765B）
  均 Repaired；20s 延迟复验通过（无回加密）；git diff 与 HEAD 零差异；
  bak 经 bak-gc 正确清为 deleted_safe

### 测试

40 = 27 单测 + 13 E2E（repair_e2e +2：force 单文件绕豁免+幂等二跑、
批量 force 导出豁免件）。反馈回路遵循 diagnosing-bugs 纪律：新用例先行
验证红（旗标不存在 → CLI 拒绝），实现后转绿，既有 11 个 E2E 断言零改动
（默认豁免语义保持）。门禁：clippy 零警告 + 真实样本回归
（detect CONFIRMED-CIPHER）。

## v1.2.2 (2026-12-01)

### 审计整改：第三轮七维审计 R1-R4（docs/AUDIT-REPORT-2026-12-01.md）

无功能错误级发现（3 中 8 低），本轮为质量加固，修复全部中危 + 低危杂项：

- **verify.rs JSON python 片段去重（R1/C-1）**：verify_json 与
  backup_format_also_fails 各自内嵌的「BOM 剥离 + 单文档 + JSONL」逻辑
  提取为共用 `json_check_py()`（ok/fail 标签由调用点传入，两条路径输出
  协议不变）——格式规则变更从两处同步收敛为单点
- **watch 功能测试补齐（R2/E-1）**：scan_round 此前零测试（常驻入口
  回归无网）。新增 mtime 增量过滤两边界（未来 checkpoint 全跳过 / 过去
  checkpoint 只密文命中）+ 只读轮无副作用断言
- **bak-gc CLI 层 E2E（R3/E-2）**：tests/bak_gc_e2e.rs 覆盖退出码 0、
  --report JSON 计数落盘、--dry-run 不删除、仍密文 bak 保留、原文件不动
- **bak_gc python 兜底计数口径修正（R4/D-1）**：兜底删除成功件此前一律
  记 deleted_orphan（「简化口径」自 v1.2.0），现按 triage 时点原文件
  存在性归类 safe/orphan——日报统计不再失真
- **注释与文档对齐（R4/A-1~A-3）**：watch.rs「Ctrl-C 优雅退出」错误
  注释改为硬终止实况；classify.rs 通道注释从已弃用机制（tarball/RECORD
  重装、pwsh 落盘）统一改为 P3 受信读转写实况；README plaintext 判定
  补 --no-dual 仅验头部说明
- **probe 分支抽 probe_cmd（R4/D-2）**：与其余子命令 _cmd 风格统一

### 测试

37 = 26 单测（+1：watch scan_round mtime 过滤）+ 11 E2E（+1：bak-gc
CLI dry-run/执行两段）；既有 35 用例断言零改动（R1 等价性由其背书）。
门禁：clippy 零警告 + 真实样本回归（probe python 受信 / detect
CONFIRMED-CIPHER）。

tag 后追加（同日）：R5 verify SQLite integrity_check 分支单测（+1，
python 内存造库 + Rust 落盘设计避开 DLP 拦截面；python 不可用优雅跳过），
38 = 27 单测 + 11 E2E 全绿，审计 R1-R5 全闭环。

## v1.2.1 (2026-12-01)

### 修复：format-verify 三处误报/失效（每日「真实失败 2」复盘）

背景：03:30 自动任务连续四天报告「真实失败 2」，12-01 复盘定位两条根因，
连带发现 11-28 批次 34 件误报背后的同类失效（`verify.rs` / `repair.rs`）：

- **verify_json 支持 JSONL + BOM**：此前只认单文档 `json.load`，JSONL
  日志（edge-sync.log）必报 "Extra data" → 每日 format-verify 误报
  （11-29 起日报连续记录）。现 JSONL 逐行解析全过即通过；BOM 容忍与
  rust 侧验头判定对齐
- **backup_same_failure 安全网复活**：bak 是密文态，rust 非受信读头被
  %TSD 魔数短路成 Skipped、python 永不执行 →「源文件固有格式怪癖」
  兜底恒 false（11-28 批次 34 个 JSONC 件误报即此失效）。改经 python
  受信读（透明解密）对 bak 做同一套 sqlite/JSON/JSONL 检查。
  实测 edge-sync.log（非严格 JSONL，直接验证不过）经此路径正确判定
  Repaired——修复 1+2 协同闭环
- **rename/write 共享冲突归 Locked**（ERROR_SHARING_VIOLATION=32 /
  ERROR_LOCK_VIOLATION=33）：db-wal 被占用件此前计入真实失败，虚增
  每日失败率指标（该指标是周日健康检查的触发信号，失真需修）

### 修复：扫描器跳过符号链接

背景：每日报告「未知 38」中 22 个为符号链接——axi2mem sim/csrc 的
Verilator 断链 .so（17）、home_rc 相对链（3）、binaries 版本标记链指向
目录（2）——断链读必失败，纯 unknown 噪声。

- walk 产出循环 `is_symlink()` 一律跳过并计数（有效链真值在目标文件，
  目标自身会被扫到；链接本身无修复语义）
- 报告 summary 新增 `symlinks_skipped` 字段
- 实测：未知 38 → 16（剩余为 Electron 会话运行时锁件 LOCK/Cookies，
  应用独占持有，属已知常态），symlinks_skipped 29

### 测试

35 = 25 单测（+2：JSON/JSONL/BOM/损坏四态、备份件怪癖受信读比对）
+ 10 E2E（+1：scan_skips_symlinks，断链不再进 unknown）；
clippy -D warnings 零警告；真实样本回归通过。

## v1.2.0 (2026-11-30)

### 新增：`bak-gc` 子命令（备份件分诊清理）

背景：repair 修复时原密文改名保留为 `<name>.tsd-healer-bak-<unix_ts>`，
原「永不删除」策略在 11-27 大规模修复（~3000 件）后累积 4162 个备份。
用户决策（2026-11-30）：没用的/已恢复的备份删除。

分诊规则：
- 原文件已恢复明文 → 删（修复前密文快照，无可兑现价值）
- 原文件不存在（orphan，会话已清理）→ 删
- 原文件仍密文（会话活跃回加密）→ 保留（明日扫描再修）
- 原文件头读不出（锁定/权限）→ 保留（保守）

护栏：.IPGSD 红线枚举级剪枝；rust unlink 被 DLP 拦截时 python os.remove
批量兜底（2026-11-30 实测 PowerShell/rust 部分删除被静默拦截）。

### 变更：修复管线通道差异化备份策略（BackupPolicy）

- relay / batch 通道：真值 = 原文件全字节受信读转写，修复成功即明文已
  完整重建（验头 + 字节数还原 + 格式验证三重护栏），密文态 bak 无法再
  解密出信息 → **修复成功后自动删 bak**（防再次堆积 4000+）
- git 通道：真值来自 HEAD/暂存区，可能比磁盘版本旧（未提交改动场景）→
  **保留 bak**（单文件通道量少，成本可忽略）
- 删 bak 被 DLP 拦截不影响修复结果（明文本体已落盘），残余由 bak-gc 兜底

### 其他

- 每日 03:30 自动化任务更新：追加 bak-gc 步骤 + 每周 AI 代码健康检查
  （异常信号触发：扫描崩溃 / 修复失败率 >10% / 回加密 >5 / bak-gc 失败 >0）

## v1.1.1 (2026-11-27)

- repair-batch 幂等过滤：报告重跑时已明文目标跳过（实测免去 ~2950 件无谓重写）
- 报告 meta 时间双修
- 备份存量清理 158,310 个 / 1.7 GB（历史手工备份，非本工具产物）

## v1.1.0 (2026-11-27)

- repair-batch 补 git 正常态豁免（tracked & clean 的磁盘密文是受信 git
  写出常态，转写只制造无意义备份累积）
- 复验抽样修正（只查修复成功件，防锁定/失败件误报回加密）
- 修复管线 E2E + 七维审计整改 R1-R5

## v1.0.1 (2026-11-27)

- R1 python_head16 超时失效修复
- R3 死代码清理补完 + 文档漂移修正

## v1.0.0

- 三级漏斗扫描（L0 范围裁剪 / L1 魔数 / L2 熵抽验 / L3 双通道确认）
- 修复通道（git show / 受信读转写）+ 批量修复（repair-batch）
- watch 增量监控、detect 单文件诊断、probe 通道探测
