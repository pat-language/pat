# std.stats — statistics, compositional transforms, distances

The statistics pat programs need in bioinformatics and clinical work,
in one standard-library module, each function computing what its
reference implementation computes (R first, then scipy / scikit-bio /
vegan), checked on recorded reference values. `std.plot` calls it for
every statistic it prints (Wilcoxon brackets, regression bands, ROC,
QQ lambda, PCoA, clustering).

## Placement

`runtime/std/stats.pat`, pure pat (the same results in the interpreter
and every compiled mode), registered like `std.dataframe` and
`std.plot`; `std.plot` declares `# calls: stats`. The tree type
(`PhyloTree`, `newick`) lives here too, because UniFrac needs it and
`std.plot` draws it.

## Data frames

Two layers, so that each module stays usable alone:

1. **`std.stats` works on lists**: `list[float]` values, `list[str]`
   groups, `list[list[float]]` rows (samples x features). It does not
   import `std.dataframe`; a program using only statistics compiles
   without the frame machinery.
2. **`std.dataframe` speaks statistics** (it declares `# calls:
   stats`): a column hands its cells to a statistic, and a frame runs the
   usual analyses and returns its results as frames, ready for
   `filter`, `sort`, `join`, `write_df` or plotting.

   - `Column.floats() -> list[float]` (int cells converted; a str or
     bool column raises `ValueError`), `Column.texts() -> list[str]`
     (any kind, as printed): the bridge for every list function,
     `t_test(df.column("age")?.floats(), ...)`.
   - `df.describe(cols, by = "")`: per column (and per group) n, mean,
     sd, min, q1, median, q3, max (R's `summary`, rstatix
     `get_summary_stats`).
   - `df.compare(value, group, method = "wilcoxon", ref_group = "",
     adjust = "holm")`: every pair of groups (or each group against
     `ref`) with n1, n2, statistic, p, p_adj, method (ggpubr
     `compare_means`, rstatix `pairwise_wilcox_test`); `method` is
     `"wilcoxon"`, `"t"`, `"kruskal"` (one row) or `"anova"`.
   - `df.test_features(features, group, method = "wilcoxon",
     adjust = "BH")`: one test per feature column between the
     groups, with the effect (difference of medians or means, log2 fold
     change), p and BH-adjusted p, sorted by p: the differential
     abundance / expression table.
   - `df.fisher(a, b)`, `df.chisq(a, b)`: the contingency table of two
     categorical columns and its test, as one row.
   - `df.cor(cols, method = "pearson", adjust = "BH")`: the long table
     (var1, var2, r, p, p_adj).
   - `df.p_adjust(col, method, into = "p_adj")`: a frame with the
     adjusted column added.
   - Wide feature tables (rows: samples, columns: taxa or genes):
     `df.transform(cols, "clr" | "closure" | "hellinger", pseudocount)`
     returns the frame with those columns transformed;
     `df.dist(cols, metric) -> list[list[float]]` the sample distance
     matrix (for `pcoa`, `hclust`, `permanova`); `df.alpha(cols,
     index)` adds one diversity column per index.

   `std.plot` keeps taking lists; a frame's column goes in through
   `floats()` / `texts()`.

## Results

A test returns a `TestResult`: `statistic`, `p`, `df` (NaN when the
test has none), `estimate`, `lo` and `hi` (the confidence interval,
NaN when the test gives none), `method` (the reference's name, e.g.
"Wilcoxon rank sum exact test"). `alternative` is `"two-sided"` (the
default), `"less"` or `"greater"`, with R's meaning: the first sample
relative to the second.

## Scope

### Descriptive

`mean`, `var` and `sd` (n - 1), `median`, `quantile(xs, p, type = 7)`
(R's types 1-9; 7 is R's and numpy's default), `iqr`, `mad` (scaled
by 1.4826, as R), `cor(a, b, method)` for `"pearson"`, `"spearman"`
and `"kendall"` (tau-b), `rank` (ties averaged).

### Distributions

`d`/`p`/`q` functions as R names them, for `norm`, `t`, `chisq`, `f`,
`beta`, `gamma`, `binom`, `pois`, `hyper`: `pnorm(x)`, `qt(p, df)`,
`dhyper(x, m, n, k)`, and so on. Built on log-gamma, the regularized
incomplete gamma and beta functions, and their inverses (Newton with a
bisection fallback).

### Tests

| function | reference | notes |
|---|---|---|
| `t_test(a, b = [], paired, var_equal)` | R `t.test` | Welch by default; one-sample when b is empty |
| `wilcoxon_test(a, b, paired, exact, correct)` | R `wilcox.test` | exact below 50 values without ties, else normal with tie and continuity corrections; the Hodges-Lehmann estimate and its interval |
| `kruskal_test(values, groups)` | R `kruskal.test` | tie-corrected chi-square |
| `fisher_test(table)` | R `fisher.test` | 2x2: the conditional MLE odds ratio and its exact interval; r x c: the network algorithm's p (exact for modest tables) |
| `chisq_test(table, correct)` | R `chisq.test` | Yates's correction on 2x2 by default; goodness of fit with `p` |
| `binom_test(k, n, p)` | R `binom.test` | Clopper-Pearson interval |
| `cor_test(a, b, method)` | R `cor.test` | t for Pearson (Fisher z interval), exact or asymptotic for Spearman/Kendall |
| `ks_test(a, b)` | R `ks.test` | two-sample, exact for small samples |
| `anova_oneway(values, groups)` | R `oneway.test(var.equal = TRUE)`, `aov` | F test; Welch's variant with `var_equal = false` |
| `p_adjust(ps, method)` | R `p.adjust` | `"BH"` (FDR), `"BY"`, `"bonferroni"`, `"holm"`, `"hochberg"` |
| `permanova(dist, groups, permutations, seed)` | vegan `adonis2` | pseudo-F and the permutation p; a seeded generator makes the result reproducible in every mode |

### Compositional data (microbiome, metabolomics)

`closure(row)` (to proportions), `clr(row, pseudocount = 0.5)`
(centered log-ratio: log x minus the mean log; zeros replaced by the
pseudocount first, as is customary; the value is a parameter, not
hidden), `alr(row, ref)`, `ilr(row)` (the pivot basis, as
`compositions::ilr` / scikit-bio `ilr`), `rarefy(counts, depth, seed)`
(subsampling without replacement).

### Distances and dissimilarities

All between two rows of the same length; `dist_matrix(rows, metric)`
fills the symmetric matrix (parallel over rows when compiled).

| metric | reference |
|---|---|
| `euclidean`, `manhattan` (L1), `chebyshev`, `minkowski(p)`, `cosine` | scipy `pdist` |
| `bray_curtis` | vegan `vegdist`, scipy |
| `jaccard` (presence/absence), `ruzicka` (quantitative Jaccard) | vegan |
| `canberra` | vegan's variant (zero pairs skipped), as R |
| `hellinger`, `chord` | vegan (after the transform) |
| `jensen_shannon` | scipy `jensenshannon` (base e) |
| `aitchison` | Euclidean distance of the clr transforms (scikit-bio, `robCompositions`) |
| `unifrac(a, b, tree, tips, weighted, normalized)` | scikit-bio / GUniFrac: unweighted, weighted (normalized or not); the tips name the columns |

### Diversity

Alpha: `observed`, `shannon` (natural log, as vegan), `simpson`
(1 - sum p²), `inv_simpson`, `chao1` (bias-corrected, as vegan
`estimateR`), `pielou`. Beta: the distances above.

### Ordination and clustering

`pcoa(dist, k)` (classical scaling; the variance shares over the
positive eigenvalues, as vegan's `cmdscale` / scikit-bio, negative
eigenvalues reported, not corrected), `hclust(dist, method)` for
`"average"` (UPGMA), `"complete"`, `"single"`, `"ward.D2"`
(scipy/R agree on the merges; the leaf order follows scipy's
dendrogram), `cutree(h, k)`.

### Smoothing

`kde(xs, at, bw)` with `bw_nrd0` (R's default) and `bw_nrd`.

## Verification

Each function has reference cases recorded from its reference
implementation (`tests/stats/*.json`: inputs, expected outputs,
the reference call that produced them), generated once by
`tools/stats_refs.py` (scipy, scikit-bio) and `tools/stats_refs.R`
(base R, vegan) and checked in. `examples/stats.pat` runs a
representative subset in the four-mode sweep, so every mode prints the
same digits; a test compares every recorded case, to 1e-10 relative
for closed forms, 1e-7 for iterative ones (incomplete beta, quantile
inversion), exactly for counts and exact p-values on small samples.

## Order of work

1. Move the statistics now inside `std.plot` (normal and t quantiles,
   incomplete beta, Wilcoxon, KDE, quantiles, UPGMA, PCoA, Pearson) to
   `std.stats` behind the public names above; `std.plot` calls them.
2. Distributions and the tests table, with `p_adjust`.
3. Compositional transforms, distances, diversity, UniFrac.
4. `permanova`, `hclust` methods beyond average, `cutree`.
5. The frame layer in `std.dataframe` (`floats`/`texts`, `describe`,
   `compare`, `test_features`, `cor`, `p_adjust`, `transform`, `dist`,
   `alpha`), with an example in the sweep reading a CSV and writing the
   result tables.

## Performance

bench/stats times the frame layer and the heavy functions against R
(base stats, vegan, data.table's fread) on a 500 samples x 5000 taxa
count table, best of 3, the compiled binary on an M2 Pro (12 cores);
every op's checksum equals R's.

| op | pat (s) | R (s) |
|---|---|---|
| read_csv (5003 columns) | 0.012 | 0.069 |
| describe (100 taxa by cohort) | 0.011 | 0.013 |
| test_features, Wilcoxon (5000 tests + BH) | 0.69 | 1.42 |
| test_features, Welch t | 0.27 | 0.27 |
| transform clr | 0.20 | 0.06 |
| alpha shannon | 0.055 | 0.092 |
| dist bray_curtis (500 x 500) | 0.33 | 0.77 |
| pcoa | 0.025 | 0.028 |
| permanova, 999 permutations | 0.035 | 0.72 |
| cor spearman (1225 tests + BH) | 0.11 | 0.14 |
| hclust average | 0.008 | 0.002 |

What carries the numbers:

- The frame layer looks its columns up through one name table per call
  (`__df_cols`), and a frame without a pending sort reads a column
  without copying the frame.
- `pcoa` eigendecomposes with std.array's `eigh` (LAPACK's dsyevd).
- Quantile functions invert by Brent's method (R's zeroin) from a
  doubling bracket: about 15 distribution evaluations each.
- `dist_matrix` transforms the rows once (hellinger, chord, aitchison,
  jensen_shannon) and computes the rows of the matrix in parallel
  (`par_map`).
- `permanova` squares the distances once and computes the permuted
  F statistics in parallel; the permutations are drawn in sequence
  from the one seeded stream, so p is the same for a seed.
- `hclust` keeps each row's nearest neighbour, and picks the first
  least pair as a full scan in (i, j) order does.

`transform` spends most of its time on the 5000 `df.column(name)` calls
of the benchmark's checksum: a column lookup by name scans the names.

## Status (2026-11-14)

Steps 1 to 5 are in: `runtime/std/stats.pat`, the frame layer in
`runtime/std/dataframe.pat`, `std.plot` computing through it. The 276
reference values of tests/stats_expected.txt match to 1e-9 relative
(`stats_match_their_r_references`), but Fisher's odds ratio and
interval, where R's own root finder stops near 1e-4. Choices where the
references differ: `wilcoxon_test` follows R 4.6 (exact with ties,
min(2 P(S <= s), 2 P(S >= s), 1)); `ks_test` follows R 4.3+ (exact with
ties); `chao1` follows vegan 2.7 (no (N - 1) / N factor); `kde` sums the
kernels exactly where R's density() bins. Not yet: Shapiro-Wilk, exact
Spearman / Kendall p (R's exact = TRUE), survival (KM and log-rank still
live in std.plot).
