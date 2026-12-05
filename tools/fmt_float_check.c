/* The runtime's text of a float (runtime/c/runtime.c, pat_fmt_float:
 * Ryu's shortest digits for a float and a float32) against a search kept
 * here (ref_fmt_float: the precisions 1 to 17 tried in turn, an snprintf
 * and a read back each, the value read back rounded once to its type, and
 * at a power of two the next digits up as well: Python's repr's rule),
 * or with OLD=1 against the search pat used before (old_fmt_float,
 * verbatim: read back through a double, no digits up), to count the
 * floats whose text changed. LIST=1 prints each difference (kind, the
 * value in hex, the runtime's text, the other's) on stdout. The floats:
 *
 *   f64-random   random bit patterns (N of them)
 *   f64-binades  every exponent, the mantissa's ends and random ones
 *   f64-subnorm  the first million subnormals and their negations
 *   f64-pow10    10^k for every k a double reaches, 40 neighbours each
 *   f64-decimal  random decimals of 1 to 17 digits at every exponent
 *                (a printed value read back), 4 neighbours each
 *   f64-half     decimals of 1 to 17 digits ending in 5 (halfway between
 *                two of one digit fewer), 4 neighbours each
 *   f64-edges    0, -0, inf, nan, the extremes, the thresholds 1e16 and
 *                1e-4 (and 2^53), and the powers of two, 8 neighbours each
 *   f32-all      every float32 bit pattern
 *   f16-all      every float16 bit pattern
 *   bf16-all     every bfloat16 bit pattern
 *
 * Run by tools/fmt_float_check.sh (N, and THREADS: the processes). Exit
 * status 0 when every text is the same. */

#include <math.h>
#include <sys/wait.h>
#include <unistd.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int64_t pat_fmt_float(double v, int64_t tag, char *out);
double pat_num_round(int64_t tag, double x);

enum { TAG_FLOAT = 1, TAG_F16 = 32, TAG_BF16 = 33, TAG_F32 = 34 };

/* the runtime's pat_fmt_float before Ryu, verbatim but for num_round */
static int64_t old_fmt_float(double v, int64_t tag, char *out) {
    if (isfinite(v) && v == floor(v) && fabs(v) < 1e16) return snprintf(out, 400, "%.1f", v);
    if (isnan(v)) return snprintf(out, 400, "nan"); /* a NaN of either sign */
    if (!isfinite(v)) return snprintf(out, 400, "%g", v);
    int n = 0;
    for (int prec = 1; prec <= 17; prec++) {
        n = snprintf(out, 400, fabs(v) >= 1e16 ? "%.*e" : "%.*g", fabs(v) >= 1e16 ? prec - 1 : prec, v);
        double back = strtod(out, NULL);
        if ((tag == TAG_FLOAT ? back : pat_num_round(tag, back)) == v) break;
    }
    return n;
}

/* d.ddd (n digits) times 10^x as pat writes a float: the exponent form
 * from 1e16 (`expo`) or where x < -4 or x >= n, else positional */
static int64_t ref_text(int neg, const char *d, int n, int x, int expo, char *out) {
    char *p = out;
    if (neg) *p++ = '-';
    if (expo || x < -4 || x >= n) {
        *p++ = d[0];
        if (n > 1) { *p++ = '.'; memcpy(p, d + 1, (size_t)n - 1); p += n - 1; }
        p += sprintf(p, "e%c%02d", x < 0 ? '-' : '+', x < 0 ? -x : x);
    } else if (x >= 0) {
        memcpy(p, d, (size_t)x + 1);
        p += x + 1;
        if (n > x + 1) { *p++ = '.'; memcpy(p, d + x + 1, (size_t)(n - x - 1)); p += n - x - 1; }
    } else {
        p += sprintf(p, "0.");
        for (int i = 0; i < -x - 1; i++) *p++ = '0';
        memcpy(p, d, (size_t)n);
        p += n;
    }
    *p = 0;
    return p - out;
}

/* the text "d.ddde+xx" read back at a type's width, rounded once */
static double ref_back(const char *t, int64_t tag) {
    if (tag == TAG_FLOAT) return strtod(t, NULL);
    if (tag == TAG_F32) return (double)strtof(t, NULL);
    return pat_num_round(tag, strtod(t, NULL)); /* float16, bfloat16: checked against the exact rule apart */
}

static int64_t ref_fmt_float(double v, int64_t tag, char *out) {
    if (isfinite(v) && v == floor(v) && fabs(v) < 1e16) return snprintf(out, 400, "%.1f", v);
    if (isnan(v)) return snprintf(out, 400, "nan");
    if (!isfinite(v)) return snprintf(out, 400, "%g", v);
    double a = fabs(v);
    int e2;
    double small = tag == TAG_FLOAT ? ldexp(1, -1022) : tag == TAG_F16 ? ldexp(1, -14) : ldexp(1, -126);
    int pow2 = frexp(a, &e2) == 0.5 && a > small;
    char t[64], d[32];
    for (int prec = 1; prec <= 17; prec++) {
        snprintf(t, sizeof t, "%.*e", prec - 1, a);
        int n = 0;
        char *q = t;
        for (; *q != 'e'; q++)
            if (*q != '.') d[n++] = *q;
        int x = atoi(q + 1);
        if (ref_back(t, tag) == a) {
            while (n > 1 && d[n - 1] == '0') n--;
            return ref_text(v < 0, d, n, x, a >= 1e16, out);
        }
        if (pow2 && strtod(t, NULL) < a) {
            /* the digits one unit up */
            int k = n - 1;
            while (k >= 0 && d[k] == '9') d[k--] = '0';
            if (k < 0) { memmove(d + 1, d, (size_t)n); d[0] = '1'; x++; } else d[k]++;
            char u[64];
            snprintf(u, sizeof u, "%c.%.*se%d", d[0], n - 1, d + 1, x);
            if (ref_back(u, tag) == a) {
                while (n > 1 && d[n - 1] == '0') n--;
                return ref_text(v < 0, d, n, x, a >= 1e16, out);
            }
        }
    }
    return snprintf(out, 400, "%.17g", v);
}

static int OLD = 0, LIST = 0;
static const char *KIND[64];

static double from_bits(uint64_t b) { double d; memcpy(&d, &b, 8); return d; }
static uint64_t to_bits(double d) { uint64_t b; memcpy(&b, &d, 8); return b; }

/* a float16 or bfloat16 bit pattern's value */
static double half_value(uint32_t h, int m, int ebits) {
    int bias = (1 << (ebits - 1)) - 1;
    uint32_t frac = h & ((1u << m) - 1), ex = (h >> m) & ((1u << ebits) - 1);
    double s = (h >> (m + ebits)) & 1 ? -1.0 : 1.0;
    if (ex == (1u << ebits) - 1) return frac ? NAN : s * INFINITY;
    if (ex == 0) return s * ldexp((double)frac, 1 - bias - m);
    return s * ldexp((double)(frac | (1u << m)), (int)ex - bias - m);
}

typedef struct {
    const char *name;
    uint64_t count, bad;
} Set;

static void check(Set *s, double v, int64_t tag, uint64_t *count, uint64_t *bad) {
    char a[400], b[400];
    int64_t na = pat_fmt_float(v, tag, a);
    int64_t nb = OLD ? old_fmt_float(v, tag, b) : ref_fmt_float(v, tag, b);
    (*count)++;
    if (na != nb || memcmp(a, b, (size_t)na) != 0) {
        if (LIST) printf("%s %a %.*s %.*s\n", KIND[tag], v, (int)na, a, (int)nb, b);
        else if (++*bad <= 10) fprintf(stderr, "%s: bits %016llx tag %lld: pat %.*s %s %.*s\n", s->name, (unsigned long long)to_bits(v), (long long)tag, (int)na, a, OLD ? "old" : "ref", (int)nb, b);
        if (LIST) ++*bad;
    }
}

/* a double and its k neighbours on each side */
static void check_near(Set *s, double v, int k, uint64_t *count, uint64_t *bad) {
    uint64_t b = to_bits(v);
    for (int d = -k; d <= k; d++) {
        uint64_t x = b + (uint64_t)(int64_t)d;
        if ((x ^ b) >> 63) continue; /* crossed zero */
        check(s, from_bits(x), TAG_FLOAT, count, bad);
    }
}

static uint64_t xs(uint64_t *st) {
    uint64_t x = *st;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    return *st = x;
}

typedef struct {
    Set *set;
    int which, t, nt;
    uint64_t n;
} Job;

static uint64_t N = 100000000;
static int THREADS = 8;

static void run(Job *j) {
    Set *s = j->set;
    uint64_t count = 0, bad = 0, st = 0x9E3779B97F4A7C15ull * (uint64_t)(j->which * 64 + j->t + 1);
    char buf[64];
    switch (j->which) {
        case 0: /* random bit patterns */
            for (uint64_t i = j->t; i < N; i += j->nt) check(s, from_bits(xs(&st)), TAG_FLOAT, &count, &bad);
            break;
        case 1: /* every exponent: the mantissa's ends, 4000 random */
            for (uint64_t e = j->t; e < 2048; e += j->nt)
                for (int sign = 0; sign < 2; sign++) {
                    uint64_t top = (uint64_t)sign << 63 | e << 52;
                    uint64_t ends[] = {0, 1, 2, 3, (1ull << 52) - 1, (1ull << 52) - 2, 1ull << 51, (1ull << 51) - 1, (1ull << 51) + 1};
                    for (int k = 0; k < 9; k++) check(s, from_bits(top | ends[k]), TAG_FLOAT, &count, &bad);
                    for (int k = 0; k < 4000; k++) check(s, from_bits(top | (xs(&st) & ((1ull << 52) - 1))), TAG_FLOAT, &count, &bad);
                }
            break;
        case 2: /* the first million subnormals */
            for (uint64_t m = 1 + j->t; m <= 1000000; m += j->nt) {
                check(s, from_bits(m), TAG_FLOAT, &count, &bad);
                check(s, from_bits(m | 1ull << 63), TAG_FLOAT, &count, &bad);
            }
            break;
        case 3: /* powers of ten */
            for (int k = -324 + j->t; k <= 308; k += j->nt) {
                snprintf(buf, sizeof buf, "1e%d", k);
                double v = strtod(buf, NULL);
                check_near(s, v, 20, &count, &bad);
                check_near(s, -v, 20, &count, &bad);
            }
            break;
        case 4: /* random decimals of 1 to 17 digits */
        case 5: /* decimals ending in 5 */
            for (int k = -330 + j->t; k <= 310; k += j->nt)
                for (int p = 1; p <= 17; p++)
                    for (int r = 0; r < 300; r++) {
                        uint64_t m = 0;
                        for (int q = 0; q < p; q++) m = m * 10 + (q == 0 ? 1 + xs(&st) % 9 : xs(&st) % 10);
                        if (j->which == 5) m = m - m % 10 + 5;
                        snprintf(buf, sizeof buf, "%llue%d", (unsigned long long)m, k);
                        double v = strtod(buf, NULL);
                        if (v == 0 || !isfinite(v)) continue;
                        check_near(s, v, 2, &count, &bad);
                    }
            break;
        case 6: /* the extremes, the thresholds, the powers of two */
            if (j->t == 0) {
                double sp[] = {0.0, -0.0, INFINITY, -INFINITY, NAN, -NAN, from_bits(0x7ff0000000000001ull), from_bits(0xfff8000000000001ull),
                               1.7976931348623157e308, -1.7976931348623157e308, 5e-324, -5e-324, 2.2250738585072014e-308, 2.225073858507201e-308};
                for (int k = 0; k < (int)(sizeof sp / sizeof sp[0]); k++) check(s, sp[k], TAG_FLOAT, &count, &bad);
                double th[] = {1e16, 1e-4, 1e-5, 9007199254740992.0, 1e15, 1e17, 0.5, 1.0};
                for (int k = 0; k < (int)(sizeof th / sizeof th[0]); k++)
                    for (int sign = 0; sign < 2; sign++) check_near(s, sign ? -th[k] : th[k], 100000, &count, &bad);
            }
            for (int e = -1074 + j->t; e <= 1023; e += j->nt) {
                check_near(s, ldexp(1.0, e), 8, &count, &bad);
                check_near(s, -ldexp(1.0, e), 8, &count, &bad);
            }
            break;
        case 7: /* every float32 */
            for (uint64_t b = j->t; b < (1ull << 32); b += j->nt) {
                uint32_t b32 = (uint32_t)b;
                float f;
                memcpy(&f, &b32, 4);
                check(s, (double)f, TAG_F32, &count, &bad);
            }
            break;
        case 8: /* every float16 */
            for (uint32_t h = j->t; h < 65536; h += j->nt) check(s, half_value(h, 10, 5), TAG_F16, &count, &bad);
            break;
        case 9: /* every bfloat16 */
            for (uint32_t h = j->t; h < 65536; h += j->nt) check(s, half_value(h, 7, 8), TAG_BF16, &count, &bad);
            break;
    }
    s->count = count;
    s->bad = bad;
}

int main(int argc, char **argv) {
    const char *names[] = {"f64-random", "f64-binades", "f64-subnorm", "f64-pow10", "f64-decimal", "f64-half", "f64-edges", "f32-all", "f16-all", "bf16-all"};
    if (getenv("N")) N = strtoull(getenv("N"), NULL, 10);
    if (getenv("THREADS")) THREADS = atoi(getenv("THREADS"));
    OLD = getenv("OLD") && atoi(getenv("OLD"));
    LIST = getenv("LIST") && atoi(getenv("LIST"));
    KIND[TAG_FLOAT] = "f64";
    KIND[TAG_F32] = "f32";
    KIND[TAG_F16] = "f16";
    KIND[TAG_BF16] = "bf16";
    if (THREADS < 1 || THREADS > 256) THREADS = 8;
    uint64_t total = 0, bad = 0;
    for (int w = 0; w < 10; w++) {
        /* the sets named on the command line, or all */
        int want = argc == 1;
        for (int a = 1; a < argc; a++) want |= strcmp(argv[a], names[w]) == 0;
        if (!want) continue;
        /* processes, not threads: the C library's conversions take a
         * lock, which threads contend for */
        Set s = {names[w], 0, 0};
        int fds[256][2];
        for (int t = 0; t < THREADS; t++) {
            if (pipe(fds[t]) != 0 || fork() == 0) {
                Set mine = {names[w], 0, 0};
                Job job = {&mine, w, t, THREADS, N};
                run(&job);
                fflush(stdout);
                uint64_t r[2] = {mine.count, mine.bad};
                if (write(fds[t][1], r, sizeof r) != sizeof r) _exit(2);
                _exit(0);
            }
            close(fds[t][1]);
        }
        for (int t = 0; t < THREADS; t++) {
            uint64_t r[2] = {0, 1};
            if (read(fds[t][0], r, sizeof r) != sizeof r) r[1] = 1; /* a child that died */
            close(fds[t][0]);
            s.count += r[0];
            s.bad += r[1];
        }
        while (wait(NULL) > 0) {}
        fprintf(LIST ? stderr : stdout, "%-12s %12llu floats, %llu different\n", s.name, (unsigned long long)s.count, (unsigned long long)s.bad);
        fflush(stdout);
        fflush(stderr);
        total += s.count;
        bad += s.bad;
    }
    fprintf(LIST ? stderr : stdout, "%-12s %12llu floats, %llu different\n", "total", (unsigned long long)total, (unsigned long long)bad);
    return bad != 0;
}
