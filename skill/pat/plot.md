# Plotting with std.plot

Read this when a pat program has to draw a figure: a line, a scatter, a
histogram, bars, a heatmap, a grid of panels, written as SVG, PNG or PDF.
`std.plot` is pure pat and part of the standard library: it needs no
dependency and no import (`from std.plot import Figure` is accepted).
Every block below compiles and prints its `#>` lines; a block without a
module docstring is the body of a `main() throws IoError, ValueError`.

## The model

A `Figure` is a canvas in pixels. It hands out `Axes` (one plot area
each); each drawing method appends one layer to an axes; then
`fig.attach(ax)` moves the axes into the figure, and
`fig.savefig(path)` writes it. The data are plain lists: `list[float]`
for positions and values, `list[str]` for categories and groups, one
entry per observation.

```pat
xs = [0.0, 1.0, 2.0, 3.0, 4.0]
var fig = Figure(800, 500)  # width, height in pixels
var ax = fig.add_axes()
ax.line(xs, [0.0, 1.0, 4.0, 9.0, 16.0], label = "x²")
ax.scatter(xs, [0.0, 2.0, 3.0, 7.0, 15.0], label = "measured")
ax.set_title("Growth")
ax.set_xlabel("day")
ax.set_ylabel("size")
fig.attach(ax)  # ax moves into the figure here
fig.savefig("growth.svg")
fig.savefig("growth.png")
svg = read_file("growth.svg")?
png = read_bytes("growth.png")?
print(svg.starts_with("<svg"), "measured" in svg, len(svg.split("<circle")) - 1)
#> true true 6
print(png[1:4], len(png) > 1000)
#> [80, 78, 71] true
```

The SVG holds 6 circles: the 5 points and the scatter's legend key. The
legend appears on its own, on the right, as soon as a layer has a
`label`.

- **Formats.** `savefig` picks the format from the extension: `.svg`,
  `.png` or `.pdf`; any other extension raises `IoError`. The PDF is
  vector, one page at 96 figure pixels per inch, its text selectable. The PNG is rendered at
  `fig.scale` image pixels per figure pixel (2.0: a 800x500 figure is a
  1600x1000 image); set `fig.scale = 1.0` before `savefig` for a 1:1
  image. `fig.svg()` returns the SVG text without writing a file.
- **Same bytes everywhere.** The interpreter and every compiled mode
  write byte-identical files.
- **Text.** The SVG keeps the text as written; the PNG draws Latin-1,
  common typographic signs, × ± ≤ ≥, a few Greek letters and the
  superscript digits, and `?` for any other character. The PDF looks like
  the PNG and its text is copied as written.
- **Errors.** `savefig` raises `ValueError` when no axes is attached,
  for an unknown theme, palette or colormap, for ticks whose labels are
  not one per position; `IoError` when the file
  cannot be written.

## Draw first, then attach

`fig.attach(ax)` takes the axes by value (`own Axes`): after it, `ax` is
gone. Finish every layer and setting on `ax`, then attach. To change an
axes already attached, reach it through `fig.axes[i]`.

matplotlib's `fig.add_axes()` and `plt.subplots()` attach at once, and
the axes stays usable after `savefig`. In pat, `add_axes()` and
`subplots()` hand the axes to the caller, a figure with nothing attached
raises `ValueError` at `savefig`, and using `ax` after `attach` is the
compile error `use of moved value ax`. Its hint, `ax.clone()`, attaches
a copy that later drawing does not reach: draw before attaching instead.

```pat
var fig = Figure(600, 400)
var ax = fig.add_axes()
ax.hist([1.0, 2.0, 2.5, 3.0, 3.1, 3.2, 4.0, 5.5], bins = 5)
fig.attach(ax)
fig.axes[0].set_title("added after attach")
print("added after attach" in fig.svg())
#> true
```

## Several series

Each call draws one series; a layer without `color` takes the palette's
next color. For one series per group, collect each group's points into
a dict of lists, then draw one layer per group in a loop.

```pat
days = [1.0, 2.0, 3.0, 1.0, 2.0, 3.0, 1.0, 2.0, 3.0]
counts = [5.0, 9.0, 14.0, 4.0, 6.0, 7.0, 6.0, 12.0, 20.0]
strain = ["A", "A", "A", "B", "B", "B", "C", "C", "C"]
var xs_of: dict[str, list[float]] = {}
var ys_of: dict[str, list[float]] = {}
for i in range(len(days)):
    if strain[i] not in xs_of:
        xs_of[strain[i]] = []
        ys_of[strain[i]] = []
    xs_of[strain[i]].append(days[i])
    ys_of[strain[i]].append(counts[i])
var fig = Figure(700, 450)
var ax = fig.add_axes()
for name in xs_of.keys():
    ax.line(xs_of[name], ys_of[name], label = f"strain {name}")
ax.line([1.0, 3.0], [5.0, 5.0], color = 0x7F7F7F, width = 1.0)
ax.show_legend("topleft")
fig.attach(ax)
print(len(fig.axes[0].layers))
#> 4
```

A scatter colors its points by group in one call: `color_by` takes one
label per point and the legend lists the groups, sorted, under the
title given as `label`.

```pat
var fig = Figure(600, 450)
var ax = fig.add_axes()
ax.scatter(
    [1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
    [2.1, 3.9, 6.2, 1.0, 1.4, 2.2],
    color_by = ["wt", "wt", "wt", "ko", "ko", "ko"],
    colors = [0xD55E00, 0x0072B2],  # the groups in sorted order: ko, wt
    size = 4.0,
    label = "genotype",
)
fig.attach(ax)
fig.savefig("genotype.svg")
print(len(read_file("genotype.svg")?.split("<circle")) - 1)
#> 8
```

`shape_by` does the same with shapes, alone or with `color_by` (one
legend when both are the same list; else `shape_label` titles the
shapes'). `marker` sets one shape: `"circle"`, `"triangle"`, `"square"`,
`"diamond"`, `"triangle_down"`, `"plus"`, `"cross"`, and `"open_circle"`,
`"open_triangle"`, `"open_square"`, `"open_diamond"`,
`"open_triangle_down"`. matplotlib's `"o"`, `"^"` or `"s"` raise
`ValueError` at `savefig`. `size` is the radius in pixels, not an area.

```pat
var fig = Figure(600, 450)
var ax = fig.add_axes()
sex = ["f", "m", "f", "m"]
ax.scatter(
    [1.0, 2.0, 3.0, 4.0],
    [2.0, 4.0, 3.0, 5.0],
    color_by = sex,
    shape_by = sex,
    label = "sex",
)
ax.scatter([1.5, 2.5], [4.5, 2.5], marker = "open_square", color = 0x4D4D4D)
fig.attach(ax)
print(fig.svg().contains(">sex<"))
#> true
```

## Colors, themes, palettes

- A color is a packed `0xRRGGBB` int: `color = 0x1F77B4`. There are no
  color names: matplotlib's `"red"`, `"C0"` or `"#1f77b4"` strings do
  not type-check.
- `fig.set_palette("hue" | "okabe" | "tab10")`: the colors layers and
  groups take in turn (ggplot2's hue by default; `"okabe"` is
  color-blind safe, `"tab10"` is matplotlib's).
- `fig.set_theme("bw" | "grey" | "minimal" | "classic")`: `"bw"` (the
  default) is a white panel with a frame and a light grid, `"grey"` is
  ggplot2's default look, `"classic"` has axis lines and no grid.
- `colormap(name)` gives a colormap's 256 colors (`"viridis"`,
  `"magma"`, `"inferno"`, `"plasma"`, `"rdbu"`, `"gray"`); the
  value-colored layers (`heat`, `hexbin`, `dotplot`) take its name as
  `cmap`.
- `fig.base` is the base font size in pixels (14.0); the other texts
  scale with it.

```pat
var fig = Figure(500, 400)
fig.set_theme("classic")
fig.set_palette("okabe")
fig.base = 16.0
var ax = fig.add_axes()
ax.line([0.0, 1.0], [0.0, 1.0])
ax.line([0.0, 1.0], [1.0, 0.0])
fig.attach(ax)
fig.savefig("styled.png")
viridis = colormap("viridis")
print(len(viridis), f"{viridis[0]:06x}", file_size("styled.png")? > 0)
#> 256 440154 true
```

## Axes: labels, scales, limits, legend

| matplotlib / ggplot2 | pat |
|---|---|
| `ax.set_title`, `ggtitle` | `ax.set_title(t)`; `ax.set_subtitle(t)` under it |
| `ax.set_xlabel`, `xlab` | `ax.set_xlabel(t)`, `ax.set_ylabel(t)` |
| `ax.set_xscale("log")`, `scale_x_log10()` | `ax.set_scale(x = "log")`, `ax.set_scale(y = "log")`, both at once with both arguments |
| `ax.set_xlim(lo, hi)`, `xlim` | `ax.set_xlim(lo, hi)`, `ax.set_ylim(lo, hi)`, in data units on a log axis too |
| `ax.legend(loc=...)` | `ax.show_legend("right" | "topright" | "topleft" | "bottomright" | "bottomleft" | "none")` |
| `ax.set_xticks(at, labels)`, `scale_x_continuous(breaks, labels)` | `ax.set_xticks(at, labels)`, `ax.set_yticks(at, labels)`: data units, `labels` optional, `[]` for no ticks |
| `tick_params(labelrotation = 45)` | `ax.set_xtick_angle(45.0)` (90 reads upward, -90 downward); long category names turn by themselves |
| `ax.axhline`, `geom_hline` | `ax.axhline(y)`, `ax.axvline(x)` (dashed grey; `color`, `dashed = false`) |

`set_scale` sets both axes: `set_scale(y = "log")` makes x linear again.
Call it once, with every axis that is logarithmic.

```pat
var conc: list[float] = []
var resp: list[float] = []
for k in range(7):
    c = 10.0 ** (k - 3)
    conc.append(c)
    resp.append(100.0 * c / (c + 0.5))
var fig = Figure(700, 450)
var ax = fig.add_axes()
ax.line(conc, resp, width = 2.0)
ax.scatter(conc, resp)
ax.set_scale(x = "log")
ax.set_ylim(0.0, 110.0)
ax.axhline(50.0)
ax.set_xlabel("concentration (µM)")
ax.set_ylabel("response (%)")
ax.show_legend("none")
fig.attach(ax)
svg = fig.svg()
print("0.001" in svg, "1000" in svg)
#> true true
```

## Distributions

```pat
var vals: list[float] = []
var x = 0.37
for _ in range(500):
    x = 3.9 * x * (1.0 - x)  # deterministic, spread over (0, 1)
    vals.append(x)
var fig = Figure(1000, 400)
var grid = fig.subplots(1, 3)
grid[0][0].hist(vals, bins = 20)
grid[0][0].set_title("hist")
grid[0][1].density(vals, fill = false)
grid[0][1].set_title("density")
var cats: list[str] = []
for i in range(len(vals)):
    cats.append(["low", "mid", "high"][i % 3])
grid[0][2].box(cats, vals, points = false)
grid[0][2].compare("low", "high")
grid[0][2].set_title("box")
for row in move grid:
    for a in move row:
        fig.attach(a)
fig.savefig("dist.png")
print(len(fig.axes), file_size("dist.png")? > 0)
#> 3 true
```

- `hist(vals, bins = 30)`: the bin count only (no bin edges).
- `density(vals, fill = true)`: Gaussian kernel, R's `bw.nrd0`.
- `box(cats, vals, points = true)`, `violin(cats, vals, box = true)`,
  `ridges(cats, vals)`: one category label per value, categories on the
  x axis in first-seen order. `compare(a, b)` adds a Wilcoxon bracket
  between two categories of the box or violin layer.

## Bars

`bar(cats, vals)` is ggplot2's `geom_col`: one value per observation,
values of the same category (and group) summed, categories in
first-seen order. A second categorical variable goes in `groups`, laid
out by `position`: `"dodge"` (side by side), `"stack"`, or `"fill"`
(stacked to 100%). `err` adds an error bar per value (dodge only).

```pat
var fig = Figure(700, 450)
var ax = fig.add_axes()
ax.bar(
    ["Q1", "Q1", "Q2", "Q2", "Q3", "Q3"],
    [12.0, 7.0, 15.0, 9.0, 11.0, 13.0],
    groups = ["north", "south", "north", "south", "north", "south"],
    position = "stack",
    label = "region",
)
ax.set_ylabel("sales")
fig.attach(ax)
svg = fig.svg()
print("Q2" in svg, "south" in svg)
#> true true
```

A count of occurrences is a bar of 1.0 per observation: the sums are
the counts (ggplot2's `geom_bar`).

## Annotations

`text(x, y, s)`, `annotate(s, xy, xytext)` (the text at `xytext`, an
arrow from it to `xy`), `segment`, `arrow`, `axvspan` and `axhspan`
(shaded bands) take data coordinates; on a categorical axis the
categories are at 0.0, 1.0, 2.0... The text is centered on its point, as
ggplot2's; matplotlib's placement is `ha = "left", va = "bottom"`. The
automatic ranges include them; with explicit limits, what points
outside is not drawn.

```pat
var fig = Figure(700, 450)
var ax = fig.add_axes()
ax.axvspan(2.0, 3.0, color = 0x4C9A6A, alpha = 0.15)
ax.line([0.0, 1.0, 2.0, 3.0, 4.0], [0.0, 1.0, 5.0, 2.0, 1.0])
ax.annotate("peak", (2.0, 5.0), (0.8, 4.5))
ax.text(2.5, 0.3, "treated", color = 0x2F6B48, bold = true)
ax.set_xticks([0.0, 2.0, 4.0], ["start", "day 2", "day 4"])
fig.attach(ax)
fig.savefig("peak.pdf")
svg = fig.svg()
print("treated" in svg, "day 2" in svg, read_bytes("peak.pdf")?[0:4])
#> true true [37, 80, 68, 70]
```

## Facets

`fig.facet(labels, cols = 0, scales = "fixed")` is `facet_wrap`: one
axes per distinct label, in first-seen order. `ax.rows` holds the
indices of the panel's observations: pick them from each column, draw,
attach, all in one loop.

```pat
site = ["Lyon", "Lyon", "Paris", "Paris", "Nice", "Nice"]
day = [1.0, 2.0, 1.0, 2.0, 1.0, 2.0]
count = [3.0, 5.0, 8.0, 6.0, 2.0, 4.0]
var fig = Figure(900, 350)
var panels = fig.facet(site)
for var ax in move panels:
    ax.line([day[i] for i in ax.rows], [count[i] for i in ax.rows])
    fig.attach(ax)
fig.axes[0].set_title("Counts by site")
fig.axes[0].set_xlabel("day")
print(len(fig.axes), fig.axes[2].strip, fig.axes[2].rows)
#> 3 Nice [4, 5]
```

The panels share their ranges, colors and legend, and the outer ones
label the ticks; `scales = "free"`, `"free_x"` or `"free_y"` frees them.
The title, the axis labels, a shared axis's limits, scale and ticks are
set on one panel, for the grid.

## A grid of unrelated panels

`fig.subplots(rows, cols)` gives a fresh grid of axes
(`list[list[Axes]]`, row-major). Draw each panel, then move every cell
in with `for row in move grid: for a in move row: fig.attach(a)`, in
reading order. Each has its own ranges.

```pat
groups = ["a", "b", "c", "d"]
var fig = Figure(900, 700)
var grid = fig.subplots(2, 2)
for k in range(len(groups)):
    r = k // 2
    c = k % 2
    var ys: list[float] = []
    for i in range(10):
        ys.append(float((i * (k + 2)) % 7))
    grid[r][c].line([float(i) for i in range(10)], ys)
    grid[r][c].set_title(f"group {groups[k]}")
    grid[r][c].set_ylim(0.0, 7.0)
for row in move grid:
    for a in move row:
        fig.attach(a)
print(len(fig.axes), fig.rows, fig.cols)
#> 4 2 2
```

## Uncertainty and fits

```pat
xs = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
ys = [2.0, 4.1, 5.9, 8.2, 9.8, 12.1]
var fig = Figure(1000, 400)
var grid = fig.subplots(1, 2)
grid[0][0].ribbon(xs, [y - 1.0 for y in ys], [y + 1.0 for y in ys])
grid[0][0].errorbar(xs, ys, [0.5, 0.4, 0.6, 0.5, 0.7, 0.5], label = "mean ± sd")
grid[0][1].regplot(xs, ys)  # least squares, its 95% band, r and p
for row in move grid:
    for a in move row:
        fig.attach(a)
print(len(fig.axes[0].layers), len(fig.axes[1].layers))
#> 2 1
```

## Matrices

`heat(matrix)` draws rows of values (row 0 on top) with a colorbar;
`cluster_rows` / `cluster_cols` reorder by average linkage and draw the
dendrograms. `corr(cols, names)` is a correlation heatmap of variables
given as columns.

```pat
m = [[1.0, 2.0, 3.0], [2.0, 4.0, 1.0], [0.5, 1.5, 2.5]]
var fig = Figure(600, 500)
var ax = fig.add_axes()
ax.heat(
    m,
    cmap = "magma",
    row_labels = ["g1", "g2", "g3"],
    col_labels = ["s1", "s2", "s3"],
    label = "expression",
    cluster_rows = true,
)
fig.attach(ax)
svg = fig.svg()
print("g3" in svg, "expression" in svg)
#> true true
```

## From a DataFrame

The plot methods take lists: take a frame's columns with
`df.column(name).unwrap()`, then `.floats()` (an int or float column as
`list[float]`) or `.texts()` (any column as `list[str]`). See
`dataframe.md`.

```pat
var df = DataFrame(
    ["dose", "effect", "arm"],
    [
        Column("int", [1, 2, 3, 1, 2, 3], [], [], []),
        Column("float", [], [0.2, 0.5, 0.9, 0.1, 0.2, 0.4], [], []),
        Column("str", [], [], ["drug", "drug", "drug", "placebo", "placebo", "placebo"], []),
    ],
    6,
)
var fig = Figure(600, 400)
var ax = fig.add_axes()
ax.scatter(
    df.column("dose").unwrap().floats(),
    df.column("effect").unwrap().floats(),
    color_by = df.column("arm").unwrap().texts(),
    label = "arm",
)
ax.set_xlabel("dose")
fig.attach(ax)
print(len(fig.svg().split("<circle")) - 1)
#> 8
```

## The layers

Every method's docstring in `runtime/std/plot.pat` lists its keywords.

| Need | Axes method |
|---|---|
| lines, points | `line(xs, ys, color, label, width)`, `scatter(xs, ys, color_by, color, colors, cmap, size, alpha, label, marker, shape_by, markers, shape_label)` (above 20k points without groups it bins), `hexbin(xs, ys, gridsize)` |
| intervals | `errorbar(xs, ys, err)`, `ribbon(xs, lo, hi)`, `regplot(xs, ys)` |
| reference lines, bands | `axhline(y)`, `axvline(x)`, `axhspan(y0, y1)`, `axvspan(x0, x1)` |
| annotations | `text(x, y, s, color, size, ha, va, bold, angle)`, `annotate(s, xy, xytext)`, `segment(x0, y0, x1, y1, color, width, dashed)`, `arrow(x0, y0, x1, y1)` |
| distributions | `hist`, `density`, `box`, `violin`, `ridges`, `compare(a, b)`, `qq(p)` |
| categories | `bar(cats, vals, groups, position, err, colors)`, `waterfall(pct)`, `dotplot` |
| matrices | `heat(matrix, cmap, row_labels, col_labels, cluster_rows, cluster_cols)`, `corr(cols, names)` |
| omics | `ma_plot`, `volcano`, `manhattan`, `pcoa` (with `pcoa_from_dist(dm, k)`), `tree` (a `PhyloTree` from `newick(text)`), `upset`, `venn`, `alluvial` |
| clinical | `km` (Kaplan-Meier, risk table, log-rank p), `forest`, `swimmer`, `roc`, `radar` |

## Habits that do not carry over

- **No pyplot state machine.** There is no `plt.plot` acting on a
  current figure: every call is a method of an `Axes` you hold.
- **No aesthetic mapping.** ggplot2's `aes(x = col, color = grp)` over a
  data frame becomes parallel lists: the x values, the y values, and a
  `list[str]` of groups (`color_by`, `groups`, `cats`).
- **Floats, not ints.** Positions and values are `list[float]`; a
  `list[int]` is a type error (`expected float, found int`): convert
  with `[float(n) for n in ns]`, or `.floats()` on a frame's column.
- **Pixels, not inches.** `Figure(width, height)` is in pixels; there is
  no `dpi`: `fig.scale` sets the PNG's resolution.
- **Files only.** SVG, PNG and PDF; no interactive output, no
  `plt.show()`: write a file, or hand `fig.svg()` to whatever displays
  SVG.
- **No twin axis.** One x and one y scale per axes.
