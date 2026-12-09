# tsd-healer 架构设计

## 一、总体架构：范围裁剪 + 三级漏斗

```
┌────────────────────────────────────────────────────────────┐
│                        CLI (clap)                           │
│  scan / detect / probe / repair / watch / repair-batch      │
│  bak-gc（备份件分诊清理，v1.2.0）                           │
├────────────────────────────────────────────────────────────┤
│  L0 范围裁剪      ScopeFilter                              │
│  （零 IO）        黑白名单 + 应用画像 + .IPGSD 红线过滤      │
├────────────────────────────────────────────────────────────┤
│  L1 魔数初筛      MagicProbe          ── 16B pread          │
│  （便宜，并行）   %TSD-Header-###% 实锤 → confirmed-cipher  │
├────────────────────────────────────────────────────────────┤
│  L2 熵抽验        EntropySampler       ── 3×4KB 采样读      │
│  （中成本）       头明文的大文件抽中段，高熵无结构 → suspect │
├────────────────────────────────────────────────────────────┤
│  L3 双通道确认    DualChannelVerify    ── 全文件哈希比对     │
│  （贵，批量）     rust读 vs python受信读 → confirmed-partial │
├────────────────────────────────────────────────────────────┤
│  分类器          Classifier                                  │
│                  git文件/包资产/应用数据/构建产物/孤立 → 通道 │
├────────────────────────────────────────────────────────────┤
│  报告            Reporter（JSON + 控制台摘要）               │
└────────────────────────────────────────────────────────────┘
```

**漏斗数据流**（以 D:\workspace 10 万文件为例）：

```
100,000 文件
  └─ L0 裁剪后 ~80,000（排除 .git 对象、缓存）
      └─ L1 命中魔数 ~50（密文实锤，直接出结果）
      └─ L1 头明文的大文件 ~2,000 进入 L2
          └─ L2 高熵可疑 ~100 进入 L3
              └─ L3 哈希分歧 < 20 → confirmed-partial
```

## 二、关键设计决策

### 2.1 为什么 L1 用 pread(16B) 而不是整文件读

TSD 魔数固定在文件头 16 字节（`%TSD-Header-###%`）。16B 预读是页缓存友好的
最小 IO 单元，10 万文件也只产生 10 万次 4KB 以内的读，rayon 并行下秒级完成。

### 2.2 为什么需要 L2（头明文≠全文件明文）

2026-11-25 zcode 事件实测：db.sqlite 头部是正常 `SQLite format 3` 明文，数据页
全密文。L1 会漏掉这类「部分密文态」。L2 对**头部正常的大文件**（>64KB 的
sqlite/db/json/log 类）抽样段 3 个偏移（25%/50%/75%）各 4KB：

- 计算 Shannon 熵 + 结构特征（可打印字符比、零字节比）
- 熵 > 7.2/byte 且可打印比 < 5% 且已知明文魔数不匹配 → `suspect`
- **suspect 不是结论**，必须 L3 确认，避免对压缩文件/媒体文件误报

### 2.3 L3 双通道：为什么以及怎么做

「部分密文」的唯一实锤判据：**同一文件，受信进程与非受信进程读到的字节不同**。

- 通道 A（非受信，几乎总是）：Rust 自身读全文件 → SHA-256
- 通道 B（受信，需探测）：python 子进程读全文件 → SHA-256（stdin 传路径 +
  超时强杀，stdout 回传）
- 哈希一致 → `plaintext`；分歧 → `confirmed-partial`
- **批量优化**：一次 python 子进程对多个文件连续哈希（stdin 传清单，stdout 逐行
  回 `path\tsha256`），摊薄进程启动开销

**通道受信状态自探测（probe 三步法，运行时动态执行）**：
1. 取已知密文样本（如 zcode 密文备份件）
2. Rust 读其头部：`%TSD` → Rust 当前非受信（正常态，可当通道 A）
3. python 读其头部：明文魔数 → python 当前受信（可当通道 B）
   - 若 python 也读到 `%TSD` → python 也非受信 → 本轮无法做 L3，报 unknown
4. 反向用已知明文样本验证无「读篡改」
探测结果写入报告头部，L3 开始前必须探测成功，否则降级跳过 L3。

### 2.4 python 调用契约（跨进程边界）

```text
tsd-healer 启动 python 子进程：
  stdin : 每行一个绝对路径
  stdout: 每行 "OK\t<path>\t<sha256-hex>" 或 "ERR\t<path>\t<reason>"
```

python 脚本内嵌在 Rust 二进制（`include_str!`），运行时落到临时目录执行，
避免依赖外部脚本文件（脚本本身可能被 TSD 毒化——闭环保真）。

### 2.5 并行模型

- L0/L1/L2：`rayon` 数据并行，work-stealing，IO 与 CPU 天然混合负载
- L3：文件级并行，但 python 子进程**单实例串行喂清单**（避免并发 python
  各自探测受信态的竞态——受信状态是进程属性，串行单进程语义最可控）
- 跨级流水：L1 命中的密文实锤文件直接收结果，不阻塞漏斗推进

### 2.6 修复路由（P2/P3 实装）

```
文件判定为密文
  ├─ 在 git 仓库且被 track ──────────→ 通道 A：git show 真值
  │    └─ tracked & clean → git 正常态豁免（不修，git 自读透明）
  │    │    └─ --force-export（v1.3.0）绕过豁免：目标从「git 自读正常」
  │    │       切换为「磁盘明文可读」（非受信进程也要读），真值照常导出；
  │    │       字节级幂等（磁盘已等于真值则跳过），不依赖 python 受信态
  │    └─ git 无真值（untracked）→ 降级受信读中转
  ├─ 路径含 node_modules/<pkg>/ ────→ 通道 B：受信读转写
  ├─ 路径含 site-packages/<pkg>/ ───→ 通道 C：受信读转写
  ├─ 应用数据目录（.zcode 等）+ 数据库/配置扩展名 → 通道 D：受信读转写
  ├─ 构建产物目录（out/dist/.next）─→ 通道 E：受信读转写
  └─ 其余 ────────────────────────→ 通道 F：只报告
```

> P3 统一决策（2026-11-26 实战定稿）：B/C/E 三类真值同源——磁盘密文本体经
> 受信读即为明文真值，统一走 TrustedRelay 转写管线（tarball/RECORD 重装法
> 成本高且会覆盖本地 patch，已弃用）。

通道 D 修复管线（2026-11-25 zcode db 实战验证；P3 起全部通道统一此管线）：

```
进程/锁检查 → python 受信读明文（stdin 传路径防注入 + 超时强杀）
→ 内存中验头（拦 %TSD → 拒绝动手）→ 原文件改名 .tsd-healer-bak-<ts>
→ Rust 直写（非受信直写 = 稳定明文，2026-11-25 探测结论，取代早期 pwsh 方案）
→ 复验头 → 格式级回归（SQLite integrity_check / JSON 单文档+JSONL / pyc magic）
   └─ 回归失败时对密文 bak 经 python 受信读做同套检查：同样失败 = 源文件
      固有格式怪癖（如 JSONC trailing comma），转写保真即通过（v1.2.1）
→ rename/write 共享冲突（os error 32/33）归锁定不计失败（v1.2.1）
→ 20s 延迟复验（防异步回加密）→ 报告
```

### 2.7 安全护栏（代码级强制，不可绕过）

| # | 护栏 | 实现位置 |
|---|---|---|
| 1 | `.IPGSD` 路径硬过滤，永不读 | ScopeFilter + 单测 |
| 2 | P1 全程只读（唯一写操作=报告文件） | scan 命令代码路径 |
| 3 | 修复前原文件只改名备份；通道差异化 bak 策略（v1.2.0）：relay/batch 成功即删（真值=全字节受信读转写，密文 bak 无可兑现价值），git 通道保留（真值可能比磁盘旧） | repair 通道公共前置 + BackupPolicy |
| 4 | 产物落盘前验头 | 通道 D 管线硬编码 |
| 5 | 锁定文件跳过不强解锁；rename/write 共享冲突（os error 32/33）归锁定不计失败（v1.2.1） | 修复前置检查 + write_with_backup 错误分类 |
| 6 | DLP 拒绝 → 记录跳过 | 重试由外层批次重跑承担（`--offset` 续修 / 每日 automation） |
| 7 | 全事件 JSON 留痕 | Reporter |

## 三、模块划分（P1-P3 全量）

```
src/
├── main.rs        CLI 入口（clap）：scan/detect/probe/repair/watch/repair-batch
├── scope.rs       L0 范围裁剪：黑白名单、应用画像、.IPGSD 红线
├── magic.rs       L1 魔数探测：16B pread + %TSD-Header 判定
├── entropy.rs     L2 熵抽验：3×4KB 采样 + Shannon 熵 + 结构特征
├── dual.rs        L3 双通道确认：python 契约 + 哈希比对 + 三步探测
├── classify.rs    分类器：修复通道预判（A-F）
├── repair.rs      修复器：git show / 受信读转写 / 批量转写（P2/P3）+ BackupPolicy
├── verify.rs      修复后格式级回归验证（P3）+ 密文 bak 受信读怪癖比对（v1.2.1）
├── watch.rs       mtime 增量监控 + checkpoint 状态（P3）
├── bak_gc.rs      备份件分诊清理：已明文/orphan 删，仍密文/读不出保留；python 兜底 DLP 拦截（v1.2.0）
├── report.rs      JSON 报告 + 控制台摘要
├── walk.rs        目录遍历（jwalk 并行 + process_read_dir 真剪枝 + 符号链接跳过 v1.2.1）
└── dual_hash.py   内嵌 python 哈希脚本（include_str! 落临时目录执行）
```

依赖策略：运行时依赖压缩到 `clap / jwalk / rayon / sha2 / serde+serde_json`，
全部纯 Rust 无 C 依赖，`cargo install --path .` 一步到位。

## 四、数据结构（报告 schema 摘要）

```jsonc
{
  "meta": { "started": "...", "finished": "...", "duration_secs": 12.3,
            "channel_probe": { "rust_trusted": false, "python_trusted": true } },
  "summary": { "scanned": 380996, "skipped_scope": 23712, "symlinks_skipped": 29,
               "forbidden_skipped": 2, "read_errors": 16,
               "confirmed_cipher": 49, "confirmed_partial": 0,
               "suspect": 0, "plaintext": 380931, "unknown": 16 },
  "findings": [
    { "path": "...", "verdict": "confirmed-cipher", "size": 142331392,
      "classify": { "channel": "D", "reason": "app-data/.zcode sqlite" },
      "evidence": { "magic_offset0": "%TSD-Header-###%" } }
  ]
}
```

## 五、性能与正确性验收

- 正确性：阳性样本（zcode 密文备份件）判 `confirmed-cipher`；阴性样本（修复后
  明文 db.sqlite）判 `plaintext`；`.IPGSD` 路径不出现在任何扫描结果
- 性能：见 plan.md §3.3 预算表，P1 交付时附实测数据
