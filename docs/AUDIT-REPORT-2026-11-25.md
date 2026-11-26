# tsd-healer 项目审计报告（2026-11-25）

> 审计范围：全仓库代码 + 文档 + 构建配置 + 全盘扫描实测数据。
> 审计基准：P2 完成态（commit a9cbaba），14/14 单测全绿，release 零警告。
> 实测数据来源：`perf_report_full.json`（C:\Users\qi.shao\.workbuddy + D:\workspace 全量，
> 116.31s / 349,738 文件 / 90,246 密文实锤）。

---

## 一、现状描述

**规模**：Rust 源码 11 个文件 + 1 个内嵌 python 脚本 + 3 份文档，合计 2,243 行。
运行时依赖 6 个纯 Rust crate（clap / jwalk / rayon / sha2 / serde / serde_json）。

**结构**：单 crate 二进制，模块按漏斗层级划分——`scope`（L0 裁剪）→ `magic`（L1 魔数）
→ `entropy`（L2 采样）→ `dual`（L3 双通道）→ `classify`（修复通道路由）→ `repair`
（A/D 通道实现）→ `walk`（jwalk 并行遍历）→ `scan`/`detect`（编排）→ `report`（JSON）。

**质量水平**：14 个单测（scope 6 / magic 2 / entropy 3 / dual 1 / repair 2），全部通过；
release 编译零警告；文档（README / plan / architecture）与实现基本一致且含实战验收记录。

**性能实测**（本次全盘扫描）：

| 指标 | 实测 | plan.md 预算 | 达成 |
|---|---|---|---|
| 全流程吞吐 | 3,009 文件/s | ~3,333 文件/s（10万/30s） | 90% |
| L3 进入量 | 0（无 suspect） | < 50 | ✅ |
| 内存 | 未超标（进程正常退出） | < 200MB | ✅（未量化，见问题 P-6） |
| 误报率 | 0（抽查 smartdns-rs 磁盘态确为密文） | 0 | ✅ |

**密文分布实测**：smartdns-rs 59,863（git 正常态密文）+ .mcp-servers 16,027 +
WorkBuddy binaries 13,007 + workspace 488 + TokenTracker 785 + 其他 ~883。

---

## 二、问题清单

### 性能类（本次重点）

**P-1【高】jwalk 目录级剪枝失效——`.git` 对象目录实际被完整遍历**
- 位置：`src/walk.rs:35-41`
- 描述：jwalk 0.8.1 迭代器模式下无中途回退能力，代码在**收到 entry 之后**才判定
  `decide(&path, true) == Skip` 然后 `continue`——目录自身的 `read_dir` 早已完成，
  其子项仍在产出。`.git/objects` 在大型仓库可达数十万文件，本次实测 skipped_scope
  38,051 中绝大部分是「遍历完才跳过」的 `.git` 内部项。jwalk 官方支持
  `process_read_dir` 回调 + `dir_entry.read_children_path = None` 真剪枝（见
  jwalk 0.8.1 lib.rs L339-L341 文档注释）。
- 严重程度：高（大型 git 仓库场景遍历耗时可能翻倍以上）
- 影响范围：scan 全流程耗时

**P-2【中】scan.rs 单文件逐项串行 L3——rust_sha256 未并行**
- 位置：`src/scan.rs:130-161`（L3 确认循环）
- 描述：`python_sha256_batch` 已批量优化（单 python 进程串行受信读，符合设计），
  但通道 A 的 `rust_sha256(&it.path)` 在 for 循环里逐个执行，单线程读全文件。
  受信读（python）才是瓶颈时影响有限，但两侧不对称：一侧批量串行、一侧单线程串行，
  未利用 rayon。本次实测 suspect=0 未触发；一旦触发（如 db.sqlite 类大文件批量
  部分密文），通道 A 将成为瓶颈。
- 严重程度：中（当前数据未触发，潜在瓶颈）
- 影响范围：L3 确认阶段耗时

**P-3【中】cli 输出 90,246 行 findings 逐行 println——不可控噪音**
- 位置：`src/report.rs:89-99`（`print_console_summary` 明细循环）
- 描述：全盘扫描时控制台输出 9 万行明细（本次实测 tail -30 才截住），终端渲染
  成为隐性耗时源，也淹没真正重要的摘要。JSON 报告已有完整明细，控制台应截断。
- 严重程度：中（性能 + 可用性双重问题）
- 影响范围：scan 控制台体验、终端渲染耗时

**P-4【中】`in_git_repo` 每文件逐级 stat——findings 构建期 O(N×depth) 系统调用**
- 位置：`src/classify.rs:70-79` + `src/scan.rs:176-184`（每个密文实锤都调 classify）
- 描述：对 90,246 个密文文件各调一次 `in_git_repo`，每个向上遍历父目录逐级
  `.git` exists()（NTFS 上每次 1-2 个系统调用，平均深度 ~6-8）。约 50 万+ 次多余
  stat。可用「仓库根缓存」消除：按路径前缀缓存已找到的 repo root（同一仓库下所有
  文件命中），或一次性扫描前预收集所有 repo root 到 HashSet。
- 严重程度：中（90K 文件时约数秒系统调用开销）
- 影响范围：findings 构建阶段耗时

**P-5【低】read_head 每文件分配 Vec——热路径堆分配**
- 位置：`src/magic.rs:34-40`
- 描述：`vec![0u8; 32]` 每文件一次堆分配。rayon 并行下分配器竞争存在但影响小
  （分配仅 32B）。可改 `File::read` 到栈上 `[u8; 32]` 数组返回 `Option<[u8; 32]>`
  或复用 buffer。
- 严重程度：低（微优化）
- 影响范围：L1 阶段微耗时

### 功能/正确性类

**P-6【中】read_errors 统计缺失——摘要报告数字失真**
- 位置：`src/scan.rs:62, 108-111, 186-188`
- 描述：`read_errors` 声明后从未真正统计（注释已自认「近似」），最终摘要恒为 0。
  `read_head` 返回 None 的文件（权限/DLP 锁）被静默计入 plaintext 余量——
  **被 DLP 挡住的密文文件会被报告成明文**。这弱化了「L3 实锤判定，不猜」的
  设计原则。
- 严重程度：中（正确性语义问题：unknown 被吞进 plaintext）
- 影响范围：摘要可信度

**P-7【中】`Command::output()` 死锁窗口——python 输出 > 管道缓冲时**
- 位置：`src/dual.rs:82-87`（python_head16）、`src/detect.rs:91-96`
- 描述：`Command::output()` 内部会并发读管道，此处安全；但 `python_head16` 用
  `-c` 传文件路径，若路径含单引号会被 python 语法截断（构造错误脚本）。
  detect.rs 的哈希脚本同样。低概率但属注入类缺陷。
- 严重程度：低（本机路径场景，实际触发概率低）
- 影响范围：probe/detect 单文件路径含引号时误判

**P-8【低】`probe` 变量冗余赋值**
- 位置：`src/scan.rs:48`
- 描述：`if p.l3_possible() { Some(p) } else { Some(p) }` 两分支相同，逻辑冗余
  （意图是报告仍记录探测结果，但写法令人困惑）。
- 严重程度：低
- 影响范围：可读性

### 工程规范类

**P-9【低】双基准文件（tsd_report.json / perf_report_full.json）入库风险**
- 位置：`.gitignore`（只忽略 tsd_report.json / scan_*.json）
- 描述：perf_report_full.json 未被 ignore 规则覆盖（35MB+，含绝对路径），容易误提交。
- 严重程度：低
- 影响范围：仓库卫生

**P-10【低】architecture.md 索引漂移**
- 位置：`docs/architecture.md:139-140`
- 描述：依赖策略里列了 `sysinfo`，实际未使用也未列入 Cargo.toml。
- 严重程度：低
- 影响范围：文档一致性

### 测试类

**P-11【中】零集成测试——扫描主流程无自动化验证**
- 位置：仓库级（tests/ 目录不存在）
- 描述：现有 14 个单测全部针对纯函数（scope/entropy/magic/b64）。`scan::run`
  的编排逻辑（漏斗衔接、L3 降级、报告生成）与 `repair::repair_one` 的通道
  分发无任何集成测试。本次 90K 密文实战数据恰好可做回归基线。
- 严重程度：中（重构 P-1/P-4 时无护栏）
- 影响范围：后续演进安全性

**P-12【低】L2 采样对「明文魔数在头部但中段部分密文」以外场景未覆盖**
- 位置：`src/entropy.rs` 测试
- 描述：无「头明文+尾密文」构造样本的单测（当前只有纯明文/纯随机两极）。
- 严重程度：低
- 影响范围：L2 规则回归保障弱

---

## 三、改进建议（按收益/风险比排序）

### 建议 1：jwalk process_read_dir 真剪枝【性能，高优先】

- **现状**：P-1。`.git` 等目录遍历完才跳过，本次实测 38K 项白遍历；大型仓库
  （smartdns-rs 有 59,863 个密文文件在工作区，.git 对象量同量级）浪费更大。
- **做法**：`walk_filtered` 改用 `WalkDirGeneric::process_read_dir` 回调，在
  回调里对每个子 entry 判定 `scope::decide`；目录级 Skip / Forbidden 时置
  `dir_entry.read_children_path = None`（jwalk 0.8.1 官方文档示例写法），
  文件级 Skip/Forbidden 时直接从 children vec 中移除。目录级判定保留在回调内，
  `walk_filtered` 主体只收集 `(path, size)`。
- **涉及文件**：`src/walk.rs`（重写遍历主体 ~40 行）、`src/scope.rs`（decide
  签名可能需微调以适配回调参数）。
- **预期收益**：遍历量减少 10-20%（本次数据 38,051/349,738 ≈ 11%），大仓库场景
  更多；全流程耗时预计 -5~15%。
- **改动风险**：中——剪枝逻辑从「后置过滤」变「前置回调」，需保证统计口径
  （dirs_skipped / files_skipped / forbidden）不变，且 `.git` 文件级跳过语义
  与现状一致（现状：`.git` 内文件计入 files_skipped）。
- **验证方式**：`cargo test`（补充 walk 剪枝单测：构造临时目录树含 .git/node_modules/
  .IPGSD，断言产物清单与统计数字）；对同一目标跑剪枝前后两版 scan，比对
  `summary.scanned/skipped_scope` 数字一致 + 耗时对比。

### 建议 2：控制台明细截断 + 分组统计【性能+可用性】

- **现状**：P-3。9 万行 println 既是终端渲染负担也淹没摘要。
- **做法**：`print_console_summary` 明细改为「按 verdict×顶层目录分组计数」，
  控制台只输出分组表 + 前 N（如 20）条明细样例；完整明细只留 JSON。
  顶层目录 = findings 路径的前 3 段（D:/workspace/<repo>）。
- **涉及文件**：`src/report.rs`（print_console_summary 改造 ~30 行）。
- **预期收益**：控制台输出从 90K 行 → ~30 行；终端渲染耗时归零；分布一目了然。
- **改动风险**：低——纯输出层，不影响判定与报告数据。
- **验证方式**：全盘 scan 重跑，肉眼核对分组数之和 = findings 总数；JSON 报告
  字段不变。

### 建议 3：in_git_repo 仓库根缓存【性能】

- **现状**：P-4。90K 文件 × 逐级 stat ≈ 50 万次系统调用。
- **做法**：`classify::classify` 增加可选的 `RepoCache` 参数（`RefCell<HashMap
  <PathBuf, Option<PathBuf>>>`，按父目录缓存 repo root 查找结果）；或更简单——
  scan 编排层先对 findings 按「路径前缀去重」批量预判，同仓库文件共享一次查找。
  最小改动版：给 `in_git_repo` 加 `thread_local!` 缓存（rayon 线程各一份，
  每线程缓存命中即可）。
- **涉及文件**：`src/classify.rs`。
- **预期收益**：50 万次 stat → 每仓库每线程 ~1 次；findings 构建阶段预计从秒级
  降到毫秒级。
- **改动风险**：低——纯查找缓存，命中逻辑不变。
- **验证方式**：`cargo test`（补缓存命中/穿透单测）；全盘 scan 前后 findings
  中 classify 字段逐字节一致（JSON diff）。

### 建议 4：read_errors 真实统计【正确性】

- **现状**：P-6。读失败文件被静默算作明文。
- **做法**：L1 阶段 `read_head` 返回 None 时区分统计：`read_errors += 1` 并把
  该文件以 `Verdict::Unknown` 进 findings（evidence 标 `read_failed`）。将
  scan.rs:108-111 的注释与近似代码删除，`plaintext_total` 改为精确计算。
- **涉及文件**：`src/scan.rs`（L1 循环 + 统计逻辑 ~20 行）。
- **预期收益**：摘要不再虚报明文；DLP 锁文件显式暴露（正是 TSD 对抗最需要
  可见性的对象）。
- **改动风险**：低——只影响统计路径，判定逻辑不变。注意 plaintext 总数口径
  变化会让旧报告与新报告数字不可直接对比（需在 CHANGELOG 说明）。
- **验证方式**：构造一个无权限文件（icacls 拒绝）跑 scan，断言 read_errors=1
  且 verdict=unknown；正常目录扫描数字与旧版一致。

### 建议 5：L3 通道 A 并行化【性能，潜在】

- **现状**：P-2。rust_sha256 串行。
- **做法**：L3 确认循环里先 `par_iter().map(rust_sha256).collect()` 再比对。
  python 批量侧保持串行（设计使然，受信态单进程语义）。
- **涉及文件**：`src/scan.rs`。
- **预期收益**：L3 触发时（大文件批量部分密文）通道 A 耗时 ÷ 核数。本次实测
  未触发，收益为潜在。
- **改动风险**：低。
- **验证方式**：构造多个大文件 suspect 场景（或直接用 zcode db 备份件 + 副本）
  对比耗时。

### 建议 6：read_head 栈上缓冲【性能，微】

- **现状**：P-5。每文件 32B 堆分配。
- **做法**：`read_head` 返回 `Option<Box<[u8; 32]>>` 不划算；改为返回
  `Option<(usize, [u8; 32])>`（长度 + 满数组），调用方按长度切片。或最简单：
  内部 `let mut buf = [0u8; HEAD_LEN];` 栈数组 + `read_exact` 循环后转 Vec
  仅在非空时。推荐前者，零分配。
- **涉及文件**：`src/magic.rs` + 全部 5 个调用点。
- **预期收益**：热路径 35 万次堆分配 → 0。量级估计 <2% 总耗时，属于顺手改。
- **改动风险**：低——API 变更需同步调用点。
- **验证方式**：`cargo test`；L1 判定结果与旧版逐文件一致。

### 建议 7：python 路径注入防护【健壮性】

- **现状**：P-7。`-c` 拼接 python 代码，路径含单引号即语法错误。
- **做法**：路径经 stdin 传给 python（python_head16 与 detect.rs 的哈希调用
  改用已内嵌的 dual_hash.py 契约，或临时脚本 + stdin 单行路径），杜绝字符串
  拼接。
- **涉及文件**：`src/dual.rs`（python_head16）、`src/detect.rs`。
- **预期收益**：消除注入面；probe/detect 对任意路径稳定。
- **改动风险**：低。
- **验证方式**：路径含 `'` 的文件 detect 正常判定。

### 建议 8：文档与工程规范收尾【规范】

- **现状**：P-8 / P-9 / P-10。
- **做法**：a) scan.rs:48 冗余分支改 `Some(p)` 直接收值；b) .gitignore 追加
  `perf_report*.json` 与 `*_report*.json`；c) architecture.md 删除 sysinfo
  字样（或注明 P3 计划）。
- **涉及文件**：`src/scan.rs`、`.gitignore`、`docs/architecture.md`。
- **预期收益**：文档一致性恢复；仓库卫生。
- **改动风险**：零。
- **验证方式**：通读 + `git status` 确认无报告文件入库。

### 建议 9：补集成测试基线【测试】

- **现状**：P-11。主流程无护栏。
- **做法**：新建 `tests/scan_e2e.rs`：用 `tempfile` 构造临时目录树（明文/密文
  魔数文件/子目录/.git 假目录），调用 `tsd-healer` 二进制（`env!("CARGO_BIN_EXE_")`）
  跑 scan，断言退出码与 JSON summary 数字。密文样本用程序内构造（写入
  `%TSD-Header-###%` 头）。
- **涉及文件**：`tests/scan_e2e.rs`（新增）、`Cargo.toml`（dev-dependencies:
  tempfile）。
- **预期收益**：P-1/P-3/P-4 重构有回归护栏；scan 主流程从此可验证。
- **改动风险**：低。注意 CI 无 TSD 环境时 L3 探测会因样本缺失跳过——测试需
  用 `--no-dual` 或断言其降级路径。
- **验证方式**：`cargo test` 全绿。
- **备注**：建议在建议 1/3/4 实施前先落此测试，作为重构护栏。

---

## 四、优先级与并行性

| 序 | 建议 | 类型 | 优先级 | 并行性 |
|---|---|---|---|---|
| 0 | 建议 9：集成测试基线 | 测试 | **先做**（护栏） | — |
| 1 | 建议 1：jwalk 真剪枝 | 性能 | 高 | 与 2/3/6 并行（文件不相交） |
| 2 | 建议 2：控制台截断 | 性能+可用性 | 高 | 与 1/3 并行 |
| 3 | 建议 3：repo 根缓存 | 性能 | 中 | 与 1/2 并行 |
| 4 | 建议 4：read_errors 统计 | 正确性 | 中 | 需在 1 之后（同改 scan.rs L1 段） |
| 5 | 建议 5：L3 并行化 | 性能 | 低（未触发） | 可与 4 串行连做 |
| 6 | 建议 6：read_head 零分配 | 性能 | 低 | 与 1 并行（magic.rs 独立） |
| 7 | 建议 7：注入防护 | 健壮性 | 低 | 独立 |
| 8 | 建议 8：规范收尾 | 规范 | 低 | 独立 |

**执行顺序建议**：9 → (1 ∥ 2 ∥ 3) → 4 → (5, 6, 7, 8)。建议 4 与 1 都动
`src/scan.rs`，必须串行；其余组内文件不相交可并行。

---

## 五、本次审计未做改动

依据 project-audit 纪律，本次仅输出本报告，未修改任何代码。实施阶段按
software-improvement 改动纪律（最小改动 / 逐点验证 / 注释同步）逐条执行。
