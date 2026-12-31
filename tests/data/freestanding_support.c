/* runtime/c/freestanding/support.c's functions against the host's C
 * library, bit by bit. support.c is compiled apart with its functions
 * renamed (freestanding_names.h); tests/freestanding_target.rs builds and
 * runs the two. Prints the count of comparisons; exit 1 on a difference. */
#include <float.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define EACH(X) X(trunc) X(floor) X(ceil) X(nearbyint) X(rint) X(round) X(fabs) X(sqrt)
#define DECLARE(f) double my_##f(double);
EACH(DECLARE)
double my_roundeven(double);
double my_copysign(double, double), my_fmod(double, double), my_fma(double, double, double);
float my_fmaf(float, float, float), my_sqrtf(float);
double my_frexp(double, int *), my_ldexp(double, int), my_strtod(const char *, char **);
long long my_strtoll(const char *, char **, int);
int my_snprintf(char *, size_t, const char *, ...);
void *my_memcpy(void *, const void *, size_t), *my_memmove(void *, const void *, size_t), *my_memset(void *, int, size_t);
void *my_memchr(const void *, int, size_t);
int my_memcmp(const void *, const void *, size_t), my_bcmp(const void *, const void *, size_t);
int my_strcmp(const char *, const char *), my_strncmp(const char *, const char *, size_t);
size_t my_strlen(const char *), my_strcspn(const char *, const char *);
char *my_strchr(const char *, int), *my_strpbrk(const char *, const char *), *my_strstr(const char *, const char *), *my_strdup(const char *);

/* what support.c's program entry calls: not run here */
int64_t pat_main_throws;
void pat_init(void) {}
int64_t pat_top(void) { return 0; }
int64_t pat_main(void) { return 0; }
void pat_core_init(void) {}
void pat_exit_now(int64_t code) { exit((int)code); }
void pat_ending(void) {}
void pat_raise_obj(void *e) { (void)e; abort(); }
void *pat_box_none(void) { return NULL; }
void pat_release(void *p) { (void)p; }
const void *pat_tasks;
void pat_console_write(int64_t which, const char *p, int64_t n) { (void)which, (void)p, (void)n; }
void *box_of_bits(int64_t tag, int64_t bits) { (void)tag, (void)bits; return NULL; }
void display_to_stream(void *v, void *to) { (void)v, (void)to; }

static uint64_t r = 88172645463325252ull;
static uint64_t rnd(void) { r ^= r << 13; r ^= r >> 7; r ^= r << 17; return r; }
static double of(uint64_t u) { double x; memcpy(&x, &u, 8); return x; }
static uint64_t bits(double x) { uint64_t u; memcpy(&u, &x, 8); return u; }

static long cases, bad;
#define CHECK(ok, ...) do { cases++; if (!(ok) && bad++ < 20) { printf(__VA_ARGS__); puts(""); } } while (0)
/* the host's fma; Windows's own gives 0.0 for a negative product too small
   to show beside z = 0.0, which is -0.0 */
static double host_fma(double x, double y, double z) {
    double r = fma(x, y, z);
#ifdef _WIN32
    if (r == 0 && z == 0 && x != 0 && y != 0) r = copysign(r, copysign(1, x) * copysign(1, y));
#endif
    return r;
}
static float host_fmaf(float x, float y, float z) {
    float r = fmaf(x, y, z);
#ifdef _WIN32
    if (r == 0 && z == 0 && x != 0 && y != 0) r = copysignf(r, copysignf(1, x) * copysignf(1, y));
#endif
    return r;
}
static int same(double a, double b) { return bits(a) == bits(b) || (isnan(a) && isnan(b)); }

static const double special[] = {0.0, -0.0, 0.5, -0.5, 1.5, 2.5, 0.125, 9.5, 99.5, 999.5, 1e22, 1e23, 1e308, -1e308, DBL_MAX, DBL_MIN,
    5e-324, 2.2250738585072011e-308, 0.1, 0.3, 1e-5, 9.9999e-5, 123456.5, 999999.5, 0x1p52, 0x1p53, 0x1p63, 0x1.fffffffffffffp-2, INFINITY, -INFINITY, NAN};
#define SPECIAL ((int)(sizeof special / sizeof *special))

/* any bits, a subnormal, an eighth, a small integer, an ordinary number */
static double value(void) {
    uint64_t u = rnd();
    switch (rnd() % 6) {
    case 0: return ((double)(rnd() % 20001) - 10000) / 8;
    case 1: return of(u & 0x800fffffffffffffull);
    case 2: return (double)(rnd() % 7) - 3;
    case 3: return special[u % SPECIAL];
    case 4: return ((double)(int64_t)u) / (double)(1ull << (rnd() % 63));
    default: return of(u);
    }
}

/* the host's text as C and glibc have it, where another libc differs:
 * macOS writes a NaN without its sign, and `%.3g` of 1005 as 1.00e+03,
 * with the zeros `g` leaves out */
static int host_text(char *t, size_t cap, const char *format, int prec, double x) {
    int n = snprintf(t, cap, format, prec, x);
    if (isnan(x)) {
        if (signbit(x) && t[0] != '-') memmove(t + 1, t, (size_t)n + 1), t[0] = '-', n++;
        return n;
    }
    char *e = strpbrk(t, "eE");
    if ((format[3] | 32) == 'g' && e && strchr(t, '.')) {
        char *z = e;
        while (z[-1] == '0') z--;
        if (z[-1] == '.') z--;
        memmove(z, e, strlen(e) + 1);
    }
    return (int)strlen(t);
}

static void text_of(double x) {
    static const char *formats[] = {"%.*e", "%.*f", "%.*g", "%.*E", "%.*F", "%.*G"};
    char a[1500], b[1500];
    int prec = (int)(rnd() % 22) - 1, k = (int)(rnd() % 6); /* -1: C's own, 6 */
    int n = host_text(a, sizeof a, formats[k], prec, x), m = my_snprintf(b, sizeof b, formats[k], prec, x);
    CHECK(n == m && !strcmp(a, b), "%s of %a at %d: %s, not %s", formats[k], x, prec, b, a);
    /* 17 digits give the double back; the text cut short; literal text */
    if (isnan(x)) return;
    n = snprintf(a, 12, "<%.17g%%>", x), m = my_snprintf(b, 12, "<%.17g%%>", x);
    CHECK(n == m && !strcmp(a, b), "cut %a: %s, not %s", x, b, a);
}

static void read_text(const char *t) {
    char *p, *q;
    double a = strtod(t, &p), b = my_strtod(t, &q);
    CHECK(same(a, b) && p == q, "strtod %s: %a, not %a (%d characters, not %d)", t, b, a, (int)(q - t), (int)(p - t));
}

static void read_float(double x) {
    char t[1500];
    snprintf(t, sizeof t, "%.*e", (int)(rnd() % 25), x);
    read_text(t);
    snprintf(t, sizeof t, "%.17g", x);
    CHECK(same(my_strtod(t, NULL), x), "strtod %s is not %a", t, x);
    /* halfway to the next double, exactly, and a digit past it */
    if (isfinite(x) && x != 0 && fabs(x) < 1e300 && rnd() % 8 == 0) {
        int e;
        uint64_t m = (uint64_t)ldexp(frexp(fabs(x), &e), 53) * 2 + 1;
        if (e - 54 >= 0 && e - 54 < 10) {
            snprintf(t, sizeof t, "%llu", (unsigned long long)(m << (e - 54)));
            read_text(t);
        } else if (e - 54 < 0 && e - 54 >= -60) {
            /* m / 2^k has k decimals: m * 5^k by long multiplication */
            int k = 54 - e, n = 0;
            uint8_t d[200];
            for (uint64_t v = m; v; v /= 10) d[n++] = (uint8_t)(v % 10);
            for (int i = 0; i < k; i++) {
                int c = 0;
                for (int j = 0; j < n; j++) { c += d[j] * 5; d[j] = (uint8_t)(c % 10); c /= 10; }
                if (c) d[n++] = (uint8_t)c;
            }
            int w = 0;
            for (int j = n - 1; j >= 0; j--) t[w++] = (char)('0' + d[j]);
            sprintf(t + w, "e-%d", k);
            read_text(t);
            sprintf(t + w, "1e-%d", k + 1);
            read_text(t);
        }
    }
}

static void functions(double x) {
    double y = value(), z = value(), a, b;
#define ONE(f) a = f(x), b = my_##f(x); CHECK(same(a, b), #f " %a: %a, not %a", x, b, a);
    EACH(ONE)
    a = nearbyint(x), b = my_roundeven(x); /* the rounding mode in force */
    CHECK(same(a, b), "roundeven %a: %a, not %a", x, b, a);
    CHECK(bits(copysign(x, y)) == bits(my_copysign(x, y)), "copysign %a %a", x, y);
    a = fmod(x, y), b = my_fmod(x, y);
    CHECK(same(a, b), "fmod %a %a: %a, not %a", x, y, b, a);
    if (rnd() & 1) z = -x * y * (rnd() & 1 ? 1 : 1 + DBL_EPSILON); /* what is left is small */
    a = host_fma(x, y, z), b = my_fma(x, y, z);
    CHECK(same(a, b), "fma %a %a %a: %a, not %a", x, y, z, b, a);
    float u = (float)x, v = (float)y, w = (float)z;
    a = host_fmaf(u, v, w), b = my_fmaf(u, v, w);
    CHECK(same(a, b), "fmaf %a %a %a: %a, not %a", u, v, w, b, a);
    a = sqrtf(u), b = my_sqrtf(u);
    CHECK(same(a, b), "sqrtf %a: %a, not %a", u, b, a);
    int e = 0, f = 0, k = (int)(rnd() % 4400) - 2200;
    a = frexp(x, &e), b = my_frexp(x, &f);
    CHECK(same(a, b) && (e == f || !isfinite(x)), "frexp %a: %a %d, not %a %d", x, b, f, a, e);
    a = ldexp(x, k), b = my_ldexp(x, k);
    CHECK(same(a, b), "ldexp %a %d: %a, not %a", x, k, b, a);
}

static int sign(int x) { return (x > 0) - (x < 0); }

static void bytes_and_text(void) {
    static const char *before[] = {"", " ", "\t\n-", "+", "-", "0x", "-0X", "0", "--"}, *after[] = {"", "x", "g1", " 2"};
    static const int bases[] = {0, 2, 8, 10, 16, 36};
    char t[80], *p, *q;
    int base = bases[rnd() % 6];
    snprintf(t, sizeof t, rnd() & 1 ? "%s%llu%s" : "%s%llx%s", before[rnd() % 9], (unsigned long long)(rnd() >> rnd() % 64), after[rnd() % 4]);
    if (rnd() % 8 == 0) strcat(t, "99999999999999");
    /* `0b101` in base 0 or 2 is C23's, which a recent host reads and
     * support.c, C17's as the runtime's own calls, does not */
    if ((base == 0 || base == 2) && strstr(t, "0b")) base = 10;
    long long a = strtoll(t, &p, base), b = my_strtoll(t, &q, base);
#ifdef _WIN32
    /* `0x` with no digit after it is the 0 before an x (C17); Windows reads
     * nothing there */
    if (p == t && q > t && q[-1] == '0' && (*q == 'x' || *q == 'X')) p = q;
#endif
    CHECK(a == b && p == q, "strtoll `%s` in base %d: %lld, not %lld", t, base, b, a);

    char h[12], w[5];
    int n = (int)(rnd() % 12), k = (int)(rnd() % 5);
    for (int i = 0; i < n; i++) h[i] = "ab\xe9"[rnd() % 3];
    for (int i = 0; i < k; i++) w[i] = "ab\xe9"[rnd() % 3];
    h[n] = w[k] = 0;
    CHECK(strstr(h, w) == my_strstr(h, w), "strstr %s %s", h, w);
    CHECK(strcspn(h, w) == my_strcspn(h, w) && strpbrk(h, w) == my_strpbrk(h, w), "strcspn, strpbrk %s %s", h, w);
    CHECK(strchr(h, w[0]) == my_strchr(h, w[0]) && memchr(h, w[0], (size_t)n) == my_memchr(h, w[0], (size_t)n), "strchr, memchr %s %s", h, w);
    CHECK(sign(strcmp(h, w)) == sign(my_strcmp(h, w)) && sign(strncmp(h, w, (size_t)k)) == sign(my_strncmp(h, w, (size_t)k)), "strcmp, strncmp %s %s", h, w);
    CHECK(strlen(h) == my_strlen(h), "strlen %s", h);
    char *d = my_strdup(h);
    CHECK(!strcmp(h, d), "strdup %s", h);
    free(d);

    /* two copies of a buffer, one changed by each library */
    uint8_t x[96], y[96];
    for (int i = 0; i < 96; i++) x[i] = y[i] = (uint8_t)rnd();
    size_t from = rnd() % 40, to = rnd() % 40, len = rnd() % 56;
    memmove(x + to, x + from, len);
    CHECK(my_memmove(y + to, y + from, len) == y + to && !memcmp(x, y, 96), "memmove %d %d %d", (int)to, (int)from, (int)len);
    memset(x + to, (int)from + 200, len);
    CHECK(my_memset(y + to, (int)from + 200, len) == y + to && !memcmp(x, y, 96), "memset %d %d", (int)to, (int)len);
    len = rnd() % 40;
    memcpy(x + 48 + to % 8, x + from % 8, len);
    CHECK(my_memcpy(y + 48 + to % 8, y + from % 8, len) == y + 48 + to % 8 && !memcmp(x, y, 96), "memcpy %d %d %d", (int)to, (int)from, (int)len);
    y[rnd() % 96] ^= (uint8_t)(rnd() & 1);
    CHECK(sign(memcmp(x, y, 96)) == sign(my_memcmp(x, y, 96)) && !memcmp(x, y, 96) == !my_bcmp(x, y, 96), "memcmp");
}

int main(void) {
    static const char *texts[] = {"", ".", "-", "+.5", "5.", "1e", "1e+", "1e5x", " \t12", "inf", "-INF", "infinity", "Infinit", "nan", "NaN1", "00012.500",
        "1e400", "-1e-400", "1e99999999999", "1e-99999999999", "0e99999", "0.000000000000000000000000000001e30", "4.9406564584124654e-324",
        "2.4703282292062327e-324", "2.4703282292062328e-324", "2.2250738585072011e-308", "2.2250738585072014e-308", "1.7976931348623157e308",
        "1.7976931348623158e308", "1.7976931348623159e308", "9007199254740993", "9007199254740992.99999", "179769313486231580793728971405301e276"};
    for (size_t i = 0; i < sizeof texts / sizeof *texts; i++) read_text(texts[i]);
    /* `f"{x:.1%}"` multiplies by 100 before the conversion: infinity too */
    for (int i = 0; i < SPECIAL; i++)
        for (int prec = -1; prec <= 20; prec++) {
            char a[600], b[600];
            double x = special[i] * 100.0;
            int n = host_text(a, sizeof a, "%.*f", prec, x), m = my_snprintf(b, sizeof b, "%.*f", prec, x);
            CHECK(n == m && !strcmp(a, b), "100 * %a at %d: %s, not %s", special[i], prec, b, a);
        }
    /* every special value at every precision and conversion */
    for (int i = 0; i < SPECIAL; i++)
        for (int prec = 0; prec <= 20; prec++)
            for (int k = 0; k < 3; k++) {
                char a[600], b[600], f[8];
                snprintf(f, sizeof f, "%%.%d%c", prec, "feg"[k]);
                char star[] = {'%', '.', '*', "feg"[k], 0};
                host_text(a, sizeof a, star, prec, special[i]), my_snprintf(b, sizeof b, f, special[i]);
                CHECK(!strcmp(a, b), "%s of %a: %s, not %s", f, special[i], b, a);
            }
    char none[4] = "abc";
    CHECK(my_snprintf(none, 4, "%d", 1) == -1 && !none[0], "%%d is not a conversion it has");
    for (int i = 0; i < CASES; i++) {
        double x = value();
        text_of(x);
        read_float(x);
        for (int j = 0; j < 4; j++) functions(value());
        bytes_and_text();
    }
    printf("%ld comparisons, %ld differences\n", cases, bad);
    return bad != 0;
}
