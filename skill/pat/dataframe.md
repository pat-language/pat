# Data frames with std.dataframe

Read this when a pat program works on a table: a CSV, TSV or parquet
file read into columns, filtered, sorted, grouped, joined, summarised
and written out. `std.dataframe` is pandas' `read_csv` plus dplyr's
verbs, in the standard library: no dependency, no import (`from
std.dataframe import column, read_df` is accepted). Every block below
compiles and prints its `#>` lines; a block without a module docstring
is the body of a `main() throws IoError, ValueError`.

## The model

- A `DataFrame` is named columns of equal length: `df.names`,
  `df.height` (the row count), `df.schema()`. There is no index and no
  row labels.
- A `Column` has a `kind`, `"int"`, `"float"`, `"str"` or `"bool"`, and
  its cells in the matching list: `.ints`, `.flts`, `.strs`, `.bools`.
- There is no null. A missing field is NaN in a float column and `""` in
  a str column; an int or bool column with a missing field is read as a
  float or str column.
- Expressions are `DfExpr` values built from `column("name")` and the
  literals `lit_i`, `lit_f`, `lit_s`, `lit_b`. Each verb takes
  expressions and returns a new frame; the frame it is called on is
  unchanged.
- A missing column or a type mismatch raises `ValueError` when the verb
  runs (not at compile time); a file that cannot be read raises
  `IoError`. The function calling the verbs declares
  `throws IoError, ValueError`.

```pat
csv_lines = [
    "order,customer,category,amount,qty",
    "1,ada,books,42.5,2",
    "2,grace,books,18,1",
    "3,ada,games,60,1",
    "4,linus,games,25,3",
    "5,grace,books,9.99,2",
]
write_file("sales.csv", "\n".join(csv_lines) + "\n")?
df = read_df("sales.csv")
print(df.schema())
#> [order: int, customer: str, category: str, amount: float, qty: int]
print(df.height, df.names[1])
#> 5 customer
print(df.head(3))
#> order  customer  category  amount  qty
#> 1      ada       books     42.5    2
#> 2      grace     books     18.0    1
#> 3      ada       games     60.0    1
#> 3 rows x 5 cols
```

`print(df)` shows the first 10 rows and the frame's size.

## Reading and building

- `read_df(path, only = [], sep = ",", na_values = default_na_values(),
  header = true)` reads a delimited file as pandas' `read_csv` does:
  the same column types, names and cells. `only` reads those columns,
  in that order (pandas' `usecols`). `sep` is one ASCII character as a
  `str`. `header = false` names the columns `"0"`, `"1"`, ...
- `read_table(path)` is `read_df` with `sep = "\t"`.
- `read_parquet(path)` reads a parquet file (int, float, string and
  bool columns, no nulls) in compiled programs and `pat run`; the
  interpreter raises `IoError`.
- `DataFrame(names, cols, height)` builds a frame from lists:
  `Column(kind, ints, flts, strs, bools)` with the matching list filled
  and the three others `[]`. `height` must equal every column's
  length: the constructor does not check it.

```pat
lines = [
    "gene\tlength\tgc\tstatus",
    "BRCA1\t81189\t0.43\tNA",
    "TP53\t19149\t\tknown",
    "MYC\t5364\t0.52\tnovel",
]
write_file("genes.tsv", "\n".join(lines) + "\n")?
genes = read_table("genes.tsv", only = ["gc", "gene"])
print(genes.schema())
#> [gc: float, gene: str]
print(genes.column("gc").unwrap().flts)
#> [0.43, nan, 0.52]
var frame = DataFrame(
    ["sample", "reads", "passed"],
    [
        Column("str", [], [], ["s1", "s2"], []),
        Column("int", [1200, 950], [], [], []),
        Column("bool", [], [], [], [true, false]),
    ],
    2,
)
print(frame.schema())
#> [sample: str, reads: int, passed: bool]
```

## Reading cells

`df.column(name)` returns `Option[Column]` (`None` for a missing name):
take it with `.unwrap()` or `match`. The column it gives holds exactly
the frame's rows. Then:

- `.ints`, `.flts`, `.strs`, `.bools`: the cells, for the column's kind.
- `.floats()`: an int or float column as `list[float]` (for std.stats
  and std.plot); `.texts()`: any column as `list[str]`.
- `.cell(i)`: one cell as text; `.len()`.

Read a column once, before a loop over rows: each `df.column(name)`
call gathers the column again.

```pat
write_file("sales.csv", "customer,amount,qty\nada,42.5,2\ngrace,18,1\nada,60,1\n")?
df = read_df("sales.csv").filter(column("qty").eq(lit_i(1)))
who = df.column("customer").unwrap()
amount = df.column("amount").unwrap()
for i in range(df.height):
    print(f"{who.strs[i]}: {amount.flts[i]:.2f}")
#> grace: 18.00
#> ada: 60.00
print(df.column("qty").unwrap().floats(), df.column("missing").is_none())
#> [1.0, 1.0] true
```

`df.cols[i]` is the storage under the frame, not its rows: after a
`filter`, `sort` or `join` it still holds every original row. Read
cells through `df.column(name)`.

## Selecting, filtering, computing, sorting

| pandas / polars | pat |
|---|---|
| `df[df.amount > 20]` | `df.filter(column("amount").gt(lit_i(20)))` |
| `(a > 1) & (b == "x")`, `\|` | `column("a").gt(lit_i(1)) & column("b").eq(lit_s("x"))`, `\|` |
| `==  !=  <  <=  >  >=` | `.eq .ne .lt .le .gt .ge`, each taking a `DfExpr` |
| `df[["a", "b"]]`, `select` | `df.select([column("a"), column("b")])` |
| `rename(columns={"a": "x"})` | `df.select([column("a").alias("x"), ...])` |
| `df.assign(t=df.a * df.b)`, `with_columns` | `df.with_column("t", column("a") * column("b"))` (replaces a column of that name) |
| `drop(columns=[...])` | `df.drop_columns([...])` |
| `sort_values("a", ascending=False)` | `df.sort("a", descending = true)` (one key) |
| `head(n)` | `df.head(n)` |
| `len(df)`, `df.dtypes` | `df.height`, `df.schema()` |

- Arithmetic: `+ - * / %` between expressions; `/` is float division
  (`column("a") / lit_i(2)` gives 0.5 for 1), unlike pat's integer `/`.
  `+` on str columns concatenates. int with float gives float.
- A literal broadcasts: `df.with_column("one", lit_i(1))`.
- Compare an int column with an int literal (`lit_i`), rounding the
  bound yourself: in compiled programs an int column compared with a
  `lit_f` selects the wrong rows (`column("n").gt(lit_f(2.5))` keeps
  every row), where the interpreter is right.
- `&` and `|` combine bool expressions; there is no `not`: flip the
  comparison (`.ne` for `.eq`, `.ge` for `.lt`).
- `.sort(by, descending)` takes one column and both arguments. Ascending
  keeps the order of equal keys and puts NaN last; descending is that
  order reversed (NaN first, equal keys in reverse order). For several
  keys, sort by the secondary key, then by the primary one ascending.

```pat
csv_lines = [
    "order,customer,category,amount,qty",
    "1,ada,books,42.5,2",
    "2,grace,books,18,1",
    "3,ada,games,60,1",
    "4,linus,games,25,3",
    "5,grace,books,9.99,2",
]
write_file("sales.csv", "\n".join(csv_lines) + "\n")?
df = read_df("sales.csv")
big = df.filter(column("amount").gt(lit_i(20)) & column("category").eq(lit_s("games")))
print(big.select([column("order"), column("customer").alias("who")]))
#> order  who
#> 3      ada
#> 4      linus
#> 2 rows x 2 cols
var t = df.with_column("total", column("amount") * column("qty"))
t = t.with_column("share", column("qty") / lit_i(10))
t = t.drop_columns(["order", "category"]).sort("total", false).sort("customer", false)
print(t)
#> customer  amount  qty  total  share
#> ada       60.0    1    60.0   0.1
#> ada       42.5    2    85.0   0.2
#> grace     18.0    1    18.0   0.1
#> grace     9.99    2    19.98  0.2
#> linus     25.0    3    75.0   0.3
#> 5 rows x 5 cols
```

## Group-by and aggregate

`df.agg(keys, exprs)` is `group_by(keys)` and `summarise(exprs)` in one
call: one row per group, groups in first-seen order, the key columns
first. An aggregation is `column(...)` followed by `.sum()`, `.mean()`,
`.count()`, `.min()` or `.max()`, named with `.alias(...)`. `keys = []`
aggregates the whole frame into one row.

```pat
csv_lines = [
    "order,customer,category,amount,qty",
    "1,ada,books,42.5,2",
    "2,grace,books,18,1",
    "3,ada,games,60,1",
    "4,linus,games,25,3",
    "5,grace,books,9.99,2",
]
write_file("sales.csv", "\n".join(csv_lines) + "\n")?
df = read_df("sales.csv")
by_cat = df.agg(
    ["category"],
    [
        column("amount").sum().alias("revenue"),
        column("order").count().alias("orders"),
        column("amount").max().alias("largest"),
    ],
)
print(by_cat.sort("revenue", true))
#> category  revenue  orders  largest
#> games     85.0     2       60.0
#> books     70.49    3       42.5
#> 2 rows x 4 cols
print(df.agg([], [column("qty").sum().alias("items")]))
#> items
#> 9
#> 1 rows x 1 cols
```

The five aggregations are the whole list: a median, a standard deviation
or a quantile per group comes from `df.describe(cols, by)` (below) or
from std.stats on each group's `floats()`.

## Joining

`df.join(other, on, "inner")` is a hash join on one key column present
in both frames: the inner join is the only kind (another `how` raises
`ValueError`). The right frame's key column is dropped, and a right
column whose name the left already has is renamed `<name>_r`.

```pat
write_file("orders.csv", "id,customer,amount\n1,ada,42.5\n2,grace,18\n3,bob,7\n4,ada,60\n")?
write_file("people.csv", "customer,city,id\nada,London,100\ngrace,Arlington,200\n")?
j = read_df("orders.csv").join(read_df("people.csv"), "customer", "inner")
print(j)
#> id  customer  amount  city       id_r
#> 1   ada       42.5    London     100
#> 2   grace     18.0    Arlington  200
#> 4   ada       60.0    London     100
#> 3 rows x 5 cols
```

A left join is the inner join plus the left rows whose key the right
frame lacks: build those rows yourself (a `set` of the right keys, then
the left key column's cells not in it).

## Missing values

A missing field is one of `default_na_values()` (pandas' list: `""`,
`NA`, `NaN`, `null`, `N/A`, ...); `na_values = []` makes every field
data, and extending `default_na_values()` adds words.

| pandas | pat |
|---|---|
| `df.dropna(subset=["x"])`, x float | `df.filter(column("x").eq(column("x")))` (NaN differs from itself) |
| `df.dropna(subset=["s"])`, s str | `df.filter(column("s").ne(lit_s("")))` |
| `df.x.isna().sum()` | `df.height` minus the height of the filter above |
| `df.fillna(0)` | build the column in pat (`isnan(v)`), then a new `DataFrame` |

`.sum()` and `.mean()` of a float column holding NaN give NaN, and
`.count()` counts the NaN rows too; `.min()` and `.max()` pass NaN
over. pandas' `sum`, `mean` and `count` skip NaN: filter the NaN rows
out first to get pandas' numbers.

```pat
write_file("m.csv", "g,x\na,1.5\na,NA\nb,2.0\nb,4.0\n")?
df = read_df("m.csv")
print(df.agg(["g"], [column("x").mean().alias("mean"), column("x").count().alias("n")]))
#> g  mean  n
#> a  nan   2
#> b  3.0   2
#> 2 rows x 3 cols
clean = df.filter(column("x").eq(column("x")))
print(clean.agg(["g"], [column("x").mean().alias("mean"), column("x").count().alias("n")]))
#> g  mean  n
#> a  1.5   1
#> b  3.0   2
#> 2 rows x 3 cols
xs = df.column("x").unwrap().flts
filled = [0.0 if isnan(v) else v for v in xs]
fixed = DataFrame(
    ["g", "x"],
    [df.column("g").unwrap(), Column("float", [], filled, [], [])],
    df.height,
)
print(fixed.column("x").unwrap().flts)
#> [1.5, 0.0, 2.0, 4.0]
```

## Writing out

- `write_df(df, path)`: CSV with a header, always comma-separated
  whatever the extension; NaN is written `nan` (pandas writes an empty
  field), which `read_df` reads back as missing.
- `write_parquet(df, path)`: parquet (snappy), compiled programs and
  `pat run`.
- `write_csv(path, rows, sep)`: any `list[list[str]]`, with a `char`
  separator (`'\t'`), quoting fields as needed: the way to a TSV or to a
  layout of your own.

```pat
var df = DataFrame(
    ["k", "x"],
    [Column("str", [], [], ["a", "b"], []), Column("float", [], [0.5, nan], [], [])],
    2,
)
write_df(df, "out.csv")
print(read_file("out.csv")?)
#> k,x
#> a,0.5
#> b,nan
#>
write_parquet(df, "out.parquet")
print(read_parquet("out.parquet").schema())
#> [k: str, x: float]
var rows = [df.names.clone()]
for i in range(df.height):
    rows.append([df.column("k").unwrap().cell(i), df.column("x").unwrap().cell(i)])
write_csv("out.tsv", rows, '\t')?
print(read_file("out.tsv")?.split("\n")[1])
#> a	0.5
```

## Statistics on frames

The frame methods return frames; std.stats' functions take lists
(`mean`, `sd`, `median`, `quantile`, `cor`, `t_test`, `wilcoxon_test`,
`p_adjust`, ...: R's definitions).

- `df.describe(cols, by = "")`: n, mean, sd, min, q1, median, q3, max
  per column (and group).
- `df.compare(value, group, method)`: `"wilcoxon"`, `"t"` (each pair of
  groups) or `"kruskal"`, `"anova"`; `df.test_features(features,
  group)`: one test per feature column, sorted by p, adjusted.
- `df.cor(cols, method)`, `df.fisher(a, b)`, `df.chisq(a, b)`,
  `df.p_adjust(col, method, into)`.
- Compositional data: `df.transform(cols, "clr" | "closure" |
  "hellinger")`, `df.dist(cols, metric)`, `df.alpha(cols, index)`.

```pat
var df = DataFrame(
    ["arm", "y"],
    [
        Column("str", [], [], ["a", "a", "a", "b", "b", "b"], []),
        Column("float", [], [1.0, 2.0, 3.0, 4.0, 6.0, 8.0], [], []),
    ],
    6,
)
d = df.describe(["y"], by = "arm")
print(d.select([column("arm"), column("mean"), column("median"), column("sd")]))
#> arm  mean  median  sd
#> a    2.0   2.0     1.0
#> b    6.0   6.0     2.0
#> 2 rows x 4 cols
ys = df.column("y").unwrap().floats()
print(mean(ys), median(ys), f"{sd(ys):.3f}")
#> 4.0 3.5 2.608
```

`describe` passes NaN into its statistics: drop the NaN rows before it.

## Below the frame: rows and big files

- `read_csv(path, sep)` gives every record as `list[list[str]]`;
  `csv_reader(path, sep)` streams them, one record at a time, in
  constant memory (`for rec in r`). Both take the separator as a `char`
  (`','`), where `read_df` takes a `str`.
- std.table reads a large delimited file's lines in byte ranges from
  several tasks (`line_reader`, `byte_ranges`, `index_lines`,
  `scan_floats`): the layer for a matrix of thousands of columns read
  in parallel.

```pat
write_file("big.csv", "id,v\n1,10\n2,20\n3,30\n")?
var total = 0
var r = csv_reader("big.csv", ',')?
for rec in r:
    if rec[0] != "id":
        total += int(rec[1])
print(total)
#> 60
```

## Performance

- Build with `--release` (`patc prog.pat -o prog --release`). In
  compiled programs `read_df` parses in parallel and the verbs run C
  kernels over chunks; the interpreter (`pat run --interp`) takes the
  slow pure-pat path.
- The verbs are lazy about rows: `filter`, `sort`, `head` and `join`
  record row indices and gather a column only when it is read.
  `df.sort(k, true).head(n)` is a top-k, not a full sort.
- Read only the columns the program uses: `read_df(path, only = [...])`.
- Read a column once (`df.column(name)`) and loop over its list; do not
  call `df.column` per row.

## Habits that do not carry over

- **Python operators on columns.** pandas' `df.a > 3` is
  `column("a").gt(lit_i(3))`. `column("a") > lit_i(3)` is a plain
  `bool`, not an expression: `filter` rejects it with the compile error
  `expected DfExpr, found bool`; a bare `3` where a
  `DfExpr` is expected is `expected DfExpr, found int`.
- **Indexing.** `df["a"]` is `DataFrame is not indexable`: use
  `df.column("a").unwrap()` for the cells, `column("a")` in an
  expression.
- **`?` on a column.** `df.column("a")` is an `Option`: `?` is a compile
  error, write `.unwrap()`.
- **NaN-skipping reductions.** pandas' `sum`, `mean`, `count` and
  `describe` skip NaN; pat's propagate it (see Missing values).
- **Mutating in place.** There is no `inplace=True` and no
  `df["c"] = ...`: every verb returns a new frame; rebind a `var`
  (`df = df.with_column(...)`).
- **Several sort keys, a list of keys, `apply`, `pivot`, `merge(how=
  "left")`, `concat`.** None exists: chain sorts as above, loop over the
  columns' lists in pat for the rest, and build a new `DataFrame` from
  the columns you computed.
