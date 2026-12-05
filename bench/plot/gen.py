"""Generate the plotting benchmark's datasets (deterministic).

Writes into /tmp/plotbench:
  line1m.npy    float64[2, 1_000_000]   x, y of a noisy sine (1M points)
  scatter.npy   float64[3, 200_000]     x, y, class in {0,1} (200k points)
  hist.npy      float64[10_000_000]     values ~ N(0,1) with outliers (10M)
  heat.npy      float64[1000, 1000]     a smooth 2D field (1M cells)
Also writes the line/scatter as CSV for R (R has no npy reader here).
"""

import os
import time

import numpy as np

OUT = "/tmp/plotbench"
os.makedirs(OUT, exist_ok=True)

t0 = time.perf_counter()
rng = np.random.default_rng(42)

n = 1_000_000
x = np.arange(n, dtype=np.float64)
y = np.sin(2 * np.pi * x / 5000.0) + 0.1 * rng.standard_normal(n)
np.save(f"{OUT}/line1m.npy", np.vstack([x, y]))

m = 200_000
sx = rng.uniform(0, 10, m)
sy = 0.5 * sx + rng.standard_normal(m)
sc = (sy > 0.5 * sx).astype(np.float64)
np.save(f"{OUT}/scatter.npy", np.vstack([sx, sy, sc]))

h = 10_000_000
hv = rng.standard_normal(h)
hv[rng.integers(0, h, h // 1000)] += 20.0  # outliers
np.save(f"{OUT}/hist.npy", hv)

g = 1000
xx, yy = np.meshgrid(np.linspace(0, 4 * np.pi, g), np.linspace(0, 4 * np.pi, g))
np.save(f"{OUT}/heat.npy", np.sin(xx) * np.cos(yy) + 0.05 * rng.standard_normal((g, g)))

# CSV copies for R
np.savetxt(f"{OUT}/line1m.csv", np.vstack([x, y]).T, delimiter=",", fmt="%.6g")
np.savetxt(f"{OUT}/scatter.csv", np.vstack([sx, sy, sc]).T, delimiter=",", fmt="%.6g")

print("generated in", round(time.perf_counter() - t0, 1), "s ->", OUT)
for f in sorted(os.listdir(OUT)):
    print(" ", f, os.path.getsize(f"{OUT}/{f}") // 2**20, "MB")
