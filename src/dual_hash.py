#!/usr/bin/env python
# dual_hash.py —— tsd-healer L3 双通道确认的受信读侧。
# 契约：stdin 每行一个绝对路径；stdout 每行 "OK\t<path>\t<sha256hex>" 或 "ERR\t<path>\t<reason>"。
# 本脚本由 tsd-healer 内嵌落盘执行，不依赖外部文件状态。
import hashlib
import sys


def main():
    for line in sys.stdin:
        path = line.rstrip("\r\n")
        if not path:
            continue
        try:
            h = hashlib.sha256()
            with open(path, "rb") as f:
                while True:
                    b = f.read(1 << 20)
                    if not b:
                        break
                    h.update(b)
            print("OK\t%s\t%s" % (path, h.hexdigest()))
        except Exception as e:
            print("ERR\t%s\t%s" % (path, e))


if __name__ == "__main__":
    main()
