# Plotting for pat: benchmark of the existing libraries, and a proposal for `std.plot`

pat has no graphical layer today. This document (1) benchmarks the
existing scientific plotting libraries on identical graphs, (2) lists
what each does well and where each breaks, (3) picks the ideas worth
keeping, and (4) proposes where the layer lives in pat and what its API
looks like. The benchmark is `bench/plot/` (scripts + `results/*.json`);
the machine is the same as `bench/dataframe/` (Apple M2 Pro 12 cores,
macOS 27.2 arm64).

## The benchmark

`gen.py` writes deterministic data into `/tmp/plotbench`: a 1M-point
noisy sine (`line1m`), a 200k-point two-class scatter (`scatter`), 10M
values with outliers (`hist`), a 1000x1000 smooth field (`heat`).
Every library plots the same data and saves; each op is timed best of 3
(slow ops once), data loading excluded, and the output file's size is
recorded. Ops: `line_png`, `scatter_png`, `hist_png`, `heat_png`,
`panels_png` (2x2), `line_svg`, `line_pdf`, and the interactive libs'
`*_html`. Python 3.9.6 (`/usr/bin/python3`), R 4.6.2. `bench/plot/bench.pat`
is a pat proof of concept (see below).

### Results (seconds / output KB)

| lib | ver | rss MB | line_png | scatter_png | hist_png | heat_png | panels_png | line_svg | line_pdf | line_html | hist_html |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| pyplot (matplotlib) | 3.8.0 | 611 | 0.264/116 | 0.939/236 | 0.145/12 | 0.220/533 | 1.133/331 | 0.065/411 | 0.073/169 | - | - |
| seaborn | 0.13.2 | 1554 | 1.119/113 | 1.197/569 | 3.392/14 | 0.519/711 | - | 0.873/411 | - | - | - |
| plotly | 7.1.0 | 1888 | - | - | - | - | - | - | - | 0.172/23811 | 1.104/132815 |
| bokeh | 3.4.3 | 467 | - | - | - | - | - | - | - | 0.731/20838 | 0.072/8 |
| altair | 6.0.0 | 1603 | - | - | - | - | - | - | - | 2.340/41516 | 19.948/269827 |
| R base graphics | 4.6.2 | 543 | 206/342\* | 1.127/290 | 0.295/37 | 1.272/49 | 3.906/318 | 0.064/2321 | 0.112/491 | - | - |
| lattice | 0.23.1 | 1490 | 206.5/363\* | 1.496/264 | 0.87/32 | 1.72/53 | - | 0.097/2313 | - | - | - |
| ggplot2 | 4.0.3 | 1792 | 304.6/328\* | 1.246/308 | 1.807/32 | 0.808/307 | 4.137/335 | - | 0.249/499 | - | - |
| pat PoC (`bench.pat`) | - | - | - | - | - | - | - | 0.048/104 | - | - | - |

(\* R's line ops use a 100k-point decimation: even at 100k points the
Quartz `png()` device takes 206-305 s to rasterize the line, while the
svg/pdf devices write the same data in 0.06-0.25 s — on this setup the
R bottleneck is the raster device, not the plotting system (raw 1M-point
line plots were killed after 7-16 minutes in trial runs). bokeh's
`hist_html` is small because the op pre-bins with `np.histogram` — the
lesson below. ggplot2's svg needs the svglite package (null here).)

### What the numbers say

- **Static raster is fast and compact everywhere it is native.**
  matplotlib renders the 1M-point line to PNG in 0.26 s / 116 KB and
  SVG in 0.065 s / 411 KB (its path simplification decimates for vector
  output automatically). pat's PoC, decimating to 2400 min/max bins by
  hand, does the SVG in 0.048 s / 104 KB — native SVG emission in pat is
  competitive with matplotlib's C code.
- **Vector formats must not carry raw points.** plotly embeds the raw
  1M points in HTML: 24 MB; altair's 10M-value histogram: 276 MB and
  19.9 s (it bins client-side). matplotlib's SVG/PDF stay small only
  because of simplification. Rule: decimate/bin in the data layer, never
  ship raw points to a vector/interactive format.
- **Binning belongs in the numeric kernel, not a data-frame round trip.**
  seaborn's histogram of 10M values takes 3.4 s (pandas binning) vs
  matplotlib's 0.145 s; altair 19.9 s. pat's dataframe kernels already
  do this class of pass in C (groupby-agg).
- **Interactive HTML is a different product** (browser zoom/hover), not
  a faster static path; it costs file size and memory (plotly 1.9 GB
  RSS) and needs an export helper (kaleido/selenium) for static images.
- **R's raster PNG device is the bottleneck for line plots on macOS**:
  base, lattice and ggplot2 all take 206-305 s to rasterize a 100k-point
  line to PNG (Quartz), while their vector devices do it in 0.06-0.25 s.
  Scatter/hist/heat are 1-2 s everywhere. pat's own PNG writer would be
  a simple in-memory raster, so it avoids this entirely.

## Per-library pros, cons, issues

**matplotlib / pyplot 3.8** — *pros*: ubiquitous, headless Agg backend,
`savefig` to png/pdf/svg/eps in one call, automatic path simplification
keeps vector files small, colormaps (viridis family), log scales, twin
axes, legends, mathtext, huge ecosystem. *cons/issues*: the pyplot state
machine (`gca()`) is a footgun — use the OO API (`Figure`/`Axes`);
single-threaded and GIL-bound; scatter of 200k points takes 0.94 s with
no automatic decimation; 611 MB RSS mostly interpreter+numpy+matplotlib.

**seaborn 0.13.2** — *pros*: statistical plots with good defaults
(hist+KDE, violin, regression), themes, pandas-native. *cons/issues*:
a thin matplotlib wrapper — inherits its limits and adds data-frame
round trips (hist 3.4 s vs 0.145 s; 1.5 GB RSS); not for millions of
points.

**plotly 7.1** — *pros*: real interactivity in the browser
(zoom/pan/hover), `Scattergl` (WebGL) for dense data, clean
graph_objects API, Dash for apps. *cons/issues*: HTML embeds raw data
(24 MB for 1M points, 136 MB for the 10M histogram) — downsample first;
static export needs kaleido (a subprocess + extra dep); 1.9 GB RSS.

**bokeh 3.4.3** — *pros*: lowest RSS (467 MB), WebGL scatter, compact
output when data is pre-aggregated, embeddable/server model for real
apps. *cons/issues*: verbose API for simple plots; raw-data HTML still
big (21 MB line); no native static image export (needs a browser via
selenium); API churn between versions.

**altair 6.0** — *pros*: declarative grammar of graphics (the ggplot2
model) compiled to Vega-Lite; composable specs, automatic scales and
legends. *cons/issues*: catastrophic on raw big data (19.9 s / 276 MB
for the 10M histogram — it ships the raw values and bins in JS);
static export needs vl-convert; 1.6 GB RSS.

**R base graphics 4.6.2** — *pros*: ships with R (zero install), every
output device (png/pdf/svg/cairo), `plot()` generic dispatch, fine for
moderate data. *cons/issues*: line plots rasterize slowly on the Quartz png device
(206 s for 100k points here; raw 1M killed at 7 min in a trial run),
while svg/pdf devices are fast; stateful `par()`; weak defaults;
single-threaded.

**lattice 0.23.1** — *pros*: trellis conditioning/multi-panel in one
call, decent speed, ships with R. *cons/issues*: dated API; still slow
on raw huge data.

**ggplot2 4.0.3** — *pros*: the grammar of graphics (aes + geom + facet +
scale + theme), publication-quality defaults, enormous ecosystem.
*cons/issues*: builds layers over the full data (histogram of 10M took
1.8 s; a 100k-point line to PNG 304 s — again the Quartz raster device,
not ggplot2); 1.8 GB RSS; svg output needs the extra svglite package;
R startup cost.

**gnuplot** (not installed here; from experience) — *pros*: pipe-friendly,
fast, terminal + png/svg/pdf/cairo outputs. *cons/issues*: dated,
stringly-typed syntax, no real data structures or grammar.

**plotters (Rust)** — not benchmarked here (no Rust plotting bench run);
chosen by reputation as the shim candidate: immediate-mode API, SVG /
PNG / bitmap backends in one crate, fast. This is the arrow-rs of
plotting: one portable library cargo resolves per platform.

## Ideas to pick (and issues to avoid)

Pick:

1. **Grammar-of-graphics API shape** (ggplot2/altair): a `Figure` holds
   `Axes`; each axes holds layers (`line`, `scatter`, `bars`, `heat`),
   each layer an aesthetic mapping (x, y, color, size) + style. But
   *evaluate eagerly* — no spec-to-JS compilation, no client-side work.
2. **Decimation in the data layer** (matplotlib's path simplification,
   made explicit): line plots over ~2x the pixel width are min/max binned
   per pixel column (LTTB-style); scatter over a threshold is
   grid-binned; histograms always bin in the numeric kernel. pat PoC:
   1M points -> 2400 bins -> 104 KB SVG in 0.048 s.
3. **Vector output as one `<path>`** with compact float formatting, never
   one element per point (pat's naive per-circle scatter SVG was 5.5 MB;
   a path is ~10x smaller).
4. **`savefig(path)` with the format from the extension** (matplotlib's
   idea), covering svg / png / pdf — all writable natively (see below).
5. **Devices are implicit**: open on savefig, close after — no
   `png()/dev.off()` ceremony (R's model is explicit but clunky).
6. **Colormaps**: viridis family, perceptually uniform; log scales, twin
   axes, legends, titles, mathtext-ish labels — matplotlib's feature set.
7. **Panels/facets** (lattice/ggplot2): `fig.subplots(2, 2)`.
8. Interactive HTML only as an explicit opt-in (`savefig("x.html")`) with
   decimated data — never raw.

Avoid:

- raw points in vector/interactive output (plotly 24 MB, altair 276 MB);
- per-element SVG (5.5 MB scatter);
- data-frame round trips for binning (seaborn 3.4 s, altair 19.9 s);
- the pyplot global state machine;
- subprocess export helpers (kaleido, selenium) — write the formats
  natively;
- single-threaded rendering — the emission kernels run over pat's task
  pool like the dataframe kernels.

## The bioinformatics & medicine gallery (specs)

The plots below are the everyday vocabulary of bioinformatics and
clinical research. For each: the data it takes (in pat terms), the
visual encoding, the special features it needs, the reference
implementation, and the `std.plot` surface it implies. This section is
the spec the implementation follows; the phase plan at the end ranks
them.

Data conventions throughout: numeric series are `list[float]` /
`list[int]` or a `std.dataframe` Column (so `df.column("age")` drops
in); categorical labels are `list[str]`; tables are
`list[list[str]]` row-major or a DataFrame. All heavy numeric work
(ordination stats, KM, tests, binning) is a C kernel over the task
pool; the interp runs pure-pat fallbacks, byte-identical.

### 1. Scatter (and its bioinformatics dialects: MA, volcano)

- **Data**: `xs`, `ys` (equal length); optional aesthetics `color_by`,
  `size_by`, `alpha`.
- **Encoding**: points; overplotting handled by `alpha` or by hexbin /
  grid-binning (2D histogram rendered as colored cells) above a point
  threshold.
- **Features**: log scales on either/both axes (`scale = "log" |
  "loglog"`) with decade major ticks, minor ticks and minor grid lines;
  reference lines (`axhline`/`axvline`); axis labels with units.
- **MA plot**: y = log2(case/control), x = mean — a scatter with
  derived columns plus a horizontal line at 0 and threshold lines at
  |M| = 1. **Volcano**: y = -log10(p), x = log2FC, points colored by
  significance (|M| > 1 and p < 0.05), threshold lines. Both are
  scatter + lines + a color transform; helpers `ax.ma_plot(a, b)` and
  `ax.volcano(log2fc, p)` compute the derived coordinates in a kernel.
- **Reference**: matplotlib `scatter` (no auto-decimation — 200k pts
  0.94 s), ggplot2 `geom_point` + `scale_x_log10`.
- **API**: `ax.scatter(xs, ys, color_by = ..., alpha = 0.6)`,
  `ax.set_scale("loglog")`, `ax.axhline(0)`, `ax.axvline(1)`.

### 2. PCoA (principal coordinates analysis; beta-diversity ordination)

- **Data**: sample scores `coords: list[list[float]]` (n x k, usually
  k = 2..3), `groups: list[str]`, `% variance explained per axis`,
  optional environmental/feature vectors for a biplot.
  The ordination itself (classical MDS on a distance matrix:
  double-centering + eigendecomposition) belongs to the data layer —
  `std.linalg`/`std.plot.pcoa_from_dist(dm) -> (coords, var_pct)`.
- **Encoding**: one point per sample, colored by group; axis labels
  "PC1 (34.2%)"; **group confidence ellipses** (95% normal ellipse from
  the group's 2D covariance) or convex hulls; centroids; optional
  biplot arrows (feature loadings) with labels.
- **Reference**: R vegan `ordiplot` + ggforce `geom_mark_ellipse`;
  scikit-bio.
- **API**: `ax.pcoa(coords, groups, var_pct, ellipses = true,
  hulls = false, vectors = loadings)`.
- **Kernels**: 2D covariance + ellipse path; hull (Andrew's monotone
  chain); axis tick formatting with percents.

### 3. Kaplan-Meier curves (OS, PFS, any time-to-event)

- **Data**: `times: list[float]`, `events: list[int]` (1 = event, 0 =
  censored), `groups: list[str]` (one curve per group). OS and PFS are
  the same geom with different endpoints.
- **Encoding**: step function S(t) per group, distinct colors; small
  tick marks at censored observations; dashed line at the median
  survival (first t with S <= 0.5); optional Greenwood CI ribbon;
  **risk table** below the plot (number at risk per group at chosen
  times, as a second axes sharing the x scale); log-rank p-value in
  the legend or on the plot.
- **Stats in the kernel**: KM product-limit estimator; number at risk;
  median; Greenwood variance; log-rank chi-square (1 df) p-value.
- **Reference**: R survminer `ggsurvplot(..., risk.table = TRUE,
  pval = TRUE, conf.int = TRUE, censor = TRUE)`.
- **API**: `fig.km(times, events, groups, risk_table = true,
  pval = true, conf_int = true, median = true, xlab = "Months")`.
- **Kernels**: KM + log-rank + Greenwood (one pass, chunked over the
  pool by time order); step-path emission; censor ticks; the risk
  table as text rows in a shared-x sub-axes.

### 4. Radar (spider) charts

- **Data**: a small table: `values: list[list[float]]` (one row per
  entity/group), `axis_labels: list[str]` (k variables), optional
  per-entity names; optional min/max band rows for spread.
- **Encoding**: k axes radiating from the center, values normalized
  to [0, 1] (or to given min/max); one filled translucent polygon per
  entity; concentric polygon grid rings at 20/40/60/80/100% with
  labels; axis labels at the rim.
- **Reference**: R fmsb / ggradar, circlize `coord_radar`.
- **API**: `ax.radar(values, axis_labels, names = ..., normalize =
  true, band = [minrow, maxrow])`.
- **Kernels**: polar mapping + polygon grid + text at angles.

### 5. Alluvial / Sankey diagrams

- **Data**: a long table `rows: list[list[str]]` (one stratum value per
  stage/axis, plus an optional alluvium id column) and `freq:
  list[float]`.
- **Encoding**: at each stage a vertical stack of stratum boxes
  (height = sum freq); ribbons (cubic Bezier) connect the same
  alluvium across consecutive stages, colored by the first-stage
  stratum; y axis = count/frequency.
- **Reference**: R ggalluvial (`geom_alluvium`/`geom_stratum`), D3
  sankey.
- **API**: `fig.alluvial(rows, freq, id_col = 0)`.
- **Kernels**: the layout (stratum ordering within each stage to
  reduce crossings — sorted by target order, as ggalluvial does), ribbon
  geometry; emission as filled paths (vector) or cells (raster).

### 6. Taxonomic trees, circular ("round") layout

- **Data**: a tree in Newick format (string) or an edge list
  `(parent, child, length)` + `tip_labels: list[str]` + optional tip
  metadata (abundance, clade) for points/rings.
- **Encoding**: circular layout — leaves equally spaced by angle,
  internal node angle = mean of children, radius = cumulative branch
  length (or node depth); edges as straight lines or arc segments;
  tip labels around the rim (rotated, or horizontal with leader
  lines); optional concentric annotation rings outside the labels
  (heatmap ring, abundance dots).
- **Reference**: R ggtree `layout = "circular"` + `geom_tippoint` +
  `ggtree:: gheatmap` rings; ETE3.
- **API**: `var t = PhyloTree.from_newick(s); fig.tree(t, layout =
  "circular", tip_points = abundance, rings = [clade])`.
- **Kernels**: Newick parser (pure pat, small), circular layout,
  arc/line path emission, rotated text (raster) or angled text
  (SVG).

### 7. Also in the gallery (shorter specs)

- **Forest plot**: per-study estimate + CI as a horizontal line with a
  square, log x scale often; pooled estimate as a diamond; numbers
  table at right. Data: `estimates`, `lo`, `hi`, `labels`, plus
  `pooled`. Ref: forestplot (R), matplotlib.
- **ROC curve**: TPR vs FPR step curve + AUC + diagonal reference +
  optimal-threshold point. Data: `scores`, `labels` (0/1); kernel
  computes ROC + AUC (trapezoid). Ref: pROC, sklearn.
- **Heatmap with dendrograms**: matrix + row/col clustering trees
  (hierarchical clustering kernel; linkage + leaf ordering).
  Ref: pheatmap. Data: `matrix: list[list[float]]`, optional
  `row_clust`/`col_clust`.
- **Correlation matrix heatmap**: corr computed in the kernel
  (chunked), cells colored by r in [-1, 1], optional upper-triangle
  labels. Ref: corrplot.
- **Box/violin + jitter + significance brackets**: grouping
  categorical, values numeric; bracket with p (Wilcoxon) between two
  groups. Ref: ggpubr `stat_compare_means`. Kernel: quantiles,
  Wilcoxon rank-sum p.
- **UpSet plot** (intersection view, better than Venn past 3 sets):
  set sizes bar chart + intersection matrix + connecting lines.
  Data: list of sets (`list[list[str]]` or bit columns). Ref:
  UpSetR.
- **Venn diagram**: 2-3 sets, area-proportional circles. Ref:
  VennDiagram/euler.
- **Waterfall plot** (oncology best response): one bar per patient,
  % change from baseline, sorted, RECIST threshold line at -30% /
  +20%, bars colored response category. Data: `patient`, `pct_change`.
- **Swimmer plot**: one horizontal lane per patient, bar from start
  to event/censor time, markers for response/relapse. Data: `patient`,
  `start`, `end`, `event_type`.
- **Density / ridgeline**: per-group density curves stacked with
  offset. Kernel: KDE (Gaussian, Silverman bandwidth). Ref: ggridges.

## Where the layer lives in pat (the placement question)

Agreed with the instinct: **out of the main language** — no new syntax,
no new core types. It is a standard-library module, exactly like
`std.dataframe` and `std.gpu`:

```
runtime/std/plot.pat      the safe shell: Figure/Axes/layers, savefig
runtime/c/runtime.c       the hot kernels: binning/decimation, path
                          building, rasterizing, SVG/PNG/PDF writers
runtime/plot-shim/        OPTIONAL Rust staticlib over the `plotters`
                          crate (the parquet-shim pattern), linked by
                          patc on demand only into programs that name
                          png/pdf output beyond the native writers
```

Why not shell out to Python/R at runtime: pat programs must not depend on
a Python or R install (the parquet lesson — we link one portable Rust
library per platform instead). SVG needs no shim at all (it is text; a C
kernel writes it directly, and the interpreter can run the pure-pat
fallback, so plots work under `pat run` too). PNG needs a rasterizer +
zlib for DEFLATE — zlib is already linked (`std.gz`), and a simple
raster (DDA lines, filled rects for bars, image scaling for heatmaps) is
a few hundred lines of C; PDF for vector line plots is writable directly
(path operators + the core Helvetica font, no compression needed). The
plotters shim remains an option later for antialiased text and fancier
backends, but phase 1 needs no external dependency at all.

Ownership/FFI follow the dataframe rules: kernels `unsafe` internally,
safe at the pat API; `__native()` gates the C kernels with pure-pat
reference paths in the interpreter; outputs byte-identical between interp
and compiled (SVG text identical; PNG raster from the same deterministic
kernel order).

## Proposal for pat: `std.plot` (phase 1)

```pat
from std.plot import Figure

var fig = Figure(1200, 800)            # pixels
var ax = fig.add_axes()                # a fresh axes; margins automatic
ax.line(xs, ys, color = 0x1F77B4, label = "sine")    # xs/ys: list[float]
ax.scatter(sx, sy, color_by = sc, cmap = "viridis", size = 2)
ax.hist(vals, bins = 100)
ax.set_title("noisy sine"); ax.set_xlabel("t"); ax.show_legend()
fig.attach(ax)                         # ownership: the figure takes the axes
fig.savefig("/tmp/out.svg")            # .svg | .png | .pdf

var grid = fig.subplots(2, 2)          # a grid; attach each cell
grid[0][0].heat(m, cmap = "magma")
# ...
for row in move grid:
    for a in move row:
        fig.attach(a)
```

Semantics: layers draw in order; data is decimated to the pixel grid at
draw time (line: min/max per column, scatter: grid binning above a
point threshold, hist: always binned); axes auto-range from the data
with log-scale support; colors accept hex or a colormap name. Data input
is `list[float]`/`list[int]` or a `std.dataframe` Column, so
`df.column("y")` drops straight in.

Phase 1 scope (bioinformatics core, from the gallery): scatter with
log/log scales + alpha/hexbin, MA/volcano helpers, Kaplan-Meier (OS/
PFS) with risk table + log-rank p + CI ribbon, radar, heatmap,
histogram bars, 1 axes + subplots, SVG + PNG + PDF writers, viridis +
a few colormaps, titles/labels/legend. Phase 2: PCoA (ellipses/hulls,
`pcoa_from_dist`), alluvial, circular taxonomic trees, forest, ROC.
Phase 3: waterfall, swimmer, UpSet, Venn, dendrograms on heatmaps,
density/ridgeline, the plotters shim for AA text, HTML interactive
output (decimated), polar.

## Status

Benchmark done (`bench/plot/`, results committed under `results/`),
pat PoC done (`bench/plot/bench.pat`: 1M-point line to 104 KB SVG in
0.048 s, 200k scatter in 0.468 s), and the bioinformatics/medicine
gallery above is specced.

**Phase 1 implemented** in `runtime/std/plot.pat` (pure pat — the same
code runs in the interpreter and every compiled mode, so SVG/PNG
outputs are byte-identical across modes, verified by `cmp` and by
`tools/sweep.sh` on `examples/plot.pat`):

- `Figure(width, height)` + `add_axes()` / `subplots(r, c)` /
  `attach(ax)` / `savefig(path)` (pat's ownership rules: the caller owns
  an axes until `attach` moves it into the figure).
- Layers on `Axes`: `line` (thinned to first/lowest/highest/last per
  pixel column), `scatter` (circles; `color_by` groups with a titled
  legend; above 20k ungrouped points grid-binned cells colored by a
  colormap), `hist`, `heat` (row/column labels, colorbar;
  block-averaged, capped 240x200), `radar`, `km` (step curves, censor
  marks, Greenwood CI ribbons, at-risk table, log-rank p), `ma_plot`,
  `volcano`, `axhline`/`axvline` (dashed); `set_scale` (log axes with
  decade ticks), `set_xlim`/`set_ylim`, title/subtitle/labels, legend
  (right, or inside a panel corner).
- Look: ggplot2's `theme_bw` by default (`grey`, `minimal`, `classic`
  too), ggplot2's hue palette (`okabe`, `tab10` too) as one discrete
  scale per axes, margins laid out from measured text.
- Colormaps: viridis/magma/inferno/plasma (matplotlib's exact 256-entry
  LUTs) + gray, via `colormap(name)`.
- Writers: one backend-neutral scene, written as SVG (native text in
  Helvetica / Arial / Arimo, which share their glyph widths), PDF, or PNG
  (rasterized at `fig.scale` x the figure size, 2 by default: exact-area
  anti-aliasing, the embedded Arimo outlines for text, zlib through the
  runtime's extern C symbols — no Python/R shim). savefig picks the
  format from the extension. `tools/plot_font.py` regenerates the
  embedded font from Arimo's TrueType files.
- Phase 2 and 3 layers: `bar` (dodge/stack/fill, error bars),
  `waterfall`, `box` (+ jitter), `violin`, `compare` (Wilcoxon
  brackets), `density`, `ridges`, `errorbar`, `ribbon`, `regplot`,
  `roc`, `forest`, `manhattan`, `qq`, `dotplot`, `heat(cluster_rows,
  cluster_cols)` with dendrograms, `corr`, `pcoa` + `pcoa_from_dist`,
  `alluvial`, `hexbin`, `tree` + `newick`, `upset`, `venn`, `swimmer`;
  categorical axes for the category-keyed layers.
- Statistics checked against scipy/scikit-learn on the gallery's data:
  Wilcoxon exact p (0.04482), Pearson r (0.797), AUCs (0.922, 0.856,
  0.632), lambda (1.011), PCoA variance shares (24.04%, 9.21%). The
  statistics move to a `std.stats` module next (plot will call it).
- Verified: KM log-rank p matches R's `survdiff` (0.009049 -> "p =
  0.0090") and the curve matches `survfit` on the same data.

- Ticks: `set_xticks` / `set_yticks` (positions, labels) and
  `set_xtick_angle`. The tick labels' layout (`__xlab_layout`) gives
  their height, and the side margins grow until each label is inside
  the cell (`__xlab_room`).
- Annotations: `text`, `annotate`, `segment`, `arrow`, `axhspan`,
  `axvspan`. They are layers like the others: drawn in call order, and
  counted in the automatic ranges as ggplot2 does, so that an annotation
  is visible unless explicit limits exclude it.
- Scatter markers: `marker`, and `shape_by` as `color_by` for shapes
  (ggplot2's `shape` aesthetic), one legend when both are the same list.
  Every shape is a filled path of area πr², the open ones with a hole
  wound the other way, so the three writers draw the same shape at the
  same opacity.
- Facets: `fig.facet(labels, cols, scales)`, below.
- The PDF writer: the same scene as vector operators, below.

## Facets

```pat
var panels = fig.facet(species, cols = 3)
for var ax in move panels:
    ax.scatter([xs[i] for i in ax.rows], [ys[i] for i in ax.rows])
    fig.attach(ax)
fig.axes[0].set_xlabel("length")
```

A facet panel is an `Axes`, handed out and attached as `subplots`' cells
are: every layer, setting and annotation works in a panel, and the
ownership rule stays the one the user knows. What the split adds is on
the axes, `rows` (the observations with the panel's label) and `strip`
(the label). Picking a column's rows is a comprehension, so any number
of columns of any type follows, and one loop draws and attaches.

What belongs to the grid is decided at render time, when every panel is
known: the layers are prepared, the categories joined, the extents
joined on the shared axes and only then expanded, so a shared range has
ggplot2's margins. The groups of the panels are joined layer by layer
(sorted when each panel's are), which gives one color scale and one
legend. The panels are drawn from a copy: a figure renders the same
twice, and a panel's settings stay as the program wrote them.

ggplot2's `facet_wrap` is the reference for the look (a grey strip with
the label, the theme's variants, ticks on the outer panels, those above
an empty cell included) and for the default grid (`wrap_dims`). The
panels are in first-seen order, as the module's categorical axes are.

## The PDF writer

One page, its matrix scaling figure pixels to points at 96 per inch (CSS'
and the SVG's) and turning y down; the primitives are then written with
the scene's own coordinates. Opacities are ExtGState entries, clips are
`q ... re W n ... Q` groups.

**Text is an embedded TrueType font**, rather than the standard
Helvetica: the glyphs are the ones the PNG draws, the text is laid out
with the widths it was measured with, and characters outside WinAnsi (µ
is in it; ≤, −, Greek letters and superscripts are not) need no
fallback. The outlines are already TrueType's quadratic curves on a
1024-unit grid, so the file is six tables written from them without loss
(glyf, head, hhea, hmtx, loca, maxp): about 200 lines. It is a
TrueType font rather than a Type 3 one, which several publishers refuse.
Each character of the figure is a glyph of its own, 1, 2, 3... in order
of use, with its code point in the ToUnicode map; a character Arimo's
subset lacks has the glyph of `?` and keeps its code point. The
subset's name tag comes from the font's CRC, so the bytes depend on the
figure alone.

**Cells overlap.** A PDF viewer anti-aliases every rectangle on its own,
which shows the background as hairlines between a heatmap's cells. Each
cell is drawn reaching half a cell under the neighbors painted after it:
the edges fall where they should, over a color rather than over the
page.

The files were checked with qpdf's library, MuPDF, Poppler, Ghostscript
and macOS' Quartz: each figure of the gallery, rendered by the first two
renderers at the PNG's size, differs from it by 0.2 to 1.7 levels out of
255 on average (anti-aliasing).

Not yet: the plotters shim, HTML output. One compiler note:
the render pipeline's functions carry the `_slow` suffix so the LLVM
backend keeps them out of line — without it, `alwaysinline` on every
`__`-helper blew the SVG writer up to ~355k IR lines and `cc -O3` crawled.
