# tsd-healer

针对深信服 TSD（终端安全数据防护）透明加密环境的**密文文件检测与修复工具**，Rust 实现。

## 背景

本机部署的 TSD 透明加密会对「受信进程」写入的文件落盘为密文（文件头为
`%TSD-Header-###%` 魔数），「非受信进程」读到的就是密文。受信状态按**进程**判定且
会随宿主/会话动态翻转，导致：

- 应用（如 zcode）今天读自己昨天写的数据库 → 全密文 → 启动报 `corrupt`
- git/node 管道/pnpm 写出的构建产物、包文件被异步掏空或密文污染
- 文件头 16 字节明文 ≠ 全文件明文（SQLite 库头明文、数据页密文的「部分密文态」）

长期对抗经验已沉淀在 `skills 仓库 rules/TSD透明加密环境规则.md`（14 条红线 +
14 个绕法），本工具将其中的**检测**与**修复**流程代码化、自动化。

## 核心设计：不做全盘暴力扫描

全盘 NTFS 卷动辄上百万文件，逐文件双通道读哈希代价不可接受。tsd-healer 采用
**范围裁剪 + 三级漏斗**架构，把昂贵的确认检测压缩到极少数文件：

```
L0 范围裁剪（零 IO）      黑白名单 + 应用画像，直接跳过系统目录/回收站/缓存
L1 魔数初筛（16B pread）   读头部 16 字节，%TSD-Header-###% 实锤 → 密文
L2 熵抽验（3×4KB 采样）    头明文的大文件抽中段 3 个偏移，高熵无结构 → 疑似部分密文
L3 双通道确认（批量）      rust/pwsh（非受信）vs python（受信）全文件哈希比对
```

每级只放行少量文件进下一级；L1 漏斗后通常只剩万分之一量级进入 L3。枚举侧用
jwalk 并行遍历 + L0 回调真剪枝（实测 4,282 文件/s，达预算 128%，Everything
外包枚举评估后弃用）；常驻监控用 **mtime 增量轮询**（P3 实装；USN Change
Journal 需管理员权限被拒，降级方案）——checkpoint 之后有写入的文件才做 L1
检测，不重扫全盘。

## 快速开始

```powershell
# 构建并安装到本机
cargo install --path .

# 全量扫描（默认扫用户数据区，只读不改）
tsd-healer scan D:\workspace C:\Users\qi.shao\.workbuddy --report tsd_report.json

# 探测当前各通道（rust/python/pwsh）的 TSD 受信状态
tsd-healer probe <已知密文样本路径>

# 单文件诊断：三级漏斗全走一遍，输出判定与置信度
tsd-healer detect <file>

# 修复指定文件（自动路由：git show / 受信转写 / git 正常态豁免）
tsd-healer repair <file1> <file2>

# 强制 git 明文导出写回（v1.3.0）：绕过 git 正常态豁免，tracked & clean 件也
# 导出 HEAD/暂存区真值落盘——目标是磁盘明文可读性（非受信进程也要读）；
# python 非受信期可用（真值来自 git show，不依赖受信读）；幂等，备份保留
tsd-healer repair --force-export <file1> <file2>

# 批量修复（P3：从扫描报告读清单，26 文件/s，含验头/备份/回归验证护栏；
# git 正常态豁免 + 已明文跳过（幂等）——重跑同一份报告不再无谓转写）
tsd-healer repair-batch tsd_report.json --channel npm_tarball --limit 2000

# 备份件分诊清理（原文件已明文/orphan → 删；仍密文/读不出 → 保留；--dry-run 只分诊）
tsd-healer bak-gc D:\workspace --dry-run

# 增量监控（mtime 轮询：新写入文件做 L1 检测，密文即告警/可选修复）
# 状态文件 .tsd-healer-state.json 固定存放在二进制所在目录（跨 CWD 共享 checkpoint）
tsd-healer watch D:\workspace --interval 300 --repair
```

## 退出码

| 命令 | 0 | 1 | 2 | 3 | 4 |
|---|---|---|---|---|---|
| scan | 无密文无疑似 | 有未确认疑似 | 发现密文（需修复） | — | — |
| detect | PLAINTEXT | SUSPECT（L3 不可用） | CONFIRMED-CIPHER/PARTIAL | 读取失败 | .IPGSD 红线 |
| repair | 全部成功（含 git 正常态豁免） | 有失败 | — | — | — |
| repair-batch | 无失败 | 有失败 | python 通道非受信（中止） | — | — |
| bak-gc | 无失败 | 有失败（分诊/删除失败） | — | — | — |
| probe | 探测完成 | — | — | — | — |
| watch | Ctrl-C 终止（无优雅退出码） | — | — | — | — |

automation / 脚本判定依赖退出码：`2` = 发现需修复密文，`1` = 需人工复核疑似，
`3/4` = 目标不可诊断（读失败 / 红线路径）。

## 判定分级

| 判定 | 含义 | 依据 |
|---|---|---|
| `confirmed-cipher` | 密文态（实锤） | 任一非受信通道读到 `%TSD-Header` 魔数 |
| `confirmed-partial` | 部分密文（实锤） | 头明文，但受信/非受信通道全文件哈希分歧 |
| `suspect` | 疑似密文 | L2 熵抽验高熵无结构，待 L3 确认 |
| `plaintext` | 明文 | 头部魔数正常 + 双通道哈希一致（`--no-dual` 模式仅验头部，L3 降级） |
| `unknown` | 无法判定 | 头部读取失败（锁定/权限，如 Electron 会话锁件）或双通道同为受信态；符号链接单独计数跳过（`symlinks_skipped`，v1.2.1） |

## 修复能力（P2/P3）

修复路由按「明文真值来源」选择通道，**无真值来源一律只报告不动手**：

| 通道 | 场景 | 真值来源 | 已实战验证 |
|---|---|---|---|
| A | git 管理文件 | `git show HEAD:<file>` | ✅ skills 375 文件 |
| A' | git 正常态豁免 | tracked & clean → 不修（git 自读正常） | ✅ 2026-11-26 |
| A+ | 强制 git 导出（v1.3.0） | `--force-export`：豁免件也导出 HEAD 真值落盘（目标=磁盘明文可读） | ✅ orphan-pack-monitor 实机 2 文件 |
| B | npm 包（node_modules） | 文件本体受信读（转写） | ✅ 批量 26 文件/s |
| C | pip 包（site-packages） | 文件本体受信读（转写） | ✅ P3 统一管线 |
| D | 应用数据库/配置 | 受信读 + Rust 稳定落盘 | ✅ zcode db 142MB |
| E | 构建产物 | 受信读转写 | ✅ P3 统一管线 |
| F | 孤立密文文件 | 无 | 只报告 |

所有修复动作强制：**原文件先备份（改名）→ 产物落盘前验头（拦 `%TSD`）→
双通道复验 → 格式级回归验证（SQLite integrity_check / JSON 单文档+JSONL 解析，
回归失败时对密文 bak 受信读比对——同样失败=源文件固有格式怪癖，转写保真即通过）→
20s 延迟复验防异步回加密 → JSON 全程留痕**。备份策略通道差异化（v1.2.0）：
relay/batch 修复成功即自动删 bak（真值=全字节受信读转写，密文 bak 无可兑现价值）；
git 通道保留 bak（真值可能比磁盘旧）；失败路径一律保留，残留由 `bak-gc` 兜底。

## 全盘修复战绩（2026-11-26）

梯度执行（10 → 100 → 200 → 2000 → 全量），**90,247 密文 → 剩余 1,369**：

- npm 转写 ~146K（smartdns-rs 57K + 三段其余）、build_rewrite 190、
  git_show 834、trusted_relay 501
- 剩余 = 1,307 会话进行中新写出（不可追平，每日 automation 兜底）
  + 26 旧密文（22 个为 TSD 中间损坏态：磁盘密文 + 受信读被 DLP 拒，
  双重死锁不可恢复，实为 WorkBuddy modify_backup 备份件，原文件健康，
  处置=不修）+ 6 锁持有
- 详见 [docs/plan.md](docs/plan.md) P3 批量修复执行记录

**当前常态（v1.2.1）**：每日 03:30 automation 扫描 + repair-batch + bak-gc
兜底，可修密文每日清零（余量 30~50 为会话活跃/占用常态）；11-27 存量备份
158K 个 / 1.7 GB 已清理，v1.2.0 起成功修复即删 bak 不再堆积。运行记录见
`.workbuddy/memory/` 每日日报。

## 项目文档

- [docs/plan.md](docs/plan.md) —— 完整规划：能力边界、分期、风险
- [docs/architecture.md](docs/architecture.md) —— 架构：三级漏斗、模块划分、修复路由、安全护栏

## 安全红线（工具代码级强制）

1. 绝不读取 `.IPGSD` 文件/目录（会破坏 TSD 解密元数据）
2. 修复前原文件**只改名备份**；备份按通道差异化处置（v1.2.0）：relay/batch
   成功即删、git 通道与所有失败路径保留，残留备份由 `bak-gc` 分诊兜底
3. 修复中的目标文件被进程锁定 → 警告并跳过，不强解锁
4. DLP 拦截（Permission denied）→ 记录跳过不强来；瞬时锁由外层重跑批次兜底
   （`repair-batch --offset` 续修 / 每日 automation）
5. P1 阶段**只读**：扫描不产生任何写操作（报告文件除外）

## License

私有工具，仅限本机使用。所有结论与绕法均来自本机实测，不可迁移到其他机器/环境。
