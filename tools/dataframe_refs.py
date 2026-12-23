"""pandas' results for tests/data/dataframe/verbs.pat's cases:

    python3 tools/dataframe_refs.py > tests/data/dataframe/verbs.expected

(pandas 3). One block per case, in the program's order: the schema, then a
line per row. Missing cells are written as pat stores them: `nan` in a
float column, an empty text in a str one, a bool column with a missing
cell as the texts true and false.
"""

import warnings

import numpy as np
import pandas as pd

warnings.filterwarnings("ignore", message="You are merging on int and float")
nan, inf = np.nan, np.inf


def kind(c):
    """A column's pat kind."""
    if c.dtype == bool:
        return "bool"
    if np.issubdtype(c.dtype, np.integer) if isinstance(c.dtype, np.dtype) else False:
        return "int"
    if c.dtype == np.float64:
        return "float"
    return "str"


def cell(v, k, fmt):
    """A cell as pat prints it."""
    if k == "float":
        return "nan" if np.isnan(v) else fmt(float(v))
    if k == "int":
        return str(int(v))
    if v is None or v is pd.NA or (isinstance(v, float) and np.isnan(v)):
        return ""
    if isinstance(v, (bool, np.bool_)):
        return "true" if v else "false"
    return str(v)


def show(name, df, fmt=repr):
    """A frame: its schema, then its rows."""
    kinds = [kind(df[c]) for c in df.columns]
    print("== " + name)
    print("|".join(f"{c}: {k}" for c, k in zip(df.columns, kinds)))
    for row in zip(*[df[c] for c in df.columns]):
        print("|".join(cell(v, k, fmt) for v, k in zip(row, kinds)))


def rounded(name, df):
    """A frame, its floats with 9 decimals."""
    show(name, df, lambda v: f"{v:.9f}")


def ids(name, df):
    """A frame's `id` column on one line."""
    k = kind(df["id"])
    print("== " + name + ": " + " ".join(cell(v, k, repr) for v in df["id"]))


def sort(df, by, desc=False):
    """A stable sort, NaN last."""
    by = [by] if isinstance(by, str) else by
    asc = [not d for d in desc] if isinstance(desc, list) else [not desc] * len(by)
    return df.sort_values(by, ascending=asc, kind="stable", na_position="last")


def small():
    """verbs.pat's small()."""
    return pd.DataFrame({
        "id": range(10),
        "i": [3, -1, 3, 0, -7, -1, 3, 9223372036854775807, -1, 0],
        "f": [1.5, nan, -0.0, 0.0, -inf, nan, 1.5, inf, 0.0, -2.5],
        "s": ["pear", "", "prefixed_b", "prefixed_a", "pear", "Zoé", "", "prefixed", "prefixed_a", "z"],
        "b": [True, False, True, True, False, False, True, False, True, False],
    })


def large(n):
    """verbs.pat's large()."""
    g, v, t, x = [], [], [], 20261223
    for _ in range(n):
        x = (x * 1103515245 + 12345) % 2147483648
        g.append((x // 65536) % 7 - 3)
        x = (x * 1103515245 + 12345) % 2147483648
        k = (x // 65536) % 40
        v.append(nan if k == 0 else (k - 20) / 4.0)
        x = (x * 1103515245 + 12345) % 2147483648
        t.append("category_" + str((x // 65536) % 11))
    return pd.DataFrame({"id": range(n), "g": g, "v": v, "t": t})


def sorts():
    df = small()
    for k in ["i", "f", "s", "b"]:
        ids("sort " + k, sort(df, k))
        ids("sort " + k + " descending", sort(df, k, True))
        for n in [0, 1, 2, 9]:
            ids(f"head {n} of sort " + k, sort(df, k).head(n))
            ids(f"head {n} of sort " + k + " descending", sort(df, k, True).head(n))
    show("sorted cells", sort(df, "f", True))
    ids("sort_values b f", sort(df, ["b", "f"]))
    ids("sort_values b f descending", sort(df, ["b", "f"], True))
    ids("sort_values b up f down", sort(df, ["b", "f"], [False, True]))
    ids("sort_values s down i up f down", sort(df, ["s", "i", "f"], [True, False, True]))
    ids("head 2 of sort_values s down i up", sort(df, ["s", "i"], [True, False]).head(2))
    kept = df[df.i < 3]
    ids("sort after a filter", sort(kept, "f"))
    ids("sort after a sort", sort(sort(kept, "s", True), "b"))
    none = df[df.i > 1e300]
    show("sort of no row", sort(none, "f", True))
    show("sort_values of no row", sort(none, ["s", "f"]).head(3))
    show("sort of one row", sort(df[df.id == 5], "f", True))
    big = large(400)
    for k in ["g", "v", "t"]:
        ids("large " + k, sort(big, k))
        ids("large " + k + " descending", sort(big, k, True))
        ids("large head " + k, sort(big, k).head(30))
        ids("large head " + k + " descending", sort(big, k, True).head(30))
    ids("large t v", sort(big, ["t", "v"], [False, True]))
    ids("large g t v", sort(big, ["g", "t", "v"], [True, False, True]).head(50))


def merge(a, b, k, how):
    """A join with pat's column names."""
    return a.merge(b, on=k, how=how, suffixes=("", "_r"))


def group(df, keys, aggs):
    """agg(keys, ...): groups in order of appearance; aggs: (column, function, name)."""
    if len(df) == 0:
        out = {k: df[k] for k in keys}
        out.update({n: df[c].astype(float) for c, f, n in aggs})
        return pd.DataFrame(out)
    fs = {"sd": "std", "variance": "var", "mean": "mean"}
    if not keys:
        return pd.DataFrame({n: [getattr(df[c], fs.get(f, f))()] for c, f, n in aggs})
    g = df.groupby(keys, sort=False)
    out = pd.DataFrame({n: getattr(g[c], fs.get(f, f))() for c, f, n in aggs})
    return out.reset_index()


def named(*aggs):
    """(column, function) pairs with pat's default names."""
    return [(c, f, f"{f}({c})") for c, f in aggs]


def joins():
    l = pd.DataFrame({"k": [2, 5, 1, 2, -1, 7], "x": [10, 11, 12, 13, 14, 15],
                      "s": ["a", "b", "c", "d", "", "f"], "b": [True, False, True, False, True, False]})
    r = pd.DataFrame({"y": [0.5, 1.5, nan, 3.5, 4.5], "k": [3, 2, 7, 2, -1],
                      "x": [100, 101, 102, 103, 104], "b": [True, True, False, False, True]})
    fl = pd.DataFrame({"k": [2.0, nan, 1.0, 2.0, 5.0, nan, 0.0], "x": range(7)})
    fr = pd.DataFrame({"k": [nan, 2.0, 3.0, 2.0, -1.0, -0.0], "y": range(10, 16)})
    sl = pd.DataFrame({"k": ["b", "a", "é", "b", "prefixed_1"], "x": [1, 2, 3, 4, 5]})
    sr = pd.DataFrame({"k": ["prefixed_2", "b", "é", "c"], "y": ["p", "q", "", "s"]})
    bl = pd.DataFrame({"k": [True, True], "x": [1, 2]})
    br = pd.DataFrame({"k": [False, True, True], "y": [3, 4, 5]})
    none = l[l.k > 100]
    for how in ["inner", "left", "right", "outer"]:
        show("int keys " + how, merge(l, r, "k", how))
        show("float keys " + how, merge(fl, fr, "k", how))
        show("str keys " + how, merge(sl, sr, "k", how))
        show("bool keys " + how, merge(bl, br, "k", how))
        show("int and float keys " + how, merge(l, fr, "k", how))
        show("float and int keys " + how, merge(fr, l, "k", how))
        show("no left row " + how, merge(none, r, "k", how))
        show("no right row " + how, merge(r, none, "k", how))
        show("one row " + how, merge(l.head(1), sort(r, "y", True).head(1), "k", how))
        j = merge(l[l.x != 12], sort(r, "x", True), "k", how)
        show("views " + how, j)
        a = j.assign(s=j.s.fillna(""))
        show("join then agg " + how, group(a, ["s"], named(("y", "sum"), ("x", "count"), ("x_r", "max"))))
        show("join then sort " + how, sort(j, ["y", "x"], True))
    big = large(300)
    dim = big[big.id < 8].assign(id2=lambda d: d.id)[["g", "id2"]]
    for how in ["left", "outer"]:
        j = merge(big[big.g != 2], dim, "g", how)
        show("large " + how, group(j, ["g"], named(("id", "count"), ("id2", "sum"), ("id", "sum"))))
        ids("large order " + how, j)


def expressions():
    df = small()
    df["half"] = df.i / 2
    none = df.s == ""
    show("is_na", pd.DataFrame({"i": df.i.isna(), "f": df.f.isna(), "s": none}))
    ids("filter is_na", df[df.f.isna()])
    ids("filter ~is_na", df[~df.f.isna()])
    ids("filter ~(a & b)", df[~(df.b & (df.f > 0.0))])
    ids("filter ~~b", df[df.b])
    show("fillna literal", pd.DataFrame({"f": df.f.fillna(9.5), "s": df.s.where(~none, "none")}))
    show("fillna int literal", pd.DataFrame({"f": df.f.fillna(-1)}))
    show("fillna column", pd.DataFrame({"f": df.f.fillna(df.half), "g": df.f.fillna(df.id)}))
    show("fillna without a missing cell", pd.DataFrame({"i": df.i.fillna(4), "b": df.b.fillna(False)}))
    show("fillna in an expression", pd.DataFrame({"m": [(df.f.fillna(0.0) + df.id).max()]}))
    e = df[df.id < 0]
    show("expressions of no row", pd.DataFrame({"n": ~e.b, "f": e.f.fillna(1.0)}))


def aggregations():
    df = pd.DataFrame({"k": list("abacbadad"), "k2": [-1, 1, -1, 1, 1, 2, 2, -1, 2],
                       "x": [1.0, nan, 4.0, 2.5, 7.0, nan, nan, 10.5, nan], "n": [5, 3, -2, 8, 4, 9, 1, 0, 1]})
    stats = named(*[(c, f) for c in ["x", "n"] for f in ["median", "sd", "variance"]])
    rounded("one group", group(df, [], stats))
    rounded("by k", group(df, ["k"], stats))
    rounded("by k2", group(df, ["k2"], stats))
    rounded("by k k2", group(df, ["k", "k2"], stats))
    rounded("by k after a sort", group(sort(df, "n"), ["k"], stats))
    rounded("one group of a view", group(df[df.n > 1], [], stats))
    rounded("of one row", group(df.head(1), ["k"], stats))
    rounded("of no row", group(df.head(0), ["k"], stats))
    rounded("of an expression", group(df.assign(m=df.x * df.n), ["k"], [("m", "median", "m")]))
    show("sums by k2", group(df, ["k2"], named(("n", "sum"), ("n", "mean"), ("n", "min"), ("n", "max"))))
    s = small()
    show("count of a bool", group(s.assign(c=s.b), ["b"], [("c", "count", "count(b)"), ("s", "min", "min(s)"), ("s", "max", "max(s)")]))
    big = large(500)
    rounded("large by g", group(big, ["g"], named(("v", "median"), ("v", "sd"), ("v", "variance"))))
    rounded("large", group(big, [], named(("v", "median"), ("v", "sd"), ("id", "median"), ("id", "variance"))))


sorts()
joins()
expressions()
aggregations()
