"""DataFrames (std.dataframe, phase 1): CSV in, verbs, aggregated out.

A `DataFrame` is named columns of equal length; `column("name")` builds
expressions (`column("amount") * column("qty")`, `.gt(lit_i(500))`),
aggregations (`.sum()`, `.mean()`, `.count()`, `.min()`, `.max()`,
`.median()`, `.sd()`, `.variance()` with `.alias(...)`). The verbs are
dplyr's: filter, select, with_column, agg(keys, exprs), sort,
sort_values, head, join, drop_columns.
"""

from std.dataframe import DataFrame, column, lit_f, lit_i, lit_s, read_df, write_df

def main() throws IoError, ValueError:
    """Build a small sales CSV, then query it.

    throws IoError: the scratch CSV cannot be written or read.
    throws ValueError: a column is missing or an expression mismatches.
    """
    var path = "dataframe_example.csv"
    write_csv(
        path,
        [
            ["order", "customer", "category", "amount", "qty"],
            ["1", "ada", "books", "42.50", "2"],
            ["2", "grace", "books", "18.00", "1"],
            ["3", "ada", "games", "60.00", "1"],
            ["4", "linus", "games", "25.00", "3"],
            ["5", "grace", "books", "9.99", "2"],
        ],
        ',',
    )?
    var df = read_df(path)
    print(df.schema())
    print(df)

    # filter + computed column + group-by aggregate, sorted
    var big = df.filter(column("amount").gt(lit_i(20)))
    var with_total = big.with_column("total", column("amount") * column("qty"))
    var q = with_total.agg(
        ["category", "customer"],
        [
            column("total").sum().alias("spent"),
            column("order").count().alias("orders"),
            column("amount").max().alias("max_order"),
        ],
    )
    q = q.sort("spent", descending = true)
    print(q)

    # select a projection, join with a dimension, drop a column
    var dim = read_df(path).select([column("category")]).agg(
        ["category"],
        [column("category").count().alias("n")],
    )
    var j = df.join(dim, "category", "inner").drop_columns(["qty"])
    print(j.head(3))
    write_df(q, "dataframe_out.csv")

    # an int column against a float literal compares as floats, on either side
    var ids = df.select([column("qty")])
    print(ids.filter(column("qty").gt(lit_f(2.5))).height)
    print(ids.filter(column("qty").lt(lit_f(2.5))).height)
    print(ids.filter(column("qty").eq(lit_f(2.0))).height)
    print(ids.filter(lit_f(2.5).le(column("qty"))).height)
    remove(path)
    remove("dataframe_out.csv")
