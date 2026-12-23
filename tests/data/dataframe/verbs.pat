"""std.dataframe against pandas: sorts, joins, missing cells and
aggregations over NaN, ties, empty frames, one row, repeated keys and keys
of one side only. tools/dataframe_refs.py writes what pandas gives,
verbs.expected, case by case in this order."""

from std.dataframe import Column, DataFrame, DfExpr, column, lit_b, lit_f, lit_i, lit_s

def show(name: str, df: DataFrame):
    """Print a frame: its name, its schema, a line per row.

    name: the case.
    df: the frame.
    """
    print("== " + name)
    print("|".join(df.schema()))
    var cols = df.columns()
    for r in range(df.height):
        var row: list[str] = []
        for c in cols:
            row.append(c.cell(r))
        print("|".join(row))

def show_ids(name: str, df: DataFrame):
    """Print the order of a frame's rows: its `id` column on one line.

    name: the case.
    df: the frame.
    """
    match df.column("id"):
        case Some(c):
            print("== " + name + ": " + " ".join(c.texts()))
        case None:
            print("== " + name + ": no id")

def show_rounded(name: str, df: DataFrame):
    """Print a frame, its floats with 9 decimals (pandas computes a
    variance in another order).

    name: the case.
    df: the frame.
    """
    print("== " + name)
    print("|".join(df.schema()))
    var cols = df.columns()
    for r in range(df.height):
        var row: list[str] = []
        for c in cols:
            if c.kind == "float":
                row.append(f"{c.flts[r]:.9f}")
            else:
                row.append(c.cell(r))
        print("|".join(row))

def ints(xs: list[int]) -> Column:
    """An int column.

    xs: the cells.
    returns: the column.
    """
    return Column("int", xs.clone(), [], [], [])

def flts(xs: list[float]) -> Column:
    """A float column.

    xs: the cells.
    returns: the column.
    """
    return Column("float", [], xs.clone(), [], [])

def strs(xs: list[str]) -> Column:
    """A str column.

    xs: the cells.
    returns: the column.
    """
    return Column("str", [], [], xs.clone(), [])

def bools(xs: list[bool]) -> Column:
    """A bool column.

    xs: the cells.
    returns: the column.
    """
    return Column("bool", [], [], [], xs.clone())

def small() -> DataFrame:
    """Ten rows with ties, NaN, both zeros, infinities and texts that
    share their first eight bytes.

    returns: the frame.
    """
    return DataFrame(
        ["id", "i", "f", "s", "b"],
        [
            ints([0, 1, 2, 3, 4, 5, 6, 7, 8, 9]),
            ints([3, -1, 3, 0, -7, -1, 3, 9223372036854775807, -1, 0]),
            flts([1.5, nan, -0.0, 0.0, -inf, nan, 1.5, inf, 0.0, -2.5]),
            strs(
                [
                    "pear",
                    "",
                    "prefixed_b",
                    "prefixed_a",
                    "pear",
                    "Zoé",
                    "",
                    "prefixed",
                    "prefixed_a",
                    "z",
                ],
            ),
            bools([true, false, true, true, false, false, true, false, true, false]),
        ],
        10,
    )

def large(n: int) -> DataFrame:
    """n pseudo-random rows, enough for the compiled modes to sort, join
    and group by chunks.

    n: the rows.
    returns: the frame.
    """
    var id: list[int] = []
    var g: list[int] = []
    var v: list[float] = []
    var t: list[str] = []
    var x = 20261223
    for i in range(n):
        id.append(i)
        x = (x * 1103515245 + 12345) % 2147483648
        g.append((x / 65536) % 7 - 3)
        x = (x * 1103515245 + 12345) % 2147483648
        var k = (x / 65536) % 40
        v.append(nan if k == 0 else float(k - 20) / 4.0)
        x = (x * 1103515245 + 12345) % 2147483648
        t.append("category_" + str((x / 65536) % 11))
    return DataFrame(["id", "g", "v", "t"], [ints(id), ints(g), flts(v), strs(t)], n)

def sorts() throws ValueError:
    """One key, several keys, the first rows, after a filter.

    throws ValueError: a column is missing.
    """
    var df = small()
    for k in ["i", "f", "s", "b"]:
        show_ids("sort " + k, df.sort(k))
        show_ids("sort " + k + " descending", df.sort(k, descending = true))
        for n in [0, 1, 2, 9]:
            show_ids(f"head {n} of sort " + k, df.sort(k).head(n))
            show_ids(f"head {n} of sort " + k + " descending", df.sort(k, true).head(n))
    show("sorted cells", df.sort("f", true))
    show_ids("sort_values b f", df.sort_values(["b", "f"]))
    show_ids("sort_values b f descending", df.sort_values(["b", "f"], [true]))
    show_ids("sort_values b up f down", df.sort_values(["b", "f"], [false, true]))
    show_ids("sort_values s down i up f down", df.sort_values(["s", "i", "f"], [true, false, true]))
    show_ids("head 2 of sort_values s down i up", df.sort_values(["s", "i"], [true, false]).head(2))
    var kept = df.filter(column("i").lt(lit_i(3)))
    show_ids("sort after a filter", kept.sort("f"))
    show_ids("sort after a sort", kept.sort("s", true).sort("b"))
    var empty = df.filter(column("i").gt(lit_f(1e300)))
    show("sort of no row", empty.sort("f", true))
    show("sort_values of no row", empty.sort_values(["s", "f"]).head(3))
    var one = df.filter(column("id").eq(lit_i(5)))
    show("sort of one row", one.sort("f", true))
    var big = large(400)
    for k in ["g", "v", "t"]:
        show_ids("large " + k, big.sort(k))
        show_ids("large " + k + " descending", big.sort(k, true))
        show_ids("large head " + k, big.sort(k).head(30))
        show_ids("large head " + k + " descending", big.sort(k, true).head(30))
    show_ids("large t v", big.sort_values(["t", "v"], [false, true]))
    show_ids("large g t v", big.sort_values(["g", "t", "v"], [true, false, true]).head(50))

def joins() throws ValueError:
    """The four kinds over keys of each type.

    throws ValueError: a key is missing.
    """
    var l = DataFrame(
        ["k", "x", "s", "b"],
        [
            ints([2, 5, 1, 2, -1, 7]),
            ints([10, 11, 12, 13, 14, 15]),
            strs(["a", "b", "c", "d", "", "f"]),
            bools([true, false, true, false, true, false]),
        ],
        6,
    )
    var r = DataFrame(
        ["y", "k", "x", "b"],
        [
            flts([0.5, 1.5, nan, 3.5, 4.5]),
            ints([3, 2, 7, 2, -1]),
            ints([100, 101, 102, 103, 104]),
            bools([true, true, false, false, true]),
        ],
        5,
    )
    var fl = DataFrame(
        ["k", "x"],
        [flts([2.0, nan, 1.0, 2.0, 5.0, nan, 0.0]), ints([0, 1, 2, 3, 4, 5, 6])],
        7,
    )
    var fr = DataFrame(
        ["k", "y"],
        [flts([nan, 2.0, 3.0, 2.0, -1.0, -0.0]), ints([10, 11, 12, 13, 14, 15])],
        6,
    )
    var sl = DataFrame(
        ["k", "x"],
        [strs(["b", "a", "é", "b", "prefixed_1"]), ints([1, 2, 3, 4, 5])],
        5,
    )
    var sr = DataFrame(
        ["k", "y"],
        [strs(["prefixed_2", "b", "é", "c"]), strs(["p", "q", "", "s"])],
        4,
    )
    var bl = DataFrame(["k", "x"], [bools([true, true]), ints([1, 2])], 2)
    var br = DataFrame(["k", "y"], [bools([false, true, true]), ints([3, 4, 5])], 3)
    var empty = l.filter(column("k").gt(lit_i(100)))
    for how in ["inner", "left", "right", "outer"]:
        show("int keys " + how, l.join(r, "k", how))
        show("float keys " + how, fl.join(fr, "k", how))
        show("str keys " + how, sl.join(sr, "k", how))
        show("bool keys " + how, bl.join(br, "k", how))
        show("int and float keys " + how, l.join(fr, "k", how))
        show("float and int keys " + how, fr.join(l, "k", how))
        show("no left row " + how, empty.join(r, "k", how))
        show("no right row " + how, r.join(empty, "k", how))
        show("one row " + how, l.head(1).join(r.sort("y", true).head(1), "k", how))
        var j = l.filter(column("x").ne(lit_i(12))).join(r.sort("x", true), "k", how)
        show("views " + how, j)
        show(
            "join then agg " + how,
            j.agg(["s"], [column("y").sum(), column("x").count(), column("x_r").max()]),
        )
        show("join then sort " + how, j.sort_values(["y", "x"], [true]))
    var big = large(300)
    var dim = big.filter(column("id").lt(lit_i(8))).with_column("id2", column("id")).drop_columns(
        ["id", "v", "t"],
    )
    for how in ["left", "outer"]:
        var j = big.filter(column("g").ne(lit_i(2))).join(dim, "g", how)
        show(
            "large " + how,
            j.agg(["g"], [column("id").count(), column("id2").sum(), column("id").sum()]),
        )
        show_ids("large order " + how, j)

def expressions() throws ValueError:
    """Missing cells told, filled and left out; negation.

    throws ValueError: a type does not fit.
    """
    var df = small().with_column("half", column("i") / lit_i(2))
    show(
        "is_na",
        df.select(
            [
                column("i").is_na().alias("i"),
                column("f").is_na().alias("f"),
                column("s").is_na().alias("s"),
            ],
        ),
    )
    show_ids("filter is_na", df.filter(column("f").is_na()))
    show_ids("filter ~is_na", df.filter(~column("f").is_na()))
    show_ids("filter ~(a & b)", df.filter(~(column("b") & column("f").gt(lit_f(0.0)))))
    show_ids("filter ~~b", df.filter(~~column("b")))
    show(
        "fillna literal",
        df.select(
            [
                column("f").fillna(lit_f(9.5)).alias("f"),
                column("s").fillna(lit_s("none")).alias("s"),
            ],
        ),
    )
    show("fillna int literal", df.select([column("f").fillna(lit_i(-1)).alias("f")]))
    show(
        "fillna column",
        df.select(
            [
                column("f").fillna(column("half")).alias("f"),
                column("f").fillna(column("id")).alias("g"),
            ],
        ),
    )
    show(
        "fillna without a missing cell",
        df.select(
            [column("i").fillna(lit_i(4)).alias("i"), column("b").fillna(lit_b(false)).alias("b")],
        ),
    )
    show(
        "fillna in an expression",
        df.agg([], [(column("f").fillna(lit_f(0.0)) + column("id")).max().alias("m")]),
    )
    var empty = df.filter(column("id").lt(lit_i(0)))
    show(
        "expressions of no row",
        empty.select([(~column("b")).alias("n"), column("f").fillna(lit_f(1.0)).alias("f")]),
    )

def aggregations() throws ValueError:
    """median, sd and variance, grouped and not.

    throws ValueError: a type does not fit.
    """
    var df = DataFrame(
        ["k", "k2", "x", "n"],
        [
            strs(["a", "b", "a", "c", "b", "a", "d", "a", "d"]),
            ints([-1, 1, -1, 1, 1, 2, 2, -1, 2]),
            flts([1.0, nan, 4.0, 2.5, 7.0, nan, nan, 10.5, nan]),
            ints([5, 3, -2, 8, 4, 9, 1, 0, 1]),
        ],
        9,
    )
    var stats: list[DfExpr] = []
    for c in ["x", "n"]:
        stats.append(column(c).median())
        stats.append(column(c).sd())
        stats.append(column(c).variance())
    show_rounded("one group", df.agg([], stats))
    show_rounded("by k", df.agg(["k"], stats))
    show_rounded("by k2", df.agg(["k2"], stats))
    show_rounded("by k k2", df.agg(["k", "k2"], stats))
    show_rounded("by k after a sort", df.sort("n").agg(["k"], stats))
    show_rounded("one group of a view", df.filter(column("n").gt(lit_i(1))).agg([], stats))
    show_rounded("of one row", df.head(1).agg(["k"], stats))
    show_rounded("of no row", df.head(0).agg(["k"], stats))
    show_rounded(
        "of an expression",
        df.agg(["k"], [(column("x") * column("n")).median().alias("m")]),
    )
    show(
        "sums by k2",
        df.agg(
            ["k2"],
            [column("n").sum(), column("n").mean(), column("n").min(), column("n").max()],
        ),
    )
    show(
        "count of a bool",
        small().agg(["b"], [column("b").count(), column("s").min(), column("s").max()]),
    )
    var big = large(500)
    show_rounded(
        "large by g",
        big.agg(["g"], [column("v").median(), column("v").sd(), column("v").variance()]),
    )
    show_rounded(
        "large",
        big.agg(
            [],
            [
                column("v").median(),
                column("v").sd(),
                column("id").median(),
                column("id").variance(),
            ],
        ),
    )

def main() throws ValueError:
    """Every case.

    throws ValueError: a verb failed.
    """
    sorts()
    joins()
    expressions()
    aggregations()
