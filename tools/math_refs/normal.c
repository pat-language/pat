/* tests/data/math/erfinv.txt.gz, erfcinv.txt.gz, ndtr.txt.gz and
 * ndtri.txt.gz (tests/math_correctly_rounded.rs), and the check of
 * runtime/c/erfinv.c against MPFR: erfinv, erfcinv, ndtr (the standard
 * normal's distribution function) and ndtri (its quantile), correctly
 * rounded to nearest at binary64 and binary32 (subnormals included).
 *
 * Build, from the repository's root (MPFR and GMP installed; on Linux drop
 * the -I/-L or point them at the install):
 *
 *   cc -O2 -DPAT_ERFINV_STATS -o /tmp/normal_refs tools/math_refs/normal.c \
 *      runtime/c/erfinv.c -I/opt/homebrew/include -L/opt/homebrew/lib \
 *      -lmpfr -lgmp -lpthread -lm
 *
 * Run:
 *
 *   /tmp/normal_refs erfinv gen | gzip -9 -n > tests/data/math/erfinv.txt.gz
 *   /tmp/normal_refs erfinv check 1000000      runtime/c/erfinv.c against
 *                                               MPFR on random inputs: the
 *                                               misrounded count, the fast
 *                                               path's failures, the
 *                                               undecided ones
 *   /tmp/normal_refs erfinv check32 1000000    the same at binary32
 *
 * The reference: ndtr is MPFR's erfc(-z / sqrt(2)) / 2 at 256 and 384 bits,
 * both rounded to the float (Ziv: they must agree). For an inverse g of an
 * increasing or decreasing f (erf, erfc, ndtr), y is the correctly rounded
 * g(t) exactly when t lies strictly between f at the two midpoints around y
 * (y +- half an ulp, exact in MPFR): f is evaluated there at 256 bits and
 * compared with t, an undecided comparison (|f(m) - t| < 2^-240 |t|) is
 * counted and reported. A wrong y is followed ulp by ulp to the right one.
 * No inverse is computed by MPFR, which has none of them.
 *
 * What gen writes, one case a line, in the test's format (`s|w|r x y`,
 * binary64 hex; `f x y`, binary32 hex): the specials (signed zeros, the
 * domain's ends and beyond, NaN and the infinities, subnormals, 1e-300,
 * the neighbours of 1/2, 1 and 2, the tails); the 2,000 inputs, among
 * 400,000 random ones, whose exact result lies nearest the middle of two
 * doubles; 2,000 random doubles; 1,000 random float32 and the float32
 * specials. A fixed seed: the same file each time. */
#include <math.h>
#include <mpfr.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

double pat_erfinv(double), pat_erfcinv(double), pat_ndtr(double), pat_ndtri(double);
float pat_erfinvf(float), pat_erfcinvf(float), pat_ndtrf(float), pat_ndtrif(float);
extern long pat_erfinv_level2, pat_erfinv_undecided;

static int fn; /* 0 erfinv, 1 erfcinv, 2 ndtr, 3 ndtri */
static const char *names[] = {"erfinv", "erfcinv", "ndtr", "ndtri"};

static uint64_t b64(double d) { uint64_t u; memcpy(&u, &d, 8); return u; }
static uint32_t b32(float f) { uint32_t u; memcpy(&u, &f, 4); return u; }
static double d64(uint64_t u) { double d; memcpy(&d, &u, 8); return d; }
static float f32(uint32_t u) { float f; memcpy(&f, &u, 4); return f; }

static double imp64(double x) {
    switch (fn) {
    case 0: return pat_erfinv(x);
    case 1: return pat_erfcinv(x);
    case 2: return pat_ndtr(x);
    default: return pat_ndtri(x);
    }
}

static float imp32(float x) {
    switch (fn) {
    case 0: return pat_erfinvf(x);
    case 1: return pat_erfcinvf(x);
    case 2: return pat_ndtrf(x);
    default: return pat_ndtrif(x);
    }
}

/* Φ(m) = erfc(-m / sqrt(2)) / 2 at the precision of y */
static void phi(mpfr_t y, const mpfr_t m) {
    mpfr_prec_t p = mpfr_get_prec(y) + 20;
    mpfr_t a, s;
    mpfr_inits2(p, a, s, (mpfr_ptr)0);
    mpfr_sqrt_ui(s, 2, MPFR_RNDN);
    mpfr_div(a, m, s, MPFR_RNDN);
    mpfr_neg(a, a, MPFR_RNDN);
    mpfr_erfc(a, a, MPFR_RNDN);
    mpfr_div_2ui(y, a, 1, MPFR_RNDN);
    mpfr_clears(a, s, (mpfr_ptr)0);
}

/* the forward function of the inverse under test */
static void fwd(mpfr_t y, const mpfr_t m) {
    if (fn == 0)
        mpfr_erf(y, m, MPFR_RNDN);
    else if (fn == 1)
        mpfr_erfc(y, m, MPFR_RNDN);
    else
        phi(y, m);
}

/* ndtr's reference at precision p (53 or 24), with Ziv's check: *ok = 0
 * when 256 and 384 bits disagree */
static double ref_ndtr(double z, int p, int *ok) {
    *ok = 1;
    if (isnan(z)) return z;
    double r[2];
    for (int k = 0; k < 2; k++) {
        mpfr_t a, y;
        mpfr_init2(a, 64);
        mpfr_init2(y, k ? 384 : 256);
        mpfr_set_d(a, z, MPFR_RNDN);
        phi(y, a);
        mpfr_exp_t emin = mpfr_get_emin(), emax = mpfr_get_emax();
        mpfr_t o;
        mpfr_init2(o, p);
        mpfr_set_emin(p == 53 ? -1073 : -148);
        mpfr_set_emax(p == 53 ? 1024 : 128);
        int inex = mpfr_set(o, y, MPFR_RNDN);
        inex = mpfr_check_range(o, inex, MPFR_RNDN);
        mpfr_subnormalize(o, inex, MPFR_RNDN);
        r[k] = p == 53 ? mpfr_get_d(o, MPFR_RNDN) : mpfr_get_flt(o, MPFR_RNDN);
        mpfr_set_emin(emin);
        mpfr_set_emax(emax);
        mpfr_clears(a, y, o, (mpfr_ptr)0);
    }
    if (b64(r[0]) != b64(r[1])) *ok = 0;
    return r[1];
}

/* the neighbour of y toward +inf (dir 1) or -inf at precision p */
static double step(double y, int dir, int p) {
    if (p == 53) return nextafter(y, dir > 0 ? INFINITY : -INFINITY);
    return nextafterf((float)y, dir > 0 ? INFINITY : -INFINITY);
}

/* sign of f(m) - t, m the midpoint of y and its neighbour in dir; *und
 * set when undecided. *dist the |f(m) - t| / |t| */
static int side(double y, int dir, double t, int p, int *und, double *dist) {
    double n = step(y, dir, p);
    if (isinf(n)) return dir; /* beyond the largest float: f there is past t */
    mpfr_t m, v, tt;
    mpfr_init2(m, 64);
    mpfr_init2(v, 256);
    mpfr_init2(tt, 64);
    mpfr_set_d(m, y, MPFR_RNDN);
    mpfr_add_d(m, m, n, MPFR_RNDN); /* exact at 64 bits */
    mpfr_div_2ui(m, m, 1, MPFR_RNDN);
    fwd(v, m);
    mpfr_set_d(tt, t, MPFR_RNDN);
    mpfr_sub(v, v, tt, MPFR_RNDN);
    int s = mpfr_sgn(v);
    mpfr_abs(v, v, MPFR_RNDN);
    mpfr_div_d(v, v, fabs(t) > 0 ? fabs(t) : 1.0, MPFR_RNDN);
    *dist = mpfr_get_d(v, MPFR_RNDN);
    if (*dist < 0x1p-240) *und = 1;
    mpfr_clears(m, v, tt, (mpfr_ptr)0);
    return s;
}

/* the correctly rounded inverse at t, starting from a candidate; *hard the
 * distance of the exact value from the nearest midpoint (fraction of the
 * interval of f between the midpoints); *und set when undecided */
static double ref_inv(double t, double y, int p, double *hard, int *und) {
    *und = 0;
    *hard = 1;
    if (isnan(y) || isinf(y)) return y; /* domain ends and NaN: the specials check them */
    /* the exact zeros: erfinv(0), erfcinv(1), ndtri(1/2) */
    if ((fn == 0 && t == 0) || (fn == 1 && t == 1) || (fn == 3 && t == 0.5)) return fn == 0 ? t : 0.0;
    /* the forward function increases for erfinv and ndtri, decreases for erfcinv */
    int inc = fn != 1;
    for (int it = 0; it < 64; it++) {
        double dl, dh;
        int sl = side(y, -1, t, p, und, &dl), sh = side(y, 1, t, p, und, &dh);
        /* increasing: f(m_lo) < t < f(m_hi) */
        int lo_ok = inc ? sl < 0 : sl > 0, hi_ok = inc ? sh > 0 : sh < 0;
        if (lo_ok && hi_ok) {
            double w = dl + dh;
            *hard = (dl < dh ? dl : dh) / (w > 0 ? w : 1);
            return y;
        }
        y = step(y, lo_ok ? 1 : -1, p);
    }
    *und = 2;
    return y;
}

static uint64_t rng = 0x9e3779b97f4a7c15ull;
static uint64_t next(uint64_t *s) {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    return *s;
}

/* a random input of the function's domain: half uniform over its range,
 * half random bits (every binade alike) */
static double rnd_in(uint64_t *s) {
    uint64_t u = next(s);
    double unif = (double)(u >> 11) * 0x1p-53; /* [0, 1) */
    int bits = next(s) & 1;
    uint64_t r = next(s);
    double rb = d64(r & 0x3fffffffffffffffull); /* [0, 2) by bits */
    while (rb >= 1.0 || rb == 0.0) {
        r = next(s);
        rb = d64(r & 0x3fefffffffffffffull);
    }
    double sg = (u & 1) ? -1.0 : 1.0;
    switch (fn) {
    case 0: return bits ? sg * rb : sg * unif;
    case 1: return bits ? ((u & 2) ? 2.0 - rb : rb) : 2.0 * unif;
    case 2: return bits ? sg * 39.0 * rb : -39.0 + 48.5 * unif;
    default: return bits ? ((u & 2) ? 1.0 - rb : rb) : unif;
    }
}

static int in_domain(double x) {
    switch (fn) {
    case 0: return x > -1 && x < 1;
    case 1: return x > 0 && x < 2;
    case 2: return !isnan(x);
    default: return x > 0 && x < 1;
    }
}

/* the reference at precision p of x; *hard, *und as ref_inv's */
static double ref(double x, int p, double *hard, int *und) {
    *hard = 1;
    *und = 0;
    if (fn == 2) {
        int ok;
        double r = ref_ndtr(x, p, &ok);
        *und = !ok;
        return r;
    }
    double y = p == 53 ? imp64(x) : imp32((float)x);
    if (!in_domain(x)) return y;
    return ref_inv(x, y, p, hard, und);
}

typedef struct {
    int p;
    long n, start;
    long bad, und;
    double maxhard;
} Job;

static void *check_job(void *v) {
    Job *j = v;
    uint64_t s = rng + 0x100000001b3ull * (uint64_t)(j->start + 1);
    for (long i = 0; i < j->n; i++) {
        double x = rnd_in(&s);
        if (j->p == 24) x = (float)x;
        if (!in_domain(x) && fn != 2) continue;
        double h;
        int und;
        double r = ref(x, j->p, &h, &und);
        double y = j->p == 53 ? imp64(x) : imp32((float)x);
        if (und) j->und++;
        if (b64(r) != b64(y)) {
            if (j->bad < 10) fprintf(stderr, "%s(%a): %a, MPFR %a\n", names[fn], x, y, r);
            j->bad++;
        }
    }
    return 0;
}

static void check(int p, long n) {
    int nt = 8;
    pthread_t th[8];
    Job jobs[8];
    for (int i = 0; i < nt; i++) {
        jobs[i] = (Job){p, n / nt, i, 0, 0, 0};
        pthread_create(&th[i], 0, check_job, &jobs[i]);
    }
    long bad = 0, und = 0;
    for (int i = 0; i < nt; i++) {
        pthread_join(th[i], 0);
        bad += jobs[i].bad;
        und += jobs[i].und;
    }
    printf("%s binary%d: %ld random inputs, %ld misrounded, %ld undecided by MPFR; "
           "runtime/c/erfinv.c: %ld to the accurate level, %ld undecided there\n",
           names[fn], p == 53 ? 64 : 32, n / nt * nt, bad, und, pat_erfinv_level2, pat_erfinv_undecided);
}

typedef struct { double x, h; } Hard;
static int by_hard(const void *a, const void *b) {
    double u = ((const Hard *)a)->h, v = ((const Hard *)b)->h;
    return u < v ? -1 : u > v;
}

typedef struct {
    long n, start;
    Hard *out;
} GJob;

static void *gen_job(void *v) {
    GJob *j = v;
    uint64_t s = rng ^ (0x51ed27ull * (uint64_t)(j->start + 7));
    for (long i = 0; i < j->n; i++) {
        double x;
        do x = rnd_in(&s); while (!in_domain(x));
        double h = 1;
        int und;
        if (fn == 2) {
            /* ndtr: the distance of Φ(x) from a midpoint, at 256 bits */
            mpfr_t a, y, u;
            mpfr_init2(a, 64);
            mpfr_inits2(256, y, u, (mpfr_ptr)0);
            mpfr_set_d(a, x, MPFR_RNDN);
            phi(y, a);
            if (mpfr_regular_p(y)) {
                long e = mpfr_get_exp(y), ue = e - 53;
                if (ue < -1074) ue = -1074;
                mpfr_div_2si(y, y, ue, MPFR_RNDN);
                mpfr_frac(u, y, MPFR_RNDN);
                mpfr_sub_d(u, u, 0.5, MPFR_RNDN);
                mpfr_abs(u, u, MPFR_RNDN);
                h = mpfr_get_d(u, MPFR_RNDN);
            }
            mpfr_clears(a, y, u, (mpfr_ptr)0);
        } else {
            ref(x, 53, &h, &und);
        }
        j->out[i] = (Hard){x, h};
    }
    return 0;
}

static void line64(char t, double x) {
    double h;
    int und;
    double y = ref(x, 53, &h, &und);
    if (und) fprintf(stderr, "undecided: %a\n", x);
    printf("%c %016llx %016llx\n", t, (unsigned long long)b64(x), (unsigned long long)b64(y));
}

static void line32(float x) {
    double h;
    int und;
    float y = (float)ref(x, 24, &h, &und);
    if (und) fprintf(stderr, "undecided: %a\n", x);
    printf("f %08x %08x\n", b32(x), b32(y));
}

static void gen(void) {
    static const double common[] = {0.0, -0.0, NAN, INFINITY, -INFINITY, 0x1p-1074, 0x1p-1022, 0x1.fffffffffffffp-1023, 1e-300, 1e-200, 1e-100, 1e-20,
                                    0x1p-60, 0x1.0000000000001p-60, 0x1.fffffffffffffp-61, 1e-10, 0.1, 0.25, 0.5, 0x1.fffffffffffffp-2,
                                    0x1.0000000000001p-1, 0.75, 0.9, 0.99, 0x1.fffffffffffffp-1, 0x1.ffffffffffffep-1, 1.0, 0x1.0000000000001p+0,
                                    1.5, 0x1.7ffffffffffffp+0, 0x1.8000000000001p+0, 0x1.fffffffffffffp+0, 2.0, 0x1.0000000000001p+1, 3.0, -0.5,
                                    -0x1.fffffffffffffp-1, -1.0, -0x1.0000000000001p+0, -1e-300, -0x1p-1074, -2.0, 1e300, -1e300};
    for (size_t i = 0; i < sizeof common / sizeof *common; i++) line64('s', common[i]);
    static const double nd[] = {-38.4, -38.46, -38.47, -38.48, -38.5, -38.52, -40.0, -37.5, -37.0, -30.0, -27.0, -20.0, -10.0, -8.0, -5.0,
                                -3.0, -2.0, -1.0, -0x1p-60, -0x1p-50, 1.0, 1.96, 0x1p-50, 2.0, 5.0, 8.0, 8.29, 8.3, 9.0, 0x1.2000000000001p+3, 10.0, 40.0};
    if (fn == 2)
        for (size_t i = 0; i < sizeof nd / sizeof *nd; i++) line64('s', nd[i]);
    static const double tails[] = {1e-320, 1e-310, 1e-250, 1e-150, 1e-50, 1e-16, 1e-6, 0.001, 0.025, 0.975, 0.999, 1 - 1e-6, 1 - 1e-12};
    for (size_t i = 0; i < sizeof tails / sizeof *tails; i++) {
        line64('s', tails[i]);
        if (fn == 1) line64('s', 2.0 - tails[i]);
        if (fn == 0) line64('s', -tails[i]);
    }
    /* the hardest of 400,000 random inputs */
    enum { N = 400000, NT = 8 };
    Hard *all = malloc(sizeof(Hard) * N);
    pthread_t th[NT];
    GJob jobs[NT];
    for (int i = 0; i < NT; i++) {
        jobs[i] = (GJob){N / NT, i, all + i * (N / NT)};
        pthread_create(&th[i], 0, gen_job, &jobs[i]);
    }
    for (int i = 0; i < NT; i++) pthread_join(th[i], 0);
    qsort(all, N, sizeof(Hard), by_hard);
    for (int i = 0; i < 2000; i++) line64('w', all[i].x);
    free(all);
    uint64_t s = rng;
    for (int i = 0; i < 2000; i++) {
        double x;
        do x = rnd_in(&s); while (!in_domain(x));
        line64('r', x);
    }
    static const float c32[] = {0.0f, -0.0f, NAN, INFINITY, -INFINITY, 0x1p-149f, 0x1p-126f, 0.5f, 0x1.fffffep-2f, 0x1.000002p-1f,
                                0x1.fffffep-1f, 1.0f, 1.5f, 0x1.fffffep+0f, 2.0f, -1.0f, -0.5f, 1e-30f, 1e-40f, 0.975f, 0.025f};
    for (size_t i = 0; i < sizeof c32 / sizeof *c32; i++) line32(c32[i]);
    for (int i = 0; i < 1000; i++) {
        double x;
        do x = (float)rnd_in(&s); while (!in_domain(x));
        line32((float)x);
    }
}

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s erfinv|erfcinv|ndtr|ndtri gen|check N|check32 N\n", argv[0]);
        return 2;
    }
    fn = -1;
    for (int i = 0; i < 4; i++)
        if (!strcmp(argv[1], names[i])) fn = i;
    if (fn < 0) return 2;
    if (!strcmp(argv[2], "gen")) gen();
    else if (!strcmp(argv[2], "check")) check(53, argc > 3 ? atol(argv[3]) : 1000000);
    else if (!strcmp(argv[2], "check32")) check(24, argc > 3 ? atol(argv[3]) : 1000000);
    else return 2;
    return 0;
}
