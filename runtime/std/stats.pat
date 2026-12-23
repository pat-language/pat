# names: TestResult t_test wilcoxon_test kruskal_test fisher_test chisq_test chisq_gof binom_test cor_test ks_test anova_oneway p_adjust permanova mean variance sd median quantile iqr mad rank cor dnorm pnorm qnorm pt qt pchisq qchisq pf qf pbeta qbeta pgamma dbinom pbinom dpois ppois dhyper phyper closure clr alr ilr rarefy distance dist_matrix unifrac observed shannon simpson inv_simpson chao1 pielou pcoa PCoA hclust Hclust cutree kde bw_nrd0 bw_nrd PhyloTree newick
# calls: array
"""std.stats: statistics, compositional transforms, distances.

Each function computes what its reference implementation computes (R
first, then scipy / vegan / GUniFrac), named in its docstring; the
recorded reference cases are tests/stats_expected.txt (made by
tools/stats_refs.R) and examples/stats.pat prints them in every mode.
Values come in as lists (`list[float]` values, `list[str]` groups,
`list[list[float]]` rows of samples x features); std.dataframe's
columns hand theirs over with `floats()` / `texts()`. Pure pat: the same
digits in the interpreter and every compiled mode.

Tests return a `TestResult`; `alternative` is "two-sided" (the
default), "less" or "greater", the first sample relative to the
second, as R.
"""

# ---------------------------------------------------------------- helpers

def __s_abs(x: float) -> float:
    """|x|.

    x: the value.
    returns: its absolute value.
    """
    if x < 0.0:
        return -x
    return x

def __s_min(a: float, b: float) -> float:
    """The smaller of two floats.

    a, b: the floats.
    returns: the smaller.
    """
    if a < b:
        return a
    return b

def __s_max(a: float, b: float) -> float:
    """The larger of two floats.

    a, b: the floats.
    returns: the larger.
    """
    if a > b:
        return a
    return b

def __s_sorted(xs: list[float]) -> list[float]:
    """A sorted copy.

    xs: the values.
    returns: them, ascending.
    """
    var s = xs.clone()
    s.sort()
    return s

def __s_order(xs: list[float]) -> list[int]:
    """The indices that sort the values (stable merge sort).

    xs: the values.
    returns: the permutation, ascending.
    """
    var n = xs.len()
    var idx: list[int] = []
    var aux: list[int] = []
    for i in range(n):
        idx.append(i)
        aux.append(0)
    var w = 1
    while w < n:
        var i = 0
        while i < n:
            var mid = i + w
            if mid > n:
                mid = n
            var hi = i + 2 * w
            if hi > n:
                hi = n
            var a = i
            var b = mid
            var k = i
            while a < mid and b < hi:
                if xs[idx[b]] < xs[idx[a]]:
                    aux[k] = idx[b]
                    b = b + 1
                else:
                    aux[k] = idx[a]
                    a = a + 1
                k = k + 1
            while a < mid:
                aux[k] = idx[a]
                a = a + 1
                k = k + 1
            while b < hi:
                aux[k] = idx[b]
                b = b + 1
                k = k + 1
            i = i + 2 * w
        var t = idx
        idx = aux
        aux = t
        w = w * 2
    return idx.clone()

def __s_levels(groups: list[str]) -> list[str]:
    """The distinct groups in first-seen order.

    groups: the labels.
    returns: the levels.
    """
    var seen: set[str] = set()
    var out: list[str] = []
    for g in groups:
        if not seen.contains(g):
            seen.add(g)
            out.append(g)
    return out

def __s_split(values: list[float], groups: list[str], levels: list[str]) -> list[list[float]]:
    """The values of each level.

    values: the values.
    groups: each value's group.
    levels: the levels.
    returns: per level its values, in order.
    """
    var idx: dict[str, int] = {}
    var out: list[list[float]] = []
    for k in range(levels.len()):
        idx[levels[k]] = k
        out.append([])
    for i in range(values.len()):
        out[idx[groups[i]]].append(values[i])
    return out

# ---------------------------------------------------------------- special functions

def __s_lgamma(x: float) -> float:
    """log Gamma(x) (Lanczos, g = 7, 9 terms; relative error ~1e-15).

    x: the argument (> 0).
    returns: ln Gamma(x).
    """
    var c = [
        0.99999999999980993,
        676.5203681218851,
        -1259.1392167224028,
        771.32342877765313,
        -176.61502916214059,
        12.507343278686905,
        -0.13857109526572012,
        9.9843695780195716e-6,
        1.5056327351493116e-7,
    ]
    if x < 0.5:
        return log(pi / __s_abs(sin(pi * x))) - __s_lgamma(1.0 - x)
    var xx = x - 1.0
    var a = c[0]
    var t = xx + 7.5
    for i in range(1, 9):
        a = a + c[i] / (xx + float(i))
    return 0.5 * log(2.0 * pi) + (xx + 0.5) * log(t) - t + log(a)

def __s_lchoose(n: float, k: float) -> float:
    """log of the binomial coefficient.

    n, k: the arguments.
    returns: ln C(n, k).
    """
    return __s_lgamma(n + 1.0) - __s_lgamma(k + 1.0) - __s_lgamma(n - k + 1.0)

def __s_gamma_p(a: float, x: float) -> float:
    """The regularized lower incomplete gamma P(a, x).

    a: the shape (> 0).
    x: the argument (>= 0).
    returns: P(a, x).
    """
    if x <= 0.0:
        return 0.0
    if x < a + 1.0:
        return __s_gser(a, x)
    return 1.0 - __s_gcf(a, x)

def __s_gamma_q(a: float, x: float) -> float:
    """The regularized upper incomplete gamma Q(a, x) = 1 - P(a, x),
    computed directly in the upper tail (no cancellation).

    a: the shape (> 0).
    x: the argument (>= 0).
    returns: Q(a, x).
    """
    if x <= 0.0:
        return 1.0
    if x < a + 1.0:
        return 1.0 - __s_gser(a, x)
    return __s_gcf(a, x)

def __s_gser(a: float, x: float) -> float:
    """P(a, x) by its series.

    a: the shape.
    x: the argument.
    returns: P(a, x).
    """
    var ap = a
    var sum = 1.0 / a
    var d = sum
    for i in range(10000):
        ap = ap + 1.0
        d = d * x / ap
        sum = sum + d
        if __s_abs(d) < __s_abs(sum) * 1e-16:
            break
    return sum * exp(-x + a * log(x) - __s_lgamma(a))

def __s_gcf(a: float, x: float) -> float:
    """Q(a, x) by its continued fraction (Lentz).

    a: the shape.
    x: the argument.
    returns: Q(a, x).
    """
    var b = x + 1.0 - a
    var c = 1e300
    var d = 1.0 / b
    var h = d
    for i in range(1, 10000):
        var an = -float(i) * (float(i) - a)
        b = b + 2.0
        d = an * d + b
        if __s_abs(d) < 1e-300:
            d = 1e-300
        c = b + an / c
        if __s_abs(c) < 1e-300:
            c = 1e-300
        d = 1.0 / d
        var dl = d * c
        h = h * dl
        if __s_abs(dl - 1.0) < 1e-16:
            break
    return exp(-x + a * log(x) - __s_lgamma(a)) * h

def __s_betacf(a: float, b: float, x: float) -> float:
    """The continued fraction of the incomplete beta (Lentz).

    a, b: the shapes.
    x: the argument.
    returns: the fraction.
    """
    var qab = a + b
    var qap = a + 1.0
    var qam = a - 1.0
    var c = 1.0
    var d = 1.0 - qab * x / qap
    if __s_abs(d) < 1e-300:
        d = 1e-300
    d = 1.0 / d
    var h = d
    for m in range(1, 10000):
        var fm = float(m)
        var m2 = 2.0 * fm
        var aa = fm * (b - fm) * x / ((qam + m2) * (a + m2))
        d = 1.0 + aa * d
        if __s_abs(d) < 1e-300:
            d = 1e-300
        c = 1.0 + aa / c
        if __s_abs(c) < 1e-300:
            c = 1e-300
        d = 1.0 / d
        h = h * d * c
        aa = -(a + fm) * (qab + fm) * x / ((a + m2) * (qap + m2))
        d = 1.0 + aa * d
        if __s_abs(d) < 1e-300:
            d = 1e-300
        c = 1.0 + aa / c
        if __s_abs(c) < 1e-300:
            c = 1e-300
        d = 1.0 / d
        var dl = d * c
        h = h * dl
        if __s_abs(dl - 1.0) < 1e-16:
            break
    return h

def __s_ibeta(a: float, b: float, x: float, lower: bool) -> float:
    """The regularized incomplete beta I_x(a, b), or its complement,
    each computed on the side that keeps its precision.

    a, b: the shapes.
    x: the argument, in [0, 1].
    lower: I_x(a, b) (else 1 - I_x(a, b)).
    returns: the probability.
    """
    if x <= 0.0:
        if lower:
            return 0.0
        return 1.0
    if x >= 1.0:
        if lower:
            return 1.0
        return 0.0
    var lbt = __s_lgamma(a + b) - __s_lgamma(a) - __s_lgamma(b) + a * log(x) + b * log(1.0 - x)
    if x < (a + 1.0) / (a + b + 2.0):
        var v = exp(lbt) * __s_betacf(a, b, x) / a
        if lower:
            return v
        return 1.0 - v
    var w = exp(lbt) * __s_betacf(b, a, 1.0 - x) / b
    if lower:
        return 1.0 - w
    return w

def __s_cdf(x: float, kind: int, a: float, b: float) -> float:
    """One of the distribution functions __s_invert inverts.

    x: the quantile.
    kind: 0 t (a = df), 1 chi-square (a = df), 2 F (a, b = dfs), 3 beta
        (a, b shapes), 4 gamma (a shape, b rate).
    a, b: the parameters.
    returns: F(x).
    """
    if kind == 0:
        return pt(x, a)
    if kind == 1:
        return pchisq(x, a)
    if kind == 2:
        return pf(x, a, b)
    if kind == 3:
        return pbeta(x, a, b)
    return pgamma(x, a, b)

def __s_invert(p: float, lo: float, hi: float, kind: int, a: float, b: float) -> float:
    """Invert a distribution function: the bracket [lo, hi] is narrowed by
    doubling from 1 (above lo) until it holds the quantile, then Brent's
    method (R's zeroin) runs to the last bit of a float.

    p: the probability.
    lo, hi: a bracket of the quantile.
    kind: 0 t (a = df), 1 chi-square (a = df), 2 F (a, b = dfs), 3 beta
        (a, b shapes), 4 gamma (a shape, b rate).
    a, b: the parameters.
    returns: x with F(x) = p.
    """
    var xa = lo
    var xb = hi
    var fa = __s_cdf(xa, kind, a, b) - p
    var fb = 0.0
    var step = 1.0
    var found = false
    while lo + step < hi:
        var f = __s_cdf(lo + step, kind, a, b) - p
        if f >= 0.0:
            xb = lo + step
            fb = f
            found = true
            break
        xa = lo + step
        fa = f
        step = step * 2.0
    if not found:
        fb = __s_cdf(xb, kind, a, b) - p
    if fa >= 0.0:
        return xa
    if fb <= 0.0:
        return xb
    # Brent's zeroin on [xa, xb], fa < 0 < fb
    var xc = xa
    var fc = fa
    var d = xb - xa
    var e = d
    for it in range(200):
        if (fb > 0.0) == (fc > 0.0):
            xc = xa
            fc = fa
            d = xb - xa
            e = d
        if __s_abs(fc) < __s_abs(fb):
            xa = xb
            xb = xc
            xc = xa
            fa = fb
            fb = fc
            fc = fa
        var tol = 2.0 * 2.220446049250313e-16 * __s_abs(xb) + 1e-300
        var m = 0.5 * (xc - xb)
        if __s_abs(m) <= tol or fb == 0.0:
            return xb
        if __s_abs(e) >= tol and __s_abs(fa) > __s_abs(fb):
            var sv = fb / fa
            var pp = 0.0
            var q = 0.0
            if xa == xc:
                pp = 2.0 * m * sv
                q = 1.0 - sv
            else:
                var qq = fa / fc
                var r = fb / fc
                pp = sv * (2.0 * m * qq * (qq - r) - (xb - xa) * (r - 1.0))
                q = (qq - 1.0) * (r - 1.0) * (sv - 1.0)
            if pp > 0.0:
                q = -q
            else:
                pp = -pp
            if 2.0 * pp < 3.0 * m * q - __s_abs(tol * q) and pp < __s_abs(0.5 * e * q):
                e = d
                d = pp / q
            else:
                d = m
                e = m
        else:
            d = m
            e = m
        xa = xb
        fa = fb
        if __s_abs(d) > tol:
            xb = xb + d
        elif m > 0.0:
            xb = xb + tol
        else:
            xb = xb - tol
        fb = __s_cdf(xb, kind, a, b) - p
    return xb

# ---------------------------------------------------------------- distributions

def dnorm(x: float, mean: float = 0.0, sd: float = 1.0) -> float:
    """The normal density (R's dnorm).

    x: the value.
    mean: the mean.
    sd: the standard deviation.
    returns: the density.
    """
    var z = (x - mean) / sd
    return exp(-0.5 * z * z) / (sd * sqrt(2.0 * pi))

def pnorm(x: float, mean: float = 0.0, sd: float = 1.0, lower: bool = true) -> float:
    """The normal distribution function (R's pnorm), each tail computed
    directly (Q(1/2, z^2/2) / 2: no cancellation far out).

    x: the quantile.
    mean: the mean.
    sd: the standard deviation.
    lower: P(X <= x) (else P(X > x)).
    returns: the probability.
    """
    var z = (x - mean) / sd
    var tail = 0.5 * __s_gamma_q(0.5, z * z / 2.0)
    var below = z < 0.0
    if below == lower:
        return tail
    return 1.0 - tail

def qnorm(p: float, mean: float = 0.0, sd: float = 1.0) -> float:
    """The normal quantile (R's qnorm): Acklam's approximation refined
    by a Halley step.

    p: the probability, in (0, 1).
    mean: the mean.
    sd: the standard deviation.
    returns: x with P(X <= x) = p.
    """
    if p <= 0.0:
        return -inf
    if p >= 1.0:
        return inf
    var a = [
        -39.69683028665376,
        220.9460984245205,
        -275.9285104469687,
        138.357751867269,
        -30.66479806614716,
        2.506628277459239,
    ]
    var b = [
        -54.47609879822406,
        161.5858368580409,
        -155.6989798598866,
        66.80131188771972,
        -13.28068155288572,
    ]
    var c = [
        -0.007784894002430293,
        -0.3223964580411365,
        -2.400758277161838,
        -2.549732539343734,
        4.374664141464968,
        2.938163982698783,
    ]
    var d = [0.007784695709041462, 0.3224671290700398, 2.445134137142996, 3.754408661907416]
    var x = 0.0
    if p < 0.02425:
        var q = sqrt(-2.0 * log(p))
        x = (
            (((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q + c[5])
            / ((((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q + 1.0)
        )
    elif p <= 1.0 - 0.02425:
        var q = p - 0.5
        var r = q * q
        x = (
            (((((a[0] * r + a[1]) * r + a[2]) * r + a[3]) * r + a[4]) * r + a[5])
            * q
            / (((((b[0] * r + b[1]) * r + b[2]) * r + b[3]) * r + b[4]) * r + 1.0)
        )
    else:
        var q = sqrt(-2.0 * log(1.0 - p))
        x = (
            -(((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q + c[5])
            / ((((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q + 1.0)
        )
    # one Halley step on the tail that holds p
    var e = pnorm(x) - p
    if p >= 0.5:
        # pnorm(x) - p = (1 - p) - Q(x), with no cancellation
        e = (1.0 - p) - pnorm(x, lower = false)
    var u = 0.0
    if x * x / 2.0 < 700.0:
        u = e * sqrt(2.0 * pi) * exp(x * x / 2.0)
    elif e != 0.0:
        # exp(x^2 / 2) nears overflow from p = 1e-306 down (inf below
        # p = 1e-310): through the logarithm
        u = sqrt(2.0 * pi) * exp(log(fabs(e)) + x * x / 2.0)
        if e < 0.0:
            u = -u
    x = x - u / (1.0 + x * u / 2.0)
    return mean + sd * x

def pt(t: float, df: float, lower: bool = true) -> float:
    """Student's t distribution function (R's pt).

    t: the quantile.
    df: the degrees of freedom.
    lower: P(T <= t) (else P(T > t)).
    returns: the probability.
    """
    var tail = 0.5 * __s_ibeta(df / 2.0, 0.5, df / (df + t * t), true)
    var below = t < 0.0
    if below == lower:
        return tail
    return 1.0 - tail

def qt(p: float, df: float) -> float:
    """Student's t quantile (R's qt).

    p: the probability.
    df: the degrees of freedom.
    returns: t with P(T <= t) = p.
    """
    if p == 0.5:
        return 0.0
    if p < 0.5:
        return -qt(1.0 - p, df)
    return __s_invert(p, 0.0, 1e6, 0, df, 0.0)

def pchisq(x: float, df: float, lower: bool = true) -> float:
    """The chi-square distribution function (R's pchisq).

    x: the quantile.
    df: the degrees of freedom.
    lower: P(X <= x) (else P(X > x), computed directly).
    returns: the probability.
    """
    if lower:
        return __s_gamma_p(df / 2.0, x / 2.0)
    return __s_gamma_q(df / 2.0, x / 2.0)

def qchisq(p: float, df: float) -> float:
    """The chi-square quantile (R's qchisq).

    p: the probability.
    df: the degrees of freedom.
    returns: x with P(X <= x) = p.
    """
    return __s_invert(p, 0.0, df + 100.0 * sqrt(df) + 1000.0, 1, df, 0.0)

def pf(x: float, df1: float, df2: float, lower: bool = true) -> float:
    """The F distribution function (R's pf).

    x: the quantile.
    df1, df2: the degrees of freedom.
    lower: P(F <= x) (else P(F > x)).
    returns: the probability.
    """
    if x <= 0.0:
        if lower:
            return 0.0
        return 1.0
    return __s_ibeta(df1 / 2.0, df2 / 2.0, df1 * x / (df1 * x + df2), lower)

def qf(p: float, df1: float, df2: float) -> float:
    """The F quantile (R's qf).

    p: the probability.
    df1, df2: the degrees of freedom.
    returns: x with P(F <= x) = p.
    """
    return __s_invert(p, 0.0, 1e7, 2, df1, df2)

def pbeta(x: float, a: float, b: float, lower: bool = true) -> float:
    """The beta distribution function (R's pbeta).

    x: the quantile.
    a, b: the shapes.
    lower: P(X <= x) (else P(X > x)).
    returns: the probability.
    """
    return __s_ibeta(a, b, x, lower)

def qbeta(p: float, a: float, b: float) -> float:
    """The beta quantile (R's qbeta).

    p: the probability.
    a, b: the shapes.
    returns: x with P(X <= x) = p.
    """
    return __s_invert(p, 0.0, 1.0, 3, a, b)

def pgamma(x: float, shape: float, rate: float = 1.0, lower: bool = true) -> float:
    """The gamma distribution function (R's pgamma).

    x: the quantile.
    shape: the shape.
    rate: the rate.
    lower: P(X <= x) (else P(X > x)).
    returns: the probability.
    """
    if lower:
        return __s_gamma_p(shape, x * rate)
    return __s_gamma_q(shape, x * rate)

def dbinom(k: int, n: int, p: float) -> float:
    """The binomial probability (R's dbinom).

    k: the successes.
    n: the trials.
    p: the success probability.
    returns: P(X = k).
    """
    if k < 0 or k > n:
        return 0.0
    if p <= 0.0:
        if k == 0:
            return 1.0
        return 0.0
    if p >= 1.0:
        if k == n:
            return 1.0
        return 0.0
    return exp(__s_lchoose(float(n), float(k)) + float(k) * log(p) + float(n - k) * log(1.0 - p))

def pbinom(k: int, n: int, p: float, lower: bool = true) -> float:
    """The binomial distribution function (R's pbinom), by the
    incomplete beta.

    k: the successes.
    n: the trials.
    p: the success probability.
    lower: P(X <= k) (else P(X > k)).
    returns: the probability.
    """
    if k < 0:
        if lower:
            return 0.0
        return 1.0
    if k >= n:
        if lower:
            return 1.0
        return 0.0
    return __s_ibeta(float(n - k), float(k + 1), 1.0 - p, lower)

def dpois(k: int, lam: float) -> float:
    """The Poisson probability (R's dpois).

    k: the count.
    lam: the mean.
    returns: P(X = k).
    """
    if k < 0:
        return 0.0
    if lam <= 0.0:
        if k == 0:
            return 1.0
        return 0.0
    return exp(float(k) * log(lam) - lam - __s_lgamma(float(k) + 1.0))

def ppois(k: int, lam: float, lower: bool = true) -> float:
    """The Poisson distribution function (R's ppois).

    k: the count.
    lam: the mean.
    lower: P(X <= k) (else P(X > k)).
    returns: the probability.
    """
    if k < 0:
        if lower:
            return 0.0
        return 1.0
    if lower:
        return __s_gamma_q(float(k) + 1.0, lam)
    return __s_gamma_p(float(k) + 1.0, lam)

def dhyper(x: int, m: int, n: int, k: int) -> float:
    """The hypergeometric probability (R's dhyper): x white balls in k
    draws from m white and n black.

    x: the white balls drawn.
    m: the white balls.
    n: the black balls.
    k: the draws.
    returns: P(X = x).
    """
    if x < 0 or x > k or x > m or k - x > n:
        return 0.0
    return exp(
        __s_lchoose(float(m), float(x)) + __s_lchoose(float(n), float(k - x)) - __s_lchoose(float(m + n), float(k)),
    )

def phyper(x: int, m: int, n: int, k: int, lower: bool = true) -> float:
    """The hypergeometric distribution function (R's phyper), by
    summing the smaller side.

    x: the white balls drawn.
    m: the white balls.
    n: the black balls.
    k: the draws.
    lower: P(X <= x) (else P(X > x)).
    returns: the probability.
    """
    var lo = k - n
    if lo < 0:
        lo = 0
    var hi = k
    if m < hi:
        hi = m
    var below = 0.0
    var above = 0.0
    for i in range(lo, hi + 1):
        if i <= x:
            below = below + dhyper(i, m, n, k)
        else:
            above = above + dhyper(i, m, n, k)
    if lower:
        return below
    return above

# ---------------------------------------------------------------- descriptive

def mean(xs: list[float]) -> float:
    """The arithmetic mean.

    xs: the values.
    returns: their mean (NaN when empty).
    """
    if xs.len() == 0:
        return nan
    var s = 0.0
    for x in xs:
        s = s + x
    return s / float(xs.len())

def variance(xs: list[float]) -> float:
    """The sample variance (n - 1, R's var).

    xs: the values.
    returns: it (NaN below two values).
    """
    var n = xs.len()
    if n < 2:
        return nan
    var m = mean(xs)
    var s = 0.0
    for x in xs:
        s = s + (x - m) * (x - m)
    return s / float(n - 1)

def sd(xs: list[float]) -> float:
    """The sample standard deviation (n - 1, R's sd).

    xs: the values.
    returns: it.
    """
    return sqrt(variance(xs))

def quantile(xs: list[float], p: float, kind: int = 7) -> float:
    """A sample quantile, R's quantile(type = kind) for the continuous
    types 4 to 9 (7: R's and numpy's default) and the discontinuous 1 to
    3.

    xs: the values.
    p: the probability, in [0, 1].
    kind: the type, 1 to 9.
    returns: the quantile.
    """
    var s = __s_sorted(xs)
    var n = s.len()
    if n == 0:
        return nan
    var nf = float(n)
    if kind <= 3:
        var nppm = nf * p
        if kind == 3:
            nppm = nf * p - 0.5
        var j = int(floor(nppm + 4.0 * 2.220446e-16))
        var h = 0.0
        if kind == 1:
            if nppm > float(j) + 4.0 * 2.220446e-16:
                h = 1.0
        elif kind == 2:
            h = 0.5
            if nppm > float(j) + 4.0 * 2.220446e-16:
                h = 1.0
        else:
            if nppm > float(j) + 4.0 * 2.220446e-16 or j % 2 == 1:
                h = 1.0
        var lo = s[__s_clampi(j - 1, 0, n - 1)]
        var hi = s[__s_clampi(j, 0, n - 1)]
        if j == 0:
            lo = s[0]
        if j >= n:
            hi = s[n - 1]
        return (1.0 - h) * lo + h * hi
    var a = 1.0
    var b = 1.0
    if kind == 4:
        a = 0.0
        b = 1.0
    elif kind == 5:
        a = 0.5
        b = 0.5
    elif kind == 6:
        a = 0.0
        b = 0.0
    elif kind == 8:
        a = 1.0 / 3.0
        b = 1.0 / 3.0
    elif kind == 9:
        a = 3.0 / 8.0
        b = 3.0 / 8.0
    var fuzz = 4.0 * 2.220446e-16
    var nppm = a + p * (nf + 1.0 - a - b)
    var j = int(floor(nppm + fuzz))
    var h = nppm - float(j)
    if __s_abs(h) < fuzz:
        h = 0.0
    var lo = s[__s_clampi(j - 1, 0, n - 1)]
    var hi = s[__s_clampi(j, 0, n - 1)]
    if h == 0.0:
        return lo
    return (1.0 - h) * lo + h * hi

def __s_clampi(i: int, lo: int, hi: int) -> int:
    """An int clamped to [lo, hi].

    i: the int.
    lo, hi: the bounds.
    returns: the clamped value.
    """
    if i < lo:
        return lo
    if i > hi:
        return hi
    return i

def median(xs: list[float]) -> float:
    """The median.

    xs: the values.
    returns: it.
    """
    return quantile(xs, 0.5)

def iqr(xs: list[float]) -> float:
    """The interquartile range (type 7, R's IQR).

    xs: the values.
    returns: q3 - q1.
    """
    return quantile(xs, 0.75) - quantile(xs, 0.25)

def mad(xs: list[float]) -> float:
    """The median absolute deviation scaled by 1.4826 (R's mad).

    xs: the values.
    returns: it.
    """
    var m = median(xs)
    var d: list[float] = []
    for x in xs:
        d.append(__s_abs(x - m))
    return 1.4826 * median(d)

def rank(xs: list[float]) -> list[float]:
    """Ranks, ties averaged (R's rank).

    xs: the values.
    returns: each value's rank, from 1.
    """
    var n = xs.len()
    var o = __s_order(xs)
    var r: list[float] = []
    for i in range(n):
        r.append(0.0)
    var i = 0
    while i < n:
        var j = i
        while j + 1 < n and xs[o[j + 1]] == xs[o[i]]:
            j = j + 1
        var avg = 0.5 * float(i + j + 2)
        for k in range(i, j + 1):
            r[o[k]] = avg
        i = j + 1
    return r

def __s_pearson(a: list[float], b: list[float]) -> float:
    """Pearson's correlation.

    a, b: the paired values.
    returns: r (NaN when a side is constant).
    """
    var n = a.len()
    var ma = mean(a)
    var mb = mean(b)
    var sab = 0.0
    var saa = 0.0
    var sbb = 0.0
    for i in range(n):
        sab = sab + (a[i] - ma) * (b[i] - mb)
        saa = saa + (a[i] - ma) * (a[i] - ma)
        sbb = sbb + (b[i] - mb) * (b[i] - mb)
    if saa <= 0.0 or sbb <= 0.0:
        return nan
    return sab / sqrt(saa * sbb)

def __s_kendall(a: list[float], b: list[float]) -> list[float]:
    """Kendall's tau-b with its pair counts.

    a, b: the paired values.
    returns: [tau_b, concordant - discordant, the pairs tied on a, on b].
    """
    var n = a.len()
    var s = 0.0
    var ta = 0.0
    var tb = 0.0
    var n0 = float(n) * float(n - 1) / 2.0
    for i in range(n):
        for j in range(i + 1, n):
            var da = a[i] - a[j]
            var db = b[i] - b[j]
            if da == 0.0:
                ta = ta + 1.0
            if db == 0.0:
                tb = tb + 1.0
            if da * db > 0.0:
                s = s + 1.0
            elif da * db < 0.0:
                s = s - 1.0
    var den = sqrt((n0 - ta) * (n0 - tb))
    var tau = nan
    if den > 0.0:
        tau = s / den
    return [tau, s, ta, tb]

def cor(a: list[float], b: list[float], method: str = "pearson") -> float throws ValueError:
    """A correlation (R's cor): "pearson", "spearman" (Pearson's of the
    ranks) or "kendall" (tau-b).

    a, b: the paired values.
    method: the method.
    returns: the coefficient.
    throws ValueError: an unknown method or unequal lengths.
    """
    if a.len() != b.len():
        raise ValueError("std.stats: cor: the two samples differ in length")
    match method:
        case "pearson":
            return __s_pearson(a, b)
        case "spearman":
            return __s_pearson(rank(a), rank(b))
        case "kendall":
            return __s_kendall(a, b)[0]
        case _:
            pass
    raise ValueError("std.stats: cor: unknown method " + method)

# ---------------------------------------------------------------- tests

class TestResult:
    """A test's outcome, as R's htest.

    statistic: the test statistic (t, W, V, H, X-squared, F, D, z, ...).
    p: the p-value.
    df: the (first) degrees of freedom (NaN when the test has none).
    df2: the second degrees of freedom (F tests; NaN otherwise).
    estimate: the effect estimate (a mean difference, an odds ratio, a
        location shift, a proportion, a correlation, R squared; NaN when
        the test gives none).
    lo, hi: the estimate's confidence interval (NaN when none).
    method: the reference's name for the test.
    alternative: "two-sided", "less" or "greater".
    """
    statistic: float = nan
    p: float = nan
    df: float = nan
    df2: float = nan
    estimate: float = nan
    lo: float = nan
    hi: float = nan
    method: str = ""
    alternative: str = "two-sided"

def __s_check_alt(alternative: str) throws ValueError:
    """Check an alternative's name.

    alternative: the name.
    throws ValueError: not "two-sided", "less" or "greater".
    """
    if alternative != "two-sided" and alternative != "less" and alternative != "greater":
        raise ValueError(
            "std.stats: alternative must be \"two-sided\", \"less\" or \"greater\", got " + alternative,
        )

def __s_p_t(t: float, df: float, alternative: str) -> float:
    """A t statistic's p-value.

    t: the statistic.
    df: the degrees of freedom.
    alternative: the alternative.
    returns: the p-value.
    """
    if alternative == "less":
        return pt(t, df)
    if alternative == "greater":
        return pt(t, df, lower = false)
    return 2.0 * pt(-__s_abs(t), df)

def __s_p_z(z: float, alternative: str) -> float:
    """A z statistic's p-value.

    z: the statistic.
    alternative: the alternative.
    returns: the p-value.
    """
    if alternative == "less":
        return pnorm(z)
    if alternative == "greater":
        return pnorm(z, lower = false)
    return 2.0 * __s_min(pnorm(z), pnorm(z, lower = false))

def t_test(
    a: list[float],
    b: list[float] = [],
    mu: float = 0.0,
    paired: bool = false,
    var_equal: bool = false,
    alternative: str = "two-sided",
    conf: float = 0.95,
) -> TestResult throws ValueError:
    """Student's t test (R's t.test): one-sample when b is empty, paired,
    Welch's two-sample (the default) or the pooled-variance one; the
    estimate is the mean (one-sample), the mean difference (paired) or
    the difference of the means, with its confidence interval.

    a: the first sample.
    b: the second sample (empty: one-sample test of a against mu).
    mu: the hypothesized mean (difference).
    paired: a paired test (a and b of equal length).
    var_equal: pool the variances (Student's test) instead of Welch's.
    alternative: "two-sided", "less" or "greater".
    conf: the confidence level of the interval.
    returns: the result (statistic t).
    throws ValueError: too few values, unequal paired lengths, or a bad
        alternative.
    """
    __s_check_alt(alternative)
    var r = TestResult()
    r.alternative = alternative
    var x = a.clone()
    var one = b.len() == 0
    if paired:
        if a.len() != b.len():
            raise ValueError("std.stats: t_test: paired samples differ in length")
        x = []
        for i in range(a.len()):
            x.append(a[i] - b[i])
        one = true
    var se = 0.0
    var df = 0.0
    var t = 0.0
    if one:
        var n = x.len()
        if n < 2:
            raise ValueError("std.stats: t_test: not enough observations")
        se = sqrt(variance(x) / float(n))
        df = float(n - 1)
        t = (mean(x) - mu) / se
        r.estimate = mean(x)
        r.method = "One Sample t-test"
        if paired:
            r.method = "Paired t-test"
    else:
        var nx = float(a.len())
        var ny = float(b.len())
        if nx < 2.0 or ny < 2.0:
            raise ValueError("std.stats: t_test: not enough observations")
        var vx = variance(a)
        var vy = variance(b)
        if var_equal:
            df = nx + ny - 2.0
            var v = ((nx - 1.0) * vx + (ny - 1.0) * vy) / df
            se = sqrt(v * (1.0 / nx + 1.0 / ny))
            r.method = "Two Sample t-test"
        else:
            var sx = vx / nx
            var sy = vy / ny
            se = sqrt(sx + sy)
            df = (sx + sy) * (sx + sy) / (sx * sx / (nx - 1.0) + sy * sy / (ny - 1.0))
            r.method = "Welch Two Sample t-test"
        t = (mean(a) - mean(b) - mu) / se
        r.estimate = mean(a) - mean(b)
    r.statistic = t
    r.df = df
    r.p = __s_p_t(t, df, alternative)
    if alternative == "less":
        r.lo = -inf
        r.hi = mu + (t + qt(conf, df)) * se
    elif alternative == "greater":
        r.lo = mu + (t - qt(conf, df)) * se
        r.hi = inf
    else:
        var q = qt(1.0 - (1.0 - conf) / 2.0, df)
        r.lo = mu + (t - q) * se
        r.hi = mu + (t + q) * se
    return r

def __s_ties(r: list[float]) -> list[float]:
    """The tie group sizes of ranked values.

    r: the ranks.
    returns: each tie group's size (singletons included).
    """
    var s = __s_sorted(r)
    var out: list[float] = []
    var i = 0
    while i < s.len():
        var j = i
        while j + 1 < s.len() and s[j + 1] == s[i]:
            j = j + 1
        out.append(float(j - i + 1))
        i = j + 1
    return out

def __s_scale(z: list[float]) -> int:
    """The factor that makes mid-ranks integers: 2 when one is a half.

    z: the ranks.
    returns: 1 or 2.
    """
    for v in z:
        if v != floor(v):
            return 2
    return 1

def __s_perm_sum_counts(z: list[float], m: int, f: int) -> list[float]:
    """The null distribution of the sum of m of the ranks z (all
    C(N, m) choices equally likely), as counts of each scaled sum (R's
    dpermdist2); the ranks scaled by f to integers.

    z: the ranks (mid-ranks with ties).
    m: how many are summed.
    f: the scale factor.
    returns: the counts, indexed by f times the sum.
    """
    var top = 0
    var zs: list[int] = []
    for v in z:
        var k = int(floor(v * float(f) + 0.5))
        zs.append(k)
        top = top + k
    var c: list[list[float]] = []
    for k in range(m + 1):
        var row: list[float] = []
        for t in range(top + 1):
            row.append(0.0)
        c.append(row)
    c[0][0] = 1.0
    var seen = 0
    for v in zs:
        seen = seen + 1
        var k = seen
        if k > m:
            k = m
        while k >= 1:
            var t = top
            while t >= v:
                c[k][t] = c[k][t] + c[k - 1][t - v]
                t = t - 1
            k = k - 1
    return c[m].clone()

def __s_subset_sum_counts(z: list[float], f: int) -> list[float]:
    """The null distribution of a signed-rank sum: the sum of a random
    subset of the ranks z (each in with probability 1/2), as counts of
    each scaled sum (R's dpermdist1).

    z: the ranks (mid-ranks with ties).
    f: the scale factor.
    returns: the counts, indexed by f times the sum.
    """
    var top = 0
    var zs: list[int] = []
    for v in z:
        var k = int(floor(v * float(f) + 0.5))
        zs.append(k)
        top = top + k
    var c: list[float] = [1.0]
    for t in range(top):
        c.append(0.0)
    for v in zs:
        var t = top
        while t >= v:
            c[t] = c[t] + c[t - v]
            t = t - 1
    return c

def __s_dist_le(c: list[float], q: float, f: int, shift: float) -> float:
    """P(S <= q) for a statistic S = sum - shift whose scaled sums have
    the counts c (R's sum(d[s < q + 1e-8])).

    c: the counts of each scaled sum.
    q: the value.
    f: the scale factor.
    shift: the statistic's offset from the sum.
    returns: the probability.
    """
    var tot = 0.0
    var below = 0.0
    var lim = (q + shift) * float(f) + 1e-8
    for i in range(c.len()):
        tot = tot + c[i]
        if float(i) < lim:
            below = below + c[i]
    return __s_min(1.0, below / tot)

def __s_dist_gt(c: list[float], q: float, f: int, shift: float) -> float:
    """P(S > q), R's upper tail: 1 - P(S <= q), or the direct sum when
    that is near 1.

    c: the counts of each scaled sum.
    q: the value.
    f: the scale factor.
    shift: the statistic's offset from the sum.
    returns: the probability.
    """
    var y = __s_dist_le(c, q, f, shift)
    if __s_abs(y - 1.0) >= 0.015625:
        return 1.0 - y
    var tot = 0.0
    var above = 0.0
    var lim = (q + shift) * float(f) + 1e-8
    for i in range(c.len()):
        tot = tot + c[i]
        if float(i) >= lim:
            above = above + c[i]
    return above / tot

def __s_has_ties(r: list[float]) -> bool:
    """Whether ranks have ties.

    r: the ranks.
    returns: some rank repeats.
    """
    return __s_ties(r).len() != r.len()

def __s_q_le(c: list[float], p: float, f: int, shift: float) -> float:
    """The smallest statistic value q with P(S <= q) >= p (R's qwilcox /
    qsignrank, untied case).

    c: the counts of each scaled sum.
    p: the probability.
    f: the scale factor.
    shift: the statistic's offset from the sum.
    returns: q.
    """
    var tot = 0.0
    for v in c:
        tot = tot + v
    var acc = 0.0
    for i in range(c.len()):
        acc = acc + c[i]
        if c[i] > 0.0 and acc / tot >= p * (1.0 - 64.0 * 2.220446e-16):
            return float(i) / float(f) - shift
    return float(c.len() - 1) / float(f) - shift

def __s_rank_sum_stat(a: list[float], b: list[float], mu: float) -> list[float]:
    """The rank-sum statistic of a - mu against b, with the ranks.

    a, b: the samples.
    mu: the shift.
    returns: [W, then the N ranks].
    """
    var all: list[float] = []
    for v in a:
        all.append(v - mu)
    for v in b:
        all.append(v)
    var r = rank(all)
    var s = 0.0
    for i in range(a.len()):
        s = s + r[i]
    var out = [s - float(a.len() * (a.len() + 1)) / 2.0]
    for v in r:
        out.append(v)
    return out

def __s_signed_stat(x: list[float], mu: float) -> list[float]:
    """The signed-rank statistic of x - mu, with the ranks of |x - mu|
    (zeros ranked too) and the zero flags.

    x: the values.
    mu: the location.
    returns: [V, n, then n ranks, then n flags (1 for a zero)].
    """
    var d: list[float] = []
    var ab: list[float] = []
    for v in x:
        d.append(v - mu)
        ab.append(__s_abs(v - mu))
    var r = rank(ab)
    var vs = 0.0
    for i in range(d.len()):
        if d[i] > 0.0:
            vs = vs + r[i]
    var out = [vs, float(d.len())]
    for v in r:
        out.append(v)
    for v in d:
        if v == 0.0:
            out.append(1.0)
        else:
            out.append(0.0)
    return out

def __s_ptail(a: list[float], b: list[float], one: bool, mu: float, lower: bool) -> float:
    """A rank statistic's tail probability at a shift, under its own
    tied-rank distribution (R's ptail in the exact interval).

    a, b: the samples (b empty in the signed-rank case).
    one: the signed-rank case, on a.
    mu: the shift.
    lower: P(S <= s) (else R's upper tail).
    returns: the probability.
    """
    if one:
        var st = __s_signed_stat(a, mu)
        var n = int(st[1])
        var z: list[float] = []
        for i in range(n):
            z.append(st[2 + i])
        var f = __s_scale(z)
        var c = __s_subset_sum_counts(z, f)
        if lower:
            return __s_dist_le(c, st[0], f, 0.0)
        return __s_dist_gt(c, st[0], f, 0.0)
    var st = __s_rank_sum_stat(a, b, mu)
    var z: list[float] = []
    for i in range(1, st.len()):
        z.append(st[i])
    var f = __s_scale(z)
    var m = a.len()
    var c = __s_perm_sum_counts(z, m, f)
    var shift = float(m * (m + 1)) / 2.0
    if lower:
        return __s_dist_le(c, st[0], f, shift)
    return __s_dist_gt(c, st[0] - 0.25, f, shift)

def __s_ci_scan(
    diffs: list[float],
    alpha: float,
    lower_end: bool,
    a: list[float],
    b: list[float],
    one: bool,
) -> float:
    """One end of the exact interval with ties, R's scan over the sorted

    diffs: the sorted differences (or Walsh averages).
    alpha: the tail's level.
    lower_end: the interval's lower end (else the upper).
    a, b: the samples (b empty in the signed-rank case).
    one: the signed-rank case, on a.
    differences: the first midpoint whose tail probability exceeds
    alpha. [not a parameter]
    returns: the end.
    """
    var al = alpha + 10.0 * 2.220446e-16
    var nd = diffs.len()
    if lower_end:
        if __s_ptail(a, b, one, diffs[0] - 1.0, false) > al:
            return -inf
        for k in range(nd - 1):
            if __s_ptail(a, b, one, (diffs[k] + diffs[k + 1]) / 2.0, false) > al:
                return diffs[k]
        return diffs[nd - 1]
    if __s_ptail(a, b, one, diffs[nd - 1] + 1.0, true) > al:
        return inf
    var k = nd - 2
    while k >= 0:
        if __s_ptail(a, b, one, (diffs[k] + diffs[k + 1]) / 2.0, true) > al:
            return diffs[k + 1]
        k = k - 1
    return diffs[0]

def __s_exact_ci(
    r: var TestResult,
    diffs: list[float],
    c: list[float],
    f: int,
    shift: float,
    alpha: float,
    alternative: str,
    top: int,
):
    """The exact interval without ties, R 4.6's rule: qu the alpha
    quantile of the statistic, one step further when its probability
    does not exceed alpha; the interval runs between the qu-th smallest
    and the qu-th largest difference.

    r: the result (lo, hi set).
    diffs: the sorted differences (or Walsh averages).
    c: the statistic's null counts.
    f: their scale factor.
    shift: the statistic's offset from the scaled sums.
    alpha: one minus the confidence level.
    alternative: the alternative.
    top: the statistic's largest value (m n, or n (n + 1) / 2).
    """
    var a = alpha
    if alternative == "two-sided":
        a = alpha / 2.0
    var qu = int(floor(__s_q_le(c, a, f, shift) + 0.5))
    if __s_dist_le(c, float(qu), f, shift) <= a + 10.0 * 2.220446e-16:
        qu = qu + 1
    r.lo = -inf
    r.hi = inf
    if qu == 0:
        return
    if alternative != "less":
        r.lo = diffs[qu - 1]
    if alternative != "greater":
        r.hi = diffs[top - qu]

def wilcoxon_test(
    a: list[float],
    b: list[float] = [],
    paired: bool = false,
    mu: float = 0.0,
    alternative: str = "two-sided",
    correct: bool = true,
    conf: float = 0.95,
) -> TestResult throws ValueError:
    """The Wilcoxon tests, as R 4.6's wilcox.test: the rank-sum (Mann-
    Whitney) test of a against b, or the signed-rank test of a (or of
    a - b when paired) against mu. Exact below 50 values (per sample),
    ties and zeros included (the permutation distribution of the mid-
    ranks, R's dpermdist); the two-sided p is min(2 P(S <= s),
    2 P(S >= s), 1). From 50 values, the normal approximation with the
    tie correction and, with correct, the continuity correction. In the
    exact case the estimate is the Hodges-Lehmann shift (the median of
    the pairwise differences, or of the Walsh averages) with R's exact
    interval (conf.int = TRUE); else NaN.

    a: the first sample.
    b: the second sample (empty: the signed-rank test of a).
    paired: the signed-rank test of a - b.
    mu: the hypothesized location (shift).
    alternative: "two-sided", "less" or "greater".
    correct: apply the continuity correction (normal approximation).
    conf: the confidence level of the interval.
    returns: the result (statistic W or V).
    throws ValueError: an empty sample, unequal paired lengths, or a bad
        alternative.
    """
    __s_check_alt(alternative)
    var r = TestResult()
    r.alternative = alternative
    var alpha = 1.0 - conf
    if b.len() > 0 and not paired:
        var nx = a.len()
        var ny = b.len()
        if nx == 0:
            raise ValueError("std.stats: wilcoxon_test: an empty sample")
        var st = __s_rank_sum_stat(a, b, mu)
        var w = st[0]
        var z: list[float] = []
        for i in range(1, st.len()):
            z.append(st[i])
        r.statistic = w
        var tied = __s_has_ties(z)
        if nx < 50 and ny < 50:
            r.method = "Wilcoxon rank sum exact test"
            var f = __s_scale(z)
            var c = __s_perm_sum_counts(z, nx, f)
            var shift = float(nx * (nx + 1)) / 2.0
            var pl = __s_dist_le(c, w, f, shift)
            var pg = __s_dist_gt(c, w - 0.25, f, shift)
            if alternative == "less":
                r.p = pl
            elif alternative == "greater":
                r.p = pg
            else:
                r.p = __s_min(__s_min(2.0 * pl, 2.0 * pg), 1.0)
            var diffs: list[float] = []
            for x in a:
                for y in b:
                    diffs.append(x - y)
            diffs.sort()
            r.estimate = median(diffs)
            if tied:
                r.lo = -inf
                r.hi = inf
                if alternative == "two-sided":
                    r.lo = __s_ci_scan(diffs, alpha / 2.0, true, a, b, false)
                    r.hi = __s_ci_scan(diffs, alpha / 2.0, false, a, b, false)
                elif alternative == "greater":
                    r.lo = __s_ci_scan(diffs, alpha, true, a, b, false)
                else:
                    r.hi = __s_ci_scan(diffs, alpha, false, a, b, false)
            else:
                __s_exact_ci(r, diffs, c, f, shift, alpha, alternative, nx * ny)
            return r
        var tsum = 0.0
        for t in __s_ties(z):
            tsum = tsum + t * t * t - t
        var n = float(nx + ny)
        var dz = w - float(nx * ny) / 2.0
        var sigma = sqrt(float(nx * ny) / 12.0 * ((n + 1.0) - tsum / (n * (n - 1.0))))
        r.method = "Wilcoxon rank sum test"
        if correct:
            dz = dz - __s_correction(dz, alternative)
            r.method = "Wilcoxon rank sum test with continuity correction"
        r.p = __s_p_z(dz / sigma, alternative)
        return r
    # signed rank
    var x: list[float] = []
    if paired:
        if a.len() != b.len():
            raise ValueError("std.stats: wilcoxon_test: paired samples differ in length")
        for i in range(a.len()):
            x.append(a[i] - b[i])
    else:
        for v in a:
            x.append(v)
    var n = x.len()
    if n == 0:
        raise ValueError("std.stats: wilcoxon_test: an empty sample")
    if n < 50:
        r.method = "Wilcoxon signed rank exact test"
        var st = __s_signed_stat(x, mu)
        var v = st[0]
        r.statistic = v
        var rk: list[float] = []
        var zero = false
        var znz: list[float] = []
        for i in range(n):
            rk.append(st[2 + i])
            if st[2 + n + i] > 0.5:
                zero = true
            else:
                znz.append(st[2 + i])
        var tied = __s_has_ties(rk)
        var z = rk.clone()
        var center = float(n * (n + 1)) / 4.0
        if tied or zero:
            z = znz.clone()
            center = 0.0
            for t in z:
                center = center + t
            center = center / 2.0
        var f = __s_scale(z)
        var c = __s_subset_sum_counts(z, f)
        var pl = __s_dist_le(c, v, f, 0.0)
        var pg = __s_dist_gt(c, v - 0.25, f, 0.0)
        if alternative == "less":
            r.p = pl
        elif alternative == "greater":
            r.p = pg
        elif v > center:
            r.p = __s_min(2.0 * pg, 1.0)
        else:
            r.p = __s_min(2.0 * pl, 1.0)
        var walsh: list[float] = []
        for i in range(n):
            for j in range(i, n):
                walsh.append((x[i] + x[j]) / 2.0)
        walsh.sort()
        r.estimate = median(walsh)
        if tied or zero:
            r.lo = -inf
            r.hi = inf
            var nob: list[float] = []
            if alternative == "two-sided":
                r.lo = __s_ci_scan(walsh, alpha / 2.0, true, x, nob, true)
                r.hi = __s_ci_scan(walsh, alpha / 2.0, false, x, nob, true)
            elif alternative == "greater":
                r.lo = __s_ci_scan(walsh, alpha, true, x, nob, true)
            else:
                r.hi = __s_ci_scan(walsh, alpha, false, x, nob, true)
        else:
            __s_exact_ci(r, walsh, c, f, 0.0, alpha, alternative, n * (n + 1) / 2)
        return r
    var nz: list[float] = []
    for v in x:
        if v - mu != 0.0:
            nz.append(v - mu)
    var nn = nz.len()
    var ab: list[float] = []
    for v in nz:
        ab.append(__s_abs(v))
    var rk = rank(ab)
    var vstat = 0.0
    for i in range(nn):
        if nz[i] > 0.0:
            vstat = vstat + rk[i]
    r.statistic = vstat
    var tsum = 0.0
    for t in __s_ties(rk):
        tsum = tsum + t * t * t - t
    var fnn = float(nn)
    var dz = vstat - fnn * (fnn + 1.0) / 4.0
    var sigma = sqrt(fnn * (fnn + 1.0) * (2.0 * fnn + 1.0) / 24.0 - tsum / 48.0)
    r.method = "Wilcoxon signed rank test"
    if correct:
        dz = dz - __s_correction(dz, alternative)
        r.method = "Wilcoxon signed rank test with continuity correction"
    r.p = __s_p_z(dz / sigma, alternative)
    return r

def __s_correction(z: float, alternative: str) -> float:
    """The continuity correction of a rank statistic's deviation.

    z: the statistic minus its null mean.
    alternative: the alternative.
    returns: the correction (0.5 toward zero for two-sided).
    """
    if alternative == "greater":
        return 0.5
    if alternative == "less":
        return -0.5
    if z > 0.0:
        return 0.5
    if z < 0.0:
        return -0.5
    return 0.0

def kruskal_test(values: list[float], groups: list[str]) -> TestResult:
    """The Kruskal-Wallis rank-sum test (R's kruskal.test), tie-corrected.

    values: the values.
    groups: each value's group.
    returns: the result (statistic H, df groups - 1).
    """
    var lv = __s_levels(groups)
    var rk = rank(values)
    var n = float(values.len())
    var parts = __s_split(rk, groups, lv)
    var s = 0.0
    for p in parts:
        var t = 0.0
        for v in p:
            t = t + v
        s = s + t * t / float(p.len())
    var tsum = 0.0
    for t in __s_ties(rk):
        tsum = tsum + t * t * t - t
    var h = (12.0 * s / (n * (n + 1.0)) - 3.0 * (n + 1.0)) / (1.0 - tsum / (n * n * n - n))
    var r = TestResult()
    r.statistic = h
    r.df = float(lv.len() - 1)
    r.p = pchisq(h, r.df, lower = false)
    r.method = "Kruskal-Wallis rank sum test"
    return r

def anova_oneway(values: list[float], groups: list[str], var_equal: bool = true) -> TestResult:
    """One-way analysis of variance (R's oneway.test / aov): the F test
    of equal group means; with var_equal false, Welch's test.

    values: the values.
    groups: each value's group.
    var_equal: assume equal variances (the classic F test).
    returns: the result (statistic F, df and df2).
    """
    var lv = __s_levels(groups)
    var parts = __s_split(values, groups, lv)
    var k = float(lv.len())
    var n = float(values.len())
    var r = TestResult()
    if var_equal:
        var gm = mean(values)
        var ssb = 0.0
        var ssw = 0.0
        for p in parts:
            var m = mean(p)
            ssb = ssb + float(p.len()) * (m - gm) * (m - gm)
            for v in p:
                ssw = ssw + (v - m) * (v - m)
        r.statistic = (ssb / (k - 1.0)) / (ssw / (n - k))
        r.df = k - 1.0
        r.df2 = n - k
        r.method = "One-way analysis of means"
    else:
        var sw = 0.0
        var swm = 0.0
        var ws: list[float] = []
        var ms: list[float] = []
        var ns: list[float] = []
        for p in parts:
            var w = float(p.len()) / variance(p)
            ws.append(w)
            ms.append(mean(p))
            ns.append(float(p.len()))
            sw = sw + w
            swm = swm + w * mean(p)
        var m = swm / sw
        var tmp = 0.0
        for i in range(ws.len()):
            tmp = tmp + (1.0 - ws[i] / sw) * (1.0 - ws[i] / sw) / (ns[i] - 1.0)
        tmp = tmp / (k * k - 1.0)
        var num = 0.0
        for i in range(ws.len()):
            num = num + ws[i] * (ms[i] - m) * (ms[i] - m)
        r.statistic = num / ((k - 1.0) * (1.0 + 2.0 * (k - 2.0) * tmp))
        r.df = k - 1.0
        r.df2 = 1.0 / (3.0 * tmp)
        r.method = "One-way analysis of means (not assuming equal variances)"
    r.p = pf(r.statistic, r.df, r.df2, lower = false)
    return r

# ---------------------------------------------------------------- contingency tables

def __s_nhyper(logdc: list[float], lo: int, ncp: float) -> list[float]:
    """The noncentral hypergeometric probabilities over the support.

    logdc: the central log densities over the support.
    lo: the support's first value.
    ncp: the odds ratio.
    returns: the probabilities.
    """
    var d: list[float] = []
    var mx = -inf
    for i in range(logdc.len()):
        var v = logdc[i] + log(ncp) * float(lo + i)
        d.append(v)
        mx = __s_max(mx, v)
    var s = 0.0
    for i in range(d.len()):
        d[i] = exp(d[i] - mx)
        s = s + d[i]
    for i in range(d.len()):
        d[i] = d[i] / s
    return d

def __s_mnhyper(logdc: list[float], lo: int, ncp: float) -> float:
    """The noncentral hypergeometric mean.

    logdc: the central log densities over the support.
    lo: the support's first value.
    ncp: the odds ratio.
    returns: the mean.
    """
    if ncp == 0.0:
        return float(lo)
    if isinf(ncp):
        return float(lo + logdc.len() - 1)
    var d = __s_nhyper(logdc, lo, ncp)
    var m = 0.0
    for i in range(d.len()):
        m = m + float(lo + i) * d[i]
    return m

def __s_pnhyper(logdc: list[float], lo: int, x: int, ncp: float, upper: bool) -> float:
    """The noncentral hypergeometric distribution function.

    logdc: the central log densities over the support.
    lo: the support's first value.
    x: the quantile.
    ncp: the odds ratio.
    upper: P(X >= x) (else P(X <= x)).
    returns: the probability.
    """
    var hi = lo + logdc.len() - 1
    if ncp == 0.0:
        if upper:
            return float(x <= lo)
        return float(x >= lo)
    if isinf(ncp):
        if upper:
            return float(x <= hi)
        return float(x >= hi)
    var d = __s_nhyper(logdc, lo, ncp)
    var s = 0.0
    for i in range(d.len()):
        var v = lo + i
        if (upper and v >= x) or (not upper and v <= x):
            s = s + d[i]
    return s

def __s_root(logdc: list[float], lo: int, x: int, target: float, kind: int, invert: bool) -> float:
    """Solve for the odds ratio t in (0, 1] (or its inverse) where a
    noncentral hypergeometric quantity meets a target, by bisection to
    full precision (R's uniroot stops near 1e-4, so its intervals agree
    with these to about that).

    logdc: the central log densities over the support.
    lo: the support's first value.
    x: the observed count.
    target: the target value.
    kind: 0 the mean, 1 P(X <= x), 2 P(X >= x).
    invert: solve over 1 / t (the odds ratio above 1).
    returns: t (or 1 / t).
    """
    var l = 0.0
    var h = 1.0
    if invert:
        l = 2.220446e-16
    for i in range(200):
        var mid = 0.5 * (l + h)
        var ncp = mid
        if invert:
            ncp = 1.0 / mid
        var v = 0.0
        if kind == 0:
            v = __s_mnhyper(logdc, lo, ncp)
        elif kind == 1:
            v = __s_pnhyper(logdc, lo, x, ncp, false)
        else:
            v = __s_pnhyper(logdc, lo, x, ncp, true)
        # each quantity is monotone in ncp: increasing for the mean and
        # the upper tail, decreasing for the lower tail
        var up = kind != 1
        if invert:
            up = not up
        if (v < target) == up:
            l = mid
        else:
            h = mid
    var t = 0.5 * (l + h)
    if invert:
        return 1.0 / t
    return t

def fisher_test(
    table: list[list[int]],
    alternative: str = "two-sided",
    conf: float = 0.95,
) -> TestResult throws ValueError:
    """Fisher's exact test (R's fisher.test). For a 2 x 2 table: the p
    of the tables at most as probable as the observed one (R's relative
    tolerance 1e-7), the conditional maximum-likelihood odds ratio and
    its exact interval; for a larger table the p-value by enumerating
    the tables with the observed margins (practical for modest totals).

    table: the counts, rows of columns.
    alternative: "two-sided", "less" or "greater" (2 x 2 only).
    conf: the confidence level of the odds ratio's interval.
    returns: the result (estimate: the odds ratio, 2 x 2).
    throws ValueError: a table smaller than 2 x 2, ragged rows, negative
        counts, or a bad alternative.
    """
    __s_check_alt(alternative)
    var nr = table.len()
    if nr < 2:
        raise ValueError("std.stats: fisher_test: the table needs at least 2 rows")
    var nc = table[0].len()
    for row in table:
        if row.len() != nc:
            raise ValueError("std.stats: fisher_test: ragged table")
        for v in row:
            if v < 0:
                raise ValueError("std.stats: fisher_test: negative count")
    if nc < 2:
        raise ValueError("std.stats: fisher_test: the table needs at least 2 columns")
    var r = TestResult()
    r.alternative = alternative
    r.method = "Fisher's Exact Test for Count Data"
    if nr == 2 and nc == 2:
        var x = table[0][0]
        var m = table[0][0] + table[1][0]
        var n = table[0][1] + table[1][1]
        var k = table[0][0] + table[0][1]
        var lo = k - n
        if lo < 0:
            lo = 0
        var hi = k
        if m < hi:
            hi = m
        var logdc: list[float] = []
        for v in range(lo, hi + 1):
            logdc.append(log(dhyper(v, m, n, k)))
        if alternative == "less":
            r.p = __s_pnhyper(logdc, lo, x, 1.0, false)
        elif alternative == "greater":
            r.p = __s_pnhyper(logdc, lo, x, 1.0, true)
        else:
            var d = __s_nhyper(logdc, lo, 1.0)
            var dx = d[x - lo] * (1.0 + 1e-7)
            var s = 0.0
            for v in d:
                if v <= dx:
                    s = s + v
            r.p = __s_min(1.0, s)
        # the conditional MLE
        if x == lo:
            r.estimate = 0.0
        elif x == hi:
            r.estimate = inf
        else:
            var mu = __s_mnhyper(logdc, lo, 1.0)
            if mu > float(x):
                r.estimate = __s_root(logdc, lo, x, float(x), 0, false)
            elif mu < float(x):
                r.estimate = __s_root(logdc, lo, x, float(x), 0, true)
            else:
                r.estimate = 1.0
        var alpha = 1.0 - conf
        if alternative == "two-sided":
            alpha = alpha / 2.0
        r.lo = 0.0
        r.hi = inf
        if alternative != "less" and x != lo:
            var p = __s_pnhyper(logdc, lo, x, 1.0, true)
            if p > alpha:
                r.lo = __s_root(logdc, lo, x, alpha, 2, false)
            elif p < alpha:
                r.lo = __s_root(logdc, lo, x, alpha, 2, true)
            else:
                r.lo = 1.0
        if alternative != "greater" and x != hi:
            var p = __s_pnhyper(logdc, lo, x, 1.0, false)
            if p < alpha:
                r.hi = __s_root(logdc, lo, x, alpha, 1, false)
            elif p > alpha:
                r.hi = __s_root(logdc, lo, x, alpha, 1, true)
            else:
                r.hi = 1.0
        return r
    # r x c: enumerate the tables with these margins
    var rs: list[int] = []
    var cs: list[int] = []
    var total = 0
    for i in range(nr):
        var s = 0
        for j in range(nc):
            s = s + table[i][j]
        rs.append(s)
        total = total + s
    for j in range(nc):
        var s = 0
        for i in range(nr):
            s = s + table[i][j]
        cs.append(s)
    var base = 0.0
    for v in rs:
        base = base + __s_lgamma(float(v) + 1.0)
    for v in cs:
        base = base + __s_lgamma(float(v) + 1.0)
    base = base - __s_lgamma(float(total) + 1.0)
    var lobs = base
    for row in table:
        for v in row:
            lobs = lobs - __s_lgamma(float(v) + 1.0)
    var acc: list[float] = [0.0]
    var rem = cs.clone()
    __s_fisher_enum(rs, rem, 0, 0, rs[0], base, exp(lobs) * (1.0 + 1e-7), acc)
    r.p = __s_min(1.0, acc[0])
    return r

def __s_fisher_enum(
    rs: list[int],
    rem: var list[int],
    i: int,
    j: int,
    rowleft: int,
    lp: float,
    pobs: float,
    acc: var list[float],
):
    """Enumerate the tables with the given margins cell by cell (row i,
    column j), summing the probabilities of those at most as probable as
    the observed one; the last row is forced by the columns' remainders.

    rs: the row sums.
    rem: the column sums still to fill (mutated, restored).
    i, j: the cell to fill.
    rowleft: what row i still has to place.
    lp: the log probability so far (the margins' part, less the filled
        cells' log factorials).
    pobs: the observed table's probability (times the tolerance).
    acc: the running sum (one element).
    """
    var nr = rs.len()
    var nc = rem.len()
    if i == nr - 1:
        var l = lp
        for c in range(nc):
            l = l - __s_lgamma(float(rem[c]) + 1.0)
        var pr = exp(l)
        if pr <= pobs:
            acc[0] = acc[0] + pr
        return
    if j == nc - 1:
        if rowleft > rem[j]:
            return
        rem[j] = rem[j] - rowleft
        __s_fisher_enum(
            rs,
            rem,
            i + 1,
            0,
            rs[i + 1],
            lp - __s_lgamma(float(rowleft) + 1.0),
            pobs,
            acc,
        )
        rem[j] = rem[j] + rowleft
        return
    var after = 0
    for c in range(j + 1, nc):
        after = after + rem[c]
    var vmin = rowleft - after
    if vmin < 0:
        vmin = 0
    var vmax = rowleft
    if rem[j] < vmax:
        vmax = rem[j]
    for v in range(vmin, vmax + 1):
        rem[j] = rem[j] - v
        __s_fisher_enum(rs, rem, i, j + 1, rowleft - v, lp - __s_lgamma(float(v) + 1.0), pobs, acc)
        rem[j] = rem[j] + v

def chisq_test(table: list[list[int]], correct: bool = true) -> TestResult throws ValueError:
    """Pearson's chi-square test of independence (R's chisq.test), with
    Yates's continuity correction on a 2 x 2 table when correct.

    table: the counts, rows of columns.
    correct: apply Yates's correction (2 x 2 only).
    returns: the result (statistic X-squared, df).
    throws ValueError: a table smaller than 2 x 2 or ragged.
    """
    var nr = table.len()
    if nr < 2 or table[0].len() < 2:
        raise ValueError("std.stats: chisq_test: the table needs at least 2 x 2 cells")
    var nc = table[0].len()
    var rs: list[float] = []
    var cs: list[float] = []
    for j in range(nc):
        cs.append(0.0)
    var n = 0.0
    for row in table:
        if row.len() != nc:
            raise ValueError("std.stats: chisq_test: ragged table")
        var s = 0.0
        for j in range(nc):
            s = s + float(row[j])
            cs[j] = cs[j] + float(row[j])
        rs.append(s)
        n = n + s
    var yates = 0.0
    var r = TestResult()
    r.method = "Pearson's Chi-squared test"
    if correct and nr == 2 and nc == 2:
        yates = 0.5
        for i in range(2):
            for j in range(2):
                var e = rs[i] * cs[j] / n
                yates = __s_min(yates, __s_abs(float(table[i][j]) - e))
        r.method = "Pearson's Chi-squared test with Yates' continuity correction"
    var x2 = 0.0
    for i in range(nr):
        for j in range(nc):
            var e = rs[i] * cs[j] / n
            var d = __s_abs(float(table[i][j]) - e) - yates
            x2 = x2 + d * d / e
    r.statistic = x2
    r.df = float((nr - 1) * (nc - 1))
    r.p = pchisq(x2, r.df, lower = false)
    return r

def chisq_gof(counts: list[int], p: list[float] = []) -> TestResult throws ValueError:
    """The chi-square goodness-of-fit test (R's chisq.test(x, p = p)).

    counts: the observed counts.
    p: the expected proportions (empty: uniform; rescaled to sum 1).
    returns: the result (statistic X-squared, df = categories - 1).
    throws ValueError: p of another length than counts.
    """
    var k = counts.len()
    var probs = p.clone()
    if probs.len() == 0:
        for i in range(k):
            probs.append(1.0 / float(k))
    if probs.len() != k:
        raise ValueError("std.stats: chisq_gof: p and counts differ in length")
    var sp = 0.0
    for v in probs:
        sp = sp + v
    var n = 0.0
    for c in counts:
        n = n + float(c)
    var x2 = 0.0
    for i in range(k):
        var e = n * probs[i] / sp
        x2 = x2 + (float(counts[i]) - e) * (float(counts[i]) - e) / e
    var r = TestResult()
    r.statistic = x2
    r.df = float(k - 1)
    r.p = pchisq(x2, r.df, lower = false)
    r.method = "Chi-squared test for given probabilities"
    return r

def binom_test(
    k: int,
    n: int,
    p: float = 0.5,
    alternative: str = "two-sided",
    conf: float = 0.95,
) -> TestResult throws ValueError:
    """The exact binomial test (R's binom.test): the two-sided p sums the
    outcomes at most as probable as k (relative tolerance 1e-7); the
    estimate k / n with its Clopper-Pearson interval.

    k: the successes.
    n: the trials.
    p: the hypothesized success probability.
    alternative: "two-sided", "less" or "greater".
    conf: the confidence level.
    returns: the result (statistic k).
    throws ValueError: k outside 0..n, or a bad alternative.
    """
    __s_check_alt(alternative)
    if k < 0 or k > n:
        raise ValueError("std.stats: binom_test: k must lie in 0..n")
    var r = TestResult()
    r.alternative = alternative
    r.method = "Exact binomial test"
    r.statistic = float(k)
    r.estimate = float(k) / float(n)
    if alternative == "less":
        r.p = pbinom(k, n, p)
    elif alternative == "greater":
        r.p = pbinom(k - 1, n, p, lower = false)
    else:
        var d = dbinom(k, n, p)
        var m = float(n) * p
        if float(k) == m:
            r.p = 1.0
        elif float(k) < m:
            var y = 0
            for i in range(int(ceil(m)), n + 1):
                if dbinom(i, n, p) <= d * (1.0 + 1e-7):
                    y = y + 1
            r.p = __s_min(1.0, pbinom(k, n, p) + pbinom(n - y, n, p, lower = false))
        else:
            var y = 0
            for i in range(0, int(floor(m)) + 1):
                if dbinom(i, n, p) <= d * (1.0 + 1e-7):
                    y = y + 1
            r.p = __s_min(1.0, pbinom(y - 1, n, p) + pbinom(k - 1, n, p, lower = false))
    var alpha = 1.0 - conf
    if alternative == "two-sided":
        alpha = alpha / 2.0
    r.lo = 0.0
    r.hi = 1.0
    if alternative != "less" and k > 0:
        r.lo = qbeta(alpha, float(k), float(n - k + 1))
    if alternative != "greater" and k < n:
        r.hi = qbeta(1.0 - alpha, float(k + 1), float(n - k))
    return r

def cor_test(
    a: list[float],
    b: list[float],
    method: str = "pearson",
    alternative: str = "two-sided",
    conf: float = 0.95,
) -> TestResult throws ValueError:
    """A correlation test (R's cor.test): Pearson's with the t statistic
    and the Fisher z interval; Spearman's by the t approximation and
    Kendall's tau-b by the normal approximation with the ties
    corrections (R's exact = FALSE, no continuity correction).

    a, b: the paired values.
    method: "pearson", "spearman" or "kendall".
    alternative: "two-sided", "less" or "greater".
    conf: the confidence level (Pearson's interval).
    returns: the result (estimate: the coefficient).
    throws ValueError: unequal lengths, too few pairs, an unknown method
        or alternative.
    """
    __s_check_alt(alternative)
    var n = a.len()
    if b.len() != n:
        raise ValueError("std.stats: cor_test: the samples differ in length")
    if n < 3:
        raise ValueError("std.stats: cor_test: not enough pairs")
    var r = TestResult()
    r.alternative = alternative
    var nf = float(n)
    match method:
        case "pearson":
            var c = __s_pearson(a, b)
            var df = nf - 2.0
            r.estimate = c
            r.df = df
            r.statistic = sqrt(df) * c / sqrt(1.0 - c * c)
            r.p = __s_p_t(r.statistic, df, alternative)
            r.method = "Pearson's product-moment correlation"
            if n > 3:
                var z = 0.5 * log((1.0 + c) / (1.0 - c))
                var sg = 1.0 / sqrt(nf - 3.0)
                if alternative == "less":
                    r.lo = -1.0
                    r.hi = tanh(z + sg * qnorm(conf))
                elif alternative == "greater":
                    r.lo = tanh(z - sg * qnorm(conf))
                    r.hi = 1.0
                else:
                    var q = qnorm((1.0 + conf) / 2.0)
                    r.lo = tanh(z - sg * q)
                    r.hi = tanh(z + sg * q)
            return r
        case "spearman":
            var c = __s_pearson(rank(a), rank(b))
            r.estimate = c
            var t = c / sqrt((1.0 - c * c) / (nf - 2.0))
            r.statistic = (nf * nf * nf - nf) * (1.0 - c) / 6.0
            r.p = __s_p_t(t, nf - 2.0, alternative)
            r.method = "Spearman's rank correlation rho"
            return r
        case "kendall":
            var kd = __s_kendall(a, b)
            r.estimate = kd[0]
            var xt = __s_ties(rank(a))
            var yt = __s_ties(rank(b))
            var t0 = nf * (nf - 1.0) / 2.0
            var t1 = 0.0
            var t2 = 0.0
            var vt = 0.0
            var vu = 0.0
            var x1 = 0.0
            var y1 = 0.0
            var x2 = 0.0
            var y2 = 0.0
            for t in xt:
                t1 = t1 + t * (t - 1.0) / 2.0
                vt = vt + t * (t - 1.0) * (2.0 * t + 5.0)
                x1 = x1 + t * (t - 1.0)
                x2 = x2 + t * (t - 1.0) * (t - 2.0)
            for t in yt:
                t2 = t2 + t * (t - 1.0) / 2.0
                vu = vu + t * (t - 1.0) * (2.0 * t + 5.0)
                y1 = y1 + t * (t - 1.0)
                y2 = y2 + t * (t - 1.0) * (t - 2.0)
            var s = kd[0] * sqrt((t0 - t1) * (t0 - t2))
            var v0 = nf * (nf - 1.0) * (2.0 * nf + 5.0)
            var vs = (
                (v0 - vt - vu) / 18.0
                + x1 * y1 / (2.0 * nf * (nf - 1.0))
                + x2 * y2 / (9.0 * nf * (nf - 1.0) * (nf - 2.0))
            )
            r.statistic = s / sqrt(vs)
            r.p = __s_p_z(r.statistic, alternative)
            r.method = "Kendall's rank correlation tau"
            return r
        case _:
            pass
    raise ValueError("std.stats: cor_test: unknown method " + method)

def ks_test(
    a: list[float],
    b: list[float],
    alternative: str = "two-sided",
) -> TestResult throws ValueError:
    """The two-sample Kolmogorov-Smirnov test (R's ks.test): D the
    largest gap between the empirical distribution functions (D+ / D-
    for "greater" / "less"). Exact when m n < 10000, ties included (as R
    4.3 and later): the share of the C(m + n, m) equally likely splits of
    the pooled sample whose gap reaches D at a tie group's end, counted
    on the lattice; else the asymptotic Kolmogorov distribution.

    a, b: the samples.
    alternative: "two-sided", "less" or "greater".
    returns: the result (statistic D).
    throws ValueError: an empty sample or a bad alternative.
    """
    __s_check_alt(alternative)
    var m = a.len()
    var n = b.len()
    if m == 0 or n == 0:
        raise ValueError("std.stats: ks_test: an empty sample")
    var all: list[float] = []
    var from_a: list[bool] = []
    for v in a:
        all.append(v)
        from_a.append(true)
    for v in b:
        all.append(v)
        from_a.append(false)
    var o = __s_order(all)
    var ca = 0
    var cb = 0
    var dmax = 0
    var dplus = 0
    var dminus = 0
    var i = 0
    while i < o.len():
        var j = i
        while j < o.len() and all[o[j]] == all[o[i]]:
            if from_a[o[j]]:
                ca = ca + 1
            else:
                cb = cb + 1
            j = j + 1
        # the gap, in units of 1 / (m n)
        var g = ca * n - cb * m
        if g > dplus:
            dplus = g
        if -g > dminus:
            dminus = -g
        i = j
    dmax = dplus
    if dminus > dmax:
        dmax = dminus
    var target = dmax
    if alternative == "greater":
        target = dplus
    elif alternative == "less":
        target = dminus
    var r = TestResult()
    r.alternative = alternative
    var mn = float(m) * float(n)
    r.statistic = float(target) / mn
    if m * n < 10000:
        r.method = "Exact two-sample Kolmogorov-Smirnov test"
        # the tie groups' ends in the pooled order (k values taken)
        var srt = __s_sorted(all)
        var nn = m + n
        var end: list[bool] = [false]
        for k in range(1, nn + 1):
            end.append(k == nn or srt[k] != srt[k - 1])
        # hit[i][j]: the paths to (i, j) that reached the gap; tot[i][j]:
        # all paths to it; one row at a time
        var hit: list[float] = []
        var tot: list[float] = []
        for jj in range(n + 1):
            hit.append(0.0)
            tot.append(0.0)
        for ii in range(m + 1):
            for jj in range(n + 1):
                var t = 0.0
                var h = 0.0
                if ii == 0 and jj == 0:
                    t = 1.0
                else:
                    if ii > 0:
                        t = t + tot[jj]
                        h = h + hit[jj]
                    if jj > 0:
                        t = t + tot[jj - 1]
                        h = h + hit[jj - 1]
                var k = ii + jj
                if k > 0 and end[k]:
                    var g = ii * n - jj * m
                    var reached = false
                    if alternative == "greater":
                        reached = g >= target
                    elif alternative == "less":
                        reached = -g >= target
                    else:
                        reached = g >= target or -g >= target
                    if reached:
                        h = t
                tot[jj] = t
                hit[jj] = h
        r.p = __s_min(1.0, hit[n] / tot[n])
        return r
    r.method = "Asymptotic two-sample Kolmogorov-Smirnov test"
    var z = r.statistic * sqrt(mn / float(m + n))
    if alternative == "two-sided":
        var s = 0.0
        for k in range(1, 101):
            var t = exp(-2.0 * float(k * k) * z * z)
            if k % 2 == 1:
                s = s + t
            else:
                s = s - t
        r.p = __s_min(1.0, __s_max(0.0, 2.0 * s))
    else:
        r.p = exp(-2.0 * z * z)
    return r

def p_adjust(ps: list[float], method: str = "BH") -> list[float] throws ValueError:
    """Adjusted p-values for multiple testing (R's p.adjust): "BH"
    (Benjamini-Hochberg false discovery rate), "BY" (Benjamini-
    Yekutieli), "bonferroni", "holm", "hochberg".

    ps: the p-values.
    method: the method.
    returns: the adjusted p-values, in the input order.
    throws ValueError: an unknown method.
    """
    var n = ps.len()
    var out: list[float] = []
    for p in ps:
        out.append(p)
    if n <= 1:
        return out
    var nf = float(n)
    match method:
        case "bonferroni":
            for i in range(n):
                out[i] = __s_min(1.0, nf * ps[i])
            return out
        case "holm":
            var o = __s_order(ps)
            var run = 0.0
            for i in range(n):
                run = __s_max(run, (nf - float(i)) * ps[o[i]])
                out[o[i]] = __s_min(1.0, run)
            return out
        case _:
            pass
    var q = 1.0
    if method == "BY":
        q = 0.0
        for i in range(1, n + 1):
            q = q + 1.0 / float(i)
    elif method != "BH" and method != "hochberg":
        raise ValueError("std.stats: p_adjust: unknown method " + method)
    # descending order, stable among ties (R's order(decreasing = TRUE))
    var neg: list[float] = []
    for p in ps:
        neg.append(-p)
    var o = __s_order(neg)
    var run = inf
    for k in range(n):
        var i = float(n - k)
        var v = 0.0
        if method == "hochberg":
            v = (nf + 1.0 - i) * ps[o[k]]
        else:
            v = q * nf / i * ps[o[k]]
        run = __s_min(run, v)
        out[o[k]] = __s_min(1.0, run)
    return out

# ---------------------------------------------------------------- PERMANOVA

def permanova(
    dist: list[list[float]],
    groups: list[str],
    permutations: int = 999,
    seed: int = 42,
) -> TestResult throws ValueError:
    """Permutational multivariate analysis of variance on a distance
    matrix (vegan's adonis2 with one factor; Anderson 2001): the pseudo-
    F of the groups, R squared as the estimate, and the permutation p
    (the share of label permutations, the observed included, whose F
    reaches the observed). The permutations come from a seeded generator
    (the same p in every mode; vegan draws R's, so its p differs within
    the permutation noise). With fewer than 7 samples every permutation
    is tried once, as vegan does below 5040 permutations.

    dist: the symmetric distance matrix.
    groups: each sample's group.
    permutations: the permutations drawn.
    seed: the generator's seed.
    returns: the result (statistic pseudo-F, df, df2, estimate R^2).
    throws ValueError: a matrix and groups of different sizes, or fewer
        than two groups.
    """
    var n = dist.len()
    if groups.len() != n:
        raise ValueError("std.stats: permanova: groups and matrix differ in size")
    var lv = __s_levels(groups)
    var a = lv.len()
    if a < 2:
        raise ValueError("std.stats: permanova: fewer than two groups")
    var gi: dict[str, int] = {}
    for k in range(a):
        gi[lv[k]] = k
    var lab: list[int] = []
    for g in groups:
        lab.append(gi[g])
    var sst = 0.0
    for i in range(n):
        for j in range(i + 1, n):
            sst = sst + dist[i][j] * dist[i][j]
    sst = sst / float(n)
    # the squared distances once, flat (row-major)
    var d2: list[float] = []
    for i in range(n):
        for j in range(n):
            d2.append(dist[i][j] * dist[i][j])
    var fobs = __s_pseudo_f(d2, lab, a, sst)
    var r = TestResult()
    r.method = "PERMANOVA (adonis2, one factor)"
    r.statistic = fobs[0]
    r.estimate = fobs[1]
    r.df = float(a - 1)
    r.df2 = float(n - a)
    # few samples: every permutation once (vegan's complete enumeration
    # below minperm = 5040), the identity among them
    var nfact = 1
    for k in range(2, n + 1):
        nfact = nfact * k
        if nfact >= 5040:
            break
    if nfact < 5040:
        var hits0 = 0
        var perm0 = lab.clone()
        var cnt: list[int] = []
        for k in range(n):
            cnt.append(0)
        if __s_pseudo_f(d2, perm0, a, sst)[0] >= fobs[0] * (1.0 - 1e-12):
            hits0 = hits0 + 1
        # Heap's algorithm
        var i = 0
        while i < n:
            if cnt[i] < i:
                var j = 0
                if i % 2 == 1:
                    j = cnt[i]
                var t = perm0[i]
                perm0[i] = perm0[j]
                perm0[j] = t
                if __s_pseudo_f(d2, perm0, a, sst)[0] >= fobs[0] * (1.0 - 1e-12):
                    hits0 = hits0 + 1
                cnt[i] = cnt[i] + 1
                i = 0
            else:
                cnt[i] = 0
                i = i + 1
        r.p = float(hits0) / float(nfact)
        return r
    var state = (seed % 2147483648) * 69069 % 2147483648 + 1
    var hits = 1
    var perm = lab.clone()
    # the permutations drawn in sequence (one LCG stream), their F
    # computed in parallel
    var perms: list[list[int]] = []
    for p in range(permutations):
        # Fisher-Yates with an LCG (64-bit wraparound avoided: mod 2^31)
        var k = n - 1
        while k > 0:
            state = (state * 1103515245 + 12345) % 2147483648
            var j = state % (k + 1)
            var t = perm[k]
            perm[k] = perm[j]
            perm[j] = t
            k = k - 1
        perms.append(perm.clone())
    var fs = par_map(perms, lambda pm: __s_pseudo_f(d2, pm, a, sst)[0])
    for f in fs:
        if f >= fobs[0] * (1.0 - 1e-12):
            hits = hits + 1
    r.p = float(hits) / float(permutations + 1)
    return r

def __s_pseudo_f(d2: list[float], lab: list[int], a: int, sst: float) -> list[float]:
    """The pseudo-F and R squared of a labeling.

    d2: the squared distances, row-major.
    lab: each sample's group index.
    a: the group count.
    sst: the total sum of squares.
    returns: [F, R^2].
    """
    var n = lab.len()
    var ssw_g: list[float] = []
    var ng: list[int] = []
    for k in range(a):
        ssw_g.append(0.0)
        ng.append(0)
    for i in range(n):
        var li = lab[i]
        ng[li] = ng[li] + 1
        var acc = ssw_g[li]
        for j in range(i + 1, n):
            if lab[j] == li:
                acc = acc + d2[i * n + j]
        ssw_g[li] = acc
    var ssw = 0.0
    for k in range(a):
        if ng[k] > 0:
            ssw = ssw + ssw_g[k] / float(ng[k])
    var ssa = sst - ssw
    var f = (ssa / float(a - 1)) / (ssw / float(n - a))
    return [f, ssa / sst]

# ---------------------------------------------------------------- compositional data

def closure(row: list[float]) -> list[float]:
    """Proportions: a composition scaled to sum 1.

    row: the parts (nonnegative).
    returns: the proportions (all 0 when the row sums to 0).
    """
    var s = 0.0
    for v in row:
        s = s + v
    var out: list[float] = []
    for v in row:
        if s > 0.0:
            out.append(v / s)
        else:
            out.append(0.0)
    return out

def __s_pseudo(row: list[float], pseudocount: float) -> list[float]:
    """A composition with its zeros replaced by a pseudocount.

    row: the parts.
    pseudocount: the zeros' replacement.
    returns: the parts.
    """
    var out: list[float] = []
    for v in row:
        if v <= 0.0:
            out.append(pseudocount)
        else:
            out.append(v)
    return out

def clr(row: list[float], pseudocount: float = 0.5) -> list[float]:
    """The centered log-ratio transform: log x less the mean log (zeros
    replaced by the pseudocount first, as customary for counts; the
    result does not depend on the row's scale).

    row: the parts (counts or proportions).
    pseudocount: the zeros' replacement.
    returns: the clr coordinates (summing to 0).
    """
    var x = __s_pseudo(row, pseudocount)
    var lg: list[float] = []
    var m = 0.0
    for v in x:
        lg.append(log(v))
        m = m + log(v)
    m = m / float(x.len())
    var out: list[float] = []
    for v in lg:
        out.append(v - m)
    return out

def alr(row: list[float], ref_part: int, pseudocount: float = 0.5) -> list[float]:
    """The additive log-ratio transform: log(x_i / x_ref) for every part
    but the reference.

    row: the parts.
    ref_part: the reference part's index (R's compositions::alr uses the
        last).
    pseudocount: the zeros' replacement.
    returns: the D - 1 coordinates.
    """
    var x = __s_pseudo(row, pseudocount)
    var out: list[float] = []
    for i in range(x.len()):
        if i != ref_part:
            out.append(log(x[i] / x[ref_part]))
    return out

def ilr(row: list[float], pseudocount: float = 0.5) -> list[float]:
    """The isometric log-ratio transform in pivot coordinates (Hron et
    al.; robCompositions::pivotCoord): z_i = sqrt((D - i) / (D - i + 1))
    ln(x_i / geometric mean of x_{i+1..D}).

    row: the parts.
    pseudocount: the zeros' replacement.
    returns: the D - 1 coordinates.
    """
    var x = __s_pseudo(row, pseudocount)
    var d = x.len()
    var out: list[float] = []
    for i in range(d - 1):
        var g = 0.0
        for j in range(i + 1, d):
            g = g + log(x[j])
        g = g / float(d - i - 1)
        var k = float(d - i - 1)
        out.append(sqrt(k / (k + 1.0)) * (log(x[i]) - g))
    return out

def rarefy(counts: list[int], depth: int, seed: int = 42) -> list[int] throws ValueError:
    """Subsample counts without replacement to a depth (vegan's
    rrarefy), with a seeded generator (the same draw in every mode).

    counts: the counts.
    depth: the total to keep.
    seed: the generator's seed.
    returns: the subsampled counts.
    throws ValueError: depth above the row's total.
    """
    var total = 0
    for c in counts:
        total = total + c
    if depth > total:
        raise ValueError("std.stats: rarefy: depth above the row's total")
    var out: list[int] = []
    for c in counts:
        out.append(0)
    # draw depth reads one by one from the remaining pool
    var left = counts.clone()
    var state = (seed % 2147483648) * 69069 % 2147483648 + 7
    var pool = total
    for d in range(depth):
        state = (state * 1103515245 + 12345) % 2147483648
        var t = (state * pool) / 2147483648
        var k = 0
        var acc = left[0]
        while acc <= t:
            k = k + 1
            acc = acc + left[k]
        left[k] = left[k] - 1
        out[k] = out[k] + 1
        pool = pool - 1
    return out

# ---------------------------------------------------------------- distances

def distance(
    a: list[float],
    b: list[float],
    metric: str,
    p: float = 2.0,
    pseudocount: float = 0.5,
) -> float throws ValueError:
    """A distance or dissimilarity between two rows, as its reference
    computes it:

    "euclidean", "manhattan" (L1), "chebyshev", "minkowski" (order p),
    "cosine" (1 - cosine similarity) — scipy's pdist;
    "bray_curtis" — vegan, scipy;
    "jaccard" (presence/absence), "ruzicka" (quantitative Jaccard,
    1 - sum min / sum max) — vegan;
    "canberra" — vegan's (the mean over the parts not zero in both);
    "hellinger", "chord" — vegan's transforms, then Euclidean;
    "jensen_shannon" — scipy's jensenshannon (natural log; the square
    root of the divergence);
    "aitchison" — the Euclidean distance of the clr transforms.

    a, b: the rows.
    metric: the metric's name.
    p: the Minkowski order.
    pseudocount: the zeros' replacement (aitchison).
    returns: the distance.
    throws ValueError: rows of different lengths or an unknown metric.
    """
    var n = a.len()
    if b.len() != n:
        raise ValueError("std.stats: distance: rows of different lengths")
    match metric:
        case "hellinger":
            var pa = closure(a)
            var pb = closure(b)
            var s = 0.0
            for i in range(n):
                var d = sqrt(pa[i]) - sqrt(pb[i])
                s = s + d * d
            return sqrt(s)
        case "chord":
            var na = 0.0
            var nb = 0.0
            for i in range(n):
                na = na + a[i] * a[i]
                nb = nb + b[i] * b[i]
            var s = 0.0
            for i in range(n):
                var d = a[i] / sqrt(na) - b[i] / sqrt(nb)
                s = s + d * d
            return sqrt(s)
        case "jensen_shannon":
            var pa = closure(a)
            var pb = closure(b)
            var js = 0.0
            for i in range(n):
                var m = 0.5 * (pa[i] + pb[i])
                if pa[i] > 0.0:
                    js = js + 0.5 * pa[i] * log(pa[i] / m)
                if pb[i] > 0.0:
                    js = js + 0.5 * pb[i] * log(pb[i] / m)
            return sqrt(__s_max(js, 0.0))
        case "aitchison":
            var ca = clr(a, pseudocount)
            var cb = clr(b, pseudocount)
            var s = 0.0
            for i in range(n):
                s = s + (ca[i] - cb[i]) * (ca[i] - cb[i])
            return sqrt(s)
        case _:
            if __s_known_metric(metric):
                return __s_distance(a, b, metric, p)
    raise ValueError("std.stats: distance: unknown metric " + metric)

def __s_known_metric(metric: str) -> bool:
    """Whether __s_distance computes a metric.

    metric: the name.
    returns: true for its metrics.
    """
    for m in [
        "euclidean",
        "manhattan",
        "chebyshev",
        "minkowski",
        "cosine",
        "bray_curtis",
        "jaccard",
        "ruzicka",
        "canberra",
    ]:
        if m == metric:
            return true
    return false

def __s_distance(a: list[float], b: list[float], metric: str, p: float) -> float:
    """The distances of two rows of equal lengths that need no transform
    (see distance).

    a, b: the rows.
    metric: one of __s_known_metric's.
    p: the Minkowski order.
    returns: the distance.
    """
    var n = a.len()
    match metric:
        case "euclidean":
            var s = 0.0
            for i in range(n):
                s = s + (a[i] - b[i]) * (a[i] - b[i])
            return sqrt(s)
        case "manhattan":
            var s = 0.0
            for i in range(n):
                s = s + __s_abs(a[i] - b[i])
            return s
        case "chebyshev":
            var s = 0.0
            for i in range(n):
                s = __s_max(s, __s_abs(a[i] - b[i]))
            return s
        case "minkowski":
            var s = 0.0
            for i in range(n):
                s = s + __s_abs(a[i] - b[i]) ** p
            return s ** (1.0 / p)
        case "cosine":
            var ab = 0.0
            var aa = 0.0
            var bb = 0.0
            for i in range(n):
                ab = ab + a[i] * b[i]
                aa = aa + a[i] * a[i]
                bb = bb + b[i] * b[i]
            return 1.0 - ab / sqrt(aa * bb)
        case "bray_curtis":
            var num = 0.0
            var den = 0.0
            for i in range(n):
                num = num + __s_abs(a[i] - b[i])
                den = den + a[i] + b[i]
            if den == 0.0:
                return 0.0
            return num / den
        case "jaccard":
            var both = 0.0
            var either = 0.0
            for i in range(n):
                var pa = a[i] > 0.0
                var pb = b[i] > 0.0
                if pa and pb:
                    both = both + 1.0
                if pa or pb:
                    either = either + 1.0
            if either == 0.0:
                return 0.0
            return 1.0 - both / either
        case "ruzicka":
            var mn = 0.0
            var mx = 0.0
            for i in range(n):
                mn = mn + __s_min(a[i], b[i])
                mx = mx + __s_max(a[i], b[i])
            if mx == 0.0:
                return 0.0
            return 1.0 - mn / mx
        case "canberra":
            var s = 0.0
            var nz = 0.0
            for i in range(n):
                if a[i] != 0.0 or b[i] != 0.0:
                    nz = nz + 1.0
                    s = s + __s_abs(a[i] - b[i]) / (__s_abs(a[i]) + __s_abs(b[i]))
            if nz == 0.0:
                return 0.0
            return s / nz
        case _:
            pass
    return 0.0

def dist_matrix(
    rows: list[list[float]],
    metric: str,
    p: float = 2.0,
    pseudocount: float = 0.5,
) -> list[list[float]] throws ValueError:
    """The symmetric matrix of a distance between every two rows (scipy's
    squareform(pdist), vegan's vegdist).

    rows: the samples' rows.
    metric: the metric (see distance).
    p: the Minkowski order.
    pseudocount: the zeros' replacement (aitchison).
    returns: the matrix, zero on the diagonal.
    throws ValueError: rows of different lengths or an unknown metric.
    """
    var n = rows.len()
    for r in rows:
        if r.len() != rows[0].len():
            raise ValueError("std.stats: distance: rows of different lengths")
    # the per-row transforms once (not per pair), then the plain metric
    var m = metric
    var prep: list[list[float]] = []
    if (
        metric == "hellinger"
        or metric == "chord"
        or metric == "aitchison"
        or metric == "jensen_shannon"
    ):
        for r in rows:
            if metric == "hellinger":
                var c = closure(r)
                for k in range(c.len()):
                    c[k] = sqrt(c[k])
                prep.append(c)
            elif metric == "chord":
                var na = 0.0
                for x in r:
                    na = na + x * x
                var c: list[float] = []
                for x in r:
                    c.append(x / sqrt(na))
                prep.append(c)
            elif metric == "aitchison":
                prep.append(clr(r, pseudocount))
            else:
                prep.append(closure(r))
        m = "euclidean"
        if metric == "jensen_shannon":
            m = "__js_closed"
    elif n > 0:
        distance(rows[0], rows[0], metric, p, pseudocount)
    var idx: list[int] = []
    for i in range(n):
        idx.append(i)
    var upper: list[list[float]] = []
    if prep.len() > 0:
        upper = par_map(idx, lambda i: __s_dist_row(prep, i, m, p))
    else:
        upper = par_map(idx, lambda i: __s_dist_row(rows, i, m, p))
    var out: list[list[float]] = []
    for i in range(n):
        var r: list[float] = []
        for j in range(n):
            if j < i:
                r.append(upper[j][i - j - 1])
            elif j == i:
                r.append(0.0)
            else:
                r.append(upper[i][j - i - 1])
        out.append(r)
    return out

def __s_dist_row(rows: list[list[float]], i: int, metric: str, p: float) -> list[float]:
    """The distances from row i to the rows after it (dist_matrix's
    task; the metric is known valid).

    rows: the rows (already transformed for the metric).
    i: the row.
    metric: a distance metric, or "__js_closed" (Jensen-Shannon of
        closed rows).
    p: the Minkowski order.
    returns: d(i, j) for j = i + 1 .. n - 1.
    """
    var out: list[float] = []
    var a = rows[i]
    var n = a.len()
    for j in range(i + 1, rows.len()):
        var b = rows[j]
        if metric == "bray_curtis":
            var num = 0.0
            var den = 0.0
            for k in range(n):
                num = num + fabs(a[k] - b[k])
                den = den + a[k] + b[k]
            if den == 0.0:
                out.append(0.0)
            else:
                out.append(num / den)
        elif metric == "euclidean":
            var s = 0.0
            for k in range(n):
                s = s + (a[k] - b[k]) * (a[k] - b[k])
            out.append(sqrt(s))
        elif metric == "__js_closed":
            var js = 0.0
            for k in range(n):
                var mm = 0.5 * (a[k] + b[k])
                if a[k] > 0.0:
                    js = js + 0.5 * a[k] * log(a[k] / mm)
                if b[k] > 0.0:
                    js = js + 0.5 * b[k] * log(b[k] / mm)
            out.append(sqrt(__s_max(js, 0.0)))
        else:
            out.append(__s_distance(a, b, metric, p))
    return out

# ---------------------------------------------------------------- trees and UniFrac

@clone
class PhyloTree:
    """A rooted tree (a phylogeny, a taxonomy).

    names: each node's name (empty for unnamed inner nodes).
    parent: each node's parent (-1 for the root).
    blen: each node's branch length to its parent.
    kids: each node's children, in input order.
    root: the root node.
    lengths: whether the input gave branch lengths.
    """
    names: list[str] = []
    parent: list[int] = []
    blen: list[float] = []
    kids: list[list[int]] = []
    root: int = 0
    lengths: bool = false

    def tips(self) -> list[str]:
        """The tip names, left to right.

        returns: them.
        """
        var out: list[str] = []
        for i in __tree_tips(self):
            out.append(self.names[i])
        return out

def __tree_add(t: var PhyloTree, p: int) -> int:
    """Add a node under a parent.

    t: the tree.
    p: the parent (-1: none).
    returns: the new node.
    """
    var i = t.names.len()
    t.names.append("")
    t.parent.append(p)
    t.blen.append(0.0)
    t.kids.append([])
    if p >= 0:
        t.kids[p].append(i)
    return i

def newick(s: str) -> PhyloTree throws ValueError:
    """Parse a tree in Newick format: nested parentheses, names, ":"
    branch lengths, bracketed comments skipped, ending with ";".

    s: the text.
    returns: the tree.
    throws ValueError: unbalanced parentheses.
    """
    var t = PhyloTree()
    var cur = __tree_add(t, -1)
    t.root = cur
    var i = 0
    var n = s.byte_len()
    while i < n:
        var c = s.byte(i)
        if c == 40:
            cur = __tree_add(t, cur)
            i = i + 1
        elif c == 44:
            var p = t.parent[cur]
            if p < 0:
                raise ValueError("std.stats: newick: a comma outside parentheses")
            cur = __tree_add(t, p)
            i = i + 1
        elif c == 41:
            cur = t.parent[cur]
            if cur < 0:
                raise ValueError("std.stats: newick: unbalanced ')'")
            i = i + 1
        elif c == 58:
            var j = i + 1
            while (
                j < n
                and s.byte(j) != 44
                and s.byte(j) != 41
                and s.byte(j) != 59
                and s.byte(j) != 91
            ):
                j = j + 1
            t.blen[cur] = float(s.byte_slice(i + 1, j).trim())
            t.lengths = true
            i = j
        elif c == 91:
            while i < n and s.byte(i) != 93:
                i = i + 1
            i = i + 1
        elif c == 59 or c == 32 or c == 10 or c == 13 or c == 9:
            i = i + 1
        else:
            var j = i
            while (
                j < n
                and s.byte(j) != 44
                and s.byte(j) != 41
                and s.byte(j) != 40
                and s.byte(j) != 58
                and s.byte(j) != 59
                and s.byte(j) != 91
            ):
                j = j + 1
            var name = s.byte_slice(i, j).trim()
            if name.starts_with("'") and name.ends_with("'") and name.len() >= 2:
                name = name.slice(1, name.len() - 1)
            t.names[cur] = name
            i = j
    if cur != t.root:
        raise ValueError("std.stats: newick: unbalanced '('")
    return t

def __tree_tips(t: PhyloTree) -> list[int]:
    """The tips, left to right (depth first, children in order).

    t: the tree.
    returns: the tip nodes.
    """
    var out: list[int] = []
    var stack: list[int] = [t.root]
    while stack.len() > 0:
        var v = stack[stack.len() - 1]
        stack.pop()
        if t.kids[v].len() == 0:
            out.append(v)
        else:
            var k = t.kids[v].len() - 1
            while k >= 0:
                stack.append(t.kids[v][k])
                k = k - 1
    return out

def __tree_below(t: PhyloTree, tips: list[str], row: list[float]) -> list[float] throws ValueError:
    """Each node's summed abundance of the tips below it.

    t: the tree.
    tips: the tip name of each column of row.
    row: the abundances.
    returns: one sum per node.
    throws ValueError: a column naming no tip of the tree.
    """
    var at: dict[str, int] = {}
    for v in range(t.names.len()):
        if t.kids[v].len() == 0:
            at[t.names[v]] = v
    var s: list[float] = []
    for v in range(t.names.len()):
        s.append(0.0)
    for i in range(tips.len()):
        if not at.contains(tips[i]):
            raise ValueError("std.stats: unifrac: no tip named " + tips[i])
        s[at[tips[i]]] = s[at[tips[i]]] + row[i]
    # children before parents: reverse preorder
    var order: list[int] = []
    var stack: list[int] = [t.root]
    while stack.len() > 0:
        var v = stack[stack.len() - 1]
        stack.pop()
        order.append(v)
        for k in t.kids[v]:
            stack.append(k)
    var k = order.len() - 1
    while k >= 0:
        var v = order[k]
        if v != t.root:
            s[t.parent[v]] = s[t.parent[v]] + s[v]
        k = k - 1
    return s

def unifrac(
    a: list[float],
    b: list[float],
    t: PhyloTree,
    tips: list[str],
    weighted: bool = false,
    normalized: bool = true,
) -> float throws ValueError:
    """UniFrac between two samples on a rooted tree with branch lengths
    (Lozupone and Knight; GUniFrac, scikit-bio): unweighted, the share of
    branch length leading to only one sample's taxa; weighted, the
    branch-length-weighted gap between the two samples' relative
    abundances below each branch, normalized by sum b (pA + pB) when
    normalized (GUniFrac's d1).

    a, b: the samples' abundances, one per column.
    t: the tree.
    tips: the tip name of each column.
    weighted: weighted UniFrac (else unweighted).
    normalized: normalize the weighted distance to [0, 1].
    returns: the distance.
    throws ValueError: a column naming no tip, or a column count other
        than the tips'.
    """
    if a.len() != tips.len() or b.len() != tips.len():
        raise ValueError("std.stats: unifrac: one tip name per column")
    var sa = __tree_below(t, tips, a)
    var sb = __tree_below(t, tips, b)
    var ta = sa[t.root]
    var tb = sb[t.root]
    var num = 0.0
    var den = 0.0
    for v in range(t.names.len()):
        if v == t.root:
            continue
        var bl = t.blen[v]
        if weighted:
            var pa = sa[v] / ta
            var pb = sb[v] / tb
            num = num + bl * __s_abs(pa - pb)
            den = den + bl * (pa + pb)
        else:
            var ia = sa[v] > 0.0
            var ib = sb[v] > 0.0
            if ia != ib:
                num = num + bl
            if ia or ib:
                den = den + bl
    if weighted and not normalized:
        return num
    if den == 0.0:
        return 0.0
    return num / den

# ---------------------------------------------------------------- diversity

def observed(row: list[float]) -> float:
    """Observed richness: the parts present.

    row: the counts.
    returns: their number above 0.
    """
    var s = 0.0
    for v in row:
        if v > 0.0:
            s = s + 1.0
    return s

def shannon(row: list[float]) -> float:
    """Shannon's diversity, natural log (vegan's diversity("shannon")).

    row: the counts.
    returns: -sum p ln p.
    """
    var h = 0.0
    for p in closure(row):
        if p > 0.0:
            h = h - p * log(p)
    return h

def simpson(row: list[float]) -> float:
    """The Gini-Simpson index (vegan's diversity("simpson")).

    row: the counts.
    returns: 1 - sum p^2.
    """
    var s = 0.0
    for p in closure(row):
        s = s + p * p
    return 1.0 - s

def inv_simpson(row: list[float]) -> float:
    """The inverse Simpson index (vegan's diversity("invsimpson")).

    row: the counts.
    returns: 1 / sum p^2.
    """
    var s = 0.0
    for p in closure(row):
        s = s + p * p
    return 1.0 / s

def chao1(row: list[float]) -> float:
    """The bias-corrected Chao1 richness (vegan's estimateR): S_obs +
    F1 (F1 - 1) / (2 (F2 + 1)), F1 and F2 the singletons and
    doubletons.

    row: the counts (integers).
    returns: the estimate.
    """
    var f1 = 0.0
    var f2 = 0.0
    for v in row:
        if v == 1.0:
            f1 = f1 + 1.0
        if v == 2.0:
            f2 = f2 + 1.0
    return observed(row) + f1 * (f1 - 1.0) / (2.0 * (f2 + 1.0))

def pielou(row: list[float]) -> float:
    """Pielou's evenness: Shannon's diversity over ln S_obs.

    row: the counts.
    returns: J.
    """
    return shannon(row) / log(observed(row))

# ---------------------------------------------------------------- ordination

class PCoA:
    """A principal coordinates analysis.

    coords: per sample its coordinates on the kept axes.
    var_pct: each kept axis's percent of the positive eigenvalues' sum.
    eigenvalues: every eigenvalue, descending (negative ones reported,
        not corrected).
    """
    coords: list[list[float]] = []
    var_pct: list[float] = []
    eigenvalues: list[float] = []

def pcoa(dist: list[list[float]], k: int = 2) -> PCoA:
    """Classical multidimensional scaling (vegan's cmdscale, scikit-bio's
    pcoa): the double-centered squared distances eigendecomposed by std.array's
    eigh (LAPACK's dsyevd where present); each axis's sign makes its
    largest coordinate positive.

    dist: the symmetric distance matrix.
    k: the axes kept.
    returns: the coordinates, percents and eigenvalues.
    """
    var n = dist.len()
    var a: list[list[float]] = []
    for i in range(n):
        var row: list[float] = []
        for j in range(n):
            row.append(-0.5 * dist[i][j] * dist[i][j])
        a.append(row)
    var rm: list[float] = []
    var gm = 0.0
    for i in range(n):
        var s = 0.0
        for j in range(n):
            s = s + a[i][j]
        rm.append(s / float(n))
        gm = gm + s
    gm = gm / float(n * n)
    for i in range(n):
        for j in range(n):
            a[i][j] = a[i][j] - rm[i] - rm[j] + gm
    var m: ndarray[float, 2] = ndarray(a)
    var eg = eigh(m)
    var vals = eg[0]
    var v = eg[1]
    var ev: list[float] = []
    var neg: list[float] = []
    var pos = 0.0
    for i in range(n):
        ev.append(vals[i])
        neg.append(-vals[i])
        if vals[i] > 0.0:
            pos = pos + vals[i]
    var order = __s_order(neg)
    var res = PCoA()
    for i in order:
        res.eigenvalues.append(ev[i])
    for i in range(n):
        res.coords.append([])
    for kk in range(k):
        if kk >= n:
            break
        var e = order[kk]
        var lam = __s_max(ev[e], 0.0)
        var big = 0.0
        var sign = 1.0
        for i in range(n):
            if __s_abs(v[i, e]) > big + 1e-12:
                big = __s_abs(v[i, e])
                sign = 1.0
                if v[i, e] < 0.0:
                    sign = -1.0
        for i in range(n):
            res.coords[i].append(sign * v[i, e] * sqrt(lam))
        if pos > 0.0:
            res.var_pct.append(100.0 * lam / pos)
        else:
            res.var_pct.append(0.0)
    return res

# ---------------------------------------------------------------- clustering

class Hclust:
    """A hierarchical clustering.

    merges: per merge, the two clusters joined and the height (three
        numbers each); the leaves are 0..n-1, the k-th merge's cluster is
        n + k; the smaller id first.
    order: the leaves in dendrogram order (scipy's: left subtree first).
    n: the leaf count.
    method: the linkage.
    """
    merges: list[float] = []
    order: list[int] = []
    n: int = 0
    method: str = ""

def hclust(dist: list[list[float]], method: str = "average") -> Hclust throws ValueError:
    """Agglomerative hierarchical clustering (R's hclust, scipy's
    linkage) by the Lance-Williams updates: "average" (UPGMA),
    "complete", "single", "ward.D2" (Ward's criterion on the distances,
    R's ward.D2, scipy's ward); the closest pair merges first, ties to
    the first pair in index order.

    dist: the symmetric distance matrix.
    method: the linkage.
    returns: the merges and the leaf order.
    throws ValueError: an unknown method.
    """
    if method != "average" and method != "complete" and method != "single" and method != "ward.D2":
        raise ValueError("std.stats: hclust: unknown method " + method)
    var n = dist.len()
    var h = Hclust()
    h.n = n
    h.method = method
    if n == 0:
        return h
    var ward = method == "ward.D2"
    var d: list[list[float]] = []
    for i in range(n):
        var row: list[float] = []
        for j in range(n):
            if ward:
                row.append(dist[i][j] * dist[i][j])
            else:
                row.append(dist[i][j])
        d.append(row)
    var ids: list[int] = []
    var size: list[float] = []
    var alive: list[bool] = []
    for i in range(n):
        ids.append(i)
        size.append(1.0)
        alive.append(true)
    # each row's nearest live neighbour after it (the first at the least
    # distance): the least pair overall is then the first row's with the
    # least, the pair a full scan in (i, j) order picks
    var nn: list[int] = []
    var dnn: list[float] = []
    for i in range(n):
        nn.append(-1)
        dnn.append(inf)
        __s_hc_nn(d, alive, i, nn, dnn)
    for k in range(n - 1):
        var bi = -1
        var bd = inf
        for i in range(n):
            if alive[i] and nn[i] >= 0 and dnn[i] < bd:
                bd = dnn[i]
                bi = i
        var bj = nn[bi]
        var a = ids[bi]
        var b = ids[bj]
        if b < a:
            var t = a
            a = b
            b = t
        h.merges.append(float(a))
        h.merges.append(float(b))
        if ward:
            h.merges.append(sqrt(bd))
        else:
            h.merges.append(bd)
        var si = size[bi]
        var sj = size[bj]
        for m in range(n):
            if not alive[m] or m == bi or m == bj:
                continue
            var di = d[bi][m]
            var dj = d[bj][m]
            var nd = 0.0
            if method == "average":
                nd = (si * di + sj * dj) / (si + sj)
            elif method == "complete":
                nd = __s_max(di, dj)
            elif method == "single":
                nd = __s_min(di, dj)
            else:
                var sk = size[m]
                nd = ((si + sk) * di + (sj + sk) * dj - sk * bd) / (si + sj + sk)
            d[bi][m] = nd
            d[m][bi] = nd
        size[bi] = si + sj
        alive[bj] = false
        ids[bi] = n + k
        # the neighbours that changed: row bi's, the rows that pointed at
        # bi or bj, and the rows before bi now nearer to it
        __s_hc_nn(d, alive, bi, nn, dnn)
        for i in range(n):
            if not alive[i] or i == bi:
                continue
            if nn[i] == bi or nn[i] == bj:
                __s_hc_nn(d, alive, i, nn, dnn)
            elif i < bi and (d[i][bi] < dnn[i] or (d[i][bi] == dnn[i] and bi < nn[i])):
                nn[i] = bi
                dnn[i] = d[i][bi]
    # the leaf order: left subtree first
    if n == 1:
        h.order = [0]
        return h
    var stack: list[int] = [2 * n - 2]
    while stack.len() > 0:
        var c = stack[stack.len() - 1]
        stack.pop()
        if c < n:
            h.order.append(c)
        else:
            var m = c - n
            stack.append(int(h.merges[3 * m + 1]))
            stack.append(int(h.merges[3 * m]))
    return h

def __s_hc_nn(
    d: list[list[float]],
    alive: list[bool],
    i: int,
    nn: var list[int],
    dnn: var list[float],
):
    """Row i's nearest live neighbour after it (the first at the least
    distance), into nn[i] and dnn[i] (-1 and inf: none).

    d: the distances.
    alive: the live rows.
    i: the row.
    nn: each row's neighbour.
    dnn: each row's distance to it.
    """
    var best = -1
    var bd = inf
    var row = d[i]
    for j in range(i + 1, d.len()):
        if alive[j] and row[j] < bd:
            bd = row[j]
            best = j
    nn[i] = best
    dnn[i] = bd

def cutree(h: Hclust, k: int) -> list[int] throws ValueError:
    """Cut a clustering into k groups (R's cutree): the clusters left
    after the first n - k merges, numbered 1..k by their first member's
    position.

    h: the clustering.
    k: the group count.
    returns: each leaf's group.
    throws ValueError: k outside 1..n.
    """
    var n = h.n
    if k < 1 or k > n:
        raise ValueError("std.stats: cutree: k must lie in 1..n")
    var parent: list[int] = []
    for i in range(2 * n - 1):
        parent.append(i)
    for m in range(n - k):
        var a = int(h.merges[3 * m])
        var b = int(h.merges[3 * m + 1])
        parent[a] = n + m
        parent[b] = n + m
    var out: list[int] = []
    var label: dict[int, int] = {}
    for i in range(n):
        var r = i
        while parent[r] != r:
            r = parent[r]
        if not label.contains(r):
            label[r] = label.len() + 1
        out.append(label[r])
    return out

# ---------------------------------------------------------------- kernel density

def bw_nrd0(xs: list[float]) -> float:
    """R's default bandwidth, bw.nrd0: 0.9 min(sd, IQR / 1.34)
    n^(-1/5) (Silverman's rule of thumb).

    xs: the values.
    returns: the bandwidth.
    """
    var n = xs.len()
    if n < 2:
        return 1.0
    var s = sd(xs)
    var lo = __s_min(s, iqr(xs) / 1.34)
    if lo <= 0.0:
        lo = s
    if lo <= 0.0:
        lo = __s_abs(xs[0])
    if lo <= 0.0:
        lo = 1.0
    return 0.9 * lo * (float(n) ** (-0.2))

def bw_nrd(xs: list[float]) -> float:
    """R's bw.nrd (Scott's variation): 1.06 min(sd, IQR / 1.34)
    n^(-1/5).

    xs: the values.
    returns: the bandwidth.
    """
    var n = xs.len()
    var lo = __s_min(sd(xs), iqr(xs) / 1.34)
    return 1.06 * lo * (float(n) ** (-0.2))

def kde(xs: list[float], at: list[float], bw: float = 0.0) -> list[float]:
    """A Gaussian kernel density evaluated exactly at given points (R's
    density() bins the data and uses an FFT; the two agree to about
    1e-3 relative).

    xs: the values.
    at: where to evaluate.
    bw: the bandwidth (0: bw_nrd0).
    returns: the density at each point.
    """
    var h = bw
    if h <= 0.0:
        h = bw_nrd0(xs)
    var c = 1.0 / (float(xs.len()) * h * sqrt(2.0 * pi))
    var out: list[float] = []
    for x in at:
        var s = 0.0
        for v in xs:
            var z = (x - v) / h
            if z < 9.0 and z > -9.0:
                s = s + exp(-0.5 * z * z)
        out.append(s * c)
    return out
