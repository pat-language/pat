# DataFrames in pat — benchmark and design proposal

Motivation: tabular data (CSV/Parquet, columns of homogeneous type, filter /
project / group-by-aggregate / join / sort) is the daily work of the pat
genomics projects written in it. pat has `std.array` (ndarray: dense
numeric matrices) but no dataframe notion. This note benchmarks the existing
engines in the field and proposes what pat should build.

Reproduce: `bench/dataframe/` (`gen.py` writes a 10M-row CSV+Parquet,
`bench.py`/`bench.R` run identical ops per engine, `results/*.json` are the
raw outputs of the run below).

## Benchmark

10M rows, 6 columns (`order_id` i64, `cust_id` i64 over 1M values, `category`
string over 10 values, `region` string over 5, `amount` f64, `qty` i32).
CSV 340 MB, snappy Parquet 144 MB. Apple M-series, 12 cores, 16 GB, warm file
cache, best of 3, each engine in its own process. Seconds:

| op             | polars 1.36 | duckdb 1.4.5 | datafusion 50.1 | pyarrow 21 | pandas 2.0.3 | data.table (1 thr) | dplyr 1.2.1 |
| -------------- | ----------: | -----------: | --------------: | ---------: | -----------: | -----------------: | ----------: |
| read_csv       |       0.116 |        0.331 |           0.068 |      0.163 |        1.889 |              1.009 |       2.535 |
| read_parquet   |       0.032 |        0.104 |           0.000 |      0.064 |        0.303 |                – |           – |
| filter         |       0.015 |        0.005 |           0.013 |      0.026 |        0.087 |              0.088 |       0.105 |
| groupby-agg    |       0.025 |        0.017 |           0.034 |      0.033 |        0.192 |              0.187 |       0.167 |
| join (10-row)  |       0.074 |        0.023 |           0.044 |      0.131 |        0.855 |              0.275 |       0.578 |
| sort + head100 |       0.191 |        0.020 |           0.033 |      1.202 |        1.614 |              0.925 |       0.585 |
| expr+filter+gb |       0.031 |        0.023 |           0.046 |      0.179 |        0.405 |              0.200 |       0.165 |
| write_parquet  |       0.031 |        0.024 |           0.045 |      0.163 |        0.405 |                – |           – |
| peak RSS (MB)  |        2257 |         1054 |            1322 |       2517 |         2750 |                – |           – |

Caveats: datafusion's `read_parquet` count is ~0 s because the count is
pushed into the scan (lazy) — a feature, not a bug. data.table ran with
`OMP_NUM_THREADS=1` (a duplicate-OpenMP segfault in this particular R install,
not data.table itself); multithreaded `fread` is typically much faster than the
1.0 s shown. R has no parquet here (no `arrow` package installed).

## What the numbers say

- **Columnar beats row-based, always.** Every fast engine (polars, duckdb,
  datafusion, pyarrow, data.table) stores columns, not rows. pandas (row-
  based) is 5–40× slower on the same ops and uses the most memory.
- **Lazy plans with pushdown are a huge win**: predicate/projection pushdown
  into scans (the 0.000 s parquet count; reading only needed columns), plus
  projection of unused columns. Worth building even if phase 1 is eager.
- **Vectorized, morsel-parallel execution**: engines process chunks (~64k–
  1M rows) across all cores. duckdb's vectorized model gives the lowest RSS
  (1 GB vs 2.3–2.8 GB) — it streams and aggregates in small vectors.
- **Strings need dictionary encoding** (R's *factor*, polars' *Categorical*):
  `category` as u32 indices into a 10-entry dictionary makes groupby/join
  on strings integer ops — that's why those ops are milliseconds.
- **Hash join / hash aggregate**, not nested loops; sort is a full pass but
  top-k should use a selection (duckdb's 0.020 s sort_head vs pyarrow's 1.2 s
  full sort).
- **CSV parsing is parallel and fast in all columnar engines** (0.07–0.35 s
  for 340 MB); pandas' parser is the outlier (1.9 s).
- **Parquet** is the columnar on-disk format; every engine reads it
  efficiently. pat should speak Arrow's columnar layout in memory and Parquet
  on disk.

## API lessons from each field

- **Polars**: expression builder (`col("amount") * col("qty") > lit(1000)`)
  composed with operator overloading; eager `DataFrame` + lazy `LazyFrame` /
  `scan_*`; `group_by(...).agg(...)`; `join(how = "inner" | "left" | ...)`.
  The Expr tree is what makes chains readable and optimizable.
- **DataFusion**: SQL *and* a DataFrame API over the same Arrow core and the
  same logical-plan optimizer. Relevant if pat ever wants `df.sql("...")`;
  the DataFrame API alone is a solid model.
- **DuckDB**: SQL-first, vectorized, out-of-core (spills to disk), lowest
  memory. As an embeddable engine it is a pragmatic bridge (C API), but it is
  a C++ engine with SQL semantics — heavy to link and a second query language.
- **R**: `data.frame` is literally *named, equal-length columns* — the same
  shape as Arrow. `data.table`'s `DT[i, j, by]` packs filter / compute /
  group into one bracket (i = filter rows, j = compute/select, by = group;
  `:=` mutates in place). dplyr's verb set (`select`, `filter`, `mutate`,
  `summarise`, `arrange`, `group_by`, joins) is the readable standard and
  maps 1:1 onto method chaining. Factors = dictionary-encoded categoricals.
- **Pandas**: eager, row-based, copy-on-write; beloved API
  (`df[df.amount > 5]`, `groupby().agg()`, `merge`) but slow at scale and
  full of sharp edges (index semantics, `inplace`, axis arguments) — the
  "strange syntax" to avoid. Its lesson: *name columns, don't index rows*.

## Status

Phase 1+2 implemented: `runtime/std/dataframe.pat` (pure pat, works in the
interpreter and all compiled modes; `examples/dataframe.pat` is swept,
identical in interp/jit/clif/llvm). Eager, CSV only; the hot passes (CSV
parse, filter, join, sort, group aggregation) run chunked over the task
pool (`par_map`, up to 16 chunks). Measured on the 10M-row CSV above
(12-core M-series, JIT): read 20 s (was 30 s single-threaded), filter
2.5 s (was 3.0), group-agg 2.5 s (was 6.0) — still ~100x off polars on
CSV parse, which is the per-cell pat-loop cost; the C kernels below are
what closes that. Phase 3a done: `read_df(path, only=[...])` prunes columns at the scan
(10M-row CSV: reading 2 of 6 columns 20s -> 12s). Phase 3b done: the chunked
passes evaluate over row ranges instead of materializing a per-chunk
sub-frame — `__eval_r`/`__eval_bin_r` slice only the referenced columns
(`Column.slice`) and `__hash_join` probes only its own `[lo, hi)` range.
`bench/dataframe/bench.pat` runs the same ops as `bench.py` (one JSON line,
`results/pat.json`). Reference figures are the compiled binary
(`patc --release`, LLVM), not the JIT or the interpreter; 10M-row CSV,
12-core M-series, best of 3: read_csv 20.2 s, filter 3.2 s, groupby 4.5 s,
join 7.8 s, sort+head 38.1 s, expr+filter+groupby 7.8 s — against polars
1.36 on the same dataset that is ~110-250x slower on every op (0.116 /
0.015 / 0.025 / 0.074 / 0.191 / 0.031 s), because the verbs are per-cell
pat loops; the C kernels below are what closes that. Phase 3b-3d history:
range evaluation in the chunked passes (3b), chunked `select`/`with_column`
(3c, within run-to-run noise), and a pairwise O(n log k) chunk merge in
sort (3d, sort+head 49.6 -> 27.6 s in a JIT run; top-k selection would
still beat a full sort for `head`). Phase 4 done: the vectorizable inner
loops are C kernels in runtime/c (`pat_df_*`, unsafe internally, safe at
the pat API), one call per chunk — column binops/comparisons, scalar
broadcasts, filter's mask scan, gather (`take`), and a C merge sort of
each chunk's keys. Compiled modes take them via `__native()` (a new
prelude flag: 1 compiled, 0 in the interpreter, which keeps the pure-pat
reference paths). patc --release on the 10M-row CSV, best of 3:
read_csv 2.5 s, filter 0.30 s, groupby 0.92 s, join 1.1 s, sort+head 3.0 s
(was 38.1 s before the kernels — 10x), expr+filter+groupby 0.90 s — now
~15-37x off polars per op, was ~110-250x. Phase 5: the CSV scan itself is
a C kernel (span-based, quote-aware; inference and the typed build are C
passes over the spans, no per-cell pat string), and __eval_r no longer
deep-clones referenced columns per chunk (df.cols[i] shares the box; only
the chunk is sliced). read_csv went 21.0 -> 2.5 s, filter 2.1 -> 0.30 s.
Dictionary-encoding
string keys was measured and *rejected* for pure pat (agg on 10M rows:
1.4s direct string-dict vs 3.1s encoded — pat's native string hashing is
already fast; the extra pass costs more than int hashing saves). It
stays on the list for the C kernels, where it halves memory.
Phase 6: the remaining verbs' inner loops are C kernels too — a hash-map
gid assignment + flat group buffer + per-chunk group aggregation in agg
(`pat_df_gids`/`group_flat`/`firsts`/`agg_groups`/`list_concat`), a
range sort + C k-way heap merge in sort (`pat_df_sort_range`/`merge`), a
build-once/probe-per-chunk C hash join (`pat_df_join_build/probe/free`),
a fast float parser + per-call string interner in the CSV kernel, and
O(1) column sharing between frames (`pat_df_share_cols`; columns are
never mutated in place, so frames share the rc'd boxes instead of
deep-cloning — `with_column` 0.38 -> 0.08 s). patc --release on the 10M-row
CSV, best of 4: read_csv 0.63 s, filter 0.088 s, groupby 0.24 s,
join 0.57 s, sort+head 1.06 s, expr+filter+groupby 0.36 s — now ~5-12x
off polars per op (0.116 / 0.015 / 0.025 / 0.074 / 0.191 / 0.031 s), was
~15-37x after phase 5 and ~110-250x at phase 3. Phase 7: SWAR CSV
scanning, LSD radix sort (replacing merge sort) in the sort kernels,
word-wise string hashing, and no more deep clones of key columns in
`column()`/`agg` (the frame's columns are shared rc'd boxes —
`DataFrame.column()` returns the shared box in compiled modes), plus a
fix for quoted `""` escapes returning the wrong length. Best of 4 now:
read_csv 0.57 s, filter 0.093 s, groupby 0.12 s, join 0.53 s, sort+head
0.93 s, expr+filter+groupby 0.27 s — ~5-9x off polars per op. Phase 8
(parallel column gather in take, single-pass CSV parse with inference
fused into the scan and base-offset column builds, radix ping-pong,
single-pass join probe, parallel chunked gid assignment in agg with an
exact first-seen-order merge, 48 chunks for the memory-bound passes
(sort/join stay at 16 — more merge parts cost more)): best of 6 now
read_csv 0.40 s, filter 0.059 s, groupby 0.063 s, join 0.32 s,
sort+head 0.59 s, expr+filter+groupby 0.11 s — ~2.5-4.4x off polars per
op. Phase 9: late materialization — filter/sort/head/join record row
selections (`DataFrame.sels`) and compose them instead of gathering;
columns gather only on read, and head() on a pending sort runs top-k
(quickselect + qsort, `pat_df_topk`; the row index breaks ties and NaN
comes last in both directions, so the full sort, the merge and the top-k
give one order). Phase 10: kernel output
lists that are fully written are malloc'd, not calloc'd
(`pat_df_list_new_nz`); gid tables start small (sized from a 2k-row
distinct sample, grow on load; keys stored as h+1, hk==0 = empty);
selection compose runs chunked over the pool (`pat_df_compose_into`)
and `__sels_after` memoizes per selection box (a join shares lp/rp
across columns); the join shares the probe parts instead of cloning
them; big gathers (`Column.take` of 32k+ rows) run chunked over the pool
(`pat_df_gather_into`). Best of 8, patc --release, 10M rows, vs polars
lazy-scan (0.116 / 0.015 / 0.025 / 0.074 / 0.191 / 0.031 s): read_csv
0.488 s (4.2x — read once; parquet is the real I/O path), filter 0.017 s
(1.1x), groupby 0.046 s (1.8x), join 0.044 s (0.59x, faster),
sort+head 0.063 s (0.33x, faster), expr+filter+groupby 0.095 s (3.1x).
Phase 11: parquet read via `std.parquet` (`read_parquet`) — the same
shim pattern as std.gpu: `runtime/parquet-shim` is a Rust staticlib over
the arrow-rs `arrow`/`parquet` crates (one portable library, resolved by
cargo per platform), which patc builds on demand and links only into
programs that name `read_parquet` (others link no shim: a dataframe-only
binary is 1.2 MB, a parquet one 9.1 MB). The shim opens the file as an
ArrowArrayStream (the Arrow C Data Interface), decoding row groups on
worker threads; the C runtime drives the stream and imports each batch's
columns chunked over the pool, interning strings through a sharded
lock-free-read table. int64/int32 -> int, float64/float32 -> float,
utf8/binary -> str, bool -> bool; nulls and other types raise ValueError.
Interned string boxes (the CSV and arrow interners) are pinned
(`RC_PINNED`, like string literals), so the per-slot retain/release on a
shared string is a no-op — that alone took read_parquet 0.327 -> 0.082 s
and expr+filter+groupby 0.095 -> 0.068 s. 10M-row parquet (144 MB vs
the 340 MB CSV): read_parquet 0.082 s vs polars 0.032 (2.6x; the decode
is 0.07 s, the rest is the import copy into pat lists). Best of 8 vs
polars lazy-scan: read_csv 0.411 (3.5x), read_parquet 0.082 (2.6x),
filter 0.017 (1.1x), groupby 0.046 (1.8x), join 0.044 (0.59x, faster),
sort+head 0.063 (0.33x, faster), expr+filter+groupby 0.068 (2.2x).
Phase 12: the gid merge is fused with the group-buffer build —
`pat_df_gids_merge` counts each global group from the chunk tables'
per-local-group counts (`lc`, kept when the distinct estimate is
<= 65536) in the same pass that remaps the local gids, then scatters
the rows straight into the output buffer in a second pass;
high-cardinality keys (estimate > 65536) keep the old in-place remap
plus a separate `pat_df_group_flat`. groupby 0.046 -> 0.035 s,
expr+filter+groupby 0.068 -> 0.060 s. Best of 8, patc --release, 10M
rows, vs polars lazy-scan (0.116 / 0.032 / 0.015 / 0.025 / 0.074 /
0.191 / 0.031 s): read_csv 0.408 (3.5x — read once; parquet is the
real I/O path), read_parquet 0.083 (2.6x), filter 0.017 (1.1x),
groupby 0.035 (1.4x), join 0.044 (0.59x, faster), sort+head 0.063
(0.33x, faster), expr+filter+groupby 0.060 (1.9x).
Phase 13: agg on a view without materializing it — when the frame
carries a selection (after filter/sort/head/join) and every
aggregation's argument is a plain column, `agg` keeps the shared
columns and their selections (`__view_keep`) instead of gathering;
the gid kernels take the selection (`pat_df_gids_local` /
`pat_df_gids_merge` / `pat_df_group_flat` gained a `selw` word, 0 =
identity) and the group buffer stores storage rows, so the key and
argument columns are read in place. Output is byte-identical to the
interpreter (the buffer's per-group rows stay in ascending row order,
so the FP accumulation order is unchanged). Best of 8, patc --release,
10M rows, vs polars lazy-scan (0.116 / 0.032 / 0.015 / 0.025 / 0.074 /
0.191 / 0.031 s): read_csv 0.395 (3.4x), read_parquet 0.081 (2.5x),
filter 0.016 (1.1x), groupby 0.030 (1.2x), join 0.043 (0.58x, faster),
sort+head 0.062 (0.32x, faster), expr+filter+groupby 0.057 (1.8x).
Phase 14: parquet write — `write_parquet(df, path)` in `std.parquet`. The
C runtime builds one descriptor per column (`pat_df_parquet_prep`: int64
and float64 point straight at the list's cell buffer, bools are packed
into a bitmap, strings become i64 offsets + one data buffer) and the shim
(`pat_shim_parquet_write`) copies them into arrow arrays and encodes
with arrow-rs' `ArrowWriter` (snappy, 1M-row row groups); the shim symbol
is referenced only from programs that name std.parquet, so no weak-import
trick is needed. Round-trips (full frame, filtered view, bool column) read
back byte-identical through read_parquet; 10M rows write in 1.6 s. The
bench's write_parquet op (the expr_groupby result, as in bench.py) runs
0.060 s vs polars lazy 0.031 (1.9x).
Remaining: SIMD gather, lazy `scan_*` with predicate pushdown (a computed
column evaluated only on the filtered rows), out-of-core spill. The
group aggregation itself is single-threaded when there are few groups on
purpose: per-group FP sums must match the interpreter's sequential order,
so rows cannot be split into partial sums.

## Proposal for pat

**Storage** — columnar, Arrow-compatible logical types. A `DataFrame` is a
schema (ordered name → dtype) plus one typed array per column and a row
count. Dtypes phase 1: `int64`, `int32`, `float64`, `bool`, `string`
(+ `dictionary` for low-cardinality strings), nulls as a validity bitmap
(R's `NA` ≈ pat's `Option` at the column level). Columns are the same typed
arrays `std.array` already uses (`ptr[T]`/`list[T]`), so
`df["x"].to_ndarray()` and back compose with matmul/inv for free.

**Engine** — the hot kernels (filter, hash group-by-aggregate, hash join,
top-k/sort, CSV parse, dictionary build) in the C runtime (`runtime/c`),
parallelized over pat's existing thread pool (`spawn`/`par_map`) in morsels
of ~64k rows. pat keeps ownership semantics at the API boundary; the kernels
are `unsafe` internally, exposed safe, exactly like `std.array` + BLAS today.

**API** — `std.dataframe`, written in pat (`runtime/std/dataframe.pat`) over
the C kernels, in pat's own style (docstrings, `throws`, value channel):

```pat
from std.dataframe import DataFrame, column, lit_i, read_df

var df = read_df("sales.csv")  # phase 1: eager CSV read
var q = df.filter(column("amount").gt(lit_i(500)))
q = q.with_column("total", column("amount") * column("qty"))
q = q.agg(["category"], [column("total").sum().alias("s"), column("order_id").count().alias("n")])
print(q.sort("s", descending = true).head(100))
```

- The `Expr` builder is implementable *in pat itself* via the operator traits
  (`__add__`, `__gt__`, …) — `col("a") * col("b")` builds a tree the kernels
  evaluate vectorized. `lit(v)` for constants. This is polars' model and it
  fits pat's trait system better than pandas' boolean indexing.
- Verbs named after dplyr (filter/select/with_column/group_by/agg/sort/head/
  join/drop/rename) — the R users' muscle memory — not `DT[i, j, by]`
  (pat's `[]` can't take three arguments cleanly; the verbs carry the same
  information: i → `filter`, j → `select`/`with_column`, by → `group_by`).
- Lazy `scan_csv`/`scan_parquet` → `LazyFrame` with predicate/projection
  pushdown and column pruning at collect; eager `read_csv` for small data.
- `join(other, on, how)` with hash join; `how` ∈ inner/left/right/outer (pandas'
  names).
- Errors on the value channel (`Result`/`Option`), per pat convention —
  e.g. `df.get("nope")` → `Option[Column]`, a bad CSV row → `Err(IoError)`.

**I/O** — phase 1: CSV (parallel parser, quoted fields) + a simple columnar
binary format for pat-to-pat exchange. Parquet via the **Arrow C Data
Interface** (`extern "C"`, already pat's FFI model): link `libarrow` when
present (build flag), exchange columns zero-copy, and optionally bridge to
duckdb/polars through it. No need to write a parquet reader from scratch.

**Phasing**

1. Eager in-memory `DataFrame` + CSV read/write + filter/select/
   with_column/group_by-agg/sort/head/join, kernels in C over the pool.
   Target: polars-class numbers on the table above.
2. Lazy `LazyFrame`, pushdown, column pruning; dictionary encoding for
   strings; Arrow C Data Interface + parquet (behind a link flag).
3. Spill-to-disk for big hash agg/join (duckdb-style out-of-core), streaming
   morsels, `sql()` bridge optional.

**Alternatives considered**: embedding DuckDB (fast, but a second query
language + C++ link weight) or Polars via FFI (its C API is not stable/public);
Pandas-style eager API (rejected: row-based, slow at scale, sharp edges);
R's `DT[i, j, by]` sugar (rejected for pat syntax, but its i/j/by semantics
are preserved by the verb trio filter/select/group_by).
