/* std.math's inverse error functions and the standard normal distribution,
 * correctly rounded: erfinv, erfcinv, ndtr (Φ, the standard normal's
 * distribution function) and ndtri (Φ⁻¹, its quantile), of a float
 * (pat_erfinv ...) and of a float32 (pat_erfinvf ..., an
 * ndarray[float32]'s elements).
 *
 * CORE-MATH has none of them (commit e2e6db2d of 2026-12-04 neither). They
 * are built here on CORE-MATH's erf and erfc internals: this file includes
 * runtime/vendor/core-math/src/binary64/erfc/erfc.c, unchanged (its
 * cr_erfc renamed to keep the symbol out of the way), for its double-double
 * evaluations of erf, erfc and exp(-x^2) and their error bounds.
 *
 * The method (Ziv's): a double-double approximation v of the exact value
 * with an error bound eps, and the rounding test: v - eps and v + eps
 * round to the same float, which is then the correctly rounded result.
 * Two levels: a fast one whose bounds are CORE-MATH's proven ones
 * (cr_erf_fast 2^-68.9, cr_erfc_fast's absolute bound, the asymptotic
 * erfc's 2^-67.1, exp_1's 2^-74.1) but for exp(-x^2) beyond x^2 = 2.92,
 * exp_accurate's (a 104-bit design, taken within 2^-74 there), then, when
 * its test fails (one input in 20,000 to 50,000 for the inverses, one in
 * 700 for ndtr), an accurate one on CORE-MATH's accurate paths, whose
 * error is taken as 2^-100 relative (their target is 104 bits; CORE-MATH
 * states no bound for them). Should the accurate test fail too, the
 * result is the accurate approximation rounded: no such input is known
 * (tools/math_refs/normal.c counts them; none in the checks of
 * tests/data/math/erfinv.txt.gz and its siblings).
 *
 * The inverses: y0, a double near the root, from Giles' approximation
 * ("Approximating the erfinv function", GPU Computing Gems, 2011) or the
 * asymptotic form of erfc, refined by Newton steps; then one step in
 * double-double, y = y0 + d + y0 d^2 with d = (t - f(y0)) / f'(y0), the
 * second-order term exact for both erf and erfc (f'' = -2 y f'), the
 * third-order one bounded. erfinv(x) for |x| > 1/2 is erfcinv(1 - |x|)
 * (exact), erfcinv(q) for q in (1/2, 3/2) is erfinv(1 - q), for q > 3/2
 * -erfcinv(2 - q); ndtri(p) is -sqrt(2) erfcinv(2 p) and ndtr(z) is
 * erfc(-z / sqrt(2)) / 2, the argument a double-double and erfc's Taylor
 * expansion to second order around its high part. Results in the
 * subnormal range are rounded once, at their own precision. */

#define cr_erfc pat_erfinv_cm_erfc
#include "../vendor/core-math/src/binary64/erfc/erfc.c"
#undef cr_erfc

#include <math.h>

/* 2/sqrt(pi) and sqrt(pi)/2 (triple), 1/sqrt(2), sqrt(2) */
#define TSP_H 0x1.20dd750429b6dp+0
#define SP2_H 0x1.c5bf891b4ef6bp-1
#define SP2_M -0x1.618f13eb7ca89p-55
#define SP2_L -0x1.b1f0071b7aae4p-111
#define IS2_H 0x1.6a09e667f3bcdp-1
#define IS2_L -0x1.bdd3413b26456p-55
#define S2_H 0x1.6a09e667f3bcdp+0
#define S2_L -0x1.bdd3413b26456p-54

/* the error bound (relative) taken for CORE-MATH's accurate paths */
#define ACC 0x1p-100

#ifdef PAT_ERFINV_STATS
long pat_erfinv_level2, pat_erfinv_undecided;
#define STAT(v) __atomic_fetch_add(&(v), 1, __ATOMIC_RELAXED)
#else
#define STAT(v) ((void)0)
#endif

/* The float of precision p (53, or 24) nearest to v = 2^e (h + l) > 0,
 * given |v - exact| <= 2^e err, emin the exponent of the least subnormal
 * (-1074, -149): *ok is 0 when the rounding is not decided. */
static double round_sdd(double h, double l, double err, int e, int p, int emin, int *ok) {
    fast_two_sum(&h, &l, h, l);
    int k = ilogb(h);
    if (l < 0 && h == ldexp(1.0, k))
        k--; /* v lies below the power of two h */
    int q = k + e - (p - 1);
    if (q < emin)
        q = emin;
    double hv = ldexp(h, e - q), lv = ldexp(l, e - q);
    double ev = ldexp(err, e - q) + 0x1p-48;
    double n = rint(hv);
    double f = hv - n; /* exact: hv < 2^54 */
    double a = f + (lv - ev), b = f + (lv + ev);
    *ok = 1;
    if (a > -0.5 && b < 0.5)
        return ldexp(n, q);
    if (a > 0.5 && b < 1.5)
        return ldexp(n + 1.0, q);
    if (a > -1.5 && b < -0.5)
        return ldexp(n - 1.0, q);
    *ok = 0;
    double r = rint(f + lv);
    return ldexp(n + r, q);
}

/* exp(-y^2) as 2^e (h + l), relative error at most *rel; y <= 27.24.
 * exp_1 below y^2 = 2.92 (2^-74.139, proven), exp_accurate above. */
static void exp_m2(double y, double *h, double *l, int *e, double *rel) {
    double uh, ul;
    a_mul(&uh, &ul, y, y);
    if (uh < 2.92) {
        exp_1(h, l, -uh, -ul);
        *e = 0;
        *rel = 0x1p-74;
    } else {
        exp_accurate(h, l, e, -uh, -ul);
        *rel = ACC;
    }
}

/* p(1/x) with erfc(x) = exp(-x^2) p(1/x), for 0x1.713786d9c7c09p+1 < x <
 * 27.3: erfc_asympt_fast's evaluation (relative error 2^-67.184 for the
 * rounding, 2^-71.804 for the polynomial, 2^-97.9 for 1/x). */
static void asympt_fast(double *oh, double *ol, double x) {
    double h, l, yh, yl, uh, ul;
    yh = 1.0 / x;
    yl = yh * __builtin_fma(-x, yh, 1.0);
    static const double threshold[] = {0x1.d5p-4, 0x1.59da6ca291ba6p-3, 0x1.bcp-3, 0x1.0cp-2, 0x1.38p-2, 0x1.63p-2};
    int i;
    for (i = 0; i < 5 && yh > threshold[i]; i++)
        ;
    const double *p = T[i];
    a_mul(&uh, &ul, yh, yh);
    ul = __builtin_fma(2.0 * yh, yl, ul);
    double zh, zl;
    zh = p[12];
    zh = __builtin_fma(zh, uh, p[11]);
    zh = __builtin_fma(zh, uh, p[10]);
    s_mul(&h, &l, zh, uh, ul);
    fast_two_sum(&zh, &zl, p[9], h);
    zl += l;
    for (int j = 15; j >= 3; j -= 2) {
        d_mul(&h, &l, zh, zl, uh, ul);
        fast_two_sum(&zh, &zl, p[(j + 1) / 2], h);
        zl += l;
    }
    d_mul(&h, &l, zh, zl, uh, ul);
    fast_two_sum(&zh, &zl, p[0], h);
    zl += l + p[1];
    d_mul(oh, ol, zh, zl, yh, yl);
}

/* The same, erfc_asympt_accurate's evaluation, for 0x1.b59ffb450828cp+0 <
 * x < 27.3 (polynomials to 2^-105.4). */
static void asympt_acc(double *oh, double *ol, double x) {
    double h, l, yh, yl, uh, ul;
    yh = 1.0 / x;
    yl = yh * __builtin_fma(-x, yh, 1.0);
    static const double threshold[] = {0x1.45p-4, 0x1.e0p-4, 0x1.3fp-3, 0x1.95p-3, 0x1.f5p-3, 0x1.31p-2, 0x1.71p-2, 0x1.bcp-2, 0x1.0bp-1, 0x1.3p-1};
    int i;
    for (i = 0; i < 9 && yh > threshold[i]; i++)
        ;
    const double *p = Tacc[i];
    a_mul(&uh, &ul, yh, yh);
    ul = __builtin_fma(2.0 * yh, yl, ul);
    double zh, zl;
    zh = p[14 + 6 + i];
    zl = 0;
    for (int j = 27 + 2 * i; j >= 13; j -= 2) {
        a_mul(&h, &l, zh, uh);
        l = __builtin_fma(zh, ul, l);
        l = __builtin_fma(zl, uh, l);
        two_sum(&zh, &zl, p[(j - 1) / 2 + 6], h);
        zl += l;
    }
    for (int j = 11; j >= 1; j -= 2) {
        a_mul(&h, &l, zh, uh);
        l = __builtin_fma(zh, ul, l);
        l = __builtin_fma(zl, uh, l);
        two_sum(&zh, &zl, p[j - 1], h);
        zl += l + p[j];
    }
    a_mul(&uh, &ul, zh, yh);
    ul = __builtin_fma(zh, yl, ul);
    ul = __builtin_fma(zl, yh, ul);
    fast_two_sum(oh, ol, uh, ul);
}

/* erfc(y) and exp(-y^2) for 2^-61 <= y <= 27.24, both scaled by the same
 * 2^-e: erfc(y) = 2^e (fh + fl) within 2^e *ferr, exp(-y^2) = 2^e eh
 * within a relative 2^-52. level 1: the fast evaluations, 2: the
 * accurate ones. */
static void erfc_eval(double y, int level, double *fh, double *fl, double *ferr, double *eh, int *e) {
    double xh, xl, rel;
    int xe;
    exp_m2(y, &xh, &xl, &xe, &rel);
    if (level == 1 && y <= 0x1.713786d9c7c09p+1) {
        *ferr = cr_erfc_fast(fh, fl, y);
        *eh = ldexp(xh, xe);
        *e = 0;
        return;
    }
    if (level == 2 && y <= 0x1.b59ffb450828cp+0) {
        double t;
        cr_erf_accurate(fh, fl, y);
        double erf_h = *fh;
        fast_two_sum(fh, &t, 1.0, -*fh);
        *fl = t - *fl;
        *ferr = ACC * erf_h + 0x1p-103;
        *eh = ldexp(xh, xe);
        *e = 0;
        return;
    }
    double ph, pl;
    if (level == 1)
        asympt_fast(&ph, &pl, y);
    else
        asympt_acc(&ph, &pl, y);
    d_mul(fh, fl, ph, pl, xh, xl);
    *ferr = (level == 1 ? 0x1.d9p-68 : 0x1p-98) * *fh;
    *eh = xh;
    *e = xe;
}

/* One Newton step toward the root of f(y) = t: f = erf (kind 0, 0 < t <=
 * 1/2) or erfc (kind 1, 0 < t <= 1/2), from the double y0 > 0. y0 + d
 * (as *sh + *sl, within *err) approximates the root; *dd is the first
 * order correction (its size says how far y0 was): the second-order
 * term is added from |d| <= 2^-20 y0, and *err is finite from |d| <=
 * 2^-36 y0 (the bound below holds there). */
static void inv_step(int kind, double t, double y0, int level, double *sh, double *sl, double *err, double *dd) {
    double fh, fl, ferr, eh, g;
    int e;
    if (kind == 0) {
        if (level == 1) {
            ferr = cr_erf_fast(&fh, &fl, y0) * fh;
        } else {
            cr_erf_accurate(&fh, &fl, y0);
            ferr = ACC * fh;
        }
        double xh, xl, rel;
        int xe;
        exp_m2(y0, &xh, &xl, &xe, &rel);
        eh = xh;
        e = 0;
        g = TSP_H * eh;
    } else {
        erfc_eval(y0, level, &fh, &fl, &ferr, &eh, &e);
        g = -TSP_H * eh;
    }
    double tt = ldexp(t, -e);
    double rh = tt - fh; /* exact when f(y0) is within a factor 2 of t */
    double rr = rh - fl;
    double d1 = rr / g;
    double ad = fabs(d1);
    double d = d1;
    if (ad <= 0x1p-20 * y0)
        d = d1 + y0 * d1 * d1;
    if (fabs(d) <= y0)
        fast_two_sum(sh, sl, y0, d);
    else
        two_sum(sh, sl, y0, d);
    double yy = y0 + ad;
    *err = ferr / fabs(g) * 0x1.0001p+0 + ad * 0x1p-48 + y0 * ad * ad * 0x1p-46 + (0.34 + 1.34 * yy * yy) * ad * ad * ad * 1.5;
    if (!(fh <= 2.0 * tt && tt <= 2.0 * fh) || !(ad <= 0x1p-36 * y0))
        *err = INFINITY;
    *dd = d1;
}

/* y0, a double near erfinv(x) for 0 < x <= 1/2 (Giles' single-precision
 * approximation, its central branch). */
static double erfinv_start(double x) {
    double w = -log1p(-x * x) - 2.5;
    double p = 2.81022636e-08;
    p = 3.43273939e-07 + p * w;
    p = -3.5233877e-06 + p * w;
    p = -4.39150654e-06 + p * w;
    p = 0.00021858087 + p * w;
    p = -0.00125372503 + p * w;
    p = -0.00417768164 + p * w;
    p = 0.246640727 + p * w;
    p = 1.50140941 + p * w;
    return p * x;
}

/* y0, a double near erfcinv(q) for 0 < q <= 1/2 */
static double erfcinv_start(double q) {
    double w = -(log(q) + log1p(1.0 - q));
    if (w < 5.0)
        return erfinv_start(1.0 - q);
    if (w < 36.0) {
        w = sqrt(w) - 3.0;
        double p = -0.000200214257;
        p = 0.000100950558 + p * w;
        p = 0.00134934322 + p * w;
        p = -0.00367342844 + p * w;
        p = 0.00573950773 + p * w;
        p = -0.0076224613 + p * w;
        p = 0.00943887047 + p * w;
        p = 1.00167406 + p * w;
        p = 2.83297682 + p * w;
        return p * (1.0 - q);
    }
    /* erfc(y) ~ exp(-y^2) / (y sqrt(pi)) (1 - 1/(2 y^2)) */
    double L = -log(q), y = sqrt(L);
    for (int i = 0; i < 4; i++)
        y = sqrt(L - log(0x1.c5bf891b4ef6bp+0 * y) + log1p(-0.5 / (y * y)));
    return y;
}

/* The root of f(y) = t (kind 0: erf, kind 1: erfc; 0 < t <= 1/2) as a
 * double-double *h + *l within *err, by Newton steps from the start and
 * the fast evaluations; *ok when its rounding to precision p is decided,
 * else from the accurate evaluations. */
static void inv_dd(int kind, double t, double *h, double *l, double *err) {
    double y0 = kind == 0 ? erfinv_start(t) : erfcinv_start(t);
    double sh = y0, sl = 0, e = INFINITY, d1;
    double hi = kind == 0 ? 0.48 : 27.23, lo = kind == 0 ? 0x1p-61 : 0.47;
    for (int i = 0; i < 40; i++) {
        if (!(y0 >= lo))
            y0 = lo;
        if (!(y0 <= hi))
            y0 = hi;
        inv_step(kind, t, y0, 1, &sh, &sl, &e, &d1);
        if (fabs(d1) <= 0x1p-36 * y0)
            break;
        y0 = sh + sl;
    }
    *h = sh;
    *l = sl;
    *err = e;
}

/* The same at the accurate level, from the fast result. */
static void inv_dd_acc(int kind, double t, double h, double l, double *oh, double *ol, double *err) {
    double y0 = h + l, d1;
    inv_step(kind, t, y0, 2, oh, ol, err, &d1);
    if (fabs(d1) > 0x1p-36 * y0) {
        y0 = *oh + *ol;
        inv_step(kind, t, y0, 2, oh, ol, err, &d1);
    }
}

/* erfinv(x) for tiny |x| (< 2^-60): sqrt(pi)/2 x (1 + pi/12 x^2), the
 * next term below 2^-240 relative, rounded at precision p. */
static double erfinv_tiny(double x, int p, int emin) {
    double ax = fabs(x);
    int ex = ilogb(ax);
    double X = ldexp(ax, -ex); /* in [1, 2) */
    double h, l1, m1, m2, s1, s2;
    a_mul(&h, &l1, SP2_H, X);
    a_mul(&m1, &m2, SP2_M, X);
    two_sum(&s1, &s2, l1, m1);
    double lo = s2 + m2 + SP2_L * X;
    if (ax > 0x1p-500)
        lo += SP2_H * X * (0.26179938779914946 * ax * ax);
    double H, L;
    fast_two_sum(&H, &L, h, s1);
    L += lo;
    int ok;
    double r = round_sdd(H, L, 0x1p-150 * H, ex, p, emin, &ok);
    if (!ok)
        STAT(pat_erfinv_undecided);
    return copysign(r, x);
}

/* sign * the root, rounded at precision p, the accurate level when the
 * fast one does not decide. */
static double inv_round(int kind, double t, double sign, double scale_h, double scale_l, int p, int emin) {
    double h, l, err, r;
    int ok;
    inv_dd(kind, t, &h, &l, &err);
    for (int level = 1;; level++) {
        double H = h, L = l, E = err;
        if (scale_h != 1.0) {
            d_mul(&H, &L, h, l, scale_h, scale_l);
            E = err * 0x1.6a0ap+0 + fabs(H) * 0x1p-103;
        }
        r = round_sdd(H, L, E, 0, p, emin, &ok);
        if (ok || level == 2)
            break;
        STAT(pat_erfinv_level2);
        inv_dd_acc(kind, t, h, l, &h, &l, &err);
    }
    if (!ok)
        STAT(pat_erfinv_undecided);
    return sign * r;
}

static double erfinv_p(double x, int p, int emin) {
    double ax = fabs(x);
    if (!(ax <= 1.0))
        return (x - x) / (x - x); /* NaN, or out of [-1, 1] */
    if (ax == 1.0)
        return copysign(INFINITY, x);
    if (ax < 0x1p-60)
        return x == 0 ? x : erfinv_tiny(x, p, emin);
    double s = copysign(1.0, x);
    if (ax <= 0.5)
        return inv_round(0, ax, s, 1.0, 0, p, emin);
    return inv_round(1, 1.0 - ax, s, 1.0, 0, p, emin);
}

/* erfcinv(q), times scale (sqrt(2) for ndtri, with the sign) */
static double erfcinv_scaled(double q, double sign, double sh, double sl, int p, int emin) {
    if (!(q >= 0.0 && q <= 2.0))
        return (q - q) / (q - q);
    if (q == 0.0)
        return sign * INFINITY;
    if (q == 2.0)
        return -sign * INFINITY;
    if (q <= 0.5)
        return inv_round(1, q, sign, sh, sl, p, emin);
    if (q >= 1.5)
        return inv_round(1, 2.0 - q, -sign, sh, sl, p, emin);
    double x = 1.0 - q; /* exact, |x| <= 1/2, 0 or at least 2^-53 */
    if (x == 0.0)
        return 0.0;
    return inv_round(0, fabs(x), x < 0 ? -sign : sign, sh, sl, p, emin);
}

/* ndtr(z) = erfc(-z / sqrt(2)) / 2, rounded at precision p */
static double ndtr_p(double z, int p, int emin) {
    if (isnan(z))
        return z + z;
    double az = fabs(z);
    if (az < 0x1p-60)
        return 0.5;
    if (z > 9.0)
        return 1.0;
    if (z < -38.52)
        return 0.0;
    double wh, wl;
    a_mul(&wh, &wl, az, IS2_H);
    wl = __builtin_fma(az, IS2_L, wl);
    fast_two_sum(&wh, &wl, wh, wl);
    double r = 0;
    int ok = 0;
    for (int level = 1; level <= 2; level++) {
        double fh, fl, ferr, eh;
        int e;
        erfc_eval(wh, level, &fh, &fl, &ferr, &eh, &e);
        /* erfc(wh + wl) = erfc(wh) - 2/sqrt(pi) exp(-wh^2) wl (1 - wh wl) + O(wl^3) */
        double corr = TSP_H * eh * wl * (1.0 - wh * wl);
        double qh, ql;
        fast_two_sum(&qh, &ql, fh, fl - corr);
        double err = ferr + fabs(corr) * 0x1p-49 + fabs(qh) * (wh * wh + 1.0) * 0x1p-100;
        if (z < 0) {
            r = round_sdd(qh, ql, err, e - 1, p, emin, &ok);
        } else {
            double Qh = ldexp(qh, e - 1), Ql = ldexp(ql, e - 1), h, t;
            fast_two_sum(&h, &t, 1.0, -Qh);
            r = round_sdd(h, t - Ql, ldexp(err, e - 1) + 0x1p-106, 0, p, emin, &ok);
        }
        if (ok)
            return r;
        if (level == 1)
            STAT(pat_erfinv_level2);
    }
    STAT(pat_erfinv_undecided);
    return r;
}

double pat_erfinv(double x) { return erfinv_p(x, 53, -1074); }
double pat_erfcinv(double q) { return erfcinv_scaled(q, 1.0, 1.0, 0, 53, -1074); }
double pat_ndtr(double z) { return ndtr_p(z, 53, -1074); }

double pat_ndtri(double p) {
    if (!(p >= 0.0 && p <= 1.0))
        return (p - p) / (p - p);
    return erfcinv_scaled(2.0 * p, -1.0, S2_H, S2_L, 53, -1074);
}

float pat_erfinvf(float x) { return (float)erfinv_p(x, 24, -149); }
float pat_erfcinvf(float q) { return (float)erfcinv_scaled(q, 1.0, 1.0, 0, 24, -149); }
float pat_ndtrf(float z) { return (float)ndtr_p(z, 24, -149); }

float pat_ndtrif(float p) {
    if (!(p >= 0.0f && p <= 1.0f))
        return (p - p) / (p - p);
    return (float)erfcinv_scaled(2.0 * (double)p, -1.0, S2_H, S2_L, 24, -149);
}
