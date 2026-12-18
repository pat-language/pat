"""NaN cells in std.dataframe's aggregations, describe and write_df."""

from std.dataframe import DataFrame, Column, column, read_df, write_df

def main() throws ValueError, IoError:
    """Aggregate a frame with NaN cells, describe it, write and read it.

    throws ValueError: TODO
    throws IoError: TODO
    """
    var df = DataFrame(
        ["g", "x"],
        [
            Column("str", [], [], ["a", "a", "a", "b", "b", "c"], []),
            Column("float", [], [1.0, nan, 3.0, nan, nan, 5.0], [], []),
        ],
        6,
    )
    var all = df.agg(
        [],
        [
            column("x").sum().alias("sum"),
            column("x").mean().alias("mean"),
            column("x").count().alias("n"),
            column("x").min().alias("min"),
            column("x").max().alias("max"),
        ],
    )
    print(all.fmt())
    var by = df.agg(
        ["g"],
        [
            column("x").sum().alias("sum"),
            column("x").mean().alias("mean"),
            column("x").count().alias("n"),
            column("x").min().alias("min"),
            column("x").max().alias("max"),
        ],
    )
    print(by.sort("g", false).fmt())
    print(df.describe(["x"]).fmt())
    write_df(df, "nan.tsv")
    print(read_file("nan.tsv")?)
    var back = read_df("nan.tsv", sep = "\t")
    print(back.agg([], [column("x").count().alias("n")]).fmt())
