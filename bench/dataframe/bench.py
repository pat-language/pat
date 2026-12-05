import sys, os, time, json, resource

LIB = sys.argv[1]
DATA_CSV = "/tmp/dfbench/data.csv"
DATA_PQ = "/tmp/dfbench/data.parquet"
OUT = f"/tmp/dfbench/out_{LIB}.parquet"
N = 10_000_000

ops = {}
def timeit(name, fn, reps=3):
    best = None
    for _ in range(reps):
        t0 = time.perf_counter()
        r = fn()
        dt = time.perf_counter() - t0
        best = dt if best is None else min(best, dt)
    ops[name] = {"s": round(best, 3), "result": r}
    return r

def dim_table(make):
    cats = [f"cat_{c}" for c in "abcdefghij"]
    return make(cats, [0.05 * i for i in range(10)])

# ---------- pandas ----------
def bench_pandas():
    import pandas as pd
    version = pd.__version__
    def read_csv():
        df = pd.read_csv(DATA_CSV)
        return len(df)
    def read_parquet():
        df = pd.read_parquet(DATA_PQ)
        return len(df)
    df = pd.read_parquet(DATA_PQ)
    def filter_():
        return len(df[(df.amount > 500) & (df.qty >= 3)])
    def groupby():
        g = df.groupby("category").agg(n=("order_id", "count"), s=("amount", "sum"), q=("qty", "mean")).sort_values("s", ascending=False)
        return int(g.iloc[0].n)
    dim = dim_table(lambda c, d: pd.DataFrame({"category": c, "discount": d}))
    def join():
        j = df.merge(dim, on="category", how="inner")
        return len(j[j.amount > 0])
    def sort_head():
        return len(df.sort_values("amount", ascending=False).head(100))
    def expr():
        t = df.assign(total=df.amount * df.qty)
        t = t[t.total > 1000]
        g = t.groupby("region").agg(s=("total", "sum"), n=("order_id", "count"))
        return int(g.s.sum() > 0), len(g)
    def write():
        t = df.assign(total=df.amount * df.qty)
        t = t[t.total > 1000]
        g = t.groupby("region").agg(s=("total", "sum"), n=("order_id", "count"))
        g.to_parquet(OUT)
        return os.path.getsize(OUT) // 2**20
    return version, [("read_csv", read_csv), ("read_parquet", read_parquet), ("filter", filter_), ("groupby", groupby), ("join", join), ("sort_head", sort_head), ("expr_groupby", expr), ("write_parquet", write)]

# ---------- polars ----------
def _polars_lazy_ops(pl, lf):
    def read_csv():
        return pl.read_csv(DATA_CSV).height
    def read_parquet():
        return pl.read_parquet(DATA_PQ).height
    def filter_():
        return lf.filter((pl.col("amount") > 500) & (pl.col("qty") >= 3)).select(pl.len()).collect().item()
    def groupby():
        g = (lf.group_by("category").agg(pl.len().alias("n"), pl.col("amount").sum().alias("s"), pl.col("qty").mean().alias("q"))
               .sort("s", descending=True).collect())
        return int(g[0, "n"])
    dim = dim_table(lambda c, d: pl.DataFrame({"category": c, "discount": d}))
    def join():
        j = lf.join(dim.lazy(), on="category", how="inner").filter(pl.col("amount") > 0)
        return j.select(pl.len()).collect().item()
    def sort_head():
        return lf.sort("amount", descending=True).head(100).collect().height
    def expr():
        q = (lf.with_columns(total=pl.col("amount") * pl.col("qty")).filter(pl.col("total") > 1000)
               .group_by("region").agg(pl.col("total").sum().alias("s"), pl.len().alias("n")))
        g = q.collect()
        return bool(g["s"].sum() > 0), g.height
    def write():
        q = (lf.with_columns(total=pl.col("amount") * pl.col("qty")).filter(pl.col("total") > 1000)
               .group_by("region").agg(pl.col("total").sum().alias("s"), pl.len().alias("n")))
        q.collect().write_parquet(OUT)
        return os.path.getsize(OUT) // 2**20
    return [("read_csv", read_csv), ("read_parquet", read_parquet), ("filter", filter_), ("groupby", groupby), ("join", join), ("sort_head", sort_head), ("expr_groupby", expr), ("write_parquet", write)]

def bench_polars():
    import polars as pl
    return pl.__version__, _polars_lazy_ops(pl, pl.scan_parquet(DATA_PQ))

def bench_polars_lazy_mem():
    # same lazy plans as bench_polars, but over an in-memory frame: no parquet read inside each op
    import polars as pl
    return pl.__version__, _polars_lazy_ops(pl, pl.read_parquet(DATA_PQ).lazy())

def bench_polars_eager():
    # like-for-like with pat: eager verbs over an in-memory frame
    import polars as pl
    version = pl.__version__
    df = pl.read_parquet(DATA_PQ)
    def read_csv():
        return pl.read_csv(DATA_CSV).height
    def read_parquet():
        return pl.read_parquet(DATA_PQ).height
    def filter_():
        return df.filter((pl.col("amount") > 500) & (pl.col("qty") >= 3)).height
    def groupby():
        g = (df.group_by("category").agg(pl.len().alias("n"), pl.col("amount").sum().alias("s"), pl.col("qty").mean().alias("q"))
               .sort("s", descending=True))
        return int(g[0, "n"])
    dim = dim_table(lambda c, d: pl.DataFrame({"category": c, "discount": d}))
    def join():
        return df.join(dim, on="category", how="inner").filter(pl.col("amount") > 0).height
    def sort_head():
        return df.sort("amount", descending=True).head(100).height
    def expr():
        t = df.with_columns(total=pl.col("amount") * pl.col("qty")).filter(pl.col("total") > 1000)
        g = t.group_by("region").agg(pl.col("total").sum().alias("s"), pl.len().alias("n"))
        return bool(g["s"].sum() > 0), g.height
    def write():
        t = df.with_columns(total=pl.col("amount") * pl.col("qty")).filter(pl.col("total") > 1000)
        g = t.group_by("region").agg(pl.col("total").sum().alias("s"), pl.len().alias("n"))
        g.write_parquet(OUT)
        return os.path.getsize(OUT) // 2**20
    return version, [("read_csv", read_csv), ("read_parquet", read_parquet), ("filter", filter_), ("groupby", groupby), ("join", join), ("sort_head", sort_head), ("expr_groupby", expr), ("write_parquet", write)]

# ---------- duckdb ----------
def bench_duckdb():
    import duckdb
    version = duckdb.__version__
    con = duckdb.connect()
    con.execute("CREATE TABLE dim AS SELECT * FROM (VALUES " + ",".join(f"('cat_{c}',{0.05*i})" for i, c in enumerate("abcdefghij")) + ") AS t(category, discount)")
    def read_csv():
        con.execute("DROP TABLE IF EXISTS t; CREATE TABLE t AS SELECT * FROM read_csv_auto(?)", [DATA_CSV])
        return con.execute("SELECT count(*) FROM t").fetchone()[0]
    def read_parquet():
        con.execute("DROP TABLE IF EXISTS t; CREATE TABLE t AS SELECT * FROM read_parquet(?)", [DATA_PQ])
        return con.execute("SELECT count(*) FROM t").fetchone()[0]
    con.execute("CREATE OR REPLACE TABLE t AS SELECT * FROM read_parquet(?)", [DATA_PQ])
    def filter_():
        return con.execute("SELECT count(*) FROM t WHERE amount > 500 AND qty >= 3").fetchone()[0]
    def groupby():
        r = con.execute("SELECT category, count(*), sum(amount), avg(qty) FROM t GROUP BY category ORDER BY 3 DESC").fetchall()
        return r[0][1]
    def join():
        return con.execute("SELECT count(*) FROM t JOIN dim USING (category) WHERE t.amount > 0").fetchone()[0]
    def sort_head():
        return len(con.execute("SELECT * FROM t ORDER BY amount DESC LIMIT 100").fetchall())
    def expr():
        r = con.execute("SELECT region, sum(amount*qty), count(*) FROM t WHERE amount*qty > 1000 GROUP BY region").fetchall()
        return bool(sum(x[1] for x in r) > 0), len(r)
    def write():
        con.execute("COPY (SELECT region, sum(amount*qty) s, count(*) n FROM t WHERE amount*qty > 1000 GROUP BY region) TO ? (FORMAT PARQUET)", [OUT])
        return os.path.getsize(OUT) // 2**20
    return version, [("read_csv", read_csv), ("read_parquet", read_parquet), ("filter", filter_), ("groupby", groupby), ("join", join), ("sort_head", sort_head), ("expr_groupby", expr), ("write_parquet", write)]

# ---------- datafusion ----------
def bench_datafusion():
    import datafusion as dfmod
    from datafusion import col, lit
    from datafusion import functions as F
    version = dfmod.__version__
    ctx = dfmod.SessionContext()
    def read_csv():
        t = ctx.read_csv(DATA_CSV, has_header=True)
        return t.count()
    def read_parquet():
        t = ctx.read_parquet(DATA_PQ)
        return t.count()
    ctx.register_parquet("t", DATA_PQ)
    t = ctx.table("t")
    def filter_():
        return t.filter((col("amount") > lit(500)) & (col("qty") >= lit(3))).count()
    def groupby():
        g = (t.aggregate([col("category")], [F.count(col("order_id")).alias("n"), F.sum(col("amount")).alias("s"), F.avg(col("qty")).alias("q")])
             .sort(col("s").sort(ascending=False)).collect())
        return sum(b.num_rows for b in g)
    vals = ",".join(f"('cat_{c}',{0.05*i})" for i, c in enumerate("abcdefghij"))
    dim = ctx.sql(f"SELECT * FROM (VALUES {vals}) AS v(category, discount)")
    def join():
        j = t.join(dim, on="category", how="inner").filter(col("amount") > lit(0))
        return j.count()
    def sort_head():
        return sum(b.num_rows for b in t.sort(col("amount").sort(ascending=False)).limit(100).collect())
    def expr():
        q = (t.with_column("total", col("amount") * col("qty")).filter(col("total") > lit(1000))
             .aggregate([col("region")], [F.sum(col("total")).alias("s"), F.count(col("order_id")).alias("n")]))
        g = q.collect()
        return None, sum(b.num_rows for b in g)
    def write():
        q = (t.with_column("total", col("amount") * col("qty")).filter(col("total") > lit(1000))
             .aggregate([col("region")], [F.sum(col("total")).alias("s"), F.count(col("order_id")).alias("n")]))
        q.write_parquet(OUT)
        return os.path.getsize(OUT) // 2**20
    return version, [("read_csv", read_csv), ("read_parquet", read_parquet), ("filter", filter_), ("groupby", groupby), ("join", join), ("sort_head", sort_head), ("expr_groupby", expr), ("write_parquet", write)]

# ---------- pyarrow ----------
def bench_pyarrow():
    import pyarrow as pa, pyarrow.csv as pcsv, pyarrow.compute as pc, pyarrow.parquet as pq, pyarrow as pa_
    version = pa.__version__
    def read_csv():
        return pcsv.read_csv(DATA_CSV).num_rows
    def read_parquet():
        return pq.read_table(DATA_PQ).num_rows
    tbl = pq.read_table(DATA_PQ)
    def filter_():
        m = pc.and_(pc.greater(tbl["amount"], 500), pc.greater_equal(tbl["qty"], 3))
        return pc.sum(pc.cast(m, pa.int64())).as_py()
    def groupby():
        g = tbl.group_by("category").aggregate([("order_id", "count"), ("amount", "sum"), ("qty", "mean")])
        g = g.take(pc.sort_indices(g, sort_keys=[("amount_sum", "descending")]))
        return g.num_rows and int(g["order_id_count"][0].as_py())
    dim = dim_table(lambda c, d: pa.table({"category": c, "discount": d}))
    dim = dim.set_column(0, "category", dim["category"].cast(pa.large_string()))
    def join():
        j = tbl.join(dim, keys="category", join_type="inner")
        m = pc.greater(j["amount"], 0)
        return pc.sum(pc.cast(m, pa.int64())).as_py()
    def sort_head():
        idx = pc.sort_indices(tbl, sort_keys=[("amount", "descending")])[:100]
        return len(pc.take(tbl, idx))
    def expr():
        t2 = tbl.append_column("total", pc.multiply(tbl["amount"], tbl["qty"]))
        m = pc.greater(t2["total"], 1000)
        t2 = t2.filter(m)
        g = t2.group_by("region").aggregate([("total", "sum"), ("order_id", "count")])
        return bool(pc.sum(g["total_sum"]).as_py() > 0), g.num_rows
    def write():
        t2 = tbl.append_column("total", pc.multiply(tbl["amount"], tbl["qty"]))
        t2 = t2.filter(pc.greater(t2["total"], 1000))
        g = t2.group_by("region").aggregate([("total", "sum"), ("order_id", "count")])
        pq.write_table(g, OUT)
        return os.path.getsize(OUT) // 2**20
    return version, [("read_csv", read_csv), ("read_parquet", read_parquet), ("filter", filter_), ("groupby", groupby), ("join", join), ("sort_head", sort_head), ("expr_groupby", expr), ("write_parquet", write)]

BENCHES = {"pandas": bench_pandas, "polars": bench_polars, "polars_lazy_mem": bench_polars_lazy_mem, "polars_eager": bench_polars_eager, "duckdb": bench_duckdb, "datafusion": bench_datafusion, "pyarrow": bench_pyarrow}

version, fns = BENCHES[LIB]()
for name, fn in fns:
    try:
        timeit(name, fn)
    except Exception as e:
        ops[name] = {"error": f"{type(e).__name__}: {e}"[:200]}
rss_mb = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024  # KB -> MB on linux; macOS bytes/1024/1024
import platform
rss_mb = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / (1024 * 1024) if sys.platform == "darwin" else resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024
print(json.dumps({"lib": LIB, "version": version, "machine": {"cpu": os.cpu_count(), "platform": platform.platform()}, "peak_rss_mb": round(rss_mb), "ops": ops}))
