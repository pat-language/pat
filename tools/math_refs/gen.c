/* tests/data/math/erf.txt.gz and erfc.txt.gz (tests/math_correctly_rounded.rs):
 * MPFR's correctly rounded erf and erfc, round to nearest, at binary64's
 * and binary32's precision and exponent ranges (subnormals included).
 * Made with MPFR 4.2.2 (Homebrew) and CORE-MATH at the vendored commit.
 *
 * Build, from the repository's root (MPFR and GMP installed; on Linux
 * drop the -I/-L or point them at the install):
 *
 *   cc -O2 -o /tmp/math_refs tools/math_refs/gen.c \
 *      runtime/vendor/core-math/src/binary64/erf/erf.c \
 *      runtime/vendor/core-math/src/binary64/erfc/erfc.c \
 *      runtime/vendor/core-math/src/binary32/erf/erff.c \
 *      runtime/vendor/core-math/src/binary32/erfc/erfcf.c \
 *      -I/opt/homebrew/include -L/opt/homebrew/lib -lmpfr -lgmp -lpthread
 *
 * Run, with CORE-MATH's worst-case file of the function (src/binary64/
 * erf/erf.wc or erfc/erfc.wc at the vendored commit, not vendored):
 *
 *   /tmp/math_refs erf erf.wc | gzip -9 -n > tests/data/math/erf.txt.gz
 *   /tmp/math_refs erf erf.wc full > erf.txt     every worst case, for
 *                                                PAT_MATH_FULL
 *   /tmp/math_refs erf check32                   cr_erff against MPFR on
 *                                                all 2^32 float32 inputs
 *
 * What it writes, one case a line, in the test's format (`s|w|r x y`,
 * binary64 hex; `f x y`, binary32 hex): 56 specials; the 3,000 inputs of
 * the worst-case file (both signs for erf, an odd function) whose exact
 * value lies nearest the middle of two doubles (MPFR at 400 bits); 2,000
 * random doubles (a fixed seed: half where the function varies, half any
 * bits); the float32 inputs whose double result (CORE-MATH's) is exactly a
 * float32 midpoint, found by an exhaustive search on 12 threads; 27
 * float32 specials and 1,000 random float32. The same seed gives the same
 * file. */
#include <math.h>
#include <mpfr.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

double cr_erf(double);
double cr_erfc(double);
float cr_erff(float);
float cr_erfcf(float);

static int is_erfc;

static int mf(mpfr_t y, const mpfr_t x, mpfr_rnd_t r) { return is_erfc ? mpfr_erfc(y, x, r) : mpfr_erf(y, x, r); }

static uint64_t b64(double d) { uint64_t u; memcpy(&u, &d, 8); return u; }
static uint32_t b32(float f) { uint32_t u; memcpy(&u, &f, 4); return u; }

/* MPFR's f(x) rounded to nearest at binary64 (subnormals included) */
static double ref64(double x) {
    mpfr_exp_t emin = mpfr_get_emin(), emax = mpfr_get_emax();
    mpfr_set_emin(-1073);
    mpfr_set_emax(1024);
    mpfr_t a, y;
    mpfr_init2(a, 53);
    mpfr_init2(y, 53);
    mpfr_set_d(a, x, MPFR_RNDN);
    int inex = mf(y, a, MPFR_RNDN);
    inex = mpfr_subnormalize(y, inex, MPFR_RNDN);
    double d = mpfr_get_d(y, MPFR_RNDN);
    mpfr_clears(a, y, (mpfr_ptr)0);
    mpfr_set_emin(emin);
    mpfr_set_emax(emax);
    return d;
}

/* at binary32 */
static float ref32(float x) {
    mpfr_exp_t emin = mpfr_get_emin(), emax = mpfr_get_emax();
    mpfr_set_emin(-148);
    mpfr_set_emax(128);
    mpfr_t a, y;
    mpfr_init2(a, 24);
    mpfr_init2(y, 24);
    mpfr_set_flt(a, x, MPFR_RNDN);
    int inex = mf(y, a, MPFR_RNDN);
    inex = mpfr_subnormalize(y, inex, MPFR_RNDN);
    float f = mpfr_get_flt(y, MPFR_RNDN);
    mpfr_clears(a, y, (mpfr_ptr)0);
    mpfr_set_emin(emin);
    mpfr_set_emax(emax);
    return f;
}

/* how close f(x) lies to the middle of two doubles: |frac(y / ulp) - 1/2|
 * (smaller is harder to round to nearest) */
static double hardness(double x) {
    mpfr_t a, y, u, t;
    mpfr_inits2(400, a, y, u, t, (mpfr_ptr)0);
    mpfr_set_d(a, x, MPFR_RNDN);
    mf(y, a, MPFR_RNDN);
    double r = 1.0;
    if (mpfr_regular_p(y)) {
        long e = mpfr_get_exp(y); /* y = m * 2^e, m in [1/2, 1) */
        long ue = e - 53;
        if (ue < -1074) ue = -1074;
        mpfr_abs(t, y, MPFR_RNDN);
        mpfr_div_2si(t, t, ue, MPFR_RNDN); /* exact: a power of two */
        mpfr_frac(u, t, MPFR_RNDN);
        mpfr_sub_d(u, u, 0.5, MPFR_RNDN);
        mpfr_abs(u, u, MPFR_RNDN);
        r = mpfr_get_d(u, MPFR_RNDN);
    }
    mpfr_clears(a, y, u, t, (mpfr_ptr)0);
    return r;
}

typedef struct { double x, h; } Hard;

static int by_hardness(const void *p, const void *q) {
    double a = ((const Hard *)p)->h, b = ((const Hard *)q)->h;
    return a < b ? -1 : a > b;
}

static int cmp_d(const void *p, const void *q) {
    uint64_t a = b64(*(const double *)p), b = b64(*(const double *)q);
    return a < b ? -1 : a > b;
}

static uint64_t rng = 0x9e3779b97f4a7c15ull;
static uint64_t next(void) {
    rng ^= rng << 13;
    rng ^= rng >> 7;
    rng ^= rng << 17;
    return rng;
}

static double fn64(double x) { return is_erfc ? cr_erfc(x) : cr_erf(x); }
static float fn32(float x) { return is_erfc ? cr_erfcf(x) : cr_erff(x); }

/* float32 inputs whose double result is the middle of two float32 values */
#define NT 12
static uint32_t *mids[NT];
static size_t nmids[NT], capmids[NT];
static uint64_t bad32[NT];
static int check32;

static void *search(void *arg) {
    long k = (long)arg;
    uint64_t lo = ((uint64_t)1 << 32) * k / NT, hi = ((uint64_t)1 << 32) * (k + 1) / NT;
    for (uint64_t i = lo; i < hi; i++) {
        uint32_t w = (uint32_t)i;
        float x;
        memcpy(&x, &w, 4);
        if (isnan(x)) continue;
        if (check32) {
            float got = fn32(x), want = ref32(x);
            if (b32(got) != b32(want)) {
                bad32[k]++;
                if (bad32[k] < 5) fprintf(stderr, "cr_%sf(%a) = %a, MPFR %a\n", is_erfc ? "erfc" : "erf", x, got, want);
            }
            continue;
        }
        double d = fn64((double)x);
        float f = (float)d;
        if ((double)f == d || isinf(f)) continue;
        float g = nextafterf(f, d > (double)f ? INFINITY : -INFINITY);
        if (((double)f + (double)g) / 2 == d) {
            if (nmids[k] == capmids[k]) {
                capmids[k] = capmids[k] ? 2 * capmids[k] : 1024;
                mids[k] = realloc(mids[k], capmids[k] * 4);
            }
            mids[k][nmids[k]++] = w;
        }
    }
    return NULL;
}

static void all32(void) {
    pthread_t t[NT];
    for (long k = 0; k < NT; k++) pthread_create(&t[k], NULL, search, (void *)k);
    for (long k = 0; k < NT; k++) pthread_join(t[k], NULL);
}

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    is_erfc = strcmp(argv[1], "erfc") == 0;
    if (strcmp(argv[2], "check32") == 0) {
        check32 = 1;
        all32();
        uint64_t n = 0;
        for (int k = 0; k < NT; k++) n += bad32[k];
        printf("cr_%sf: %llu of the 2^32 float32 inputs (NaNs left out) differ from MPFR\n", argv[1], (unsigned long long)n);
        return n != 0;
    }
    int full = argc > 3 && strcmp(argv[3], "full") == 0;
    /* the worst cases */
    FILE *wc = fopen(argv[2], "r");
    if (!wc) return 2;
    size_t nw = 0, cw = 1 << 16;
    double *ws = malloc(cw * 8);
    char line[256];
    while (fgets(line, sizeof line, wc)) {
        if (line[0] == '#' || line[0] == '\n') continue;
        char *end;
        double x = strtod(line, &end);
        if (end == line) continue;
        if (nw == cw) ws = realloc(ws, (cw *= 2) * 8);
        ws[nw++] = x;
        /* the file lists |x| for an odd function: both signs */
        if (!is_erfc && x != 0) {
            if (nw == cw) ws = realloc(ws, (cw *= 2) * 8);
            ws[nw++] = -x;
        }
    }
    fclose(wc);
    qsort(ws, nw, 8, cmp_d);
    size_t u = 0;
    for (size_t i = 0; i < nw; i++)
        if (u == 0 || b64(ws[i]) != b64(ws[u - 1])) ws[u++] = ws[i];
    nw = u;
    if (full) {
        for (size_t i = 0; i < nw; i++) printf("w %016llx %016llx\n", (unsigned long long)b64(ws[i]), (unsigned long long)b64(ref64(ws[i])));
        return 0;
    }
    /* the specials */
    double sp[] = {0.0, -0.0, INFINITY, -INFINITY, NAN, 0x1p-1074, -0x1p-1074, 0x0.fffffffffffffp-1022, -0x0.fffffffffffffp-1022,
                   0x1p-1022, -0x1p-1022, 0x1.fffffffffffffp+1023, -0x1.fffffffffffffp+1023, 1.0, -1.0, 0.5, -0.5, 2.0, -2.0, 3.0, -3.0,
                   0.1, -0.1, 1e-300, -1e-300, 0x1p-28, -0x1p-28, 0x1p-54, 3.141592653589793, 4.0, -4.0, 5.0, -5.0,
                   5.9215871957945065, 5.921587195794507, -5.9215871957945065, 6.0, -6.0, 10.0, -10.0, 26.0, 26.55, 26.6, 27.0,
                   27.2, 27.226, 27.2264, 27.23, 28.0, -28.0, 1e10, -1e10, 1e300, -1e300, 0.4769362762044699, -0.4769362762044699};
    for (size_t i = 0; i < sizeof sp / sizeof sp[0]; i++) printf("s %016llx %016llx\n", (unsigned long long)b64(sp[i]), (unsigned long long)b64(ref64(sp[i])));
    /* the 3,000 hardest worst cases */
    Hard *hs = malloc(nw * sizeof(Hard));
    for (size_t i = 0; i < nw; i++) { hs[i].x = ws[i]; hs[i].h = hardness(ws[i]); }
    qsort(hs, nw, sizeof(Hard), by_hardness);
    size_t nh = nw < 3000 ? nw : 3000;
    fprintf(stderr, "%s: %zu worst cases; the hardest %.3g, the %zuth %.3g (%.1f identical bits after the round bit)\n", argv[1], nw, hs[0].h, nh, hs[nh - 1].h, -log2(hs[nh - 1].h) - 1);
    for (size_t i = 0; i < nh; i++) printf("w %016llx %016llx\n", (unsigned long long)b64(hs[i].x), (unsigned long long)b64(ref64(hs[i].x)));
    /* 2,000 random inputs: half where the function varies, half any bits */
    for (int i = 0; i < 2000; i++) {
        double x;
        if (i < 1000) {
            double t = (double)(next() >> 11) * 0x1p-53;
            x = is_erfc ? -6.0 + 34.0 * t : -6.0 + 12.0 * t;
        } else {
            uint64_t w = next();
            memcpy(&x, &w, 8);
            if (isnan(x)) { i--; continue; }
        }
        printf("r %016llx %016llx\n", (unsigned long long)b64(x), (unsigned long long)b64(ref64(x)));
    }
    /* float32: the midpoint inputs, the specials, 1,000 random */
    all32();
    size_t nm = 0;
    for (int k = 0; k < NT; k++) {
        nm += nmids[k];
        for (size_t i = 0; i < nmids[k]; i++) {
            float x;
            memcpy(&x, &mids[k][i], 4);
            printf("f %08x %08x\n", mids[k][i], b32(ref32(x)));
        }
    }
    fprintf(stderr, "%s: %zu float32 inputs whose double result is a float32 midpoint\n", argv[1], nm);
    float sp32[] = {0.0f, -0.0f, INFINITY, -INFINITY, NAN, 0x1p-149f, -0x1p-149f, 0x1p-126f, 0x1.fffffep+127f, -0x1.fffffep+127f,
                    1.0f, -1.0f, 0.5f, 2.0f, 3.0f, -3.0f, 0.1f, 3.9192059f, 3.92f, 4.0f, -4.0f, 9.0f, 9.19f, 10.0f, 10.06f, 10.1f, 11.0f};
    for (size_t i = 0; i < sizeof sp32 / sizeof sp32[0]; i++) printf("f %08x %08x\n", b32(sp32[i]), b32(ref32(sp32[i])));
    for (int i = 0; i < 1000; i++) {
        float x;
        if (i < 500) {
            double t = (double)(next() >> 11) * 0x1p-53;
            x = (float)(is_erfc ? -4.0 + 15.0 * t : -4.5 + 9.0 * t);
        } else {
            uint32_t w = (uint32_t)next();
            memcpy(&x, &w, 4);
            if (isnan(x)) { i--; continue; }
        }
        printf("f %08x %08x\n", b32(x), b32(ref32(x)));
    }
    return 0;
}
