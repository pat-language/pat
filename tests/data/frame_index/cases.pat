"""DataFrame.column on wide frames (a lookup table behind it): frames a
program builds field by field and frames the verbs and the readers build,
duplicate names (the first column wins), a missing name, names edited in
place, a frame of 2,000 columns read by name. A lookup is repeated so that
it runs before and after the table is built."""

from std.dataframe import DataFrame, Column, column, lit_i, read_df, write_df

def icol(xs: list[int]) -> Column:
    """An int column.

    xs: the cells.
    returns: the column.
    """
    return Column("int", xs.clone(), [], [], [])

def wide(n: int) -> DataFrame:
    """A frame of n int columns "c0" .. "c<n-1> and three rows: column j,
    row r holds j * 100 + r.

    n: the number of columns.
    returns: the frame.
    """
    var names: list[str] = []
    var cols: list[Column] = []
    for j in range(n):
        names.append("c" + str(j))
        cols.append(icol([j * 100, j * 100 + 1, j * 100 + 2]))
    return DataFrame(names, cols, 3)

def look(df: DataFrame, name: str) -> str:
    """The cells of a column read by name, or "none".

    df: the frame.
    name: the column's name.
    returns: the text.
    """
    match df.column(name):
        case Some(c):
            var cells: list[str] = []
            for r in range(c.len()):
                cells.append(c.cell(r))
            return name + "=" + ",".join(cells)
        case None:
            return name + "=none"

def probe(label: str, df: DataFrame, names: list[str]):
    """Print the lookups of some names, eight rounds: every round must
    answer as the first.

    label: the line's start.
    df: the frame.
    names: the names to look up.
    """
    var first: list[str] = []
    var same = true
    for rnd in range(8):
        var line: list[str] = []
        for n in names:
            line.append(look(df, n))
        if rnd == 0:
            first = line.clone()
        elif line != first:
            same = false
    print(label, df.names.len(), df.height, same)
    for l in first:
        print("  " + l)

def total(df: DataFrame) -> int:
    """The sum of the first cell of every column, read by name.

    df: the frame.
    returns: the sum.
    """
    var s = 0
    for n in df.names:
        match df.column(n):
            case Some(c):
                s += c.ints[0]
            case None:
                s += 1000000000
    return s

def main() throws ValueError, IoError:
    """Run the cases.

    throws ValueError: a failing verb.
    throws IoError: the file round trip.
    """
    print("== built field by field")
    probe(
        "narrow",
        DataFrame(["a", "b", "a"], [icol([1]), icol([2]), icol([3])], 1),
        ["a", "b", "z"],
    )
    var w = wide(100)
    probe("wide100", w, ["c0", "c1", "c63", "c64", "c99", "c100", "nope"])
    var dnames: list[str] = []
    var dcols: list[Column] = []
    for j in range(100):
        dnames.append("c" + str(j))
        dcols.append(icol([j, j, j]))
    dnames.append("c5")
    dcols.append(icol([7777, 7777, 7777]))
    dnames.append("c0")
    dcols.append(icol([8888, 8888, 8888]))
    var dup = DataFrame(dnames, dcols, 3)
    probe("duplicates", dup, ["c0", "c5", "c99", "c100"])
    print("== 2000 columns")
    var big = wide(2000)
    probe("big", big, ["c0", "c1000", "c1999", "c2000", ""])
    print("total", total(big), total(big.head(2)), total(big.clone()))
    print("== verbs on a wide frame")
    var exprs = [column("c3"), column("c4")]
    for j in range(5, 70):
        exprs.append(column("c" + str(j)))
    exprs.append(column("c9").alias("c3"))
    var s = w.select(exprs)
    probe("select", s, ["c3", "c4", "c9", "c69", "c70", "c0"])
    print("total", total(s))
    var h = w.head(2)
    probe("head", h, ["c1", "c70"])
    var f = w.filter(column("c1").gt(lit_i(100)))
    probe("filter", f, ["c1", "c2", "c99"])
    var so = w.sort("c4", true)
    probe("sort", so, ["c4", "c5"])
    var wc = w.with_column("extra", column("c1") + column("c2"))
    probe("with_column new", wc, ["extra", "c7", "c99"])
    var wr = w.with_column("c7", column("c8") * lit_i(2))
    probe("with_column replace", wr, ["c7", "c8", "c99"])
    var dr = w.drop_columns(["c2", "c50"])
    probe("drop_columns", dr, ["c2", "c3", "c50", "c51", "c99"])
    var gone: list[str] = []
    for k in range(10, 50, 2):
        gone.append("c" + str(k))
    gone.append("nope")
    var dr2 = w.drop_columns(gone)
    probe("drop_columns many", dr2, ["c10", "c11", "c48", "c49", "c99", "nope"])
    var other = DataFrame(["c0", "z"], [icol([100, 0, 101]), icol([5, 6, 7])], 3)
    var j = w.join(other, "c0", "inner")
    probe("join", j, ["c0", "c1", "z", "c99"])
    var g = w.agg(["c0"], [column("c1").sum().alias("s"), column("c2").max().alias("m")])
    probe("agg", g, ["c0", "s", "m"])
    var names: list[str] = []
    for k in range(80):
        names.append("c" + str(k))
    var t = w.transform(names, how = "closure")
    probe("transform", t.select([column("c1"), column("c2")]), ["c1", "c2"])
    probe("transform wide", t, ["c0", "c1", "c79", "c80"])
    print("== files")
    write_df(wide(200), "frame_index_wide.csv")
    var rd = read_df("frame_index_wide.csv")
    probe("read_df", rd, ["c0", "c1", "c199", "c200"])
    print("total", total(rd))
    var rd2 = read_df("frame_index_wide.csv", only = ["c5", "c150"])
    probe("read_df only", rd2, ["c5", "c150", "c0"])
    print("== names edited in place")
    var e = wide(100)
    probe("before", e, ["c3", "c99"])
    e.names[3] = "renamed"
    probe("renamed", e, ["renamed", "c3", "c4", "c99"])
    e.names.append("late")
    e.cols.append(icol([42, 43, 44]))
    probe("appended", e, ["late", "renamed", "c99", "c100"])
    var cl = e.clone()
    probe("clone", cl, ["late", "renamed", "c0"])
