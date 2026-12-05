# Dataframe engine benchmark

Compares the existing dataframe engines on identical operations over a
10M-row dataset, to inform the design of pat's own DataFrame
(see `docs/design/dataframe.md`).

```console
$ python3 gen.py        # writes data.csv (340 MB) and data.parquet (144 MB)
$ for lib in polars pandas duckdb datafusion pyarrow; do python3 bench.py $lib; done
$ Rscript bench.R data.table   # needs R + data.table
$ Rscript bench.R dplyr        # needs R + dplyr + readr
```

Each run prints one JSON line per engine (seconds, best of 3, plus peak
RSS for the Python engines); `results/*.json` holds the run referenced by
the design doc. Requires: `pip install polars duckdb datafusion pyarrow
pandas`, and R packages `data.table` (and `dplyr`, `readr` for the dplyr
run). On this machine data.table needed `OMP_NUM_THREADS=1` (duplicate
OpenMP runtime in the R install segfaults otherwise).

Ops: read_csv, read_parquet and write_parquet (pat: std.parquet, via the
arrow-rs shim patc links on demand), filter (amount > 500 & qty >= 3),
groupby category agg count/sum/mean, hash join with a 10-row dimension,
sort by amount + head 100, computed column (amount*qty) + filter +
groupby region, write that result to parquet.
