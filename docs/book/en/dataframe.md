# Data tables: `std.dataframe` and `std.parquet`

## Why a data frame

Processing data in table form is more efficient with a **whole-column memory representation**: each column is a contiguous block of a single type, and filtering, aggregating or joining operate on whole columns, in memory, in parallel. That is the model of R (`data.frame`) and Apache Arrow, popularized by pandas and polars. Pat adopts it with `std.dataframe`: a `DataFrame` is a set of `Column`s of the same length, each named, each of one type (`int`, `float`, `str`, `bool`), read from a CSV and queried with verbs inspired by dplyr. The hot kernels are in C in the runtime, parallelized over the task pool (concurrency chapter): on the 10M-row bench of `bench/dataframe/`, `patc --release` stays within a small factor of polars on each operation.

## Reading and inspecting a CSV

`read_df(path)` reads a CSV with a header line and **infers each column's type** (int, then float, else str); the texts `nan`, `-nan`, `inf`, `infinity` are read as floats, sign included. `print(df)` shows the first 10 lines as a table; `schema()`, `height`, `names` give the shape; `column("...")` returns the column (`Option`, hence `.unwrap()` or `match`):

```pat
"""std.dataframe: read a CSV, inspect, pull a column out."""

from std.dataframe import column, read_df

def main() throws IoError, ValueError:
    """Write a small CSV, read it back, look inside.

    throws IoError: the CSV cannot be written or read.
    throws ValueError: a column is missing or a type mismatches.
    """
    write_csv(
        "sales.csv",
        [
            ["order", "customer", "category", "amount", "qty"],
            ["1", "ada", "books", "42.50", "2"],
            ["2", "grace", "books", "18.00", "1"],
            ["3", "ada", "games", "60.00", "1"],
            ["4", "linus", "games", "25.00", "3"],
        ],
        ',',
    )?
    var df = read_df("sales.csv")
    print(df.schema())
    print(df.height, df.names)
    print(df)
    var amounts = df.column("amount").unwrap().floats()
    print(amounts, sum(amounts))
    remove("sales.csv")?
```

```sh
$ pat run --interp df_basics.pat
[order: int, customer: str, category: str, amount: float, qty: int]
4 [order, customer, category, amount, qty]
order  customer  category  amount  qty
1      ada       books     42.5    2  
2      grace     books     18.0    1  
3      ada       games     60.0    1  
4      linus     games     25.0    3  
4 rows x 5 cols
[42.5, 18.0, 60.0, 25.0] 145.5
```

(`write_csv` and `remove` are prelude names, like `read_csv`.) A column can also be read cell by cell: `.kind`, `.len()`, `.cell(i)`, `.texts()`, or all at once `.floats()` for a numeric column. `read_df(path, only = ["amount"])` reads only the requested columns (pruning at read time). `columns()` gives every column at once. Both hold the frame's rows; the field `cols` is the storage behind them, which a filtered or sorted frame shares with its source. A column has no null: an empty CSV field is a missing cell, stored as NaN in a numeric column (an int column with one becomes float) and as `""` in a string column.

## Querying: expressions and verbs

A query is built with **expressions** (`DfExpr`): `column("amount") * column("qty")`, comparisons `.gt(...)` / `.lt(...)` / `.eq(...)`, literals `lit_i(...)` / `lit_f(...)` / `lit_s(...)` / `lit_b(...)`, the negation `~e`, and aggregations `.sum()` `.mean()` `.count()` `.min()` `.max()` `.median()` `.sd()` `.variance()` named by `.alias("...")`. Comparisons are methods: `column("amount") > lit_i(20)` is a compile error naming `.gt`. The **verbs** chain and each returns a new frame: `filter(e)`, `select(exprs)`, `with_column(name, e)`, `agg(keys, exprs)` (group-by + summary in one), `sort(by, descending)`, `sort_values(keys, descending)` for several keys, `head(n)`, `join(other, on, how)`, `drop_columns(names)`:

```pat
"""std.dataframe: filter, compute a column, group and aggregate, sort."""

from std.dataframe import column, lit_i, read_df

def main() throws IoError, ValueError:
    """Query the sales CSV.

    throws IoError: the CSV cannot be written or read.
    throws ValueError: a column is missing or a type mismatches.
    """
    write_csv(
        "sales.csv",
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
    var df = read_df("sales.csv")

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
    remove("sales.csv")?
```

```sh
$ pat run --interp df_query.pat
category  customer  spent  orders  max_order
books     ada       85.0   1       42.5     
games     linus     75.0   1       25.0     
games     ada       60.0   1       60.0     
3 rows x 5 cols
```

Here: we keep the orders over 20, we add a `total = amount * qty` column, we group by category and customer while aggregating (sum, count, max), we sort by `spent` descending. A sort is stable (rows of equal keys keep their order) and puts NaN last, in both directions. Arithmetic: int op int stays int (`/` is a float division), a mixed numeric op goes to float, `+` on strings concatenates, comparisons return booleans (an int column compares with a float literal as floats). A missing column or an incompatible type raises a declared `ValueError`.

## Joining two tables

`join(other, on, how)` joins on a key column; `how` is `"inner"` (the default), `"left"`, `"right"` or `"outer"`, with the rows and the order of pandas' `merge`; you often chain `select` (projection), `drop_columns`, `head`:

```pat
"""std.dataframe: join two frames on a key, select, head."""

from std.dataframe import column, lit_i, read_df

def main() throws IoError, ValueError:
    """Join sales with a category dimension.

    throws IoError: a CSV cannot be written or read.
    throws ValueError: a column is missing or a type mismatches.
    """
    write_csv(
        "sales.csv",
        [
            ["order", "category", "amount"],
            ["1", "books", "42.50"],
            ["2", "games", "60.00"],
            ["3", "books", "9.99"],
        ],
        ',',
    )?
    write_csv("cats.csv", [["category", "shelf"], ["books", "bookstore"], ["games", "games"]], ',')?
    var sales = read_df("sales.csv")
    var cats = read_df("cats.csv")
    var j = sales.join(cats, "category", "inner").drop_columns(["category"])
    print(j.sort("order", descending = false).head(2))
    print(j.filter(column("amount").gt(lit_i(20))).height)
    remove("sales.csv")?
    remove("cats.csv")?
```

```sh
$ pat run --interp df_join.pat
order  amount  shelf    
1      42.5    bookstore
2      60.0    games    
2 rows x 3 cols
2
```

A row without a match has missing cells in the other frame's columns: NaN in a numeric column, `""` in a string column (a bool column becomes `"true"`, `"false"`, `""`). `is_na()` tests a cell, `fillna(e)` fills it; `sort_values` takes one direction per key:

```pat
"""std.dataframe: a left join, its missing cells, several sort keys."""

from std.dataframe import column, lit_f, read_df

def main() throws IoError, ValueError:
    """Keep every order, matched or not.

    throws IoError: a CSV cannot be written or read.
    throws ValueError: a column is missing or a type mismatches.
    """
    write_csv(
        "orders.csv",
        [["customer", "amount"], ["ada", "42.5"], ["bob", "7"], ["ada", "60"], ["grace", "18"]],
        ',',
    )?
    write_csv("rates.csv", [["customer", "discount"], ["ada", "0.1"], ["grace", "0.2"]], ',')?
    var j = read_df("orders.csv").join(read_df("rates.csv"), "customer", how = "left")
    print(j.sort_values(["discount", "amount"], [false, true]))
    print(j.filter(~column("discount").is_na()).height)
    var full = j.with_column("discount", column("discount").fillna(lit_f(0.0)))
    print(
        full.agg(
            ["customer"],
            [column("amount").median().alias("median"), column("discount").max().alias("discount")],
        ),
    )
    remove("orders.csv")?
    remove("rates.csv")?
```

```sh
$ pat run --interp df_missing.pat
customer  amount  discount
ada       60.0    0.1     
ada       42.5    0.1     
grace     18.0    0.2     
bob       7.0     nan     
4 rows x 3 cols
3
customer  median  discount
ada       51.25   0.1     
bob       7.0     0.0     
grace     18.0    0.2     
3 rows x 3 cols
```

## Writing: CSV and parquet

`write_df(df, path)` writes a frame as CSV — tab-separated when the path ends in `.tsv` or `.tab`, a NaN cell written as an empty field, which `read_df` reads back as NaN. For **parquet** (Arrow's compressed column format, much faster to read back repeatedly), `std.parquet` offers `write_parquet(df, path)` and `read_parquet(path)` — **compiled modes and `pat run`**: `patc` links the shim's library automatically, `pat run` loads its shared library (the interpreter, `pat run --interp`, raises an `IoError`; the wasm target refuses the program):

```pat
"""std.parquet: write a frame to parquet and read it back (compiled modes, pat run)."""

from std.dataframe import read_df, read_parquet, write_parquet

def main() throws IoError, ValueError:
    """CSV -> frame -> parquet -> frame, compare.

    throws IoError: a file cannot be written or read.
    throws ValueError: a column is missing or a type mismatches.
    """
    write_csv(
        "sales.csv",
        [
            ["order", "customer", "amount"],
            ["1", "ada", "42.50"],
            ["2", "grace", "18.00"],
            ["3", "ada", "60.00"],
        ],
        ',',
    )?
    var df = read_df("sales.csv")
    write_parquet(df, "sales.parquet")
    var back = read_parquet("sales.parquet")
    print(back.schema())
    print(back.height, back == df)
    remove("sales.csv")?
    remove("sales.parquet")?
```

```sh
$ pat run df_parquet.pat
[order: int, customer: str, amount: float]
3 true
```

The CSV → parquet → frame round trip gives back the same schema and the same frame (`back == df` is true): parquet keeps the types (int64/int32 → int, float64/float32 → float, utf8 → str, bool → bool); a null field or another Arrow type raises a `ValueError`.

## Summary

- `read_df(path)` reads a CSV (header, inferred types — `nan`/`inf` included —, `only = [...]` to prune); `write_df` writes it. A NaN cell is missing, as in pandas: the aggregations (`sum`, `mean`, `count`, `min`, `max`, `median`, `sd`, `variance`) skip it, `sort` puts it last, `is_na` and `fillna` find and fill it, and `describe` leaves it out. `std.parquet` adds `read_parquet`/`write_parquet`, in the compiled modes and `pat run`.
- A `DataFrame` is read with `schema()`, `height`, `names`, `column(name) -> Option[Column]`, `columns()`, `print(df)` (first 10 lines).
- Queries are `DfExpr`s (`column`, operators, `.gt`..., `lit_*`, aggregations `.sum()...` + `.alias`) used in the verbs `filter`, `select`, `with_column`, `agg`, `sort`, `sort_values`, `head`, `join`, `drop_columns` — each verb returns a new frame.
- Errors are declared: `IoError` for files, `ValueError` for a missing column or an incompatible type.
