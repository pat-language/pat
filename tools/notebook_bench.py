#!/usr/bin/env python3
"""The notebook engine's timings (`pat kernel`): the 50-cell notebook of
tests/pat_cli.rs (`notebook_cells`) appended cell by cell, then cell 11
edited. Prints the warm-up, each cell's time (median, max), the edit's, a whole
run's, and saving the state then opening it in a new kernel.

usage: tools/notebook_bench.py [path/to/pat]
"""
import json, statistics, subprocess, sys, time


def cells(a11="11"):
    out = ["var base = 10\n",
           "def scale(x: int) -> int:\n    return x * base\n",
           "var xs: list[int] = []\nclass Acc:\n    total: int\n    def add(var self, n: int):\n        self.total += n\n\nvar acc = Acc(0)\n"]
    for i in range(3, 50):
        k = (i - 3) % 4
        if k == 0:
            out.append(f"var a{i} = {a11 if i == 11 else i}\n")
        elif k == 1:
            out.append(f"var b{i} = a{i - 1} * 2\n")
        elif k == 2:
            out.append(f"xs.append(b{i - 1})\nacc.add(b{i - 1})\n")
        else:
            out.append(f"var c{i} = len(xs) + scale(1) + acc.total\nprint(c{i})\n")
    return out


def main():
    pat = sys.argv[1] if len(sys.argv) > 1 else "target/release/pat"
    p = subprocess.Popen([pat, "kernel"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    t0 = time.time()
    p.stdout.readline()
    warm = time.time() - t0

    def ask(req):
        p.stdin.write(json.dumps(req) + "\n")
        p.stdin.flush()
        return json.loads(p.stdout.readline())

    ms, wall = [], []
    for src in cells():
        t = time.time()
        a = ask({"op": "append", "source": src})
        wall.append((time.time() - t) * 1000)
        assert a["cell"]["error"] is None, a
        ms.append(a["cell"]["ms"])
    t = time.time()
    e = ask({"op": "edit", "index": 11, "source": cells("1000")[11]})
    edit = (time.time() - t) * 1000
    t = time.time()
    a = ask({"op": "run_all", "cells": cells("1000")})
    run_all = (time.time() - t) * 1000
    path = "/tmp/notebook_bench.state"
    t = time.time()
    a = ask({"op": "save_state", "path": path})
    save = (time.time() - t) * 1000
    assert a.get("saved") == path, a
    p.stdin.close()
    p.wait()
    q = subprocess.Popen([pat, "kernel"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    q.stdout.readline()
    t = time.time()
    q.stdin.write(json.dumps({"op": "open_state", "path": path, "cells": cells("1000")}) + "\n")
    q.stdin.flush()
    o = json.loads(q.stdout.readline())
    reopen = (time.time() - t) * 1000
    q.stdin.close()
    q.wait()
    print(f"warm-up (runtime library): {warm:.2f} s")
    print(f"50 cells appended: median {statistics.median(ms):.1f} ms, max {max(ms):.1f} ms (engine); round trip median {statistics.median(wall):.1f} ms, max {max(wall):.1f} ms")
    print(f"edit of cell 11: {len(e['ran'])} cells run of 50, {edit:.0f} ms")
    print(f"run_all of the 50 cells: {run_all:.0f} ms; save_state {save:.0f} ms; open_state in a new kernel: {len(o['ran'])} cells run, {reopen:.0f} ms")


main()
