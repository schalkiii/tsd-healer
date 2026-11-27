#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""tsd-healer 批量修复驱动（TSD 安全版）。

.. deprecated:: legacy
   已被 `tsd-healer repair-batch` 子命令取代（50~100 倍吞吐：批量受信读 +
   rust 批量写入），本脚本仅作单文件模式驱动保留（0.27 文件/s）。

为什么需要这个驱动：
  清单文件本身可能被 TSD 加密（bash/cat 非受信读出乱码 → 修复命令拿到
  垃圾路径全部失败）。本脚本用 python 受信读清单（或直接从 JSON 报告
  提取），全程内存中转，逐行调用 tsd-healer.exe repair。

用法：
  python tools/batch_repair.py --report perf_report_v2.json --channel trusted_relay --limit 100
  python tools/batch_repair.py --list batch.txt --limit 100

梯度护栏：--limit 控制本批数量；每批结束输出 修复/豁免/失败 统计；
失败文件自动记录到 failed_*.txt 供人工检查。
"""
import argparse
import glob
import json
import os
import subprocess
import sys

EXE = os.path.join(os.path.dirname(__file__), "..", "target", "release", "tsd-healer.exe")


def load_from_report(report_path, channel=None, repo_filter=None):
    """从扫描报告提取密文清单（python 受信读报告——报告由 rust 写出，明文）。"""
    with open(report_path, "rb") as f:
        r = json.loads(f.read())
    out = []
    for fi in r["findings"]:
        if fi["verdict"] not in ("confirmed-cipher", "confirmed-partial"):
            continue
        ch = (fi.get("classify") or {}).get("channel")
        if channel and ch != channel:
            continue
        p = fi["path"].replace("/", os.sep).replace(os.sep * 2, os.sep)
        if repo_filter and repo_filter not in p:
            continue
        out.append(p)
    return out


def load_from_list(list_path):
    """受信读清单文件（python 视角），兼容 TSD 密文态。"""
    with open(list_path, "rb") as f:
        data = f.read()
    return [l.strip().replace("/", os.sep) for l in data.decode("utf-8", "replace").splitlines() if l.strip()]


def main():
    ap = argparse.ArgumentParser()
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--report")
    g.add_argument("--list")
    ap.add_argument("--channel", help="只修该通道（trusted_relay/npm_tarball/...）")
    ap.add_argument("--repo", help="路径包含该子串才修")
    ap.add_argument("--limit", type=int, default=10)
    ap.add_argument("--offset", type=int, default=0, help="跳过前 N 个（分批续修）")
    args = ap.parse_args()

    if args.report:
        paths = load_from_report(args.report, args.channel, args.repo)
    else:
        paths = load_from_list(args.list)

    # 排除已修复（文件头明文）与备份件
    exe = os.path.abspath(EXE)
    targets = []
    for p in paths:
        if ".tsd-healer-bak-" in os.path.basename(p):
            continue
        targets.append(p)
    targets = targets[args.offset:]
    batch = targets[: args.limit]
    print(f"候选 {len(targets)}（offset {args.offset}），本批 {len(batch)}")

    ok, exempt, failed, locked = 0, 0, 0, 0
    fail_log = []
    for p in batch:
        r = subprocess.run([exe, "repair", p, "--no-delay-check"], capture_output=True, text=True)
        out = r.stdout + r.stderr
        if "Repaired" in out:
            ok += 1
        elif "GitNormalState" in out:
            exempt += 1
        elif "Locked" in out:
            locked += 1
            fail_log.append(p)
        else:
            failed += 1
            fail_log.append(p)
            print("  FAIL:", p[:100])
            for line in out.splitlines():
                if "结果" in line or "detail" in line:
                    print("    ", line.strip()[:140])

    print(f"\n本批结果: 修复 {ok} / git豁免 {exempt} / 锁定 {locked} / 失败 {failed}")
    if fail_log:
        with open("failed_batch.txt", "w") as f:
            f.write("\n".join(fail_log))
        print(f"失败/锁定清单 → failed_batch.txt")
    # 下批提示
    nxt = args.offset + args.limit
    if nxt < len(targets):
        print(f"续修: --offset {nxt} --limit {args.limit}")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
