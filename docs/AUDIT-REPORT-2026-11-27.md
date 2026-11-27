# tsd-healer 项目审计报告（2026-11-27）

> 审计范围：全仓库代码 + 文档 + 构建配置 + 2026-11-27 批量修复实测记录。
> 审计基准：v1.0.1（commit 5ad57d8），20 单测 + 4 E2E 全绿，clippy -D warnings 零警告。
> 实测数据来源：`.workbuddy/memory/2026-11-27.md`（03:30 扫描 3,001 密文 → 09:59
> repair-batch 修复 2,958 / 锁定 28 / 失败 15 / 延迟抽验 5 疑似回加密）。
> 本报告面向执行修改的 Agent：每条建议含具体做法、文件清单、验证方式。

---

## 一、现状描述

**规模**：Rust 源码 13 个文件 + 内嵌 python 脚本 1 个（dual_hash.py 28 行）+ 外置
驱动脚本 1 个（tools/batch_repair.py 112 行，legacy）+ 集成测试 1 个文件，合计
2,982 行。运行时依赖 6 个纯 Rust crate（clap / jwalk / rayon / sha2 / serde /
serde_json），dev 依赖 tempfile。

**结构**：单 crate 二进制，模块按漏斗层级与职责划分——scope（L0）→ magic（L1）
→ entropy（L2）→ dual（L3）→ classify（通道预判）→ repair（修复器 + 批量）→
verify（格式回归）→ watch（增量监控）→ walk（并行遍历）→ scan/detect（编排）→
report（JSON）→ main（CLI，六子命令）。

**质量水平**：20 单测 + 4 E2E 集成测试全部通过；release 编译 clippy 零警告；
v1.0.1 补完轮（本日）已修复 python_head16 超时失效 bug 并清理 4 处死代码；
文档与实现存在四处局部滞后（见问题清单 A-1/A-2/A-3/A-4）；每日 03:30
automation（扫描 + repair-batch --limit 5000）运行正常。

**运行时纪律**（本机实测沉淀，代码级强制）：python 子进程全部 stdin 传路径 +
读线程排空 + 超时强杀；`.IPGSD` 红线路径硬过滤；修复前改名备份；落盘前验头；
修复后格式回归 + 20s 延迟复验。

---

## 二、问题清单

### 维度 1：文档一致性

**A-1【中】README 安全红线 #4 与 architecture §2.7 #6 声称「DLP 拦截重试 3 次」，代码中无任何重试逻辑**
- 位置：`README.md` 安全红线第 4 条、`docs/architecture.md` §2.7 护栏表第 6 行
- 描述：两处文档均承诺「DLP 拦截（Permission denied）→ 重试 3 次，仍失败则记录
  跳过」/「DLP 拒绝重试 3 次 | IO 层统一重试」。对 `src/` 全量 grep
  「retry / 重试」零命中——单文件修复与批量修复路径均为单次尝试 + 记录跳过。
  实际的重试语义由外层承担（repair-batch --offset 续修、每日 automation 重跑、
  11-25 实测「1 瞬时 DLP 锁重试成功」即人工重跑）。
- 严重程度：中（文档承诺了不存在的保护；接手者会误信写路径有重试护栏）
- 影响范围：文档可信度 / 后续维护决策

**A-2【中】repair-batch 帮助文本与 HANDOFF 称「git 豁免与验头护栏不变」，批量通道实际无 git 正常态豁免**
- 位置：`src/main.rs` L85（子命令 doc 注释）、`docs/HANDOFF.md` §3、`docs/plan.md` P3
- 描述：单文件通道（repair_one → repair_via_git）有 tracked & clean 豁免判定；
  批量通道（repair_batch）从报告清单直取路径 → python 批量读 → 直接
  write_with_backup，**从不检查 git 正常态**。CLI 帮助文本与交接文档的描述与
  实现矛盾（详见 C-1）。
- 严重程度：中（与 C-1 同根，文档侧表现）
- 影响范围：文档可信度

**A-3【低】architecture §2.3 残留「`python -c` 读全文件」旧措辞**
- 位置：`docs/architecture.md` §2.3 通道 B 描述
- 描述：实际实现为 stdin 传路径的 `-c` 脚本 + 超时强杀（detect 单文件）或
  dual_hash.py 契约（scan 批量），§2.4 契约描述正确，仅 §2.3 一处措辞停留在
  R1 整改前的形态。
- 严重程度：低
- 影响范围：文档局部准确性

**A-4【低】README 退出码表 watch 行「0 = Ctrl-C 退出」与 Windows 实际行为不符**
- 位置：`README.md` 退出码表 watch 行
- 描述：watch 主循环无信号处理代码，Windows 控制台 Ctrl-C 以状态码
  0xC000013A 终止进程而非返回 0。文档「Ctrl-C 退出」作为语义描述可接受，
  但放进「退出码 0」列具有误导性。
- 严重程度：低
- 影响范围：自动化集成判定（若有人依赖 watch 退出码）

### 维度 2：文档缺漏

**结论：本维度未发现问题。** watch 状态文件位置（R2 补）、六命令退出码表（R5
补）、修复通道全景、安全红线、性能预算与实测数据均已文档化；LICENSE 按
README 尾部声明自洽（私有工具，上轮 B-2 已定性可不补）。

### 维度 3：架构优化点

**C-1【中】repair-batch 缺 git 正常态豁免，BatchResult.git_exempt 为死字段**
- 位置：`src/repair.rs` L96-198（repair_batch 主体）、L35（git_exempt 字段声明）
- 描述：`git_exempt` 字段声明后从未累加（grep 确认仅 scan.rs 单文件路径使用
  同名局部变量）。批量管线对 git 正常态密文（tracked & clean，受信 git 写出
  的磁盘常态）照做转写修复——内容无害（git 视角内容不变、status 仍 clean），
  但产生**无意义的备份累积**：git 每次写文件（commit/merge/checkout）落盘为
  密文 → 每日 automation 批量转写回明文 + 留 `*.tsd-healer-bak-<ts>` →
  备份无限累积。2026-11-26 skills 工作区 1,651 个 bak 需人工清理、2026-11-27
  09:59 批次又修复 1,604 个 skills git 正常态密文，即此模式的两次实锤。
- 严重程度：中（每日 automation 的长期副产物累积 + 与用户 2026-11-26 豁免
  决策相悖）
- 影响范围：repair-batch 子命令、每日 automation

**C-2【低】scope.rs decide() 每文件两次 components() 遍历**
- 位置：`src/scope.rs` is_forbidden（L10-24）+ .git 组件检查（L62-68）
- 描述：上轮审计 C-2 遗留未动：is_forbidden 与 .git 检查各自枚举 components()，
  热路径每文件两遍。实测吞吐达标（预算 128%），纯优化空间。
- 严重程度：低
- 影响范围：L0 耗时（当前非瓶颈）

**C-3【低】python 超时纪律代码两处同构**
- 位置：`src/repair.rs` run_python_piped（L43-92）、`src/dual.rs` python_head16
- 描述：v1.0.1 把 python_head16 对齐到「读线程 + try_wait + kill」模式后，
  与 run_python_piped 形成同构循环（~30 行 × 2）。可抽公共 helper，也可接受
  （两处注释各自携带实战教训，强行抽象损失语境）。
- 严重程度：低
- 影响范围：可维护性

**C-4【低】watch scan_round 全量文件串行 stat**
- 位置：`src/watch.rs` scan_round（L80-111）
- 描述：每轮对 walk 产出的全量文件单线程逐个 metadata()（38 万文件量级时
  每轮数秒-数十秒），mtime 过滤后的 L1 才是少量。可 rayon 化 mtime 过滤。
  当前 watch 未进 automation、无实测投诉，非紧迫。
- 严重程度：低
- 影响范围：watch 轮询耗时

### 维度 4：代码写法

**D-1【中】repair-batch 延迟复验抽样未过滤「仅修复成功者」——产生假「疑似回加密」告警**
- 位置：`src/main.rs` repair_batch_cmd 延迟复验段（L257-284）
- 描述：复验按**批次原始顺序**抽前 `min(total_ok,100)` 个文件验头，不区分
  该文件本轮是否修复成功。锁定/失败文件（内容仍为 %TSD 密文头）一旦落在
  抽样窗口内即被计为「疑似回加密」。2026-11-27 09:59 批次报「5 个疑似回加密」
  与此机制吻合（该批次锁定 28 + 失败 15）。单文件路径（delayed_recheck 过滤
  `Repaired`）与 scan --repair（repaired_paths 清单）均正确，唯批量入口没过滤。
- 严重程度：中（告警噪音污染 automation 汇报，掩盖真回加密信号）
- 影响范围：repair-batch 诊断输出可信度

**D-2【低】两处 #[allow(dead_code)] 压制未注明保留原因**
- 位置：`src/magic.rs` HeadKind（L23）、`src/report.rs` Verdict（L9）
- 描述：Verdict::Plaintext 从不构造（findings 只含非明文判定，明文走 summary
  计数）——作为报告 schema 词汇表保留是合理选择，但 allow 无注释，下轮清理
  者无法区分「有意保留」与「忘了删」。HeadKind 的 allow 疑为 R3 清理前的残留
  （各 variant 均有构造点）。
- 严重程度：低
- 影响范围：可读性

**D-3【低】tools/batch_repair.py 为 legacy 驱动脚本，未标注地位**
- 位置：`tools/batch_repair.py`
- 描述：功能已被 repair-batch 子命令取代（0.27 文件/s vs 26 文件/s，50 倍
  吞吐），脚本仍可运行且写 `failed_batch.txt` 到 CWD。无任何「已被取代」标注，
  接手者可能误用低速路径。
- 严重程度：低
- 影响范围：使用指引

### 维度 5：测试覆盖率

**E-1【中】修复管线核心分支无自动化测试（沿袭上轮 E-1，R6 仅补 classify）**
- 位置：`src/repair.rs`（git 豁免判定、A→D 降级、write_with_backup 回滚、
  repair_batch）、`src/watch.rs`（scan_round mtime 过滤）
- 描述：git 豁免判定（ls-files + status 双命令）与降级链路是修复正确性关键
  分支，仍只靠实战验证。本机 git + python 齐备，tempfile 可构造完整 git 仓库
  场景，具备补测条件。C-1/D-1 两个新发现恰好都在无测试覆盖的区域。
- 严重程度：中
- 影响范围：回归保障（C-1/D-1 修复时无护栏）

### 维度 6：测试严谨性

**结论：本维度未发现问题。** 24 个测试全部有真实断言（SHA-256/base64 硬编码
标准向量、E2E 退出码 + JSON summary 数字、.git/备份/媒体文件不泄漏进
findings）；F-1/F-2（自证循环/名实不符）已在上轮 R6 整改；无「跑通即通过」
用例。

### 维度 7：工程规范

**G-1【低】无 CHANGELOG（可选）**
- 位置：仓库根
- 描述：三轮版本演进（0.1.0 → 1.0.0 → 1.0.1）的变更记录分散在 plan.md
  执行记录节。plan.md 实际承担了 CHANGELOG 职能且信息更全（含实测数据），
  独立 CHANGELOG 属锦上添花。
- 严重程度：低（可不改）
- 影响范围：—

**其余核验通过项**：Cargo.toml release profile 规范（lto/codegen-units=1/strip）；
版本 1.0.1 与功能演进同步；git 本地 identity 已配置（qi.shao，R5 整改）；
gitignore 覆盖 target/ 与全部报告命名模式（本轮核验 `*_report*.json` 对
workspacetsd-healerdaily_report.json 错名报告也命中）；.workbuddy 记忆入库、
backup-archive 排除；HANDOFF 索引与实仓一致（版本/HEAD 快照过时属预期，
下次交接再生成）；六命令 --help 与 README 逐一核对一致（除 A-2 所述
repair-batch doc 注释一处矛盾）。

---

## 三、改进建议

**R1【优先级 1】repair-batch 补 git 正常态豁免（修 C-1 + A-2）**
- 做法：
  1. `src/repair.rs`：把 repair_via_git 中「tracked & clean 判定」块（L349-375，
     ls-files --error-unmatch + status --porcelain，含 repo root 解析）抽为
     `pub fn is_git_normal_state(path: &Path) -> bool`，repair_via_git 改调用它；
  2. `src/repair.rs`：BatchResult 删除死字段 `git_exempt`（由调用方统计）；
  3. `src/main.rs` repair_batch_cmd：组装 targets 时保留 classify.channel 信息
     （`Vec<(PathBuf, Option<String>)>`）；对 `channel == "git_show"` 的目标先调
     `is_git_normal_state`，豁免者剔除出批次并计数（每文件 2-3 次 git 子进程，
     只对 git_show 类目标做，node_modules 等批量目标不受影响）；批次统计打印
     补「豁免(git正常态) N」；子命令 doc 注释保持「git 豁免与验头护栏不变」
     （修复后该句成立）。
- 文件：`src/repair.rs`、`src/main.rs`
- 验证：`cargo test` + clippy；构造临时 git 仓库（git init + commit 一个明文
  文件 → 工作树该文件为 git 正常态）内放 tracked & clean 密文文件，跑
  repair-batch 断言：豁免计数、文件未被改写、无 bak 产生；untracked 密文照常
  修复。

**R2【优先级 2】延迟复验只查修复成功件（修 D-1）**
- 做法：`src/repair.rs` BatchResult 增加 `pub repaired_paths: Vec<String>`
  （write_with_backup 成功时 push）；`src/main.rs` 延迟复验段改为对该清单
  `take(sample_n)` 抽样（替换现按批次顺序的 'outer chunk 循环），与
  delayed_recheck 的「只查 Repaired」语义对齐。
- 文件：`src/repair.rs`、`src/main.rs`
- 验证：`cargo test`；构造「锁定文件在前 + 可修复文件在后」的批次跑
  repair-batch，断言延迟复验不再对锁定件报「疑似回加密」。

**R3【优先级 3】DLP 重试语义文档对齐（修 A-1）**
- 做法：改文档而非补实现——实际语义（单次调用内记录跳过，瞬时锁由外层
  重跑批次兜底）已覆盖文档承诺的意图，且实测写路径失败（W_OK=False 类）
  均为持续性拒绝、重试无效：
  1. `README.md` 安全红线第 4 条改为：「DLP 拦截（Permission denied）→ 记录
     跳过不强来；瞬时锁由外层重跑批次兜底（repair-batch --offset / 每日
     automation）」；
  2. `docs/architecture.md` §2.7 护栏表第 6 行同步改为「DLP 拒绝 → 记录跳过；
     重试由外层批次重跑承担」。
- 文件：`README.md`、`docs/architecture.md`
- 验证：通读两处与 repair.rs 实际行为逐点对得上。

**R4【优先级 4】修复管线 E2E 测试（修 E-1 局部，与 R1/R2 联动收口）**
- 做法：新增 `tests/repair_e2e.rs`：tempfile 构造 git 仓库 + 三种态密文文件
  （tracked & clean → 断言豁免且零改写；untracked → 断言转写修复 + 备份存在 +
  头部明文；锁定文件 → 断言跳过），驱动二进制跑 repair 与 repair-batch，
  断言退出码、文件字节、bak 计数。python 依赖的断言依赖本机环境（工具本身
  仅限本机，不设 CI 兼容门槛）。
- 文件：`tests/repair_e2e.rs`（新增）
- 验证：`cargo test` 全绿（24 + 新增）。

**R5【优先级 5】文档与杂项收尾（修 A-3 / A-4 / D-2 / D-3）**
- 做法：
  1. architecture §2.3 通道 B 措辞改为「python 子进程（stdin 传路径 + 超时
     强杀）读全文件」；
  2. README 退出码表 watch 行改为「Ctrl-C 终止（Windows 控制台默认行为，
     无优雅退出码）」；
  3. tools/batch_repair.py 模块 docstring 首行加「legacy：已被 repair-batch
     子命令取代（50 倍吞吐），仅作单文件模式驱动保留」；
  4. report.rs Verdict 的 allow 改为带注释保留（`// 报告 schema 词汇表完整性：
     findings 永不含 plaintext，variant 仅为 schema 完整保留`）；magic.rs
     HeadKind 移除 allow（各 variant 均有构造点，删后无警告则删）。
- 文件：`docs/architecture.md`、`README.md`、`tools/batch_repair.py`、
  `src/report.rs`、`src/magic.rs`
- 验证：`cargo test` + clippy（HeadKind 删 allow 后零警告）+ 通读。

**可选不排期**：C-2（decide() 单遍 components 合并）、C-3（python 超时循环抽
公共 helper）、C-4（watch mtime 过滤 rayon 化）、G-1（CHANGELOG）——均为低收益
或非瓶颈项，留待下次触动对应文件时顺手做。

---

## 四、优先级与并行性

| 建议 | 优先级 | 并行性 | 说明 |
|---|---|---|---|
| R1 批量 git 豁免 | 1 | **需串行** | 与 R2 同改 repair.rs/main.rs |
| R2 复验抽样修正 | 2 | **接 R1 串行** | 同文件链 |
| R3 DLP 语义文档 | 3 | 可并行 | 纯文档（README/architecture） |
| R4 修复 E2E | 4 | R1/R2 后做 | 测试对象是 R1/R2 定稿后的行为 |
| R5 文档杂项 | 5 | 可并行 | 与 R3 同为文档；源码部分（report/magic）独立 |

建议执行顺序：R1 → R2（同串行链），R3/R5 可与其交错（文件不相交或纯文档），
R4 收口。全程每步 `cargo test` + `cargo clippy --release -- -D warnings` 门禁，
R1/R2 落地后用真实样本回归（probe / detect / repair-batch 小批量）。

---

## 五、本次审计未做改动

依据 project-audit 纪律，本次仅输出本报告，未修改任何代码。实施阶段按
software-improvement 改动纪律（最小改动 / 逐点验证 / 注释同步）逐条执行。
