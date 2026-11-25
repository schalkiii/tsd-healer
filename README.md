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

每级只放行少量文件进下一级；L1 漏斗后通常只剩万分之一量级进入 L3。另提供
**Everything（es.exe）加速**与 **USN Journal 增量模式**（P3）两条取巧路径：
前者把全盘文件枚举外包给已建好的 NTFS 索引（毫秒级），后者只追踪变更文件，
常驻监控不重扫。

## 快速开始

```powershell
# 构建并安装到本机
cargo install --path .

# 全量扫描（默认扫用户数据区，只读不改）
tsd-healer scan --paths D:\workspace C:\Users\qi.shao\.zcode

# 只看结论
tsd-healer scan --paths D:\workspace --report tsd_report.json

# 探测当前各通道（rust/python/pwsh）的 TSD 受信状态
tsd-healer probe --sample <已知密文样本路径>

# 单文件诊断：三级漏斗全走一遍，输出判定与置信度
tsd-healer detect <file>
```

## 判定分级

| 判定 | 含义 | 依据 |
|---|---|---|
| `confirmed-cipher` | 密文态（实锤） | 任一非受信通道读到 `%TSD-Header` 魔数 |
| `confirmed-partial` | 部分密文（实锤） | 头明文，但受信/非受信通道全文件哈希分歧 |
| `suspect` | 疑似密文 | L2 熵抽验高熵无结构，待 L3 确认 |
| `plaintext` | 明文 | 双通道哈希一致 + 头部魔数正常 |
| `unknown` | 无法判定 | 探测样本缺失或全部通道同为受信态 |

## 修复能力（P2 起，P1 只检测）

修复路由按「明文真值来源」选择通道，**无真值来源一律只报告不动手**：

| 通道 | 场景 | 真值来源 | 已实战验证 |
|---|---|---|---|
| A | git 管理文件 | `git show HEAD:<file>` | ✅ smartdns 40+ 文件 |
| B | npm 包（node_modules） | registry tarball + lockfile sha512 | ✅ dsh 3102 文件 |
| C | pip 包（site-packages） | dist-info RECORD 哈希 | 规划中 |
| D | 应用数据库/配置 | 受信读明文 + pwsh 稳定落盘 | ✅ zcode db.sqlite 142MB |
| E | 构建产物 | node 管道转写 / CI 重建 | ✅ checkin stdout 中转 |
| F | 孤立密文文件 | 无 | 只报告 |

所有修复动作强制：**原文件先备份（改名不删除）→ 产物落盘前验头（拦 `%TSD`）→
双通道复验 → 20s 延迟复验防异步回加密 → JSON 全程留痕**。

## 项目文档

- [docs/plan.md](docs/plan.md) —— 完整规划：能力边界、分期、风险
- [docs/architecture.md](docs/architecture.md) —— 架构：三级漏斗、模块划分、修复路由、安全护栏

## 安全红线（工具代码级强制）

1. 绝不读取 `.IPGSD` 文件/目录（会破坏 TSD 解密元数据）
2. 修复前原文件**只改名备份，永不删除**
3. 修复中的目标文件被进程锁定 → 警告并跳过，不强解锁
4. DLP 拦截（Permission denied）→ 重试 3 次，仍失败则记录跳过
5. P1 阶段**只读**：扫描不产生任何写操作（报告文件除外）

## License

私有工具，仅限本机使用。所有结论与绕法均来自本机实测，不可迁移到其他机器/环境。
