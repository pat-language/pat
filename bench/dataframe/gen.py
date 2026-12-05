import numpy as np, polars as pl, time
n = 10_000_000
rng = np.random.default_rng(42)
cats = np.array([f"cat_{c}" for c in "abcdefghij"])
regions = np.array(["north", "south", "east", "west", "central"])
df = pl.DataFrame({
    "order_id": np.arange(n, dtype=np.int64),
    "cust_id": rng.integers(0, 1_000_000, n, dtype=np.int64),
    "category": cats[rng.integers(0, 10, n)],
    "region": regions[rng.integers(0, 5, n)],
    "amount": rng.uniform(0, 1000, n).round(2),
    "qty": rng.integers(1, 11, n, dtype=np.int32),
})
t0 = time.perf_counter()
df.write_csv("/tmp/dfbench/data.csv")
df.write_parquet("/tmp/dfbench/data.parquet", compression="snappy")
print("generated", n, "rows in", round(time.perf_counter()-t0, 1), "s; csv MB:", end=" ")
import os; print(os.path.getsize("/tmp/dfbench/data.csv")//2**20, "parquet MB:", os.path.getsize("/tmp/dfbench/data.parquet")//2**20)
