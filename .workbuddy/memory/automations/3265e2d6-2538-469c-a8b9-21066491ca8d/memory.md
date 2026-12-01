# 自动任务执行记录：tsd-healer 全盘密文扫描

## 2026-11-27 03:30（首次运行）

- 扫描命令执行成功（退出码 2 为发现密文的正常返回），耗时 50.9s，扫描 362,902 文件。
- 结果：确认密文 3001（skills 仓库 ~1640 + .workbuddy 1348），明文 359,863，未知 38。
- 汇报已追加至 D:\workspace\skills\.workbuddy\memory\2026-11-27.md。
- 注意事项：
  - `--report` 参数含反斜杠时被剥离，实际落盘为 `D:\workspace\tsd-healer\workspacetsd-healerdaily_report.json`；后续建议用正斜杠路径。
  - findings 数组含全部非明文（confirmed-cipher + unknown），分组统计需按 verdict 字段过滤。
  - 临时脚本 D:\workspace\tsd-healer\parse_daily_report.py 可复用或删除。

## 2026-11-27 09:59（任务升级：扫描 + 自动修复）

- 手动执行 repair-batch --limit 5000：3,001 密文 → 修复 2,958 / 锁定 28 / 失败 15 / 疑似回加密 5。
- skills 仓库复验 0 密文（2,112 文件全明文），修复有效。
- 未修复项集中在 .workbuddy 会话活跃文件（edge-sync db-wal/-shm、modify_backup、tool-results），属已知常态。
- 定时任务 prompt 已更新：扫描 → 读 summary → confirmed_cipher>0 时自动 repair-batch --limit 5000 → 汇总写入 skills memory 当日文件。--report 统一用正斜杠路径。

## 2026-11-27 14:15（任务 prompt 变更，非运行记录）

- 用户确认后更新 WorkBuddy automation prompt（workbuddy.db automations 表，改前整行备份于 automation-backups/tsd-healer-prompt-change-20261127.json）：
  1. 汇报落点 `D:\workspace\skills\.workbuddy\memory\` → `D:\workspace\tsd-healer\.workbuddy\memory\`（tsd-healer 记忆已迁入本仓库，skills 侧只剩迁移指引）
  2. 与 v1.1.0 输出对齐：记录 git 正常态豁免计数（tracked & clean 密文自动豁免不修）；明确锁定/豁免不计失败
- 调度不变：每日 03:30，CWD D:\workspace\tsd-healer，状态 ACTIVE

## 2026-11-28 03:30

- 扫描 375,615 文件（65.4s）：密文 4,169 / 明文 371,408 / 未知 38。密文大头：.workbuddy/plugins 3,685（node_modules）+ skills 366 + binaries 79。
- repair-batch 一轮：修复 4,105 / 锁定 28 / 失败 36 / 豁免 0 / 回加密 0；重试确认 34 个"失败"实为已修复明文（format-verify 子进程误报），真实失败仅 2（edge-sync.db-wal + edge-sync.log，会话活跃常态）。
- 修复通道 TrustedRelay；延迟复验抽验 100 个无回加密。摘要已追加至 2026-11-28.md。
- 经验：首轮失败的 "format verify failed: json verify subprocess failed" 多为误报，重试即明文跳过；真实不可修项集中在 DLP 锁定的会话活跃文件。

## 2026-11-29 03:30

- 扫描 375,553 文件（52.5s）：密文 35 / 明文 375,480 / 未知 38，较前日 4,169 大幅回落。
- 密文全为会话活跃/日志常态文件：sessions modify_backup+tool-results 26、edge-sync 日志/db-wal 4、weixinpay 日志 2、device-transfer 1、ai-ide-daily-checkin 2。
- repair-batch（一轮 + 重试确认）：修复 3 / 锁定 28 / 真实失败 2（edge-sync.db-wal 占用 + DLP 锁定）/ 豁免 0 / 回加密 0；重试轮 5 个已明文跳过（2 个 format-verify 误报）。延迟复验 3 件无回加密。
- 摘要已追加至 2026-11-29.md。整体趋势健康：可修密文已基本清零，残余为锁定常态。

## 2026-11-30 03:30

- 扫描 375,545 文件（41.8s）：密文 35 / 明文 375,472 / 未知 38，与 11-29 持平，全部为会话活跃常态文件（sessions modify_backup+tool-results 26、edge-sync 4、weixinpay 2、ai-ide-daily-checkin 2、device-transfer 1）。
- repair-batch（一轮 + 重试确认）：修复 3 / 锁定 28 / 真实失败 2（edge-sync-mapping-v4.db-wal 被占用 + 11-29 edge-sync.log）/ 豁免 0 / 回加密 0；首轮 4 个失败中 2 个为 format-verify 误报，重试已明文跳过。延迟复验 3 件无回加密。
- 摘要已追加至 2026-11-30.md。连续两日密文稳定在 35 左右的可修清零状态，属健康基线。

## 2026-12-01 03:30

- 扫描 379,770 文件（57.6s）：密文 52 / 明文 379,680 / 未知 38。密文分布：.workbuddy 36、TokenTracker 12、ai-ide-daily-checkin 2 等。
- repair-batch（一轮 + 重试确认）：修复 6 / 锁定 28 / 真实失败 2（edge-sync-mapping-v4.db-wal 被占用 + 11-30 edge-sync.log format-verify 拒绝，复验密文头确认未修）/ git 豁免 14（tracked & clean 正常态）/ 回加密 0；重试轮 8 个已明文跳过（含 2 个 format-verify 误报，与 11-28 经验一致）。延迟复验抽验 6 件无回加密。
- bak-gc：总 26 → 删-已明文 2 / 删-orphan 22 / 保留-仍密文 2（11-30 edge-sync.log 失败残留 bak）/ 失败 0。
- 失败率 3.8% < 10%、回加密 0、bak-gc 失败 0，无异常信号，跳过 AI 协助检查（当日非周日）。摘要已追加至 2026-12-01.md。
