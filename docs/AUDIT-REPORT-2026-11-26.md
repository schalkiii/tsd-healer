# tsd-healer 项目审计报告（2026-11-26）

> 审计范围：全仓库代码 + 文档 + 构建配置 + 2026-11-26 全盘复扫实测数据。
> 审计基准：P3 完成态（commit 7357c1e），17 单测 + 4 E2E 全绿，clippy 零警告。
> 实测数据来源：`scan_report_20261126.json`（380,803 文件 / 134s / 3,027 密文定论）。
> 本报告面向执行修改的 Agent：每条建议含具体做法、文件清单、验证方式。

---

## 一、现状描述

**规模**：Rust 源码 14 个文件 2,548 行 + 内嵌 python 脚本 2 个（dual_hash.py 28 行、
batch 修复脚本内嵌于 repair.rs）+ 外置驱动脚本 1 个（tools/batch_repair.py 112 行）
+ 3 份文档（README / plan / architecture）+ 1 份历史审计报告。运行时依赖 6 个纯
Rust crate（clap / jwalk / rayon / sha2 / serde / serde_json），dev 依赖 tempfile。

**结构**：单 crate 二进制，模块按漏斗层级与职责划分——scope（L0）→ magic（L1）→
entropy（L2）→ dual（L3）→ classify（通道预判）→ repair（修复器 A/D + 批量）→
verify（格式回归）→ watch（增量监控）→ walk（并行遍历）→ scan/detect（编排）→
report（JSON）→ main（CLI）。

**质量水平**：17 单测 + 4 E2E 集成测试全部通过；release 编译 clippy 零警告；
README / plan 含真实战验收记录与对账数据；文档与实现存在三处局部滞后（见问题清单）。
全盘复扫（380,803 文件 134s ≈ 2,842 文件/s）在预算 128% 性能区间，密文构成
全部定源无真异常。

---

## 二、问题清单

### 维度 1：文档一致性

**A-1【中】architecture.md §2.6 修复路由与实际实现脱节**
- 位置：`docs/architecture.md` §2.6（L95-111）
- 描述：路由图写「通道 B：registry tarball」「通道 C：RECORD 哈希」，实际 P3 已将
  B/C/E 统一为受信读转写（`src/repair.rs` L328-339 明确注释三者真值同源走
  TrustedRelay 管线，tarball/RECORD 重装法已弃用）；管线图写「pwsh WriteAllBytes
  稳定落盘」，实际 `write_with_backup` 用 `std::fs::write` Rust 直写（2026-11-25
  探测结论：Rust 非受信直写 = 稳定明文，早于并取代 pwsh 方案）。
- 严重程度：中（误导接手者去实现已弃用的 tarball 重装通道）
- 影响范围：架构文档唯一权威性

**A-2【低】architecture.md 模块清单停留在 P1**
- 位置：`docs/architecture.md` §三（L125-137）
- 描述：模块划分只列 P1 的 8 个模块，缺 repair.rs / verify.rs / watch.rs 三个
  P2/P3 模块；main.rs 说明写「scan/detect/probe」缺 repair/watch/repair-batch。
- 严重程度：低
- 影响范围：文档完整性

**A-3【低】README 缺退出码语义表**
- 位置：`README.md`（全文无）
- 描述：scan 退出 0/1/2、detect 退出 0/1/2/3/4、repair-batch 探测失败退出 2，
  automation 脚本与 CI 判定依赖退出码，但文档未说明。
- 严重程度：低
- 影响范围：自动化集成

### 维度 2：文档缺漏

**B-1【低】watch 状态文件位置未文档化（且行为有缺陷，见 C-1）**
- 位置：`README.md`、`docs/plan.md` watch 章节
- 描述：`.tsd-healer-state.json` 的存在、存放位置、删除后果均未提及。
- 严重程度：低（与 C-1 联动）
- 影响范围：watch 运维

**B-2【低】无 LICENSE 文件**
- 位置：仓库根
- 描述：Cargo.toml 写 `license = "SEE LICENSE IN README.md"`，README 尾部有
  「私有工具，仅限本机使用」声明——形式上自洽，可不补。
- 严重程度：低（本维度其余无缺漏：快速开始/判定分级/修复能力/红线均完备）

### 维度 3：架构优化点

**C-1【高】watch 状态文件写入当前工作目录，checkpoint 不互通**
- 位置：`src/watch.rs` L22、L34（`STATE_FILE: &str = ".tsd-healer-state.json"`、
  `PathBuf::from(STATE_FILE)` 相对路径）
- 描述：状态文件按 CWD 解析。从 `D:\workspace` 与 `D:\workspace\tsd-healer`
  分别启动 watch，会创建两个互不相通的 checkpoint 文件，各自首轮重新初始化，
  中间窗口的密文写入可能被跳过。
- 严重程度：高（增量监控的正确性依赖 checkpoint 连续性）
- 影响范围：watch 子命令

**C-2【低】scope.rs decide() 对每文件做两次组件遍历**
- 位置：`src/scope.rs` L10-24（is_forbidden）+ L62-68（.git 组件检查）
- 描述：is_forbidden 与 .git 检查各自枚举 components()，热路径每文件两遍。
- 严重程度：低（实测吞吐已达标 128%，纯优化空间）
- 影响范围：L0 耗时（当前非瓶颈）

### 维度 4：代码写法

**D-1【高】单文件修复/验证的 python 调用存在路径注入与无超时两处缺陷**
- 位置：`src/repair.rs` L487-490（repair_via_relay 用 `format!` 把路径拼进
  `python -c` 脚本）、`src/verify.rs` L54-55、L70-71（verify_sqlite/
  verify_json 同样拼接）、`src/dual.rs` L81-103（python_head16 用
  `wait_with_output()` 无超时）、`src/detect.rs` L88-114（L3 python 哈希无超时）
- 描述：两处不一致——批量通道（python_sha256_batch、repair_batch）已按实战
  教训改为 stdin 传递路径 + 超时强杀，单文件通道仍是路径拼接 + 无限等待：
  ① 文件名含单引号（Windows 合法字符）会破坏脚本语法 → 修复误报 Failed；
  ② cipher 样本或目标文件被 DLP 锁时 python 读挂死（2026-11-25 实测曾挂
  20 分钟），scan/detect/repair 单文件路径全部无防护。
- 严重程度：高（robustness 缺陷 + 已知实战教训未覆盖到全部调用点）
- 影响范围：repair/verify/probe/detect 单文件路径

**D-2【中】四处死代码 / 压制警告 hack**
- 位置：
  - `src/main.rs` L232 + L287：`repaired_paths` 收集后从未使用，用
    `let _ = &mut repaired_paths;` 压制警告；
  - `src/scan.rs` L376-380：`_touch` 造假函数压制 dead_code（真实原因是
    PathProfile 导入未使用）；
  - `src/scope.rs` L29：`APP_DATA_DIRS` 含占位元素 `". Continue"`（带空格
    的字符串，目录名永远匹配不上，死数据）；
  - `src/repair.rs` L599-613：`backup_same_failure` 的 `path` 参数未使用，
    `let _ = path;` hack，且「内容一致性」注释下的实现就是 `true`。
- 严重程度：中（掩盖真实意图，误导后续维护）
- 影响范围：可读性 / 规范

**D-3【低】版本号与 git identity 未维护**
- 位置：`Cargo.toml`（version = "0.1.0"）、仓库本地 git config
- 描述：P1→P3 七个 commit、全盘实战验证后版本仍 0.1.0；仓库未配置
  user.name/email（7357c1e 提交时 git 发出 identity 自动生成警告，与
  前六个提交的作者信息可能不一致）。
- 严重程度：低
- 影响范围：发布规范 / 提交历史一致性

### 维度 5：测试覆盖率

**E-1【中】P2/P3 核心路径无单测**
- 位置：`src/repair.rs`（git 正常态豁免、A→D 降级、write_with_backup 回滚）、
  `src/verify.rs`（verify_sqlite/verify_json）、`src/classify.rs`（classify、
  in_git_repo 缓存）、`src/watch.rs`（scan_round 的 mtime 过滤）
- 描述：上述模块逻辑仅靠实战验证，无自动化回归。git 豁免判定（ls-files +
  status 双命令）与降级链路是修复正确性的关键分支。
- 严重程度：中（本机环境 python 可用，具备补测条件）
- 影响范围：回归保障

### 维度 6：测试严谨性

**F-1【低】b64_roundtrip 自证循环**
- 位置：`src/repair.rs` L672-691
- 描述：测试用 tests 内自写的 b64_encode 验证 b64_decode——若编码与解码有
  对称性 bug 依然通过。python 端（真值产生方）的标准 base64 才是对照基准。
- 严重程度：低（标准字母表固定，实际风险小）
- 影响范围：单测可信度

**F-2【低】verify.rs 测试名实不符**
- 位置：`src/verify.rs` L85-89（测试名 `pyc_magic_marker`，实际断言的是
  nonexist 文件返回 Failed，与 pyc magic 无关）
- 严重程度：低
- 影响范围：测试可读性

### 维度 7：工程规范

**G-1【低】工作区遗留 130MB 扫描报告（gitignored）**
- 位置：仓库根 `perf_report_*.json` × 4（各 ~32MB）+ `scan_report_20261126.json`
- 描述：gitignore 已排除不入库，但磁盘残留 130MB。数据价值已沉淀进
  plan.md / 记忆日志（结论层面），原始 JSON 可归档或删除。
- 严重程度：低
- 影响范围：磁盘占用

**其余核验通过项**：gitignore 完备（target/ 报告 backup-archive 均排除）；
Cargo.toml release profile 规范（lto/codegen-units=1/strip）；.workbuddy 记忆
入库、backup-archive 排除的取舍合理；automation「tsd-healer 每日全盘密文
扫描」ACTIVE 且 plan.md 引用真实；README 快速开始六条命令与实际 CLI 参数
逐一核对一致；exit code / probe 参数 / watch 参数与 --help 输出一致。

---

## 三、改进建议

**R1【优先级 1】python 调用统一 stdin 传路径 + 超时（修 D-1）**
- 做法：
  1. `repair.rs` 的 `repair_via_relay`：脚本改为从 stdin 读路径（模式与
     detect.rs L88 一致），调用现有 `run_python_piped`（自带超时 + 读线程），
     超时沿用 `PYTHON_READ_TIMEOUT_SECS`(15s)；
  2. `repair.rs` 暴露 `run_python_stdin_public(code, input, timeout)`（包装
     `run_python_piped`）；
  3. `verify.rs` 的 verify_sqlite/verify_json：路径经 stdin 传入，走
     `run_python_stdin_public`（超时 60s/30s 不变）；
  4. `dual.rs` 的 `python_head16`：stdin 喂路径（已是）+ 增加 15s 超时
    （try_wait 轮询 + kill；输出仅 32 字符无管道死锁风险）；
  5. `detect.rs` L3 哈希调用：增加同款超时（复用 dual.rs 超时模式或抽公共
     helper）。
- 文件：`src/repair.rs`、`src/verify.rs`、`src/dual.rs`、`src/detect.rs`
- 验证：`cargo test`（17+4 全绿）；`cargo clippy --release` 零警告；
  手工 `tsd-healer detect <已知密文件>` 判定不变（CONFIRMED-CIPHER）；
  手工构造含单引号文件名的密文件走 repair 确认不再因脚本语法失败。

**R2【优先级 2】watch 状态文件固定路径（修 C-1 + B-1）**
- 做法：`STATE_FILE` 改为绝对路径——取 `std::env::current_exe()` 所在目录
  （target/release/ 下与二进制同驻），失败回退 temp_dir；README watch 章节
  补状态文件位置说明。
- 文件：`src/watch.rs`、`README.md`
- 验证：`cargo test`；在两个不同 CWD 下各启动 `watch <dir> --interval 1`
  数秒后 Ctrl-C，确认只产生一个 state 文件且 rounds 连续。

**R3【优先级 3】死代码清理（修 D-2）**
- 做法：删 `main.rs` repaired_paths 及 `let _` 行；删 `scan.rs` `_touch`
  及未用 PathProfile 导入；删 `scope.rs` `". Continue"` 元素；`backup_same_failure`
  去掉 path 参数与假注释块（保留「备份件同样失败→源固有格式问题」语义与
  备份等长性说明移入函数 doc 注释）。
- 文件：`src/main.rs`、`src/scan.rs`、`src/scope.rs`、`src/repair.rs`
- 验证：`cargo test` + `cargo clippy --release` 零警告（删除后不应出现
  新警告）。

**R4【优先级 4】architecture.md 同步 P2/P3 实况（修 A-1 + A-2）**
- 做法：§2.6 路由图 B/C/E 合并为「受信读转写（TrustedRelay 统一管线）」，
  管线图 pwsh WriteAllBytes 改 Rust 直写；§三模块清单补 repair/verify/watch
  三行与 main.rs 完整命令列表。
- 文件：`docs/architecture.md`
- 验证：通读改后章节与 repair.rs 实现逐点对得上。

**R5【优先级 5】README 退出码表 + 版本 bump（修 A-3 + D-3）**
- 做法：README 补六命令退出码表；Cargo.toml version 0.1.0 → 1.0.0（P3
  完成 + 全盘实战验证，语义上已到 1.0）；仓库本地 `git config user.name
  "qi.shao"` / `user.email`（与 skills 仓库作者一致）。
- 文件：`README.md`、`Cargo.toml`、git 本地配置
- 验证：`cargo build` 后 `tsd-healer --version` 输出 1.0.0；git log 新提交
  作者与历史一致。

**R6【优先级 6】测试强化（修 E-1 局部 + F-1 + F-2）**
- 做法：b64 测试补硬编码 python 基准向量（如 base64(b"hello world") =
  "aGVsbG8gd29ybGQ="）断言；verify.rs 测试改名 `nonexistent_file_fails`；
  classify.rs 补最小单测（node_modules → NpmPackage、git 仓库内 → GitShow）。
  git 豁免/降级链路的集成测试需要真实 git 仓库环境，列为后续可选项不强补。
- 文件：`src/repair.rs`(tests)、`src/verify.rs`(tests)、`src/classify.rs`(tests)
- 验证：`cargo test` 全绿，新增测试生效。

**R7【待用户确认】扫描报告大文件清理（修 G-1）**
- 做法：5 个 JSON 共 ~130MB 移入 backup-archive/（gitignored）或直接删除，
  结论已沉淀文档。
- 验证：清理后 `git status` 干净（均 gitignored）。

---

## 四、优先级与并行性

| 建议 | 优先级 | 并行性 | 说明 |
|---|---|---|---|
| R1 python 调用加固 | 1 | **需串行** | 与 R3 共享 repair.rs |
| R2 watch 状态路径 | 2 | 可并行 | 独占 watch.rs / README |
| R3 死代码清理 | 3 | **需串行** | 接 R1 之后做（同文件） |
| R4 architecture 同步 | 4 | 可并行 | 纯文档 |
| R5 退出码表+版本 | 5 | 可并行 | README 与 R2 同文件需协调 |
| R6 测试强化 | 6 | 可并行 | tests 模块独立 |
| R7 报告清理 | 待确认 | — | 破坏性动作，等用户确认 |

建议执行顺序：R1 → R3（同一串行链，共享 repair.rs/dual.rs），随后 R2、R4、
R5、R6 可交错并行；R7 单独等确认。全程每步 `cargo test` + `cargo clippy` 门禁。
