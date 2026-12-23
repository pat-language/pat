"""std.dataframe's errors: frames whose columns and height disagree, a
join kind, sort directions and types that do not fit; the storage and the
rows of a filtered frame."""

from std.dataframe import Column, DataFrame, column, lit_i, lit_s

def ints(xs: list[int]) -> Column:
    """An int column.

    xs: the cells.
    returns: the column.
    """
    return Column("int", xs.clone(), [], [], [])

def verb(df: DataFrame, k: int) -> int throws ValueError:
    """One of the verbs on a frame with a column `a`.

    df: the frame.
    k: the verb's number.
    returns: the height of its result.
    throws ValueError: the verb's.
    """
    var ok = DataFrame(["a"], [ints([3, 1, 2])], 3)
    match k:
        case 0:
            return df.filter(column("a").gt(lit_i(1))).height
        case 1:
            return df.select([column("a")]).height
        case 2:
            return df.with_column("z", column("a")).height
        case 3:
            return df.sort("a").height
        case 4:
            return df.sort_values(["a"]).height
        case 5:
            return df.agg(["a"], [column("a").count()]).height
        case 6:
            return df.join(ok, "a").height
        case 7:
            return ok.join(df, "a", "outer").height
        case _:
            return df.describe(["a"]).height

def each_verb(name: str, df: DataFrame):
    """Every verb's error, once when they all say the same.

    name: the frame's.
    df: the frame.
    """
    var seen: list[str] = []
    for k in range(9):
        var said = ""
        try:
            said = f"height {verb(df, k)}"
        except ValueError as e:
            said = f"{e}"
        if not (said in seen):
            seen.append(said)
    print(f"{name}: {seen}")

def attempt(k: int) -> DataFrame throws ValueError:
    """A call that does not fit its frame.

    k: its number.
    returns: nothing: each raises.
    throws ValueError: always.
    """
    var df = DataFrame(["a", "s"], [ints([3, 1, 2]), Column("str", [], [], ["x", "", "z"], [])], 3)
    match k:
        case 0:
            return df.join(df, "a", "cross")
        case 1:
            return df.join(df, "b")
        case 2:
            return df.join(df.select([column("s").alias("a")]), "a")
        case 3:
            return df.sort_values(["a", "s", "a"], [true, false])
        case 4:
            return df.sort_values(["a", "b"])
        case 5:
            return df.sort("b")
        case 6:
            return df.filter(~column("a"))
        case 7:
            return df.select([column("a").fillna(lit_s("x"))])
        case 8:
            return df.agg([], [column("s").median()])
        case _:
            return df.agg(["s"], [column("s").sd()])

def main() throws ValueError:
    """Print each error.

    throws ValueError: a verb failed.
    """
    var a = ints([3, 1, 2])
    each_verb("short column", DataFrame(["a", "b"], [a.clone(), ints([7])], 3))
    each_verb("height too large", DataFrame(["a"], [a.clone()], 5))
    each_verb("height too small", DataFrame(["a"], [a.clone()], 2))
    each_verb("names", DataFrame(["a", "b"], [a.clone()], 3))
    each_verb("kind", DataFrame(["a"], [Column("string", [], [], ["x"], [])], 1))
    for k in range(10):
        try:
            print(attempt(k).height)
        except ValueError as e:
            print(e)
    var df = DataFrame(["a", "b"], [a.clone(), ints([10, 20, 30])], 3)
    var kept = df.filter(column("a").gt(lit_i(1))).sort("a")
    print(kept.height, kept.names)
    for c in kept.columns():
        print(c.ints)
    var empty = df.filter(column("a").gt(lit_i(9)))
    print(
        empty.columns()[0].len(),
        empty.column("b").unwrap().len(),
        empty.with_column("c", lit_i(1)).schema(),
    )
    print(DataFrame(["a"], [a.clone()], 5).columns().len())
