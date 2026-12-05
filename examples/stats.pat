"""std.stats: the reference cases.

Each line is `label value`; tools/stats_refs.R computes the same cases
in R (base stats, vegan, GUniFrac) into tests/stats_expected.txt, and
the stats test compares the two (to 1e-9 relative, looser where R's
own root finder stops early). Values print with 12 significant digits,
the same in every mode.
"""

from std.stats import (
    TestResult,
    t_test,
    wilcoxon_test,
    kruskal_test,
    anova_oneway,
    fisher_test,
    chisq_test,
    chisq_gof,
    binom_test,
    cor_test,
    ks_test,
    p_adjust,
    permanova,
    mean,
    variance,
    sd,
    median,
    quantile,
    iqr,
    mad,
    cor,
    pnorm,
    qnorm,
    pt,
    qt,
    pchisq,
    qchisq,
    pf,
    qf,
    pbeta,
    qbeta,
    pgamma,
    dbinom,
    pbinom,
    dpois,
    ppois,
    dhyper,
    phyper,
    clr,
    alr,
    ilr,
    closure,
    distance,
    dist_matrix,
    unifrac,
    newick,
    observed,
    shannon,
    simpson,
    inv_simpson,
    chao1,
    pielou,
    pcoa,
    hclust,
    cutree,
    bw_nrd0,
    bw_nrd,
    kde,
    rarefy,
)

def num(x: float) -> str:
    """A float in scientific notation, 12 significant digits (NaN, Inf
    and -Inf as R prints them).

    x: the value.
    returns: the text.
    """
    if isnan(x):
        return "NaN"
    if isinf(x):
        if x > 0.0:
            return "Inf"
        return "-Inf"
    if x == 0.0:
        return "0"
    var neg = x < 0.0
    var a = x
    if neg:
        a = -x
    var e = int(floor(log10(a)))
    var m = a / (10.0 ** float(e))
    var digits = int(floor(m * 1e11 + 0.5))
    if digits >= 1000000000000:
        digits = digits / 10
        e = e + 1
    var ds = str(digits)
    var s = ds.slice(0, 1) + "." + ds.slice(1, ds.len()) + "e" + str(e)
    if neg:
        return "-" + s
    return s

def show(label: str, x: float):
    """Print one labeled value.

    label: the label.
    x: the value.
    """
    print(label, num(x))

def show_test(label: str, r: TestResult):
    """Print a test's statistic, p, df, estimate and interval.

    label: the case's label.
    r: the result.
    """
    show(label + ".statistic", r.statistic)
    show(label + ".p", r.p)
    if not isnan(r.df):
        show(label + ".df", r.df)
    if not isnan(r.df2):
        show(label + ".df2", r.df2)
    if not isnan(r.estimate):
        show(label + ".estimate", r.estimate)
    if not isnan(r.lo):
        show(label + ".lo", r.lo)
        show(label + ".hi", r.hi)

def main() throws ValueError:
    """Print every reference case.

    throws ValueError: a bad case.
    """
    var x = [5.1, 4.9, 6.2, 5.8, 6.0, 5.5, 5.3, 6.4, 5.9, 5.7]
    var y = [6.3, 6.8, 5.9, 7.1, 6.6, 6.9, 7.4, 6.1, 6.7, 7.0, 6.5]
    var z = [4.2, 5.0, 4.8, 5.6, 4.4, 5.2]
    var b2 = [5.4, 5.0, 6.1, 6.3, 6.2, 5.6, 5.95, 6.5, 6.45, 5.85]
    var xt = [1.0, 2.0, 2.0, 3.0, 4.0, 4.0, 4.0, 5.0, 6.0, 7.0]
    var yt = [3.0, 4.0, 4.0, 5.0, 6.0, 6.0, 7.0, 8.0, 8.0, 9.0, 9.0]
    var la: list[float] = []
    for i in range(1, 61):
        la.append(float((i * 37) % 101) / 10.0)
    var lb: list[float] = []
    for i in range(1, 56):
        lb.append(float((i * 53) % 103) / 10.0 + 0.05)
    # distributions
    show("pnorm.a", pnorm(-3.2))
    show("pnorm.b", pnorm(8.0, lower = false))
    show("qnorm.a", qnorm(0.975))
    show("qnorm.b", qnorm(1e-10))
    show("pt", pt(2.1, 7.0))
    show("qt", qt(0.995, 4.5))
    show("pchisq", pchisq(30.0, 10.0, lower = false))
    show("qchisq", qchisq(0.95, 3.0))
    show("pf", pf(3.2, 4.0, 20.0, lower = false))
    show("qf", qf(0.99, 2.0, 9.0))
    show("pbeta", pbeta(0.3, 2.5, 4.0))
    show("qbeta", qbeta(0.1, 2.0, 3.0))
    show("pgamma", pgamma(2.5, 3.0, 1.5))
    show("dbinom", dbinom(3, 10, 0.3))
    show("pbinom", pbinom(3, 10, 0.3))
    show("dpois", dpois(4, 2.5))
    show("ppois", ppois(4, 2.5))
    show("dhyper", dhyper(3, 10, 7, 8))
    show("phyper", phyper(3, 10, 7, 8))
    # descriptive
    show("mean", mean(x))
    show("var", variance(x))
    show("sd", sd(x))
    show("median", median(y))
    for k in range(1, 10):
        show("quantile.type" + str(k), quantile(x, 0.3, kind = k))
    show("iqr", iqr(y))
    show("mad", mad(y))
    show("cor.pearson", cor(x, b2))
    show("cor.spearman", cor(x, b2, method = "spearman"))
    show("cor.kendall", cor(xt, xt.clone(), method = "kendall"))
    # t tests
    show_test("t.welch", t_test(x, y))
    show_test("t.student", t_test(x, y, var_equal = true))
    show_test("t.one", t_test(x, mu = 5.0))
    show_test("t.paired", t_test(x, b2, paired = true))
    show_test("t.less", t_test(x, y, alternative = "less"))
    # Wilcoxon
    show_test("w.exact", wilcoxon_test(x, y))
    show_test("w.ties", wilcoxon_test(xt, yt))
    show_test("w.large", wilcoxon_test(la, lb))
    show_test("w.greater", wilcoxon_test(y, x, alternative = "greater"))
    show_test("v.exact", wilcoxon_test(z, mu = 4.85))
    show_test("v.paired", wilcoxon_test(x, b2, paired = true))
    show_test("v.large", wilcoxon_test(la, mu = 5.0))
    # rank and variance analyses
    var vals: list[float] = []
    var grp: list[str] = []
    for v in x:
        vals.append(v)
        grp.append("x")
    for v in y:
        vals.append(v)
        grp.append("y")
    for v in z:
        vals.append(v)
        grp.append("z")
    show_test("kruskal", kruskal_test(vals, grp))
    show_test("anova", anova_oneway(vals, grp))
    show_test("anova.welch", anova_oneway(vals, grp, var_equal = false))
    # contingency tables
    show_test("fisher", fisher_test([[12, 5], [3, 10]]))
    show_test("fisher.less", fisher_test([[12, 5], [3, 10]], alternative = "less"))
    show_test("fisher.rxc", fisher_test([[3, 1, 2], [1, 4, 0], [2, 2, 5]]))
    show_test("chisq.yates", chisq_test([[12, 5], [3, 10]]))
    show_test("chisq.2x3", chisq_test([[20, 15, 25], [30, 10, 20]]))
    show_test("chisq.gof", chisq_gof([18, 22, 30, 30]))
    show_test("binom", binom_test(7, 20))
    # correlation tests
    show_test("cor.test.pearson", cor_test(x, b2))
    show_test("cor.test.spearman", cor_test(x, b2, method = "spearman"))
    show_test("cor.test.kendall", cor_test(xt, b2, method = "kendall"))
    # Kolmogorov-Smirnov
    show_test("ks", ks_test(x, y))
    show_test("ks.ties", ks_test(xt, yt))
    show_test("ks.greater", ks_test(x, y, alternative = "greater"))
    # multiple testing
    var ps = [0.01, 0.02, 0.03, 0.04, 0.05, 0.2, 0.5, 0.001]
    for m in ["BH", "BY", "bonferroni", "holm", "hochberg"]:
        var adj = p_adjust(ps, method = m)
        for i in range(adj.len()):
            show("p_adjust." + m + "." + str(i + 1), adj[i])
    # compositional data
    var comp = [10.0, 0.0, 5.0, 85.0]
    var c = clr(comp)
    for i in range(c.len()):
        show("clr." + str(i + 1), c[i])
    var l = ilr(comp)
    for i in range(l.len()):
        show("ilr." + str(i + 1), l[i])
    var al = alr(comp, 3)
    for i in range(al.len()):
        show("alr." + str(i + 1), al[i])
    # distances
    var r1 = [10.0, 0.0, 5.0, 85.0, 3.0]
    var r2 = [4.0, 6.0, 0.0, 70.0, 20.0]
    for m in [
        "euclidean",
        "manhattan",
        "chebyshev",
        "cosine",
        "bray_curtis",
        "jaccard",
        "ruzicka",
        "canberra",
        "hellinger",
        "chord",
        "jensen_shannon",
        "aitchison",
    ]:
        show("dist." + m, distance(r1, r2, m))
    show("dist.minkowski3", distance(r1, r2, "minkowski", p = 3.0))
    var t = newick("((A:1,B:2):1,(C:1.5,D:0.5):0.5);")
    var tips = ["A", "B", "C", "D"]
    var ua = [3.0, 0.0, 2.0, 1.0]
    var ub = [0.0, 4.0, 1.0, 0.0]
    show("unifrac.unweighted", unifrac(ua, ub, t, tips))
    show("unifrac.weighted", unifrac(ua, ub, t, tips, weighted = true))
    # diversity
    var row = [10.0, 1.0, 1.0, 2.0, 5.0, 0.0, 2.0, 1.0]
    show("observed", observed(row))
    show("shannon", shannon(row))
    show("simpson", simpson(row))
    show("invsimpson", inv_simpson(row))
    show("chao1", chao1(row))
    show("pielou", pielou(row))
    # ordination and clustering on six samples
    var samples = [
        [10.0, 0.0, 5.0, 85.0, 3.0],
        [4.0, 6.0, 0.0, 70.0, 20.0],
        [12.0, 1.0, 7.0, 60.0, 2.0],
        [0.0, 9.0, 1.0, 40.0, 30.0],
        [8.0, 2.0, 4.0, 90.0, 6.0],
        [1.0, 8.0, 0.0, 50.0, 25.0],
    ]
    var bc = dist_matrix(samples, "bray_curtis")
    var pc = pcoa(bc, k = 2)
    for i in range(pc.eigenvalues.len()):
        # a zero eigenvalue comes out as round-off, which differs between
        # LAPACK and the fallback loops: print it as 0
        var ev = pc.eigenvalues[i]
        show("pcoa.eig." + str(i + 1), ev if abs(ev) > 1e-12 else 0.0)
    show("pcoa.pct.1", pc.var_pct[0])
    show("pcoa.pct.2", pc.var_pct[1])
    var eu = dist_matrix(samples, "euclidean")
    for m in ["average", "complete", "single", "ward.D2"]:
        var h = hclust(eu, method = m)
        var hs: list[float] = []
        for k in range(h.n - 1):
            hs.append(h.merges[3 * k + 2])
        hs.sort()
        for k in range(hs.len()):
            show("hclust." + m + "." + str(k + 1), hs[k])
        var g = cutree(h, 2)
        for k in range(g.len()):
            show("cutree." + m + "." + str(k + 1), float(g[k]))
    var groups = ["a", "b", "a", "b", "a", "b"]
    var pm = permanova(bc, groups, permutations = 999)
    show("permanova.F", pm.statistic)
    show("permanova.R2", pm.estimate)
    show("permanova.p.approx", pm.p)
    # kernel density
    show("bw.nrd0", bw_nrd0(y))
    show("bw.nrd", bw_nrd(y))
    var d = kde(y, [6.0, 6.5, 7.0])
    for i in range(d.len()):
        show("kde." + str(i + 1), d[i])
    var rr = rarefy([10, 0, 5, 85, 3], 50)
    var tot = 0
    for v in rr:
        tot = tot + v
    print("rarefy.total", tot)
