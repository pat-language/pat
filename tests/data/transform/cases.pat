"""DataFrame.transform ("clr", "closure", "hellinger"): what it does
with zeros and the pseudocount, negative values, NaN and infinities, int
columns, repeated and extra columns, views, and the errors. Every float
prints with its shortest exact text, so a changed last bit shows."""

from std.dataframe import DataFrame, Column

def show(df: DataFrame, cols: list[str]) throws ValueError:
    """Print the column kinds and height of a frame, then the chosen
    columns row by row.

    df: the frame.
    cols: the columns to print.
    throws ValueError: a column unreadable.
    """
    var kinds: list[str] = []
    for n in df.names:
        match df.column(n):
            case Some(c):
                kinds.append(n + ":" + c.kind)
            case None:
                kinds.append(n + ":?")
    print(" ".join(kinds), df.height)
    for r in range(df.height):
        var cells: list[str] = []
        for n in cols:
            match df.column(n):
                case Some(c):
                    cells.append(c.cell(r))
                case None:
                    cells.append("?")
        print(" ".join(cells))

def fcol(xs: list[float]) -> Column:
    """A float column.

    xs: the cells.
    returns: the column.
    """
    return Column("float", [], xs.clone(), [], [])

def icol(xs: list[int]) -> Column:
    """An int column.

    xs: the cells.
    returns: the column.
    """
    return Column("int", xs.clone(), [], [], [])

def attempt(df: DataFrame, cols: list[str], how: str):
    """Print the error a transform raises, or that it raised none.

    df: the frame.
    cols: the columns.
    how: the transform.
    """
    try:
        var t = df.transform(cols, how = how)
        print("no error", t.height)
    except ValueError as e:
        print("ValueError", e.message())

def lcg(seed: int) -> int:
    """The next state of a small generator (31 bits).

    seed: the state.
    returns: the next state.
    """
    return (seed * 1103515245 + 12345) % 2147483648

def main() throws ValueError:
    """Run the cases.

    throws ValueError: a bad column.
    """
    var nan = 0.0 / 0.0
    var inf = 1.0 / 0.0
    var df = DataFrame(
        ["id", "a", "b", "c", "n", "k"],
        [
            Column("str", [], [], ["r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7"], []),
            fcol([10.0, 0.0, 3.0, 0.0, 7.5, -2.0, nan, 1.0]),
            fcol([0.0, 0.0, 5.0, 0.0, 0.1, 4.0, 2.0, inf]),
            fcol([25.0, 0.0, 0.0, 0.0, 12.0, 0.0, 9.0, 3.0]),
            icol([4, 0, 8, 0, 1, 2, 3, 6]),
            fcol([1.5, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5, 8.5]),
        ],
        8,
    )
    var taxa = ["a", "b", "c", "n"]
    print("== clr default pseudocount")
    show(df.transform(taxa), ["a", "b", "c", "n", "k"])
    print("== clr pseudocount 1")
    show(df.transform(taxa, how = "clr", pseudocount = 1.0), ["a", "b", "c", "n"])
    print("== clr pseudocount 0.25 on two columns")
    show(df.transform(["c", "a"], how = "clr", pseudocount = 0.25), ["a", "b", "c"])
    print("== closure")
    show(df.transform(taxa, how = "closure"), ["a", "b", "c", "n"])
    print("== hellinger")
    show(df.transform(taxa, how = "hellinger"), ["a", "b", "c", "n"])
    print("== one column")
    show(df.transform(["a"], how = "clr"), ["a"])
    show(df.transform(["a"], how = "closure"), ["a"])
    print("== no columns")
    show(df.transform([], how = "clr"), ["id", "k"])
    print("== a column twice")
    show(df.transform(["c", "n", "c"], how = "clr"), ["c", "n"])
    print("== a view")
    var v = df.head(5)
    show(v.transform(taxa, how = "clr"), ["a", "b", "c", "n"])
    show(v.transform(taxa, how = "hellinger"), ["a", "b", "c", "n"])
    print("== an empty frame")
    show(df.head(0).transform(taxa, how = "clr"), ["a"])
    print("== errors")
    attempt(df, taxa, "alr")
    attempt(df, ["a", "id"], "clr")
    attempt(df, ["a", "nope"], "closure")
    attempt(df, ["id"], "hellinger")
    print("== a larger table of counts")
    var s = 12345
    var xa: list[float] = []
    var xb: list[float] = []
    var xc: list[float] = []
    var xd: list[int] = []
    for i in range(257):
        s = lcg(s)
        xa.append(float(s % 7) * 1.37)
        s = lcg(s)
        xb.append(float(s % 1000) / 3.0)
        s = lcg(s)
        xc.append(float(s % 3) if s % 5 > 1 else 0.0)
        s = lcg(s)
        xd.append(s % 100000)
    var big = DataFrame(["a", "b", "c", "d"], [fcol(xa), fcol(xb), fcol(xc), icol(xd)], 257)
    for how in ["clr", "closure", "hellinger"]:
        var t = big.transform(["a", "b", "c", "d"], how = how)
        var sum = 0.0
        var acc = 0.0
        for n in ["a", "b", "c", "d"]:
            for x in t.column(n).unwrap().floats():
                sum += x
                acc += x * x
        print(how, sum, acc, t.column("c").unwrap().flts[100], t.column("d").unwrap().flts[256])
