# tsd-healer 完整规划

> 2026-11-25 立项。目标：把 `rules/TSD透明加密环境规则.md` 中的密文检测与修复经验
> 代码化，做成一个高性能、可常驻、可修复的本地工具。

## 一、问题定义

TSD 透明加密按**进程**判定受信状态，受信进程写入 → 密文落盘；非受信进程读取 →
读到密文。受信状态随宿主/会话动态翻转，产生四类危害：

| 危害 | 实例 | 已验证修复方法 |
|---|---|---|
| 应用读自己的库全密文 | zcode db.sqlite 启动报 corrupt（2026-11-25） | python 受信读 + pwsh 稳定落盘 |
| git 工作区文件密文污染 | meituan/smartdns 会话 | git show + bash 重定向写回 |
| 包管理资产掏空/密文 | dsh pnpm node_modules 3102 文件 | tarball + sha512 + tar 解压 |
| 构建产物密文/掏空 | checkin/smartdns 产物 | node 管道中转 / CI 重建 |

**关键判定难点**：文件头 16 字节明文 ≠ 全文件明文。zcode db.sqlite 头部是正常
`SQLite format 3`，数据页全是密文——必须双通道全文件哈希比对才能定位。

## 二、能力边界（先定死，避免过度承诺）

工具**不能**做到「遇密必解」。TSD 密钥在 DLP 服务端，本地解密唯一途径是让
**受信进程**去读（透明解密）。因此修复本质是「找到明文真值来源」，无来源则无解：

| 类别 | 真值来源 | 可修性 |
|---|---|---|
| git 管理文件 | git 对象库 | ✅ 全自动 |
| npm/pip 包 | registry tarball | ✅ 全自动 |
| 应用数据库/配置 | 受信读通道（python 等） | ✅ 全自动 |
| 构建产物 | 重建/管道转写 | ⚠️ 部分自动 |
| 孤立密文文件（无任何来源） | 无 | ❌ 只报告 |
| `.IPGSD` 残留 | — | ❌ 绝不触碰（红线） |

## 三、高性能扫描策略（本工具与「暴力全盘扫描」的差异）

### 3.1 暴力扫描的问题

- 全盘 100 万+ 文件，逐文件双通道读 + 哈希 ≈ 小时级，且 SSD 写放大
- 99.9% 的文件与 TSD 无关（系统文件、缓存、媒体文件天然非密文目标）

### 3.2 tsd-healer 的四个取巧路径

**路径 1：范围裁剪（L0，零 IO）**
密文只可能出现在**受信进程写过的路径**。按画像圈定高价值范围：
- 开发区：`D:\workspace`（git 仓库、node_modules、构建产物）
- 应用数据区：`~/.zcode`、`~/.workbuddy`、`~/.trae-cn`、`~/.codebuddy`
- 显式排除：`C:\Windows`、`Program Files`、回收站、`pagefile/hiberfil`、
  浏览器/媒体缓存、`.git` 内部对象（git 自管）

**路径 2：三级漏斗（见 architecture.md）**
L1 魔数（16B pread）→ L2 熵抽验（3×4KB）→ L3 双通道哈希。每级淘汰率 99%+，
L3 只处理极少数文件。L1/L2 是纯只读、零分配的热路径，Rust + rayon 并行。

**路径 3：Everything（es.exe）加速枚举（P2 可选）**
本机装有 Everything（NTFS USN 索引，全盘枚举毫秒级）。工具支持 `--es <path>`
把「文件枚举」外包给 es.exe：`es.exe -n 1000000 -s TSD-Header` 甚至不能搜内容，
但**按路径前缀/扩展名/大小过滤**的枚举比 walkdir 快一个量级。无 es 时自动回退
自研 walkdir。

**路径 4：USN Journal 增量模式（P3）**
常驻监控不重扫全盘：读 NTFS USN Change Journal，只对**近期发生写入**的文件
做漏斗检测（TSD 密文必然伴随一次受信写入事件）。这是「监控模式」的理论基础：
密文文件的诞生必然对应一条 USN 记录，监控点可以精确到文件级。

### 3.3 性能预算（P1 验收指标）

| 指标 | 目标 |
|---|---|
| L0+L1 全量（D:\workspace，~10万文件） | < 30s |
| L2 熵抽验 | < 1s（进 L2 的文件数 < 1000） |
| L3 双通道（含 python 子进程批量） | < 60s（进 L3 的文件数 < 50） |
| 全流程内存 | < 200MB |
| 误报率 | 0（L3 实锤判定，不猜） |

## 四、分期计划

### P1：检测器（本里程碑，只读）
- [x] 项目骨架 + 文档
- [x] 三级漏斗扫描器（魔数/熵/双通道）
- [x] 通道受信状态自探测（三通道样本法）
- [x] 分类器（git/包/应用数据/构建产物/孤立 → 修复通道预判）
- [x] JSON 报告 + 控制台摘要
- [x] 真实样本验证（zcode db 密文备份件 + 明文库双对照）

### P2：修复器（2026-11-25 完成）
- [x] 通道 A：git 文件修复（git show + bash 重定向）
- [x] 通道 D：应用库/配置修复（受信读 → 验头 → pwsh WriteAllBytes → 双通道复验 → 20s 延迟复验）
- [x] 通道 A→D 自动降级（git 无真值时回退受信读中转）
- [x] python 子进程超时保护（DLP 锁挂起 15s 强杀——bucket-00326 实测教训）
- [x] 备份文件自排除（防链式 bak-of-bak）
- [x] 批量修复：skills 375 个密文文件全部修复（374 批量 + 1 瞬时 DLP 锁重试成功）
- [ ] TSD 中间损坏态独立分支（ENOENT + DLP 锁：python 预删 + 受信直写）
      —— 至今未再复现（zcode db 修复后再无 encounter），保留规则文档流程
- [x] 进程占用检测增强：is_locked 独占测试 + 批量通道 python 读失败即
      锁定归类（2026-11-26 批量实测 26 个应用持有文件全部正确归类）
- [ ] Everything 枚举集成（可选 --es）—— 不做：jwalk 并行遍历已达
      4,282 文件/s（预算 128%），瓶颈不在枚举
- [x] 通道 B：npm 包修复 —— P3 落地为转写修复（TrustedRelay 管线，
      2026-11-26 批量实测 26 文件/s）

### P3：监控与全通道（2026-11-26 实施）
- [x] USN Journal 常驻监控 → **实测降级**：fsutil 需管理员权限被拒，改为
      mtime 增量轮询（watch 子命令，checkpoint 状态文件，密文诞生即告警/
      可选修复；密文必然伴随受信写入，mtime 是充分代理信号）
- [x] 通道 B/C/E（npm/pip/构建产物）→ **统一转写修复**：三者真值同源
      （文件本体受信读即真值），走 TrustedRelay 管线，最小侵入
- [x] 批量修复通道（repair-batch）：一次 python 批量受信读（stdin manifest
      + stdout base64 回传）+ rust 批量写入，单文件模式的 ~50 倍吞吐
      （26 文件/s vs 0.27）；stdout 并发读线程防管道死锁（64KB 缓冲填满
      死锁实测修复）
- [x] 修复后自动回归验证（verify.rs）：SQLite integrity_check / JSON 全文
      解析 / pyc magic，格式级损坏即 Failed 并保留备份
- [x] git 正常态豁免（用户决策 2026-11-26）：tracked & clean 的密文不修
      （git 自读正常，磁盘密文是受信 git 写出常态），RepairOutcome 新增
      GitNormalState
      【v1.4.0（2026-12-17）用户决策反转：豁免废除，tracked & clean
      密文全部进修复通道——磁盘明文可读性优先；GitNormalState 枚举删除】
- [x] scope 排除密文备份目录（cipher-bak-* 命名，防备份件计入待修目标）
- [x] 自动化调度：注册 WorkBuddy automation 周期扫描（见 plan 尾部验收记录）

## 五、风险登记册

| 风险 | 等级 | 缓解 |
|---|---|---|
| python 受信状态会话内翻转（写态过期） | 高 | 写前验头硬保险 + base64 降级通道（2026-11-25 digest 事件实测） |
| 修复后 TSD 异步回加密 | 中 | 20s 延迟复验 + P3 常驻复扫兜底；无根治手段 |
| 修复时目标文件被应用锁定 | 中 | 修复前进程/锁检测，锁定即跳过并报告 |
| DLP 拦截读/写 | 中 | 重试 3 次 + 记录；绝不强杀进程 |
| 双通道同时非受信（都读密文） | 中 | 探测先行：用已知密文样本确认至少一个通道受信，否则报 unknown 不下结论 |
| walkdir 误入巨目录（node_modules 深层） | 低 | L0 裁剪 + 目录优先级排序，L1 仍是 16B pread 便宜操作 |
| `.IPGSD` 误读 | 致命 | 路径硬过滤 + 单测覆盖 |

## 六、验收标准

P1 验收 = 本仓库 `docs/plan.md` 勾选全部完成 + 以下实测：
1. `tsd-healer detect` 对 zcode 密文备份件判定 `confirmed-cipher` ✅（2026-11-25）
2. 对修复后的明文 db.sqlite 判定 `plaintext`（阴性对照）✅（2026-11-25）
3. `tsd-healer scan --paths D:\workspace\skills` 完整跑通并输出 JSON 报告 ✅（2026-11-25）
4. `tsd-healer probe` 正确报告三通道受信状态 ✅（2026-11-25）

P2 验收（2026-11-25 全部通过）：
1. 通道 A 单文件修复（hooks/pre-commit）：git diff 内容零差异，byte-identical ✅
2. 通道 D 单文件修复（dsh bucket）：JSON 解析有效，items 数据完整 ✅
3. 通道 A→D 降级（untracked 的 .dsh-project-memory 371 文件）✅
4. 批量修复 375 文件：374 成功 + 1 DLP 锁瞬时重试成功 ✅
5. 终扫复验：0 密文 / 2606 全明文 ✅
6. 护栏实测：备份保留（.tsd-healer-bak-*）、python 超时保护、20s 延迟复验 ✅

### 性能优化轮（2026-11-25，审计驱动）

全盘基线实测（C:\Users\qi.shao\.workbuddy + D:\workspace，349,738 文件）：
116.31s ≈ 3,009 文件/s，发现 90,246 密文实锤（smartdns-rs 59,863 为主，
.git 正常态密文堆积；抽查 git show 明文、磁盘密文，检测结果真实）。

依据 docs/AUDIT-REPORT-2026-11-25.md 落地 8 项优化：
- [x] 集成测试基线（tests/scan_e2e.rs，4 用例：检出/裁剪/退出码/.IPGSD 红线）
- [x] jwalk process_read_dir 真剪枝（.git 目录不再遍历完才跳过；smartdns-rs
      单仓验证：密文数 59,863 与基线一致，skipped 3.4万→175）
- [x] 控制台明细分组截断（9 万行 → 分组表 + 前 10 样例，全量在 JSON）
- [x] in_git_repo 线程本地缓存（消除 90K findings × 逐级 stat）
- [x] read_errors 真实统计（L1 三态出口：明文/非明文/读失败；读失败以
      unknown 进 findings，不再虚报明文）
- [x] L3 通道 A 并行化（rust_sha256 走 rayon，与 python 批量受信读并行）
- [x] read_head 栈上缓冲零分配
- [x] python 路径注入防护（-c 拼接 → stdin 传递）+ 规范收尾（gitignore、
      sysinfo 文档漂移、target/ 出索引）

性能复测（同目标 C:/Users/qi.shao/.workbuddy + D:/workspace，三轮）：
- 基线 116.3s（349,738 扫描）→ 优化后 99.3s → 最终 88.3s（378,427 扫描）
- 提速 24.1%，最终吞吐 ≈ 4,282 文件/s（预算 3,333/s 的 128%）
- 密文检出对账（基线 vs 最终）：.mcp-servers 16,027 密文在本轮复测前已被
  改名备份为 .mcp-cipher-bak-*（两两数量相等，闭环）；其余差异为
  __pycache__ 10 个密文 pyc——剪枝名单曾把 __pycache__ 目录级跳过导致漏检，
  已修正（移出剪枝名单，10/10 重新检出；TSD 环境 python 写态翻转产物，
  密文 pyc 会导致模块加载失败，不可剪）
- read_errors 381 全部定位为真实读失败（非 TSD 相关）：target/debug
  incremental .o 335 个（cargo 写入中）、axi2mem sim .so 17 个（VCS 运行
  时锁）、workbuddy session Cookies/LOCK 29 个（Electron 持有）——
  旧版这些文件被虚报为明文，新版正确标 unknown

复测后修正轮（2026-11-26）：
- 对账发现 __pycache__ 曾被目录级剪枝 → 漏检 10 个密文 pyc（python 写态
  翻转产物），已移出剪枝名单，10/10 重新检出
- 发现报告路径未规范化（shell 转义传入 C://Users// 原样入报告，跨轮次
  diff 失配），walk_filtered 入口用 components() 归一，实测修复
- v2 全盘复测：109.5s / 378,247 文件 / 90,247 密文，与 final 对账闭环：
  = final 90,236 + 10 pyc + 1（edge-sync.log，扫描间隔内新写出的正常态密文）

### P3 批量修复执行记录（2026-11-26，梯度 10 → 100 → 200 → 2000 → 全量）

修复总量：**90,247 → 剩余 1,369**（最终复扫 87.7s / 383,067 文件）。

| 通道 | 数量 | 验证 |
|---|---|---|
| smartdns-rs npm 转写 | 57,463 | 200 试点全验头 + 50 抽验 + 延迟复验 + git status 0 改动 |
| 其余 npm 三段 | 19,966 + 19,894 + 48,665 | rust 非受信验头全量 + JSON 抽查 |
| build_rewrite | 190 | 190/190 验头通过 |
| git_show | 99 + 735 | 验头 + git 对账 |
| trusted_relay | 408 + 9 + 84 | 验头 + 延迟复验 |

剩余 1,369 构成：
- 1,307 个为扫描窗口内新写出（WorkBuddy 会话进行中持续生成密文
  modify_backup，本会话不可追平；依赖每日 automation 兜底）
- 26 个旧密文 + 6 个锁持有

26 个旧密文重试后根因定位（22 个 Lint清理规则.md .d 系列备份件）：
- **诊断结论：TSD 中间损坏态，不可转写修复**。python（受信）读被 DLP
  Permission denied 拒绝，node 同样被拒；PowerShell/certutil（非受信）可读
  但读到的是密文（`%TSD-Header-###%` 头）——「磁盘密文 + 受信读被拒」
  双重死锁，文件自身明文已不可恢复
- 失败表象演化：上一轮"python read failed 15s"实为同一 DLP 拒绝
  （批量通道超时归类），本轮直接 PermissionError(13) 确认
- os.access W_OK=False（非只读属性，ACL 正常）→ DLP 写路径同样拦截，
  常规「python 预删 + 重写」通道不可用
- 文件名哈希是**路径哈希**（同哈希不同内容 = 同一目标的历史版本），
  非内容哈希——不能从孪生件盲恢复；但同目录存在可读 `.m` 变体 +
  git 历史含全部两个内容版本（c416133e 当前 2980B / d60d013a 旧 1576B）
- **处置决策：不修**。这批文件是 WorkBuddy 修改备份件（非工作文件），
  原文件 `rules/Lint清理规则.md` 工作区 + git 均为健康明文，备份件损坏
  无实际影响；强行解锁（如脱离 DLP 上下文的删写）风险大于收益

### v1.0.1 遗留项补完轮（2026-11-27，HANDOFF 交接后复查驱动）

逐项核对接手清单：plan 内两个未勾选项（TSD 中间损坏态独立分支、Everything
集成）均为已定论的「不做/保留文档流程」决策，P3 可选演进（USN/pip）分别已
降级 mtime 轮询 / 统一进 TrustedRelay 管线——无待开发功能项。复查发现
v1.0.0 审计整改存在完成度缺口，本轮补完：

- [x] **R1 补完：python_head16 超时失效 bug**——`read_to_string` 在超时循环
      之前执行，python 被 DLP 锁挂死时读侧永久阻塞（无 EOF），15s 超时永不
      触发（恰是 R1 要防的场景）。改为读线程并发排空 + try_wait 轮询，
      与 run_python_piped 同一纪律
- [x] **R3 补完：死代码清理 4 处残留**——b64_decode 的 `let table`/`let _`
      死变量、backup_same_failure 未用 `_path` 参数、scope.rs PKG_DIR_NAMES
      （#[allow(dead_code)] 占位）、scan.rs human_now 未用参数
- [x] **文档漂移修正**——README「Everything 加速 + USN Journal（P3）」段
      与实况不符（前者弃用、后者降级 mtime 轮询），改写为实况；architecture
      CLI 图补 repair-batch、walk.rs 说明改 process_read_dir 真剪枝
- [x] 仓库卫生：根目录 2 个过期报告 JSON 删除（1.2MB 错名 automation 报告
      + verify_report.json，均 gitignored，结论已沉淀记忆）
- 门禁：20 单测 + 4 E2E 全绿、clippy -D warnings 零警告、release 构建通过、
  真实样本回归（probe：rust 非受信/python 受信/L3 可用；detect：CONFIRMED-CIPHER
  退出 2）；版本 1.0.0 → 1.0.1

### v1.1.0 审计整改轮（2026-11-27，AUDIT-REPORT-2026-11-27 R1-R5 落地）

- [x] **R1 批量 git 正常态豁免**：repair_via_git 的 tracked & clean 判定抽为
      `tracked_and_clean` / `pub fn is_git_normal_state`；repair-batch 组装批次时
      对 classify=git_show 的目标先做豁免判定（剔除出批 + 计数），修复
      BatchResult.git_exempt 死字段；单文件 repair 退出码同步语义（GitNormalState
      不计失败，豁免=无需修复）。修因：批量通道对 git 正常态密文的无谓转写造成
      bak 无限累积（11-26 skills 1,651 bak 即此模式）
- [x] **R2 延迟复验只查修复成功件**：BatchResult.repaired_paths 记录修复件，
      复验抽样改用该清单——锁定/失败件头仍是密文，按批次顺序抽样会误报
      「疑似回加密」（11-27 09:59 批次报 5 个疑似回加密与此机制吻合）
- [x] **R3 DLP 重试语义文档对齐**：README 红线 #4 与 architecture §2.7 #6 的
      「重试 3 次」承诺改为实况（单次调用记录跳过，瞬时锁由外层重跑批次兜底）
- [x] **R4 修复管线 E2E**（tests/repair_e2e.rs，4 用例）：tracked & clean 豁免
      （零改写零备份）/ tracked & dirty 走 git show 真值修复（含备份产生）/
      untracked 降级中转后护栏拦截 / repair-batch 豁免+护栏复合。暂存目录选址
      三约束为本机实测：非 %TEMP%（DLP 拦 git 读）、非 target/（路径段触发
      BuildArtifact 分类走不到 git 通道）、用 .e2e-scratch/（gitignored）
- [x] **R5 文档杂项**：architecture §2.3 python 措辞对齐 stdin 契约、README
      watch 退出码行改「无优雅退出码」、batch_repair.py 标注 legacy、
      report.rs Verdict allow 加 schema 保留注释、magic.rs HeadKind 删 allow
      （暴露并删除从未构造的 Unknown variant）
- 新实测事实（E2E 构造过程发现）：**受信进程读非受信进程写出的 %TSD 头假件
  会被 DLP 拒（git add / python open 均 Permission denied）**——TSD 篡改防御；
  非受信读原样返回假密文字节。测试借此天然覆盖「验头护栏」与「锁定」路径
- 门禁：20 单测 + 8 E2E 全绿、clippy -D warnings 零警告、真实样本回归通过；
  版本 1.0.1 → 1.1.0（批量豁免为新行为，minor bump）

### v1.1.1 实测整改轮（2026-11-27，自动化任务手动全流程演练驱动）

- [x] **repair-batch 幂等过滤**：自动化实测（同报告二跑查失败明细）暴露批量
      通道对过期报告无谓重写已明文件——run 2 重写 2,993 件中约 2,950 为已明
      （每件再留一份 bak）。修复 = main.rs 构批时 rust 侧 `head_is_cipher`
      读头 16B 预检：无 %TSD 魔数即「已明文跳过」（计数并计入续修游标）；
      头读不出（锁定/权限）保守保留交批量分诊；confirmed-partial 不适用
      （其头部可能本就是明文）。v1.1.1 三跑实测：候选 3,021 → 已明文跳过
      2,987 / 本批 34（修复 6 + 锁定 28），对照 v1.1.0 二跑重写 2,993 件
- [x] **报告 meta 时间双修**：started/finished 恒同秒（都在报告构建时取
      human_now，起点从未真实记录）；format_unix 注释写 UTC+8 但从未加
      8 小时（UTC 值错标 +08:00）。修复 = 扫描起点取墙钟 unix_now +
      format_unix 补 8h，实测报告时间与本机时钟一致
- [x] **E2E +1**：repair_batch_skips_already_plaintext_targets（构造报告
      过期态：已明文件跳过不转写零 bak，密文假件留批走锁定/失败分诊）
- 门禁：20 单测 + 9 E2E 全绿、clippy -D warnings 零警告、真实样本回归
  通过；版本 1.1.0 → 1.1.1（行为增强 + bug 修复，patch bump）
- 附带产出：修复备份存量盘点 ~158K 个 / 1.7 GB（smartdns-rs 119,536 为
  P3 治理残留），清理待用户确认（明细见 .workbuddy/memory/2026-11-27.md）

### v1.2.1 失败/未知项复盘轮（2026-12-01，四天运行记录驱动）

> v1.2.0（bak-gc + 通道差异化备份，11-30 另一会话落地）详见 CHANGELOG
> 与 .workbuddy/memory/2026-11-30.md，此处不重复。

- [x] **复盘输入**：11-28~12-01 四天 03:30 日报 + 今日 daily_report.json
      逐项排查——「真实失败 2」连续四天同构成（db-wal 占用 + edge-sync.log
      format-verify 拒绝），「未知 38」逐日持平从未深查
- [x] **verify_json 支持 JSONL + BOM**：edge-sync.log 为 JSONL 形态日志，
      单文档 json.load 必报 Extra data → 每日误报。逐行解析全过即通过；
      BOM 容忍对齐 rust 验头
- [x] **backup_same_failure 复活**：bak 密文态被 rust 读头短路成 Skipped、
      python 永不执行 → 怪癖兜底恒 false（11-28 批次 34 件 JSONC 误报根因）。
      改 verify.rs::backup_format_also_fails——python 受信读（透明解密）
      + sqlite/JSON/JSONL 同套检查。实测 edge-sync.log 走此路径正确 Repaired
- [x] **共享冲突归 Locked**：rename/write 报 os error 32/33 → Locked
      而非 Failed，批量通道同步映射（db-wal 被占用不再虚增失败率）
- [x] **walk 跳过符号链接**：未知 38 中 22 个为 symlink（Verilator 断链
      .so 17 / home_rc 相对链 3 / 版本标记链 2）——产出循环 is_symlink()
      跳过+计数，summary 新增 symlinks_skipped。全盘实测：未知 38 → 16
      （余 Electron LOCK/Cookies 运行时锁件，已知常态），symlinks_skipped 29
- 门禁：35 = 25 单测（+2）+ 10 E2E（+1）全绿、clippy 零警告、真实样本
  回归通过；版本 1.2.0 → 1.2.1（均为缺陷修复，patch bump）

### v1.2.2 审计整改轮（2026-12-01，第三轮七维审计驱动）

- [x] **审计输入**：docs/AUDIT-REPORT-2026-12-01.md（commit def51ba 基线，
  前置文档梳理轮同步 README/architecture 至 v1.2.1 实况）——3 中 8 低，
  无功能错误级发现
- [x] **R1 verify 片段去重**：verify_json 与 backup_format_also_fails
      各自内嵌的 JSON 检查 python 逻辑（v1.2.1 引入双份逐字重复）提取为
      共用 json_check_py()，ok/fail 标签参数化，输出协议不变
- [x] **R2 watch 测试补齐**：scan_round 常驻入口此前零功能测试，+1 单测
      覆盖 mtime 过滤两边界（未来 checkpoint 全跳 / 过去 checkpoint 只
      密文命中）+ 只读轮无 bak 副作用
- [x] **R3 bak-gc CLI E2E**：tests/bak_gc_e2e.rs +1，覆盖退出码 0 /
      --report 计数落盘 / --dry-run 不删除 / 仍密文 bak 保留 / 原文件不动
- [x] **R4 杂项**：bak_gc python 兜底删除计数按 triage 时点归类
      safe/orphan（此前一律记 orphan，日报口径失真）；watch.rs「Ctrl-C
      优雅退出」错误注释、classify.rs 已弃用机制注释（tarball/RECORD
      重装、pwsh 落盘）、README plaintext 判定（--no-dual 仅验头）三处
      对齐实况；probe 分支抽 probe_cmd 统一 _cmd 风格
- 门禁：37 = 26 单测（+1）+ 11 E2E（+1）全绿——既有 35 断言零改动
  （R1 等价性由其背书）、clippy 零警告、真实样本回归通过；版本
  1.2.1 → 1.2.2（质量加固，patch bump）；cargo install 更新本机
  二进制，次日 automation 即用新计数口径
- [x] **R5 追加**（tag 后补齐，原列可选不排期）：verify SQLite
      integrity_check 分支单测——python 内存 serialize() 造库 + Rust
      落盘（避开 python 写 %TEMP% 被 DLP 拦），合法库过/截断库败，
      python 不可用时优雅跳过；38 = 27 单测 + 11 E2E 全绿。至此
      R1-R5 全闭环

### v1.3.0 force-export 轮（2026-12-09，用户反馈诊断驱动）

> 12-07 会话（仓库改 public / release 流程建立 / automation 断跑修复 /
> 系统 gitconfig 密文污染处置）详见 CHANGELOG 对应条目与
> .workbuddy/memory/2026-12-07.md，此处不重复。

- [x] **反馈输入**：用户报告 git 仓库内 tracked & clean 密文件被
      GitNormalState 豁免不写回，而其目标是**磁盘明文可读**（非受信
      进程——python/IDE——也要读）；python 当前非受信，relay 批量转写
      会再落盘为密文——两类需求（git 自读正常 vs 磁盘明文）在豁免
      逻辑上冲突，需要一个显式的「强制 Git 明文导出并写回」模式，
      保留备份，少量文件先验证不回加密
- [x] **根因定位**（diagnosing-bugs 纪律，红→绿）：repair.rs 豁免分支
      `if !force_export && tracked_and_clean(...)` 前置旗标；
      main.rs 批量预过滤 `if !force_export && git_show && is_git_normal_state`
      保留豁免件进批；python 门禁 force 态降级为提示不中止；游标口径
      纳入 already_plain。新用例先行验证红（旗标不存在 → CLI 拒绝），
      实现后转绿，既有 11 个 E2E 断言零改动（默认豁免语义保持）
- [x] **语义设计**：真值 = `git show HEAD:<rel>`（index 回退），不依赖
      python 受信态；rust 非受信直写 = 稳定明文；字节级幂等
      （磁盘已等于真值 → AlreadyPlain 跳过，不产生无谓 bak）；护栏
      不变（锁定跳过 / 验头拦截防 git 对象库污染 / 备份 Keep / 复验 /
      20s 延迟复验）
- [x] **实机验证**（orphan-pack-monitor，tracked & clean 密文 60 件取 2）：
      Cargo.toml（447B，经 v1.2.1 格式怪癖兜底——TOML 被 JSON 验证
      误拒、密文 bak 同败、正确判保真）与 .github/workflows/ci.yml
      （5,765B）均 Repaired；20s 延迟复验通过（无回加密）；git diff
      HEAD 零差异；bak 经 bak-gc 正确清为 deleted_safe
- [x] **环境差异披露**：反馈中 D:\work\litellm / D:\env\py3xx /
      桌面密文文档均不存在于本机（find 全盘核验），实机验证改用
      同类对象（tracked & clean 密文仓库）；桌面 report_only 件无真值
      来源不可凭空恢复——与用户判断一致
- 门禁：40 = 27 单测 + 13 E2E（repair_e2e +2）全绿、clippy 零警告、
  真实样本回归（detect CONFIRMED-CIPHER）通过；版本 1.2.2 → 1.3.0
  （新增行为模式，minor bump）
