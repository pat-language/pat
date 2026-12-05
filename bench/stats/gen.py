"""The stats benchmark's table: 500 samples x 5000 taxa of counts (negative
binomial around log-normal means, a tenth of the taxa shifted in IBD),
plus sample, cohort and age columns. Deterministic (seed 7).

    python3 gen.py [--samples 500] [--taxa 5000]    # writes /tmp/statsbench/data.csv
"""
import argparse, os
import numpy as np

ap = argparse.ArgumentParser()
ap.add_argument("--samples", type=int, default=500)
ap.add_argument("--taxa", type=int, default=5000)
a = ap.parse_args()
rng = np.random.default_rng(7)
n, t = a.samples, a.taxa
cohort = np.array(["healthy"] * (n // 2) + ["IBD"] * (n - n // 2))
base = rng.lognormal(mean=1.0, sigma=1.5, size=t)
shift = np.ones(t)
k = t // 10
shift[:k] = rng.choice([0.25, 4.0], size=k)
mu = np.where((cohort == "IBD")[:, None], base * shift, base)
size = 0.5
counts = rng.negative_binomial(size, size / (size + mu))
age = rng.integers(18, 80, size=n)
os.makedirs("/tmp/statsbench", exist_ok=True)
with open("/tmp/statsbench/data.csv", "w") as f:
    f.write("sample,cohort,age," + ",".join(f"taxon_{j}" for j in range(t)) + "\n")
    for i in range(n):
        f.write(f"s{i},{cohort[i]},{age[i]}," + ",".join(map(str, counts[i])) + "\n")
print("wrote /tmp/statsbench/data.csv:", n, "samples x", t, "taxa,", round((counts == 0).mean() * 100), "% zeros")
