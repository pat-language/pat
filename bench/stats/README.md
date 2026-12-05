# Stats benchmark

std.stats through std.dataframe against R (base stats, vegan,
data.table's fread) on a microbiome-shaped table: 500 samples x 5000
taxa of negative-binomial counts (43% zeros), a cohort column (two
groups of 250, a tenth of the taxa shifted) and an age column.

```console
$ python3 gen.py                       # writes /tmp/statsbench/data.csv (5 MB)
$ patc bench/stats/bench.pat -o /tmp/statsbench/bench --release
$ /tmp/statsbench/bench > results/pat.json        # or: bench <op> ... for some ops
$ OMP_NUM_THREADS=1 Rscript bench.R > results/R.json
```

Each run prints one JSON line: per op, the best of 3 wall-clock times
and a checksum (a count of BH-adjusted p < 0.05, or a sum to 10
significant digits) that must equal R's. R needs vegan and data.table
(`~/.local/R/library` is searched first). docs/design/stats.md,
*Performance*, holds the table of the checked-in results.

Ops: read_csv; describe (100 taxa by cohort); test_features with
Wilcoxon and with Welch's t (5000 tests + BH); transform clr; alpha
shannon; dist bray_curtis; pcoa; permanova (999 permutations); cor
spearman over 50 taxa (1225 tests + BH); hclust average.
