"""The references for tests/data/sum/sums.pat: Python's sum() of the
floats (compensated, Python 3.12 on), NumPy's sum() of float64 and
float32 arrays and mean() (pairwise), on the program's data.

    ~/.venv/bin/python tools/sum_refs.py > tests/data/sum/expected.txt
"""
import numpy as np


def gen(n, seed):
    out, x = [], seed
    scales = [1e-6, 1e-3, 1.0, 1e3, 1e6]
    for _ in range(n):
        x = x * 48271 % 2147483647
        out.append((float(x) / 2147483647.0 - 0.5) * scales[x % 5])
    return out


for n in list(range(0, 140)) + [255, 256, 257, 1000, 8191, 8193, 100003]:
    xs = gen(n, n + 1)
    a = np.array(xs, dtype=np.float64)
    b = np.array(xs, dtype=np.float32)
    # float(): Python's sum of no floats is the int 0, pat's sum of a
    # list[float] is a float
    line = f"{n} {float(sum(xs))!r} {float(a.sum())!r} {float(b.sum())!r}"
    if n > 0:
        line += f" {float(a.mean())!r}"
    if n > 0 and n % 7 == 0:
        line += f" {float(a.reshape(7, n // 7).sum())!r}"
    print(line)
