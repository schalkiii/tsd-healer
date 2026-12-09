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

## 2026-12-02 03:30

- 扫描 381,745 文件（68.1s）：密文 52 / 明文 381,676 / 未知 17。密文分布：.workbuddy 35（会话活跃常态）、TokenTracker 14、ai-ide-daily-checkin 2、dot_product_pipeline 1。
- repair-batch：修复 8 / 锁定 30 / 失败 0 / git 豁免 14 / 回加密 0；延迟复验 8 件通过。
- bak-gc：总 2 → 删-已明文 2 / 失败 0。
- 无异常信号（失败 0 / 回加密 0 / bak-gc 失败 0，非周日），跳过 AI 协助检查。摘要已追加至 2026-12-02.md。
- 备注：TokenTracker 出现 14 个密文（dashboard/src/test 等，多为 git 外文件），已全部修复或豁免，后续关注是否复发。

## 2026-12-03 03:30

- 扫描 381,234 文件（53.8s）：密文 52 / 明文 381,165 / 未知 17，与 12-02 持平。分布：.workbuddy sessions 26、TokenTracker 14（连续两日复发）、weixinpay 日志 4、ai-ide-daily-checkin 2、其余各 1。
- repair-batch：修复 8 / 锁定 30 / 失败 0 / git 豁免 14 / 回加密 0；延迟复验 8 件通过。锁定项均为会话活跃常态（DLP denied + db-wal/shm 占用）。
- bak-gc：总 0（修复自动删 bak 生效，无残余）。
- 无异常信号，跳过 AI 协助检查。摘要已追加至 2026-12-03.md。
- 经验：JSON 报告 verdict 字段值为小写 `confirmed-cipher`（非扫描 stdout 显示的 CamelCase），分组脚本按此过滤；分组脚本留存于 D:\workspace\tsd-healer\tools\group_daily_report.py 可复用（2026-12-07 由仓库根目录移入 tools/）。

## 2026-12-04 03:30

- 扫描 381,441 文件（54.8s）：密文 237 / 明文 381,188 / 未知 16，较 12-03 的 52 上升，新增两个热点：.workbuddy/binaries node cli-connector-cache 81、orphan-pack-monitor 63（首次出现）。
- repair-batch：修复 133 / 锁定 30（会话活跃常态）/ 失败 0 / git 豁免 74 / 回加密 0；延迟复验 100 件通过。
- bak-gc：总 0，无残余。
- 无异常信号（失败 0 / 回加密 0 / bak-gc 失败 0，非周日），跳过 AI 协助检查。摘要已追加至 2026-12-04.md。
- 关注：TokenTracker 14 密文连续三日出现；cli-connector-cache 与 orphan-pack-monitor 为新热点，后续观察复发情况。

## 2026-12-05 ~ 12-07 运行中断（维护者备注，12-07 排查）

- 三日 03:30 均准时启动但卡死于运行时启动阶段，90 分钟超时被杀
  （reason_code=interrupted），未执行任何扫描命令、未产出日报——
  非任务 prompt 或 tsd-healer 的问题。
- 根因：WorkBuddy 插件 weixinpay 的 MCP 服务器初始化超时
  （MCP error -32001 Request timed out），运行时陷入 startup 循环
  （单次运行 1600+ 条 Startup 事件）。
- 处置：WorkBuddy 设置中停用微信支付插件或重启/升级 WorkBuddy 后观察。
  恢复后首个正常日报请补记本段中断区间（12-05~12-07 无数据），
  并重点核查 12-04 两个新热点（cli-connector-cache / orphan-pack-monitor）
  在中断三日期间的密文堆积情况。

## 2026-12-08 16:44（恢复后首个运行，补记中断区间）

- 扫描 363,716 文件（62.3s）：密文 112 / 明文 363,588 / 未知 16，较 12-04 的 237 回落，中断三日期间无密文堆积。
- 密文分组：orphan-pack-monitor 60、.workbuddy sessions 30、TokenTracker 14、ai-ide-daily-checkin 2、edge-sync 4。
- repair-batch：修复 8 / 锁定 30 / 失败 0 / git 豁免 74 / 回加密 0；延迟复验 8 件通过。
- bak-gc：总 0，无残余。
- 中断期热点核查：cli-connector-cache 81→0 未复发；orphan-pack-monitor 63→60，git status 仅 3 个 unclean，主体为 tracked & clean 豁免常态；TokenTracker 14 连续第 5 日但已进修复/豁免通道。
- 无异常信号（失败 0 / 回加密 0 / bak-gc 失败 0，非周日），跳过 AI 协助检查。摘要已追加至 2026-12-08.md。
- 经验：unknown ~16 为稳定基线，全部是 .workbuddy\app\session\ 下被运行中宿主独占锁定的 Chromium 运行时文件（leveldb/Session Storage LOCK ×12、webview 分区 Cookies SQLite ×4、Cookies-journal ×1），head_read_failed 读不进内容无法判定。属主为宿主 App 自身（Electron 同 node 受信态），登录态/连接器正常说明 App 可读；运行期锁死不可修，重启 App 自动重建，无需排查（2026-12-08 用户问询后归档结论）。

## 2026-12-09 03:30

- 扫描 363,803 文件（47.2s）：密文 105 / 明文 363,682 / 未知 16，与 12-08 基本持平。
- 密文分组：orphan-pack-monitor 60（git 豁免常态）、.workbuddy workspace/sessions 26（锁定常态）、TokenTracker 14（git 豁免）、零星 5（device-transfer 1、edge-sync 3、projects 1）。
- repair-batch：修复 1 / 锁定 30 / 失败 0 / git 豁免 74 / 回加密 0；延迟复验 1 件通过。
- bak-gc：总 0，无残余。
- 无异常信号（失败 0 / 回加密 0 / bak-gc 失败 0，周三非周日），跳过 AI 协助检查。摘要已追加至 2026-12-09.md。
- 备注：TokenTracker 14 密文连续第 6 日出现，均进 git 豁免通道；orphan-pack-monitor 60 维持豁免常态。
