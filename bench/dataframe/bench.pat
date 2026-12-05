"""pat's own dataframe benchmark: same ops as bench.py, one JSON line out.

Run (the reference figures are the compiled binary, not the JIT):
  patc bench/dataframe/bench.pat -o /tmp/dfbench.pat --release && /tmp/dfbench.pat > results/pat.json
The dataset comes from gen.py (10M rows, /tmp/dfbench/data.csv).
read_parquet and write_parquet go through std.parquet (the arrow-rs
shim patc links on demand).
"""

from std.dataframe import Column, DataFrame, column, lit_f, lit_i, read_df
from std.parquet import read_parquet, write_parquet

CSV = "/tmp/dfbench/data.csv"

def round3(x: float) -> float:
    """Round to milliseconds.

    x: the seconds.
    returns: the rounded value.
    """
    return float(int(x * 1000.0 + 0.5)) / 1000.0

def join_str(xs: list[str], sep: str) -> str:
    """Join strings with a separator.

    xs: the strings.
    sep: the separator.
    returns: the joined string.
    """
    var out = ""
    for i in range(xs.len()):
        if i > 0:
            out += sep
        out += xs[i]
    return out

def main() throws IoError, ValueError:
    """Run all ops (best of 3) and print one JSON line.

    throws IoError: cannot read the csv.
    throws ValueError: a verb failed.
    """
    var ops: list[str] = []

    var best = -1.0
    var r = 0
    for i in range(3):
        var t0 = perf_counter()
        r = read_df(CSV).height
        var dt = perf_counter() - t0
        if best < 0.0 or dt < best:
            best = dt
    ops.append("\"read_csv\": {\"s\": " + str(round3(best)) + ", \"result\": " + str(r) + "}")

    var df = read_df(CSV)

    best = -1.0
    for i in range(3):
        t0 = perf_counter()
        r = df.filter(column("amount").gt(lit_f(500.0)) & column("qty").ge(lit_i(3))).height
        var dt2 = perf_counter() - t0
        if best < 0.0 or dt2 < best:
            best = dt2
    ops.append("\"filter\": {\"s\": " + str(round3(best)) + ", \"result\": " + str(r) + "}")

    best = -1.0
    for i in range(3):
        t0 = perf_counter()
        var g = df.agg(["category"], [column("order_id").count().alias("n"), column("amount").sum().alias("s"), column("qty").mean().alias("q")]).sort(
            "s",
            descending = true,
        )
        r = g.column("n").unwrap().ints[0]
        var dt3 = perf_counter() - t0
        if best < 0.0 or dt3 < best:
            best = dt3
    ops.append("\"groupby\": {\"s\": " + str(round3(best)) + ", \"result\": " + str(r) + "}")

    var letters = "a,b,c,d,e,f,g,h,i,j".split(",")
    var cats: list[str] = []
    var disc: list[float] = []
    for i in range(10):
        cats.append("cat_" + letters[i])
        disc.append(0.05 * float(i))
    var dim = DataFrame(
        ["category", "discount"],
        [Column("str", [], [], cats, []), Column("float", [], disc, [], [])],
        10,
    )

    best = -1.0
    for i in range(3):
        t0 = perf_counter()
        var j = df.join(dim, "category", "inner")
        r = j.filter(column("amount").gt(lit_i(0))).height
        var dt4 = perf_counter() - t0
        if best < 0.0 or dt4 < best:
            best = dt4
    ops.append("\"join\": {\"s\": " + str(round3(best)) + ", \"result\": " + str(r) + "}")

    best = -1.0
    for i in range(3):
        t0 = perf_counter()
        r = df.sort("amount", descending = true).head(100).height
        var dt5 = perf_counter() - t0
        if best < 0.0 or dt5 < best:
            best = dt5
    ops.append("\"sort_head\": {\"s\": " + str(round3(best)) + ", \"result\": " + str(r) + "}")

    best = -1.0
    for i in range(3):
        t0 = perf_counter()
        var t = df.with_column("total", column("amount") * column("qty"))
        var t2 = t.filter(column("total").gt(lit_f(1000.0)))
        var g2 = t2.agg(
            ["region"],
            [column("total").sum().alias("s"), column("order_id").count().alias("n")],
        )
        r = g2.height
        var dt6 = perf_counter() - t0
        if best < 0.0 or dt6 < best:
            best = dt6
    ops.append("\"expr_groupby\": {\"s\": " + str(round3(best)) + ", \"result\": " + str(r) + "}")

    best = -1.0
    for i in range(3):
        t0 = perf_counter()
        var t = df.with_column("total", column("amount") * column("qty"))
        var t2 = t.filter(column("total").gt(lit_f(1000.0)))
        var g2 = t2.agg(
            ["region"],
            [column("total").sum().alias("s"), column("order_id").count().alias("n")],
        )
        write_parquet(g2, "/tmp/dfbench/out.parquet")
        r = g2.height
        var dt8 = perf_counter() - t0
        if best < 0.0 or dt8 < best:
            best = dt8
    ops.append("\"write_parquet\": {\"s\": " + str(round3(best)) + ", \"result\": " + str(r) + "}")

    best = -1.0
    for i in range(3):
        t0 = perf_counter()
        var p = read_parquet("/tmp/dfbench/data.parquet")
        r = p.height
        var dt7 = perf_counter() - t0
        if best < 0.0 or dt7 < best:
            best = dt7
    ops.append("\"read_parquet\": {\"s\": " + str(round3(best)) + ", \"result\": " + str(r) + "}")

    print(
        "{\"lib\": \"pat\", \"version\": \"0.1.0\", \"machine\": {\"cpu\": 12, \"platform\": \"macOS-27.2-arm64-arm-64bit\"}, \"peak_rss_mb\": null, \"ops\": {" + join_str(ops, ", ") + "}}",
    )
