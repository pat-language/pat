"""The std.plot gallery's generator: writes the SVGs and PNGs of this
directory (docs/plot/*.svg, *.png) from deterministic synthetic data.

Run it from this directory, in any mode:

    pat run --interp gallery.pat
    patc gallery.pat -o /tmp/gallery --release && /tmp/gallery

One figure per gallery spec of docs/design/plot.md: a line plot, plain
and log-log scatters, a histogram, an MA plot, a volcano plot, a
heatmap, a radar chart, Kaplan-Meier OS/PFS panels, and a 2x2 overview.
The data is synthetic but shaped like its bioinformatics counterpart
(an LCG drives it; no libm in the data path).
"""

from std.plot import Figure, pcoa_from_dist, newick

# The generators' seeds and the recurrence's constants: named, at the
# top, private to this module (spec/style.md#globals).
private LCG_MULT: uint32 = 1664525
private LCG_ADD: uint32 = 1013904223
private LCG_SHIFT: uint32 = 8
private LCG_SCALE: float = 16777216.0
private SEED_OVERVIEW: uint32 = 149
private SEED_LINE: uint32 = 11
private SEED_SCATTER: uint32 = 23
private SEED_LOGLOG: uint32 = 37
private SEED_HIST: uint32 = 51
private SEED_MA: uint32 = 67
private SEED_VOLCANO: uint32 = 83
private SEED_HEAT: uint32 = 97
private SEED_RADAR: uint32 = 113
private SEED_KM: uint32 = 131
private SEED_BARS: uint32 = 151
private SEED_COMPO: uint32 = 163
private SEED_BOX: uint32 = 175
private SEED_VIOLIN: uint32 = 187
private SEED_DENSITY: uint32 = 199
private SEED_RIDGES: uint32 = 211
private SEED_REG: uint32 = 223
private SEED_ROC: uint32 = 235
private SEED_FOREST: uint32 = 247
private SEED_GWAS: uint32 = 259
private SEED_DOT: uint32 = 271
private SEED_CLUST: uint32 = 283
private SEED_PCOA: uint32 = 295
private SEED_ALLUV: uint32 = 307
private SEED_HEX: uint32 = 319
private SEED_TIME: uint32 = 331
private SEED_WATER: uint32 = 343
private SEED_TREE: uint32 = 401
private SEED_UPSET: uint32 = 409
private SEED_VENN: uint32 = 419
private SEED_SWIM: uint32 = 431
private SEED_FACET: uint32 = 443
private SEED_FACET_HIST: uint32 = 457
private SEED_ANNOT: uint32 = 463
private SEED_MARK: uint32 = 479
private HOUSEKEEPING_RATE: float = 0.08
private DE_FC: float = 0.5

class Rng:
    """A linear congruential generator (deterministic across modes).

    state: the recurrence's state.
    """
    state: uint32

    def next(var self) -> float:
        """The next value in [0, 1).

        returns: it.
        """
        self.state = self.state.wrapping_mul(LCG_MULT).wrapping_add(LCG_ADD)
        return float(self.state >> LCG_SHIFT) / LCG_SCALE

    def below(var self, n: float) -> float:
        """A value in [0, n).

        n: the bound.
        returns: the value.
        """
        return self.next() * n

    def normal(var self) -> float:
        """An approximately standard normal value (the sum of twelve
        uniforms less 6: no libm on the data path).

        returns: the value.
        """
        var t = 0.0
        for i in range(12):
            t = t + self.next()
        return t - 6.0

def fig_line() throws IoError, ValueError:
    """Coverage of two samples across a genome region.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_LINE)
    var xs: list[float] = []
    var ya: list[float] = []
    var yb: list[float] = []
    var i = 0
    while i < 4000:
        var x = float(i)
        var d = x - 2000.0
        if d < 0.0:
            d = -d
        var bump = 0.0
        if d < 250.0:
            bump = 60.0 * (1.0 - d / 250.0)
        xs.append(x)
        ya.append(25.0 + 15.0 * rng.next() + bump)
        var d2 = x - 3200.0
        if d2 < 0.0:
            d2 = -d2
        var bump2 = 0.0
        if d2 < 200.0:
            bump2 = 35.0 * (1.0 - d2 / 200.0)
        yb.append(18.0 + 10.0 * rng.next() + bump2)
        i = i + 1
    var fig = Figure(1100, 650)
    var ax = fig.add_axes()
    ax.line(xs, ya, label = "sample A", width = 1.0)
    ax.line(xs, yb, label = "sample B", width = 1.0)
    ax.set_title("Coverage across a genome region")
    ax.set_xlabel("position")
    ax.set_ylabel("depth")
    ax.show_legend()
    fig.attach(ax)
    fig.savefig("line_coverage.svg")
    fig.savefig("line_coverage.png")
    print("line_coverage")

def fig_scatter() throws IoError, ValueError:
    """Gene length vs mean expression, housekeeping highlighted.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_SCATTER)
    var xs: list[float] = []
    var ys: list[float] = []
    var gs: list[str] = []
    var i = 0
    while i < 600:
        var len = 200.0 + rng.below(4800.0)
        xs.append(len)
        ys.append(2.0 + 6.0 * rng.next() + len / 2000.0)
        if rng.next() < HOUSEKEEPING_RATE:
            gs.append("housekeeping")
        else:
            gs.append("other")
        i = i + 1
    var fig = Figure(900, 700)
    var ax = fig.add_axes()
    ax.scatter(xs, ys, color_by = gs, size = 3.0, alpha = 0.7, label = "gene class")
    ax.set_title("Gene length vs mean expression")
    ax.set_xlabel("length (bp)")
    ax.set_ylabel("mean expression")
    ax.show_legend()
    fig.attach(ax)
    fig.savefig("scatter_gene.svg")
    fig.savefig("scatter_gene.png")
    print("scatter_gene")

def fig_scatter_loglog() throws IoError, ValueError:
    """A log-log scatter of control vs treated expression (DE genes).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_LOGLOG)
    var xs: list[float] = []
    var ys: list[float] = []
    var gs: list[str] = []
    var i = 0
    while i < 900:
        var m = 10.0 ** (3.0 * rng.next())
        var l2fc = (rng.next() - 0.5) * 2.0 + (rng.next() - 0.5)
        xs.append(m)
        ys.append(m * (10.0 ** l2fc))
        if l2fc > DE_FC:
            gs.append("up")
        elif l2fc < -DE_FC:
            gs.append("down")
        else:
            gs.append("ns")
        i = i + 1
    var fig = Figure(900, 700)
    var ax = fig.add_axes()
    ax.scatter(
        xs,
        ys,
        color_by = gs,
        colors = [0x3B6FB6, 0xB3B3B3, 0xC0392B],
        size = 2.5,
        alpha = 0.7,
        label = "regulation",
    )
    ax.set_scale("log", "log")
    ax.set_title("Control vs treated (log-log)")
    ax.set_xlabel("control mean")
    ax.set_ylabel("treated mean")
    ax.show_legend()
    fig.attach(ax)
    fig.savefig("scatter_loglog_de.svg")
    fig.savefig("scatter_loglog_de.png")
    print("scatter_loglog_de")

def fig_hist() throws IoError, ValueError:
    """A read-depth histogram with the mean marked.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_HIST)
    var vals: list[float] = []
    var i = 0
    while i < 20000:
        vals.append(8.0 + 90.0 * rng.next() * rng.next())
        i = i + 1
    var s = 0.0
    for v in vals:
        s = s + v
    var mean = s / float(vals.len())
    var fig = Figure(900, 650)
    var ax = fig.add_axes()
    ax.hist(vals, bins = 50, label = "reads")
    ax.axvline(mean, color = 0xC0392B)
    ax.set_title("Read depth distribution")
    ax.set_xlabel("depth")
    ax.set_ylabel("count")
    fig.attach(ax)
    fig.savefig("hist_depth.svg")
    fig.savefig("hist_depth.png")
    print("hist_depth")

def fig_ma() throws IoError, ValueError:
    """An MA plot of two conditions.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_MA)
    var a: list[float] = []
    var b: list[float] = []
    var i = 0
    while i < 1500:
        var m = 10.0 ** (3.0 * rng.next())
        a.append(m)
        b.append(m * (10.0 ** ((rng.next() - 0.5) * 1.5)))
        i = i + 1
    var fig = Figure(900, 700)
    var ax = fig.add_axes()
    ax.ma_plot(a, b)
    ax.set_scale("log", "linear")
    ax.set_title("MA plot")
    ax.set_xlabel("A = mean")
    ax.set_ylabel("M = log2(B/A)")
    fig.attach(ax)
    fig.savefig("ma_plot.svg")
    fig.savefig("ma_plot.png")
    print("ma_plot")

def fig_volcano() throws IoError, ValueError:
    """A volcano plot of differential expression.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_VOLCANO)
    var fc: list[float] = []
    var ps: list[float] = []
    var i = 0
    while i < 1200:
        fc.append((rng.next() + rng.next() + rng.next() - 1.5) * 2.5)
        ps.append(0.0005 + 0.9995 * (rng.next() ** 3))
        i = i + 1
    var fig = Figure(900, 700)
    var ax = fig.add_axes()
    ax.volcano(fc, ps)
    ax.set_title("Volcano plot")
    ax.set_xlabel("log2 fold change")
    ax.set_ylabel("-log10(p)")
    fig.attach(ax)
    fig.savefig("volcano.svg")
    fig.savefig("volcano.png")
    print("volcano")

def fig_heat() throws IoError, ValueError:
    """An expression heatmap: genes x samples.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_HEAT)
    var m: list[list[float]] = []
    var r = 0
    while r < 24:
        var row: list[float] = []
        var c = 0
        while c < 12:
            row.append(2.0 + 4.0 * rng.next() + float(r % 5) * 0.7 + float(c % 3) * 0.4)
            c = c + 1
        m.append(row)
        r = r + 1
    var fig = Figure(900, 700)
    var ax = fig.add_axes()
    var genes: list[str] = []
    for gi in range(24):
        genes.append("GENE" + str(gi + 1))
    var samples: list[str] = []
    for si in range(12):
        samples.append("S" + str(si + 1))
    ax.heat(m, cmap = "viridis", row_labels = genes, col_labels = samples, label = "log2 expr")
    ax.set_title("Expression heatmap (24 genes x 12 samples)")
    ax.set_xlabel("sample")
    ax.set_ylabel("gene")
    fig.attach(ax)
    fig.savefig("heatmap_expression.svg")
    fig.savefig("heatmap_expression.png")
    print("heatmap_expression")

def fig_radar() throws IoError, ValueError:
    """A radar chart of a biomarker panel for three patients.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_RADAR)
    var rows: list[list[float]] = []
    var p = 0
    while p < 3:
        var row: list[float] = []
        var k = 0
        while k < 6:
            row.append(2.0 + 7.0 * rng.next())
            k = k + 1
        rows.append(row)
        p = p + 1
    var fig = Figure(800, 700)
    var ax = fig.add_axes()
    ax.radar(
        rows,
        ["WBC", "CRP", "IL-6", "PCT", "PLT", "HGB"],
        names = ["patient A", "patient B", "patient C"],
    )
    ax.set_title("Biomarker panel")
    fig.attach(ax)
    fig.savefig("radar_biomarkers.svg")
    fig.savefig("radar_biomarkers.png")
    print("radar_biomarkers")

class KmData:
    """Synthetic survival data: times, events, group labels.

    ts: the observation times.
    es: 1 = event, 0 = censored.
    gs: the group label per observation.
    """
    ts: list[float] = []
    es: list[int] = []
    gs: list[str] = []

def km_data(rng: var Rng, n: int, h_ctrl: float, h_trt: float, tmax: float) -> KmData:
    """Synthetic survival data for two groups.

    rng: the generator.
    n: per group.
    h_ctrl, h_trt: the event hazards per group.
    tmax: the time range's top.
    returns: the data.
    """
    var k = KmData()
    var i = 0
    while i < 2 * n:
        var g = "control"
        var h = h_ctrl
        if i >= n:
            g = "treatment"
            h = h_trt
        k.ts.append(1.0 + rng.below(tmax))
        if rng.next() < h:
            k.es.append(1)
        else:
            k.es.append(0)
        k.gs.append(g)
        i = i + 1
    return k

def fig_km() throws IoError, ValueError:
    """Kaplan-Meier panels: OS and PFS, two groups each.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_KM)
    var os = km_data(rng, 90, 0.75, 0.5, 48.0)
    var pfs = km_data(rng, 90, 0.9, 0.65, 30.0)
    var fig = Figure(1500, 620)
    var grid = fig.subplots(1, 2)
    grid[0][0].km(
        os.ts,
        os.es,
        os.gs,
        risk_table = true,
        pval = true,
        conf_int = true,
        label = "arm",
    )
    grid[0][0].set_title("Overall survival")
    grid[0][0].set_xlabel("months")
    grid[0][0].set_ylabel("survival")
    grid[0][1].km(
        pfs.ts,
        pfs.es,
        pfs.gs,
        risk_table = true,
        pval = true,
        conf_int = true,
        label = "arm",
    )
    grid[0][1].set_title("Progression-free survival")
    grid[0][1].set_xlabel("months")
    grid[0][1].set_ylabel("survival")
    for row in move grid:
        for a in move row:
            fig.attach(a)
    fig.savefig("km_os_pfs.svg")
    fig.savefig("km_os_pfs.png")
    print("km_os_pfs")

def fig_overview() throws IoError, ValueError:
    """A 2x2 overview: line+scatter, hist, heatmap, KM.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_OVERVIEW)
    var xs: list[float] = []
    var ys: list[float] = []
    var i = 0
    while i < 800:
        var x = rng.below(100.0)
        xs.append(x)
        ys.append(20.0 + 2.0 * x + 12.0 * rng.next())
        i = i + 1
    var vals: list[float] = []
    i = 0
    while i < 5000:
        vals.append(5.0 + 40.0 * rng.next() * rng.next())
        i = i + 1
    var m: list[list[float]] = []
    var r = 0
    while r < 14:
        var row: list[float] = []
        var c = 0
        while c < 10:
            row.append(3.0 * rng.next() + float(r % 4))
            c = c + 1
        m.append(row)
        r = r + 1
    var km = km_data(rng, 60, 0.7, 0.45, 40.0)
    var fig = Figure(1400, 900)
    var grid = fig.subplots(2, 2)
    # the least-squares line through the cloud
    var sx = 0.0
    var sy = 0.0
    var sxx = 0.0
    var sxy = 0.0
    for k in range(xs.len()):
        sx = sx + xs[k]
        sy = sy + ys[k]
        sxx = sxx + xs[k] * xs[k]
        sxy = sxy + xs[k] * ys[k]
    var nn = float(xs.len())
    var slope = (nn * sxy - sx * sy) / (nn * sxx - sx * sx)
    var icpt = (sy - slope * sx) / nn
    grid[0][0].scatter(xs, ys, size = 2.0, alpha = 0.5, label = "samples")
    grid[0][0].line(
        [0.0, 100.0],
        [icpt, icpt + 100.0 * slope],
        label = "least squares",
        width = 1.5,
    )
    grid[0][0].set_title("scatter + fitted line")
    grid[0][0].set_xlabel("x")
    grid[0][0].set_ylabel("y")
    grid[0][0].show_legend("topleft")
    grid[0][1].hist(vals, bins = 40, label = "values")
    grid[0][1].set_title("histogram")
    grid[0][1].set_xlabel("value")
    grid[0][1].set_ylabel("count")
    grid[1][0].heat(m, cmap = "magma", label = "score")
    grid[1][0].set_title("heatmap")
    grid[1][1].km(km.ts, km.es, km.gs, risk_table = true, pval = true)
    grid[1][1].set_title("Kaplan-Meier")
    grid[1][1].set_xlabel("months")
    grid[1][1].set_ylabel("survival")
    for row in move grid:
        for a in move row:
            fig.attach(a)
    fig.savefig("overview.svg")
    fig.savefig("overview.png")
    print("overview")

def fig_bars() throws IoError, ValueError:
    """qPCR fold changes, genes x treatments, with error bars (ggplot2
    geom_col + geom_errorbar).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_BARS)
    var genes = ["IL6", "TNF", "CXCL8", "IL1B", "CCL2"]
    var arms = ["vehicle", "drug A", "drug B"]
    var cats: list[str] = []
    var vals: list[float] = []
    var gs: list[str] = []
    var err: list[float] = []
    for gi in range(genes.len()):
        for ai in range(arms.len()):
            cats.append(genes[gi])
            gs.append(arms[ai])
            var base = 1.0
            if ai == 1:
                base = 2.0 + 2.5 * rng.next()
            if ai == 2:
                base = 1.0 + 1.5 * rng.next()
            vals.append(base)
            err.append(0.1 + 0.35 * base * rng.next())
    var fig = Figure(900, 600)
    var ax = fig.add_axes()
    ax.bar(cats, vals, groups = gs, err = err, label = "treatment")
    ax.axhline(1.0)
    ax.set_title("Cytokine expression after treatment")
    ax.set_subtitle("qPCR, fold change over vehicle, mean and SD of 3 replicates")
    ax.set_xlabel("gene")
    ax.set_ylabel("fold change")
    fig.attach(ax)
    fig.savefig("bar_grouped.svg")
    fig.savefig("bar_grouped.png")
    print("bar_grouped")

def fig_composition() throws IoError, ValueError:
    """Relative abundance of the top genera per sample (phyloseq
    plot_bar, ggplot2 position = "fill").

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_COMPO)
    var genera = [
        "Bacteroides",
        "Prevotella",
        "Faecalibacterium",
        "Ruminococcus",
        "Bifidobacterium",
        "Akkermansia",
        "Escherichia",
        "Other",
    ]
    var cats: list[str] = []
    var vals: list[float] = []
    var gs: list[str] = []
    for s in range(14):
        var name = "S" + str(s + 1)
        for gi in range(genera.len()):
            var w = rng.next() * rng.next()
            if gi == 0 and s < 7:
                w = w + 1.2
            if gi == 1 and s >= 7:
                w = w + 1.0
            if gi == 7:
                w = 0.3
            cats.append(name)
            gs.append(genera[gi])
            vals.append(w)
    var fig = Figure(1000, 600)
    var ax = fig.add_axes()
    ax.bar(cats, vals, groups = gs, position = "fill", label = "genus")
    ax.set_title("Gut microbiome composition")
    ax.set_subtitle("relative abundance of the top genera")
    ax.set_xlabel("sample")
    ax.set_ylabel("relative abundance")
    fig.attach(ax)
    fig.savefig("bar_composition.svg")
    fig.savefig("bar_composition.png")
    print("bar_composition")

def fig_box() throws IoError, ValueError:
    """Expression by tumor stage: boxes, jittered points and Wilcoxon
    brackets (ggpubr).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_BOX)
    var stages = ["I", "II", "III", "IV"]
    var cats: list[str] = []
    var vals: list[float] = []
    for si in range(stages.len()):
        var n = 18 + si * 4
        for i in range(n):
            cats.append(stages[si])
            vals.append(5.0 + 0.6 * float(si) + 1.1 * rng.normal())
    var fig = Figure(800, 650)
    var ax = fig.add_axes()
    ax.box(cats, vals)
    ax.compare("I", "II")
    ax.compare("I", "IV")
    ax.set_title("MKI67 expression by tumor stage")
    ax.set_subtitle("two-sided Wilcoxon rank-sum tests")
    ax.set_xlabel("stage")
    ax.set_ylabel("log2 expression")
    fig.attach(ax)
    fig.savefig("box_stage.svg")
    fig.savefig("box_stage.png")
    print("box_stage")

def fig_violin() throws IoError, ValueError:
    """Read length by sequencing platform (seaborn violinplot).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_VIOLIN)
    var cats: list[str] = []
    var vals: list[float] = []
    for i in range(400):
        cats.append("Illumina")
        vals.append(140.0 + 8.0 * rng.normal())
    for i in range(400):
        cats.append("ONT")
        var v = 4.0 + 0.45 * rng.normal()
        vals.append(v)
    for i in range(400):
        cats.append("PacBio HiFi")
        vals.append(4.18 + 0.06 * rng.normal())
    # Illumina in log10 bp for one shared axis
    for i in range(vals.len()):
        if cats[i] == "Illumina":
            vals[i] = log10(vals[i])
    var fig = Figure(800, 600)
    var ax = fig.add_axes()
    ax.violin(cats, vals)
    ax.set_title("Read length by platform")
    ax.set_xlabel("platform")
    ax.set_ylabel("log10 read length (bp)")
    fig.attach(ax)
    fig.savefig("violin_platform.svg")
    fig.savefig("violin_platform.png")
    print("violin_platform")

def fig_density() throws IoError, ValueError:
    """GC content of three samples (ggplot2 geom_density).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_DENSITY)
    var fig = Figure(850, 550)
    var ax = fig.add_axes()
    var names = ["gut", "skin", "soil"]
    var centers = [0.43, 0.55, 0.64]
    for k in range(3):
        var v: list[float] = []
        for i in range(800):
            v.append(centers[k] + 0.045 * rng.normal())
        ax.density(v, label = names[k])
    ax.set_title("GC content per metagenome")
    ax.set_xlabel("GC fraction")
    ax.set_ylabel("density")
    ax.show_legend("topright")
    fig.attach(ax)
    fig.savefig("density_gc.svg")
    fig.savefig("density_gc.png")
    print("density_gc")

def fig_ridges() throws IoError, ValueError:
    """Marker expression across cell types (ggridges).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_RIDGES)
    var types = ["B cells", "CD4 T", "CD8 T", "NK", "Monocytes", "DC"]
    var cats: list[str] = []
    var vals: list[float] = []
    for k in range(types.len()):
        for i in range(300):
            cats.append(types[k])
            var v = 1.0 + 0.5 * float(k) + 0.6 * rng.normal()
            if k == 3 and rng.next() < 0.4:
                v = v + 2.0
            vals.append(v)
    var fig = Figure(800, 650)
    var ax = fig.add_axes()
    ax.ridges(cats, vals)
    ax.set_title("CD69 expression across cell types")
    ax.set_xlabel("log-normalized expression")
    fig.attach(ax)
    fig.savefig("ridges_celltypes.svg")
    fig.savefig("ridges_celltypes.png")
    print("ridges_celltypes")

def fig_reg() throws IoError, ValueError:
    """Age against a biomarker, linear fit with its 95% band (seaborn
    regplot, ggpubr stat_cor).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_REG)
    var xs: list[float] = []
    var ys: list[float] = []
    for i in range(120):
        var age = 25.0 + 55.0 * rng.next()
        xs.append(age)
        ys.append(1.2 + 0.035 * age + 0.45 * rng.normal())
    var fig = Figure(800, 600)
    var ax = fig.add_axes()
    ax.regplot(xs, ys)
    ax.set_title("NfL rises with age")
    ax.set_xlabel("age (years)")
    ax.set_ylabel("log NfL (pg/mL)")
    fig.attach(ax)
    fig.savefig("regression_age.svg")
    fig.savefig("regression_age.png")
    print("regression_age")

def fig_roc() throws IoError, ValueError:
    """Three classifiers' ROC curves with AUC (pROC, scikit-learn).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_ROC)
    var labels: list[int] = []
    for i in range(300):
        if rng.next() < 0.4:
            labels.append(1)
        else:
            labels.append(0)
    var fig = Figure(700, 650)
    var ax = fig.add_axes()
    var names = ["random forest", "logistic", "CRP alone"]
    var sep = [1.9, 1.3, 0.6]
    for k in range(3):
        var sc: list[float] = []
        for i in range(labels.len()):
            sc.append(sep[k] * float(labels[i]) + rng.normal())
        ax.roc(sc, labels, label = names[k])
    ax.set_title("Sepsis prediction")
    ax.set_xlabel("1 − specificity")
    ax.set_ylabel("sensitivity")
    ax.show_legend("bottomright")
    fig.attach(ax)
    fig.savefig("roc_models.svg")
    fig.savefig("roc_models.png")
    print("roc_models")

def fig_forest() throws IoError, ValueError:
    """A meta-analysis forest plot with the pooled diamond (forestplot,
    metafor).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_FOREST)
    var labels: list[str] = []
    var est: list[float] = []
    var lo: list[float] = []
    var hi: list[float] = []
    var w: list[float] = []
    var studies = [
        "Andersen 2015",
        "Baptiste 2016",
        "Chen 2017",
        "Dubois 2018",
        "Eriksen 2019",
        "Fujita 2020",
        "Garcia 2021",
        "Hughes 2022",
    ]
    var sw = 0.0
    var swl = 0.0
    for s in studies:
        var se = 0.1 + 0.3 * rng.next()
        var l = log(0.75) + 0.25 * rng.normal()
        labels.append(s)
        est.append(exp(l))
        lo.append(exp(l - 1.96 * se))
        hi.append(exp(l + 1.96 * se))
        w.append(1.0 / (se * se))
        sw = sw + 1.0 / (se * se)
        swl = swl + l / (se * se)
    var pl = swl / sw
    var pse = sqrt(1.0 / sw)
    labels.append("Pooled (fixed effect)")
    est.append(exp(pl))
    lo.append(exp(pl - 1.96 * pse))
    hi.append(exp(pl + 1.96 * pse))
    w.append(sw)
    var fig = Figure(950, 560)
    var ax = fig.add_axes()
    ax.forest(labels, est, lo, hi, weights = w, pooled = true, header = "OR [95% CI]")
    ax.set_title("Statins and sepsis mortality")
    ax.set_xlabel("odds ratio (log scale)")
    fig.attach(ax)
    fig.savefig("forest_meta.svg")
    fig.savefig("forest_meta.png")
    print("forest_meta")

def fig_gwas() throws IoError, ValueError:
    """A GWAS: Manhattan plot and QQ plot (qqman).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_GWAS)
    var chrom: list[str] = []
    var pos: list[float] = []
    var p: list[float] = []
    for c in range(22):
        var len = 250.0 - 9.0 * float(c)
        var n = int(len * 2.0)
        for i in range(n):
            var x = len * rng.next()
            var pv = rng.next()
            if (c == 5 and __near(x, 120.0)) or (c == 15 and __near(x, 60.0)):
                pv = pv * pv * pv * pv * 1e-6
            chrom.append("chr" + str(c + 1))
            pos.append(x)
            p.append(__maxf_g(pv, 1e-30))
    var fig = Figure(1300, 480)
    var ax = fig.add_axes()
    ax.manhattan(chrom, pos, p)
    ax.set_title("Genome-wide association: serum urate")
    ax.set_xlabel("chromosome")
    ax.set_ylabel("−log10(p)")
    fig.attach(ax)
    fig.savefig("gwas_manhattan.svg")
    fig.savefig("gwas_manhattan.png")
    print("gwas_manhattan")
    var fq = Figure(600, 600)
    var aq = fq.add_axes()
    aq.qq(p)
    aq.set_title("QQ plot")
    aq.set_xlabel("expected −log10(p)")
    aq.set_ylabel("observed −log10(p)")
    fq.attach(aq)
    fq.savefig("gwas_qq.svg")
    fq.savefig("gwas_qq.png")
    print("gwas_qq")

def __near(x: float, c: float) -> bool:
    """Whether a position lies within 3 units of a center.

    x: the position.
    c: the center.
    returns: it does.
    """
    return x > c - 3.0 and x < c + 3.0

def __maxf_g(a: float, b: float) -> float:
    """The larger of two floats.

    a, b: the floats.
    returns: the larger.
    """
    if a > b:
        return a
    return b

def fig_dot() throws IoError, ValueError:
    """Marker genes across clusters (Seurat DotPlot).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_DOT)
    var clusters = ["B", "CD4 T", "CD8 T", "NK", "Mono", "DC"]
    var genes = ["MS4A1", "CD79A", "CD3E", "IL7R", "CD8A", "GZMB", "NKG7", "CD14", "LYZ", "FCER1A"]
    var owner = [0, 0, 1, 1, 2, 3, 3, 4, 4, 5]
    var size: list[list[float]] = []
    var col: list[list[float]] = []
    for c in range(clusters.len()):
        var sr: list[float] = []
        var cr: list[float] = []
        for g in range(genes.len()):
            var on = owner[g] == c or (owner[g] == 2 and c == 1 and g == 2) or (g == 5 and c == 2)
            if on:
                sr.append(0.6 + 0.4 * rng.next())
                cr.append(1.5 + 1.5 * rng.next())
            else:
                sr.append(0.02 + 0.2 * rng.next() * rng.next())
                cr.append(-0.8 + 0.6 * rng.next())
        size.append(sr)
        col.append(cr)
    var fig = Figure(900, 520)
    var ax = fig.add_axes()
    ax.dotplot(clusters, genes, size, col, size_label = "% expressing", color_label = "avg. expr.")
    ax.set_title("Canonical PBMC markers")
    fig.attach(ax)
    fig.savefig("dotplot_markers.svg")
    fig.savefig("dotplot_markers.png")
    print("dotplot_markers")

def fig_clustermap() throws IoError, ValueError:
    """A clustered expression heatmap with dendrograms (seaborn
    clustermap, pheatmap) and a correlation matrix (corrplot).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_CLUST)
    var m: list[list[float]] = []
    var genes: list[str] = []
    for g in range(28):
        var row: list[float] = []
        var prog = g % 3
        for s in range(10):
            var v = rng.normal() * 0.6
            if prog == 0 and s < 5:
                v = v + 2.0
            if prog == 1 and s >= 5:
                v = v + 2.0
            if prog == 2 and s % 2 == 0:
                v = v + 1.4
            row.append(v)
        # z-score the row
        var mu = 0.0
        for v in row:
            mu = mu + v
        mu = mu / float(row.len())
        var ss = 0.0
        for v in row:
            ss = ss + (v - mu) * (v - mu)
        var sdv = sqrt(ss / float(row.len() - 1))
        var z: list[float] = []
        for v in row:
            z.append((v - mu) / sdv)
        m.append(z)
        genes.append("G" + str(g + 1))
    var samples: list[str] = []
    for s in range(10):
        if s < 5:
            samples.append("ctrl" + str(s + 1))
        else:
            samples.append("case" + str(s - 4))
    var fig = Figure(800, 900)
    var ax = fig.add_axes()
    ax.heat(
        m,
        cmap = "rdbu",
        row_labels = genes,
        col_labels = samples,
        label = "z-score",
        cluster_rows = true,
        cluster_cols = true,
    )
    ax.set_title("Clustered expression")
    fig.attach(ax)
    fig.savefig("heatmap_clustered.svg")
    fig.savefig("heatmap_clustered.png")
    print("heatmap_clustered")
    var cols: list[list[float]] = []
    var names = ["age", "BMI", "CRP", "IL6", "albumin", "eGFR", "HbA1c", "LDL"]
    var lat: list[float] = []
    for i in range(150):
        lat.append(rng.normal())
    for k in range(names.len()):
        var v: list[float] = []
        var w = 0.0
        if k == 2 or k == 3:
            w = 0.8
        if k == 4 or k == 5:
            w = -0.6
        if k == 1 or k == 6:
            w = 0.4
        for i in range(150):
            v.append(w * lat[i] + rng.normal())
        cols.append(v)
    var fc = Figure(760, 680)
    var ac = fc.add_axes()
    ac.corr(cols, names)
    ac.set_title("Clinical variables: Pearson correlation")
    fc.attach(ac)
    fc.savefig("heatmap_correlation.svg")
    fc.savefig("heatmap_correlation.png")
    print("heatmap_correlation")

def fig_pcoa() throws IoError, ValueError:
    """A beta-diversity PCoA on Bray-Curtis distances with 95% ellipses
    (vegan, ggforce).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_PCOA)
    var abund: list[list[float]] = []
    var groups: list[str] = []
    var names = ["healthy", "IBD", "antibiotics"]
    for g in range(3):
        for s in range(16):
            var row: list[float] = []
            for t in range(30):
                var a = rng.next() * rng.next() * 10.0
                if g == 1 and t < 8:
                    a = a * 3.0
                if g == 2 and t >= 20:
                    a = a * 0.1
                if g == 2 and t < 4:
                    a = a + 6.0
                row.append(a)
            abund.append(row)
            groups.append(names[g])
    var n = abund.len()
    var dm: list[list[float]] = []
    for i in range(n):
        var row: list[float] = []
        for j in range(n):
            var num = 0.0
            var den = 0.0
            for t in range(30):
                var a = abund[i][t]
                var b = abund[j][t]
                if a < b:
                    num = num + a
                else:
                    num = num + b
                den = den + a + b
            row.append(1.0 - 2.0 * num / den)
        dm.append(row)
    var pc = pcoa_from_dist(dm)
    var fig = Figure(850, 650)
    var ax = fig.add_axes()
    ax.pcoa(pc.coords, groups, pc.var_pct, label = "cohort")
    ax.set_title("Beta diversity (Bray-Curtis PCoA)")
    fig.attach(ax)
    fig.savefig("pcoa_bray.svg")
    fig.savefig("pcoa_bray.png")
    print("pcoa_bray")

def fig_alluvial() throws IoError, ValueError:
    """Patients from subtype through treatment to response (ggalluvial).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_ALLUV)
    var subtypes = ["luminal A", "luminal B", "HER2+", "triple neg."]
    var treats = ["endocrine", "chemo", "anti-HER2"]
    var resp = ["complete", "partial", "stable", "progression"]
    var counts: dict[str, int] = {}
    var keys: list[str] = []
    for i in range(400):
        var s = int(rng.below(4.0))
        var t = 0
        if s == 1:
            t = int(rng.below(2.0))
        if s == 2:
            t = 2
        if s == 3:
            t = 1
        var r = int(rng.below(4.0))
        if t == 2 and rng.next() < 0.5:
            r = 0
        var k = subtypes[s] + "|" + treats[t] + "|" + resp[r]
        if counts.contains(k):
            counts[k] = counts[k] + 1
        else:
            counts[k] = 1
            keys.append(k)
    var rows: list[list[str]] = []
    var freq: list[float] = []
    for k in keys:
        rows.append(k.split("|"))
        freq.append(float(counts[k]))
    var fig = Figure(1000, 650)
    var ax = fig.add_axes()
    ax.alluvial(rows, freq, ["subtype", "treatment", "response"])
    ax.set_title("Breast cancer cohort: subtype, treatment, response")
    fig.attach(ax)
    fig.savefig("alluvial_cohort.svg")
    fig.savefig("alluvial_cohort.png")
    print("alluvial_cohort")

def fig_hexbin() throws IoError, ValueError:
    """100k cells' two markers, hexagonally binned (matplotlib hexbin).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_HEX)
    var xs: list[float] = []
    var ys: list[float] = []
    for i in range(100000):
        var a = rng.normal()
        var b = rng.normal()
        if rng.next() < 0.35:
            xs.append(3.0 + 0.6 * a)
            ys.append(1.0 + 0.5 * b + 0.3 * a)
        else:
            xs.append(0.8 * a)
            ys.append(2.5 + 0.7 * b - 0.4 * a)
    var fig = Figure(800, 650)
    var ax = fig.add_axes()
    ax.hexbin(xs, ys, gridsize = 45, cmap = "viridis", label = "cells")
    ax.set_title("CD4 vs CD8 (100,000 cells)")
    ax.set_xlabel("CD4 (arcsinh)")
    ax.set_ylabel("CD8 (arcsinh)")
    fig.attach(ax)
    fig.savefig("hexbin_cytometry.svg")
    fig.savefig("hexbin_cytometry.png")
    print("hexbin_cytometry")

def fig_timecourse() throws IoError, ValueError:
    """Mean and SD over time per arm (matplotlib errorbar).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_TIME)
    var days = [0.0, 1.0, 3.0, 7.0, 14.0, 21.0, 28.0]
    var fig = Figure(850, 550)
    var ax = fig.add_axes()
    var arms = ["placebo", "low dose", "high dose"]
    for k in range(3):
        var m: list[float] = []
        var sd: list[float] = []
        for d in days:
            m.append(100.0 - float(k) * 1.4 * d * (1.0 - d / 70.0) + 3.0 * rng.normal())
            sd.append(4.0 + 3.0 * rng.next())
        ax.errorbar(days, m, sd, label = arms[k])
    ax.set_title("Viral load decline")
    ax.set_xlabel("day")
    ax.set_ylabel("% of baseline (mean ± SD)")
    fig.attach(ax)
    fig.savefig("errorbar_timecourse.svg")
    fig.savefig("errorbar_timecourse.png")
    print("errorbar_timecourse")

def fig_waterfall() throws IoError, ValueError:
    """Best response per patient (oncology waterfall).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_WATER)
    var pct: list[float] = []
    var resp: list[str] = []
    for i in range(48):
        var v = 60.0 * rng.next() - 75.0 * rng.next()
        if v < -95.0:
            v = -100.0
        pct.append(v)
        if v <= -100.0 + 1e-9:
            resp.append("CR")
        elif v <= -30.0:
            resp.append("PR")
        elif v < 20.0:
            resp.append("SD")
        else:
            resp.append("PD")
    var fig = Figure(1000, 520)
    var ax = fig.add_axes()
    ax.waterfall(pct, resp, colors = [0xC0392B, 0xB3B3B3, 0x5DA5DA, 0x2E5A88])
    ax.set_title("Best overall response (RECIST 1.1)")
    ax.set_ylabel("change from baseline (%)")
    ax.set_xlabel("patients")
    fig.attach(ax)
    fig.savefig("waterfall_recist.svg")
    fig.savefig("waterfall_recist.png")
    print("waterfall_recist")

def fig_tree() throws IoError, ValueError:
    """A circular genus tree of the gut microbiome, tips colored by
    phylum and sized by abundance (ggtree layout = "circular").

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_TREE)
    var nwk = "(((((Bacteroides:0.08,Parabacteroides:0.09):0.04,(Prevotella:0.1,Alistipes:0.11):0.03):0.05,(Odoribacter:0.12,Barnesiella:0.1):0.06):0.18,((((Faecalibacterium:0.09,Ruminococcus:0.1):0.04,(Roseburia:0.07,(Blautia:0.06,Dorea:0.06):0.02):0.03,(Coprococcus:0.07,(Lachnospira:0.05,Anaerostipes:0.06):0.02):0.03):0.04,(Eubacterium:0.1,Clostridium:0.11):0.05):0.06,((Streptococcus:0.08,(Lactobacillus:0.09,Enterococcus:0.1):0.03):0.08,(Veillonella:0.07,Dialister:0.08):0.09):0.07):0.12):0.05,(((Bifidobacterium:0.12,(Collinsella:0.1,Eggerthella:0.11):0.04):0.2,Fusobacterium:0.35):0.04,(((Escherichia:0.03,(Klebsiella:0.04,Enterobacter:0.03):0.01):0.12,Haemophilus:0.2):0.1,Sutterella:0.25):0.12,(Akkermansia:0.32,Desulfovibrio:0.34):0.06):0.05,Methanobrevibacter:0.6);"
    var t = newick(nwk)
    var phylum: dict[str, str] = {}
    for g in [
        "Bacteroides",
        "Parabacteroides",
        "Prevotella",
        "Alistipes",
        "Odoribacter",
        "Barnesiella",
    ]:
        phylum[g] = "Bacteroidota"
    for g in [
        "Faecalibacterium",
        "Ruminococcus",
        "Roseburia",
        "Blautia",
        "Dorea",
        "Coprococcus",
        "Lachnospira",
        "Anaerostipes",
        "Eubacterium",
        "Clostridium",
        "Streptococcus",
        "Lactobacillus",
        "Enterococcus",
        "Veillonella",
        "Dialister",
    ]:
        phylum[g] = "Bacillota"
    for g in ["Bifidobacterium", "Collinsella", "Eggerthella"]:
        phylum[g] = "Actinomycetota"
    for g in ["Escherichia", "Klebsiella", "Enterobacter", "Haemophilus", "Sutterella"]:
        phylum[g] = "Pseudomonadota"
    phylum["Fusobacterium"] = "Fusobacteriota"
    phylum["Akkermansia"] = "Verrucomicrobiota"
    phylum["Desulfovibrio"] = "Desulfobacterota"
    phylum["Methanobrevibacter"] = "Euryarchaeota"
    var groups: list[str] = []
    var ab: list[float] = []
    for tip in t.tips():
        groups.append(phylum[tip])
        ab.append(rng.next() * rng.next() * 20.0 + 0.2)
    var fig = Figure(900, 800)
    var ax = fig.add_axes()
    ax.tree(t, groups = groups, values = ab, label = "phylum")
    ax.set_title("Gut genera: phylogeny and abundance")
    fig.attach(ax)
    fig.savefig("tree_circular.svg")
    fig.savefig("tree_circular.png")
    print("tree_circular")

def fig_upset() throws IoError, ValueError:
    """Differentially expressed genes shared between five contrasts
    (UpSetR).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_UPSET)
    var names = ["24h", "48h", "72h", "drug", "drug+IFN"]
    var probs = [0.25, 0.3, 0.35, 0.2, 0.28]
    var sets: list[list[str]] = []
    for k in range(5):
        sets.append([])
    for g in range(900):
        var core = rng.next() < 0.12
        for k in range(5):
            var p = probs[k] * 0.4
            if core:
                p = 0.85
            if k >= 3 and g % 4 == 0:
                p = p + 0.3
            if rng.next() < p:
                sets[k].append("g" + str(g))
    var fig = Figure(1000, 620)
    var ax = fig.add_axes()
    ax.upset(sets, names, max_bars = 18)
    ax.set_title("Shared DE genes across contrasts")
    fig.attach(ax)
    fig.savefig("upset_degs.svg")
    fig.savefig("upset_degs.png")
    print("upset_degs")

def fig_venn() throws IoError, ValueError:
    """Variants called by three callers (VennDiagram, eulerr).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_VENN)
    var names = ["GATK", "DeepVariant", "Strelka2"]
    var sets: list[list[str]] = [[], [], []]
    for v in range(3000):
        var real = rng.next() < 0.75
        var rates = [0.93, 0.96, 0.9]
        var fps = [0.25, 0.12, 0.3]
        for k in range(3):
            var p = fps[k]
            if real:
                p = rates[k]
            if rng.next() < p:
                sets[k].append("v" + str(v))
    var fig = Figure(800, 650)
    var ax = fig.add_axes()
    ax.venn(sets, names)
    ax.set_title("Variant calls by caller")
    fig.attach(ax)
    fig.savefig("venn_callers.svg")
    fig.savefig("venn_callers.png")
    print("venn_callers")

def fig_swimmer() throws IoError, ValueError:
    """Time on treatment per patient with responses and progression
    (oncology swimmer plot).

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_SWIM)
    var ids: list[str] = []
    var dur: list[float] = []
    var arms: list[str] = []
    var ongoing: list[bool] = []
    var eid: list[str] = []
    var et: list[float] = []
    var ek: list[str] = []
    for i in range(22):
        var id = "P" + str(101 + i)
        var d = 2.0 + 30.0 * rng.next()
        ids.append(id)
        dur.append(d)
        if i % 2 == 0:
            arms.append("cohort A")
        else:
            arms.append("cohort B")
        var on = rng.next() < 0.35
        ongoing.append(on)
        if d > 6.0:
            eid.append(id)
            et.append(2.0 + 2.0 * rng.next())
            ek.append("PR")
            if rng.next() < 0.4 and d > 12.0:
                eid.append(id)
                et.append(8.0 + 4.0 * rng.next())
                ek.append("CR")
        if not on:
            eid.append(id)
            et.append(d)
            ek.append("PD")
    var fig = Figure(900, 650)
    var ax = fig.add_axes()
    ax.swimmer(
        ids,
        dur,
        arms = arms,
        ongoing = ongoing,
        event_ids = eid,
        event_times = et,
        event_kinds = ek,
        event_colors = [0x1B9E77, 0xC0392B, 0x2E5A88],
        label = "cohort",
    )
    ax.set_title("Time on treatment")
    ax.set_subtitle("arrows: still on treatment")
    ax.set_xlabel("months")
    fig.attach(ax)
    fig.savefig("swimmer_patients.svg")
    fig.savefig("swimmer_patients.png")
    print("swimmer_patients")

def fig_facets() throws IoError, ValueError:
    """Growth against dose, one panel per cell line (ggplot2's
    facet_wrap), as SVG, PNG and PDF.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_FACET)
    var lines = ["A375", "HCT116", "HT29", "MCF7", "PC3"]
    var half = [0.05, 0.4, 8.0, 1.2, 40.0]
    var dose: list[float] = []
    var viability: list[float] = []
    var cell: list[str] = []
    var drug: list[str] = []
    for i in range(5):
        for k in range(9):
            for d in range(2):
                var x = 0.001 * 4.0 ** float(k)
                var ec = half[i]
                if d == 1:
                    ec = ec * 6.0
                dose.append(x)
                viability.append(100.0 / (1.0 + x / ec) + 5.0 * rng.normal())
                cell.append(lines[i])
                drug.append(["erlotinib", "gefitinib"][d])
    var fig = Figure(1000, 650)
    var panels = fig.facet(cell, cols = 3)
    for var ax in move panels:
        ax.axhline(50.0)
        ax.scatter(
            [dose[i] for i in ax.rows],
            [viability[i] for i in ax.rows],
            color_by = [drug[i] for i in ax.rows],
            size = 3.5,
            label = "drug",
        )
        fig.attach(ax)
    fig.axes[0].set_scale(x = "log")
    fig.axes[0].set_xticks([0.001, 0.1, 10.0], ["1 nM", "100 nM", "10 µM"])
    fig.axes[0].set_title("Dose response by cell line")
    fig.axes[0].set_xlabel("dose")
    fig.axes[0].set_ylabel("viability (%)")
    fig.savefig("facet_dose.svg")
    fig.savefig("facet_dose.png")
    fig.savefig("facet_dose.pdf")
    print("facet_dose")

def fig_facets_free() throws IoError, ValueError:
    """Distributions of different ranges, one panel each (facet_wrap with
    scales = "free").

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_FACET_HIST)
    var names = ["genes detected", "UMI count", "mitochondrial %", "doublet score"]
    var mean = [2400.0, 9000.0, 6.0, 0.12]
    var sd = [500.0, 2200.0, 1.6, 0.03]
    var what: list[str] = []
    var value: list[float] = []
    for i in range(600):
        for k in range(4):
            what.append(names[k])
            value.append(mean[k] + sd[k] * rng.normal())
    var fig = Figure(900, 600)
    fig.set_theme("grey")
    var panels = fig.facet(what, scales = "free")
    for var ax in move panels:
        ax.hist([value[i] for i in ax.rows], bins = 24, color = 0x4C72B0)
        fig.attach(ax)
    fig.axes[0].set_title("Cell quality metrics")
    fig.axes[0].set_ylabel("cells")
    fig.savefig("facet_free.svg")
    fig.savefig("facet_free.png")
    print("facet_free")

def fig_annotated() throws IoError, ValueError:
    """An annotated temperature curve: a shaded period, a text, arrows,
    named ticks.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var rng = Rng(SEED_ANNOT)
    var hours: list[float] = []
    var temp: list[float] = []
    var peak = 0.0
    var peak_at = 0.0
    for i in range(145):
        var h = float(i) * 0.5
        var t = 36.8 + 0.12 * rng.normal()
        if h > 10.0 and h < 24.0:
            t = t + 2.6 * (h - 10.0) / 14.0
        elif h >= 24.0:
            t = t + 2.6 * 2.0 ** (-(h - 24.0) / 9.0)
        if t > peak:
            peak = t
            peak_at = h
        hours.append(h)
        temp.append(t)
    var fig = Figure(1000, 560)
    var ax = fig.add_axes()
    ax.axvspan(24.0, 48.0, color = 0x4C9A6A, alpha = 0.15)
    ax.axhline(38.0, color = 0xC0392B)
    ax.line(hours, temp, color = 0x1F4E79, width = 1.8)
    ax.text(36.0, 40.0, "antibiotic", color = 0x2F6B48, bold = true)
    ax.text(72.0, 38.05, "fever", color = 0xC0392B, ha = "right", va = "bottom")
    ax.annotate(f"peak {peak:.1f} °C", (peak_at, peak), (12.0, 39.6))
    ax.arrow(10.0, 38.2, 10.0, 37.2, color = 0x7F7F7F)
    ax.text(10.0, 38.25, "admission", color = 0x595959, va = "bottom")
    ax.set_xticks([0.0, 24.0, 48.0, 72.0], ["day 0", "day 1", "day 2", "day 3"])
    ax.set_yticks([36.0, 37.0, 38.0, 39.0, 40.0])
    ax.set_ylim(36.0, 40.4)
    ax.set_title("Body temperature")
    ax.set_ylabel("°C")
    fig.attach(ax)
    fig.savefig("annotated_fever.svg")
    fig.savefig("annotated_fever.png")
    print("annotated_fever")

def fig_ticks() throws IoError, ValueError:
    """Long category names at an angle.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var sets = [
        "oxidative phosphorylation",
        "interferon gamma response",
        "epithelial-mesenchymal transition",
        "DNA repair",
        "fatty acid metabolism",
        "TNF-alpha signaling via NF-kB",
        "apoptosis",
    ]
    var fig = Figure(800, 620)
    var ax = fig.add_axes()
    ax.bar(sets, [2.6, 2.3, 1.9, 1.2, -0.9, -1.6, -2.1], directions(7, 4), label = "direction")
    ax.set_xtick_angle(60.0)
    ax.set_yticks([-2.0, -1.0, 0.0, 1.0, 2.0])
    ax.set_title("Enriched gene sets")
    ax.set_ylabel("normalized enrichment score")
    fig.attach(ax)
    fig.savefig("tick_angle.svg")
    fig.savefig("tick_angle.png")
    print("tick_angle")

def directions(n: int, up: int) -> list[str]:
    """The direction of each gene set.

    n: how many there are.
    up: how many are enriched, the first ones.
    returns: "up" or "down" each.
    """
    var out: list[str] = []
    for i in range(n):
        out.append("up" if i < up else "down")
    return out

def fig_markers() throws IoError, ValueError:
    """The scatter's markers, and shapes that follow the groups: with the
    colors, then on their own variable.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    var fig = Figure(1300, 430)
    var grid = fig.subplots(1, 3)
    var names = [
        "circle",
        "triangle",
        "square",
        "diamond",
        "triangle_down",
        "plus",
        "cross",
        "open_circle",
        "open_triangle",
        "open_square",
        "open_diamond",
        "open_triangle_down",
    ]
    for i in range(12):
        x = float(i / 7) * 1.1
        y = -float(i % 7)
        grid[0][0].scatter([x], [y], color = 0x1F4E79, size = 7.0, marker = names[i])
        grid[0][0].text(x + 0.12, y, names[i], ha = "left")
    grid[0][0].set_xlim(-0.2, 2.2)
    grid[0][0].set_xticks([])
    grid[0][0].set_yticks([])
    grid[0][0].set_title("marker")
    grid[0][0].show_legend("none")
    var rng = Rng(SEED_MARK)
    var species = ["Adelie", "Chinstrap", "Gentoo"]
    var bill = [38.8, 48.8, 47.5]
    var depth = [18.3, 18.4, 15.0]
    var xs: list[float] = []
    var ys: list[float] = []
    var sp: list[str] = []
    var sex: list[str] = []
    for i in range(105):
        k = i % 3
        male = i % 2 == 0
        shift = 1.2 if male else -1.2
        xs.append(bill[k] + shift + 1.9 * rng.normal())
        ys.append(depth[k] + 0.5 * shift + 0.7 * rng.normal())
        sp.append(species[k])
        sex.append("male" if male else "female")
    grid[0][1].scatter(xs, ys, color_by = sp, shape_by = sp, size = 3.5, label = "species")
    grid[0][1].set_title("one legend")
    grid[0][2].scatter(
        xs,
        ys,
        color_by = sp,
        shape_by = sex,
        markers = ["open_circle", "triangle"],
        size = 3.5,
        label = "species",
        shape_label = "sex",
    )
    grid[0][2].set_title("two variables")
    for c in range(1, 3):
        grid[0][c].set_xlabel("bill length (mm)")
        grid[0][c].set_ylabel("bill depth (mm)")
    for row in move grid:
        for a in move row:
            fig.attach(a)
    fig.savefig("scatter_markers.svg")
    fig.savefig("scatter_markers.png")
    print("scatter_markers")

def main() throws IoError, ValueError:
    """Generate every gallery figure.

    throws IoError: write failed.
    throws ValueError: bad input.
    """
    fig_overview()
    fig_line()
    fig_scatter()
    fig_scatter_loglog()
    fig_hist()
    fig_ma()
    fig_volcano()
    fig_heat()
    fig_radar()
    fig_km()
    fig_bars()
    fig_composition()
    fig_box()
    fig_violin()
    fig_density()
    fig_ridges()
    fig_reg()
    fig_roc()
    fig_forest()
    fig_gwas()
    fig_dot()
    fig_clustermap()
    fig_pcoa()
    fig_alluvial()
    fig_hexbin()
    fig_timecourse()
    fig_waterfall()
    fig_tree()
    fig_upset()
    fig_venn()
    fig_swimmer()
    fig_facets()
    fig_facets_free()
    fig_annotated()
    fig_ticks()
    fig_markers()
    print("gallery done")
