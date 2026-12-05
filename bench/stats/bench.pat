"""The stats benchmark in pat (std.dataframe + std.stats): the ops of
bench.R, best of 3, one JSON line out.

    patc bench/stats/bench.pat -o /tmp/statsbench/bench --release
    /tmp/statsbench/bench > bench/stats/results/pat.json
The table comes from gen.py (/tmp/statsbench/data.csv).
"""

from std.dataframe import DataFrame, read_df
from std.stats import mean, sd, quantile, shannon, pcoa, permanova, hclust

CSV = "/tmp/statsbench/data.csv"

def sig(x: float) -> str:
    """x with 10 significant digits, as R's format(signif(x, 10)) prints
    plain numbers here.

    x: the value.
    returns: the text.
    """
    if x == 0.0:
        return "0"
    var e = int(floor(log10(fabs(x))))
    var scale = 10.0 ** float(9 - e)
    var r = floor(x * scale + 0.5) / scale
    var s = str(r)
    if s.ends_with(".0"):
        s = s.slice(0, s.len() - 2)
    return s

def fmin(a: float, b: float) -> float:
    """The smaller of two floats.

    a, b: the floats.
    returns: the smaller.
    """
    if b < a:
        return b
    return a

class Op:
    """One timed op.

    name: the op.
    s: its best time in seconds.
    result: its checksum, as text.
    """
    name: str
    s: float
    result: str

def reps(only: list[str], name: str) -> int:
    """How many times to run an op: 3, or 0 when the command line names
    other ops.

    only: the ops named on the command line (none: all).
    name: the op.
    returns: the run count.
    """
    if only.len() == 0:
        return 3
    for o in only:
        if o == name:
            return 3
    return 0

def report(ops: list[Op]):
    """Print the JSON line.

    ops: the ops in order.
    """
    var out = "{\"engine\": \"pat\""
    for o in ops:
        if o.s > 1e29:
            continue
        out += ", \"" + o.name + "\": {\"s\": " + str(float(int(o.s * 1000.0 + 0.5)) / 1000.0) + ", \"result\": " + o.result + "}"
    print(out + "}")

def main() throws IoError, ValueError:
    """Run every op (best of 3) and print one JSON line.

    throws IoError: cannot read the table.
    throws ValueError: a bad column.
    """
    var ops: list[Op] = []
    var only = argv()
    var bestt = 1e30
    var res = ""
    for i in range(reps(only, "read_csv")):
        var t0 = perf_counter()
        res = str(read_df(CSV).height)
        bestt = fmin(bestt, perf_counter() - t0)
    ops.append(Op("read_csv", bestt, res))
    var df = read_df(CSV)
    var taxa: list[str] = []
    for n in df.names:
        if n.starts_with("taxon_"):
            taxa.append(n)
    var t100: list[str] = []
    for i in range(100):
        t100.append(taxa[i])

    bestt = 1e30
    for i in range(reps(only, "describe")):
        var t0 = perf_counter()
        var d = df.describe(t100, by = "cohort")
        var s = 0.0
        for c in ["n", "mean", "sd", "min", "q1", "median", "q3", "max"]:
            for v in d.column(c).unwrap().floats():
                s += v
        res = sig(s)
        bestt = fmin(bestt, perf_counter() - t0)
    ops.append(Op("describe", bestt, res))

    for m in ["wilcoxon", "t"]:
        bestt = 1e30
        for i in range(reps(only, m + "_5000")):
            var t0 = perf_counter()
            var tf = df.test_features(taxa, "cohort", method = m)
            var k = 0
            for p in tf.column("p_adj").unwrap().floats():
                if p < 0.05:
                    k += 1
            res = str(k)
            bestt = fmin(bestt, perf_counter() - t0)
        ops.append(Op(m + "_5000", bestt, res))

    bestt = 1e30
    for i in range(reps(only, "clr")):
        var t0 = perf_counter()
        var c = df.transform(taxa, how = "clr")
        var s = 0.0
        for tx in taxa:
            for v in c.column(tx).unwrap().floats():
                s += fabs(v)
        res = sig(s)
        bestt = fmin(bestt, perf_counter() - t0)
    ops.append(Op("clr", bestt, res))

    bestt = 1e30
    for i in range(reps(only, "shannon")):
        var t0 = perf_counter()
        var a = df.alpha(taxa, index = "shannon")
        var s = 0.0
        for v in a.column("shannon").unwrap().floats():
            s += v
        res = sig(s)
        bestt = fmin(bestt, perf_counter() - t0)
    ops.append(Op("shannon", bestt, res))

    bestt = 1e30
    for i in range(reps(only, "bray_curtis")):
        var t0 = perf_counter()
        var d = df.dist(taxa, metric = "bray_curtis")
        var s = 0.0
        for r in range(d.len()):
            for c in range(r + 1, d.len()):
                s += d[r][c]
        res = sig(s)
        bestt = fmin(bestt, perf_counter() - t0)
    ops.append(Op("bray_curtis", bestt, res))
    var bc: list[list[float]] = []
    if reps(only, "pcoa") + reps(only, "permanova_999") + reps(only, "hclust_average") > 0:
        bc = df.dist(taxa, metric = "bray_curtis")

    bestt = 1e30
    for i in range(reps(only, "pcoa")):
        var t0 = perf_counter()
        res = sig(pcoa(bc, k = 2).eigenvalues[0])
        bestt = fmin(bestt, perf_counter() - t0)
    ops.append(Op("pcoa", bestt, res))

    var g = df.column("cohort").unwrap().texts()
    bestt = 1e30
    for i in range(reps(only, "permanova_999")):
        var t0 = perf_counter()
        res = sig(permanova(bc, g, permutations = 999).statistic)
        bestt = fmin(bestt, perf_counter() - t0)
    ops.append(Op("permanova_999", bestt, res))

    var t50: list[str] = []
    for i in range(50):
        t50.append(taxa[i])
    bestt = 1e30
    for i in range(reps(only, "spearman_1225")):
        var t0 = perf_counter()
        var cr = df.cor(t50, method = "spearman")
        var k = 0
        for p in cr.column("p_adj").unwrap().floats():
            if p < 0.05:
                k += 1
        res = str(k)
        bestt = fmin(bestt, perf_counter() - t0)
    ops.append(Op("spearman_1225", bestt, res))

    bestt = 1e30
    for i in range(reps(only, "hclust_average")):
        var t0 = perf_counter()
        var h = hclust(bc, method = "average")
        var s = 0.0
        for k in range(h.n - 1):
            s += h.merges[3 * k + 2]
        res = sig(s)
        bestt = fmin(bestt, perf_counter() - t0)
    ops.append(Op("hclust_average", bestt, res))
    report(ops)
