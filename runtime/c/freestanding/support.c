/* What a target without an operating system has no one else to give the
 * runtime's core (symbols.txt), and the entry points of platform.c the
 * program's code calls: the C library's functions on bytes and text, a
 * float's digits and the reading of a number, the float functions the
 * processor has no instruction for, a lock with nothing to do on one
 * core, the hooks of the boxes that other files make, where there are any.
 *
 * Every definition is weak: a program linked with one of its own by the
 * same name (a faster memcpy) has that one everywhere. What is left to the
 * program is in program.txt.
 *
 * Compiled with -fno-builtin: the loop of memcpy stays a loop, where a
 * compiler that knows the function would write a call of memcpy.
 * tests/freestanding_target.rs compares the conversions and the float
 * functions with the host's C library. */
#include "../internal.h"
#include <stdarg.h>
#include <stdio.h>

#define WEAK __attribute__((weak))

/* string.h's macros: this file defines the functions */
#undef memcpy
#undef memmove
#undef memset
/* math.h's, their instruction */
#undef sqrt
#undef sqrtf

/* other names, for the comparison beside the host's C library */
#ifdef PAT_SUPPORT_NAMES
#include PAT_SUPPORT_NAMES
#endif

/* ----- bytes ----- */

/* a word of memory of any type, at an aligned address */
typedef uint64_t __attribute__((may_alias)) AnyWord;
#define BOTH_ALIGNED(a, b) ((((uintptr_t)(a) | (uintptr_t)(b)) & 7) == 0)

WEAK void *memcpy(void *restrict to, const void *restrict from, size_t n) {
    uint8_t *d = to;
    const uint8_t *s = from;
    if (BOTH_ALIGNED(d, s))
        for (; n >= 8; n -= 8, d += 8, s += 8) *(AnyWord *)d = *(const AnyWord *)s;
    while (n--) *d++ = *s++;
    return to;
}

WEAK void *memmove(void *to, const void *from, size_t n) {
    uint8_t *d = to;
    const uint8_t *s = from;
    int words = BOTH_ALIGNED(d, s);
    if ((uintptr_t)d - (uintptr_t)s >= n) { /* the start of `to` is not in `from` */
        if (words)
            for (; n >= 8; n -= 8, d += 8, s += 8) *(AnyWord *)d = *(const AnyWord *)s;
        while (n--) *d++ = *s++;
    } else {
        if (words)
            for (; n & 7; n--) d[n - 1] = s[n - 1];
        if (words)
            for (; n; n -= 8) *(AnyWord *)(d + n - 8) = *(const AnyWord *)(s + n - 8);
        while (n--) d[n] = s[n];
    }
    return to;
}

WEAK void *memset(void *p, int c, size_t n) {
    uint8_t *d = p;
    for (; n && ((uintptr_t)d & 7); n--) *d++ = (uint8_t)c;
    for (; n >= 8; n -= 8, d += 8) *(AnyWord *)d = (uint8_t)c * 0x0101010101010101ULL;
    while (n--) *d++ = (uint8_t)c;
    return p;
}

WEAK int memcmp(const void *a, const void *b, size_t n) {
    const uint8_t *x = a, *y = b;
    for (; n--; x++, y++)
        if (*x != *y) return *x - *y;
    return 0;
}

/* the memcmp a compiler calls for an equality alone */
WEAK int bcmp(const void *a, const void *b, size_t n) { return memcmp(a, b, n); }

WEAK void *memchr(const void *p, int c, size_t n) {
    const uint8_t *s = p;
    for (; n--; s++)
        if (*s == (uint8_t)c) return (void *)s;
    return NULL;
}

/* ----- text ----- */

WEAK size_t strlen(const char *s) {
    const char *p = s;
    while (*p) p++;
    return (size_t)(p - s);
}

WEAK int strcmp(const char *a, const char *b) {
    for (; *a && *a == *b; a++) b++;
    return (uint8_t)*a - (uint8_t)*b;
}

WEAK int strncmp(const char *a, const char *b, size_t n) {
    for (; n--; a++, b++) {
        if (*a != *b) return (uint8_t)*a - (uint8_t)*b;
        if (!*a) break;
    }
    return 0;
}

WEAK char *strchr(const char *s, int c) {
    for (;; s++) {
        if (*s == (char)c) return (char *)s;
        if (!*s) return NULL;
    }
}

WEAK size_t strcspn(const char *s, const char *set) {
    size_t n = 0;
    while (s[n] && !strchr(set, s[n])) n++;
    return n;
}

WEAK char *strpbrk(const char *s, const char *set) {
    s += strcspn(s, set);
    return *s ? (char *)s : NULL;
}

WEAK char *strstr(const char *s, const char *what) {
    size_t n = strlen(what);
    for (;; s++) {
        if (!strncmp(s, what, n)) return (char *)s;
        if (!*s) return NULL;
    }
}

WEAK char *strdup(const char *s) {
    size_t n = strlen(s) + 1;
    char *d = (char *)malloc(n);
    if (d) memcpy(d, s, n);
    return d;
}

static int is_space(char c) { return c == ' ' || (c >= '\t' && c <= '\r'); }

/* the value of a digit in a base up to 36, -1 for any other character */
static int digit_of(char c, int base) {
    int d = c >= '0' && c <= '9' ? c - '0' : (c | 32) >= 'a' && (c | 32) <= 'z' ? (c | 32) - 'a' + 10 : 36;
    return d < base ? d : -1;
}

/* an integer in a base from 2 to 36, or 0 (the text's prefix says it);
 * past the type's range, its end */
WEAK long long strtoll(const char *s, char **end, int base) {
    const char *p = s;
    while (is_space(*p)) p++;
    int neg = *p == '-';
    if (*p == '-' || *p == '+') p++;
    if ((base == 0 || base == 16) && p[0] == '0' && (p[1] | 32) == 'x' && digit_of(p[2], 16) >= 0) {
        p += 2;
        base = 16;
    }
    if (base == 0) base = *p == '0' ? 8 : 10;
    uint64_t max = neg ? (uint64_t)1 << 63 : INT64_MAX, v = 0;
    int over = 0, any = 0, d;
    for (; (d = digit_of(*p, base)) >= 0; p++) {
        any = 1;
        if (v > (max - (uint64_t)d) / (uint64_t)base) over = 1;
        else v = v * (uint64_t)base + (uint64_t)d;
    }
    if (end) *end = (char *)(any ? p : s);
    if (over) v = max;
    return (long long)(neg ? 0 - v : v);
}

/* ----- a float's digits -----
 * The conversions are exact: the value's whole decimal expansion, then
 * rounded once, to even on a tie (snprintf); a text's decimal shifted by
 * powers of two until its first 53 bits are read, rounded once (strtod).
 * No table, no float arithmetic. */

#define DEC_DIGITS 800 /* a double's expansion has at most 767 digits */
#define E9 1000000000u

/* the digits of a finite a >= 0 in s; returns how many. The value is
 * 0.<digits> * 10^*dp */
static int exact_digits(double a, char *s, int *dp) {
    uint64_t u;
    __builtin_memcpy(&u, &a, 8);
    int be = (int)(u >> 52) & 0x7ff;
    uint64_t m = u & ((1ULL << 52) - 1);
    if (be) m |= 1ULL << 52;
    else be = 1;
    if (!m) {
        s[0] = '0';
        *dp = 1;
        return 1;
    }
    int e = be - 1075;
    for (; !(m & 1); m >>= 1) e++;
    /* m * 2^e, or m * 5^-e with the point moved -e places: an integer,
     * its limbs in base 10^9, the least first */
    uint32_t l[90];
    int nl = 0;
    for (; m; m /= E9) l[nl++] = (uint32_t)(m % E9);
    int places = e < 0 ? -e : 0;
    for (int left = e < 0 ? -e : e; left > 0;) {
        int most = e < 0 ? 12 : 29, step = left > most ? most : left;
        uint32_t f = 1;
        if (e < 0)
            for (int i = 0; i < step; i++) f *= 5;
        else
            f <<= step;
        uint64_t carry = 0;
        for (int i = 0; i < nl; i++) {
            carry += (uint64_t)l[i] * f;
            l[i] = (uint32_t)(carry % E9);
            carry /= E9;
        }
        if (carry) l[nl++] = (uint32_t)carry;
        left -= step;
    }
    int n = 0, j = 0;
    char t[10];
    for (uint32_t v = l[nl - 1]; v; v /= 10) t[j++] = (char)('0' + v % 10);
    while (j) s[n++] = t[--j];
    for (int i = nl - 2; i >= 0; i--, n += 9) {
        uint32_t v = l[i];
        for (int d = 8; d >= 0; d--, v /= 10) s[n + d] = (char)('0' + v % 10);
    }
    *dp = n - places;
    return n;
}

/* the digits cut to the first `keep` (below 0: the value is under half a
 * unit of the last place kept), rounded to even on a tie; returns how many
 * are left */
static int round_digits(char *s, int n, int64_t keep, int *dp) {
    if (keep >= n) return n;
    int up = 0;
    if (keep >= 0) {
        int rest = 0;
        for (int i = (int)keep + 1; i < n; i++) rest |= s[i] != '0';
        up = s[keep] > '5' || (s[keep] == '5' && (rest || (keep > 0 && ((s[keep - 1] - '0') & 1))));
    }
    n = keep > 0 ? (int)keep : 0;
    if (!up) return n;
    int i = n - 1;
    for (; i >= 0 && s[i] == '9'; i--) s[i] = '0';
    if (i >= 0) {
        s[i]++;
        return n;
    }
    /* 99.5: a 1 before the zeros */
    memmove(s + 1, s, (size_t)n);
    s[0] = '1';
    (*dp)++;
    return n + 1;
}

/* a text written into `cap` bytes, `n` counting what does not fit too */
typedef struct {
    char *p;
    size_t cap, n;
} Text;

static void put(Text *t, char c) {
    if (t->n + 1 < t->cap) t->p[t->n] = c;
    t->n++;
}

/* digits i to j - 1 of s, zeros outside its n */
static void put_digits(Text *t, const char *s, int n, int64_t i, int64_t j) {
    for (; i < j; i++) put(t, i >= 0 && i < n ? s[i] : '0');
}

/* x by the conversion `conv` (one of e E f F g G) at a precision */
static void put_float(Text *t, char conv, int64_t prec, double x) {
    char s[DEC_DIGITS + 1], kind = (char)(conv | 32);
    int dp, upper = conv < 'a';
    if (signbit(x)) put(t, '-');
    if (!isfinite(x)) {
        for (const char *w = isnan(x) ? "nan" : "inf"; *w; w++) put(t, (char)(upper ? *w - 32 : *w));
        return;
    }
    if (prec < 0) prec = 6;
    int n = exact_digits(fabs(x), s, &dp);
    if (kind == 'g') {
        if (prec == 0) prec = 1;
        n = round_digits(s, n, prec, &dp);
        while (n > 1 && s[n - 1] == '0') n--; /* `g` leaves its last zeros out */
        kind = dp - 1 < -4 || dp - 1 >= prec ? 'e' : 'f';
        prec = kind == 'e' ? n - 1 : n > dp ? n - dp : 0;
    } else {
        n = round_digits(s, n, kind == 'e' ? prec + 1 : dp + prec, &dp);
    }
    if (kind == 'f') {
        if (dp <= 0) put(t, '0');
        put_digits(t, s, n, 0, dp);
        if (prec > 0) put(t, '.');
        put_digits(t, s, n, dp, dp + prec);
        return;
    }
    put_digits(t, s, n, 0, 1);
    if (prec > 0) put(t, '.');
    put_digits(t, s, n, 1, prec + 1);
    int ten = s[0] == '0' ? 0 : dp - 1;
    put(t, upper ? 'E' : 'e');
    put(t, ten < 0 ? '-' : '+');
    if (ten < 0) ten = -ten;
    if (ten >= 100) put(t, (char)('0' + ten / 100));
    put(t, (char)('0' + ten / 10 % 10));
    put(t, (char)('0' + ten % 10));
}

/* C's snprintf for floats: text, `%%`, and `%e %E %f %F %g %G` with an
 * optional precision (`%.3f`, `%.*e`). A format with any other conversion
 * writes nothing and gives -1, C's answer for an error. */
WEAK int snprintf(char *to, size_t cap, const char *format, ...) {
    Text t = {to, cap, 0};
    va_list args;
    va_start(args, format);
    for (const char *f = format; *f; f++) {
        if (*f != '%' || *++f == '%') {
            put(&t, *f);
            continue;
        }
        int64_t prec = -1;
        if (*f == '.') {
            prec = 0;
            if (*++f == '*') {
                prec = va_arg(args, int);
                f++;
            } else {
                for (; *f >= '0' && *f <= '9'; f++) prec = prec * 10 + (*f - '0');
            }
        }
        if (!*f || !strchr("eEfFgG", *f)) {
            va_end(args);
            if (cap) to[0] = 0;
            return -1;
        }
        put_float(&t, *f, prec, va_arg(args, double));
    }
    va_end(args);
    if (cap) to[t.n < cap ? t.n : cap - 1] = 0;
    return (int)t.n;
}

/* a decimal number 0.<d> * 10^dp; `more`: digits past the last were left out */
typedef struct {
    int nd, dp, more;
    uint8_t d[DEC_DIGITS];
} Dec;

static void dec_trim(Dec *a) {
    while (a->nd > 0 && a->d[a->nd - 1] == 0) a->nd--;
    if (!a->nd) a->dp = 0;
}

/* a / 2^k, k <= 59 */
static void dec_right(Dec *a, int k) {
    int r = 0, w = 0;
    uint64_t n = 0;
    for (; n >> k == 0; r++) n = n * 10 + (r < a->nd ? a->d[r] : 0); /* a is not 0 */
    a->dp -= r - 1;
    uint64_t mask = (1ULL << k) - 1;
    for (; r < a->nd; r++) {
        a->d[w++] = (uint8_t)(n >> k);
        n = (n & mask) * 10 + a->d[r];
    }
    for (; n; n = (n & mask) * 10) {
        uint8_t digit = (uint8_t)(n >> k);
        if (w < DEC_DIGITS) a->d[w++] = digit;
        else if (digit) a->more = 1;
    }
    a->nd = w;
    dec_trim(a);
}

/* a * 2^k, k <= 59 */
static void dec_left(Dec *a, int k) {
    uint8_t t[20];
    int nt = 0;
    uint64_t n = 0;
    for (int i = a->nd - 1; i >= 0; i--, n /= 10) {
        n += (uint64_t)a->d[i] << k;
        a->d[i] = (uint8_t)(n % 10);
    }
    for (; n; n /= 10) t[nt++] = (uint8_t)(n % 10);
    int keep = a->nd + nt > DEC_DIGITS ? DEC_DIGITS - nt : a->nd;
    for (int i = keep; i < a->nd; i++)
        if (a->d[i]) a->more = 1;
    memmove(a->d + nt, a->d, (size_t)keep);
    for (int i = 0; i < nt; i++) a->d[i] = t[nt - 1 - i];
    a->nd = keep + nt;
    a->dp += nt;
    dec_trim(a);
}

/* the double nearest to a number, even on a tie */
static double dec_double(Dec *a) {
    /* the shifts that bring a number of that many digits before its point
     * (or zeros after it) near 1 without passing it */
    static const uint8_t shift[] = {1, 3, 6, 9, 13, 16, 19, 23, 26};
    if (!a->nd || a->dp <= -330) return 0;
    if (a->dp > 310) return INFINITY;
    int e = -1; /* a = its digits now * 2^(e + 1), its digits in [1/2, 1) */
    while (a->dp > 0) {
        int k = a->dp >= 9 ? 27 : shift[a->dp];
        dec_right(a, k);
        e += k;
    }
    while (a->dp < 0 || a->d[0] < 5) {
        int k = -a->dp >= 9 ? 27 : shift[-a->dp];
        dec_left(a, k);
        e -= k;
    }
    for (; e < -1022 && a->nd;) { /* a subnormal has fewer bits */
        int k = -1022 - e > 59 ? 59 : -1022 - e;
        dec_right(a, k);
        e += k;
    }
    if (!a->nd) return 0;
    if (e > 1023) return INFINITY;
    dec_left(a, 53);
    uint64_t m = 0;
    for (int i = 0; i < a->dp; i++) m = m * 10 + (i < a->nd ? a->d[i] : 0);
    if (a->dp >= 0 && a->dp < a->nd) {
        int tie = a->d[a->dp] == 5 && a->dp + 1 == a->nd && !a->more;
        m += tie ? m & 1 : a->d[a->dp] >= 5;
    }
    if (m == 1ULL << 53) {
        m >>= 1;
        e++;
    }
    if (e > 1023) return INFINITY;
    uint64_t u = (m & ((1ULL << 52) - 1)) | (m >> 52 ? (uint64_t)(e + 1023) << 52 : 0);
    double r;
    __builtin_memcpy(&r, &u, 8);
    return r;
}

/* how many characters of `word` (in lower case) p starts with, in either
 * case: all of them, or 0 */
static int word_at(const char *p, const char *word) {
    int i = 0;
    for (; word[i]; i++)
        if ((p[i] | 32) != word[i]) return 0;
    return i;
}

/* C's strtod for decimal text, `inf`, `infinity` and `nan`: the double
 * nearest to the number, whatever its count of digits */
WEAK double strtod(const char *s, char **end) {
    const char *p = s;
    while (is_space(*p)) p++;
    int neg = *p == '-', k;
    if (*p == '-' || *p == '+') p++;
    double r = 0;
    if ((k = word_at(p, "infinity")) || (k = word_at(p, "inf"))) {
        r = INFINITY;
        p += k;
    } else if ((k = word_at(p, "nan"))) {
        r = __builtin_nan("");
        p += k;
    } else {
        Dec a;
        a.nd = a.dp = a.more = 0;
        int any = 0, point = 0;
        for (;; p++) {
            if (*p == '.' && !point) {
                point = 1;
                continue;
            }
            if (*p < '0' || *p > '9') break;
            any = 1;
            if (*p == '0' && a.nd == 0) { /* before the first digit that counts */
                a.dp -= point;
                continue;
            }
            if (a.nd < DEC_DIGITS) a.d[a.nd++] = (uint8_t)(*p - '0');
            else if (*p != '0') a.more = 1;
            a.dp += !point;
        }
        if (!any) {
            if (end) *end = (char *)s;
            return 0;
        }
        if ((*p | 32) == 'e') {
            const char *q = p + 1;
            int down = *q == '-', by = 0;
            if (*q == '-' || *q == '+') q++;
            if (*q >= '0' && *q <= '9') {
                for (; *q >= '0' && *q <= '9'; q++)
                    if (by < 100000000) by = by * 10 + (*q - '0');
                a.dp += down ? -by : by;
                p = q;
            }
        }
        dec_trim(&a);
        r = dec_double(&a);
    }
    if (end) *end = (char *)p;
    return neg ? -r : r;
}

/* ----- the float functions -----
 * AArch64 has an instruction for each of the roundings and for fma; the
 * x86-64 every such processor is has none. */

static uint64_t bits_of(double x) {
    uint64_t u;
    __builtin_memcpy(&u, &x, 8);
    return u;
}
static double of_bits(uint64_t u) {
    double x;
    __builtin_memcpy(&x, &u, 8);
    return x;
}

WEAK double fabs(double x) { return __builtin_fabs(x); }
WEAK double copysign(double x, double sign) { return __builtin_copysign(x, sign); }
/* correctly rounded by the processor; pat's own code has the instruction in
 * place, a program's `extern` declaration calls these */
WEAK double sqrt(double x) { return __builtin_sqrt(x); }
WEAK float sqrtf(float x) { return __builtin_sqrtf(x); }

#if defined(__aarch64__) && !defined(PAT_SOFT_FLOAT_FUNCTIONS)
WEAK double trunc(double x) { return __builtin_trunc(x); }
WEAK double floor(double x) { return __builtin_floor(x); }
WEAK double ceil(double x) { return __builtin_ceil(x); }
WEAK double nearbyint(double x) { return __builtin_nearbyint(x); }
WEAK double rint(double x) { return __builtin_rint(x); }
WEAK double round(double x) { return __builtin_round(x); }
WEAK double roundeven(double x) { return __builtin_roundeven(x); }
WEAK double fma(double x, double y, double z) { return __builtin_fma(x, y, z); }
WEAK float fmaf(float x, float y, float z) { return __builtin_fmaf(x, y, z); }
#else
WEAK double trunc(double x) {
    uint64_t u = bits_of(x);
    int e = (int)(u >> 52 & 0x7ff) - 1023; /* the bits below 2^0 cleared */
    return e >= 52 ? x : of_bits(e < 0 ? u & 1ULL << 63 : u & ~(((1ULL << 52) - 1) >> e));
}
WEAK double floor(double x) {
    double t = trunc(x);
    return t > x ? t - 1 : t;
}
WEAK double ceil(double x) {
    double t = trunc(x);
    return t < x ? __builtin_copysign(t + 1, x) : t;
}
/* halfway cases away from 0; x - trunc(x) is exact */
WEAK double round(double x) {
    double t = trunc(x);
    return __builtin_fabs(x - t) >= 0.5 ? t + __builtin_copysign(1, x) : t;
}
/* halfway cases to even */
WEAK double roundeven(double x) {
    double t = trunc(x), d = __builtin_fabs(x - t);
    return d > 0.5 || (d == 0.5 && trunc(t / 2) != t / 2) ? t + __builtin_copysign(1, x) : t;
}
WEAK double nearbyint(double x) { return roundeven(x); }
WEAK double rint(double x) { return roundeven(x); }
/* a float's value is a double's, and so is its rounding */
WEAK float truncf(float x) { return (float)trunc(x); }
WEAK float floorf(float x) { return (float)floor(x); }
WEAK float ceilf(float x) { return (float)ceil(x); }
WEAK float roundf(float x) { return (float)round(x); }
WEAK float roundevenf(float x) { return (float)roundeven(x); }
WEAK float nearbyintf(float x) { return (float)roundeven(x); }
WEAK float rintf(float x) { return (float)roundeven(x); }
WEAK double fmax(double x, double y) { return x != x || x < y ? y : x; }
WEAK double fmin(double x, double y) { return x != x || y < x ? y : x; }

/* a finite x that is not 0 as m * 2^e, m of 53 bits */
static uint64_t split(double x, int *e) {
    uint64_t u = bits_of(x) & ~(1ULL << 63), m = u & ((1ULL << 52) - 1);
    int be = (int)(u >> 52), up;
    if (be) m |= 1ULL << 52;
    else be = 1;
    up = __builtin_clzll(m) - 11;
    *e = be - 1075 - up;
    return m << up;
}

/* x * y + z rounded once: the sum in 128 bits, what falls off its end kept
 * as its last bit */
WEAK double fma(double x, double y, double z) {
    if (!isfinite(x) || !isfinite(y) || !isfinite(z) || x == 0 || y == 0) return isfinite(x) && isfinite(y) ? (isfinite(z) ? x * y + z : z) : x * y + z;
    int ex, ey, ez, neg = signbit(x) != signbit(y);
    unsigned __int128 p = (unsigned __int128)split(x, &ex) * split(y, &ey) << 20; /* 125 or 126 bits */
    int e = ex + ey - 20;
    if (z != 0) {
        unsigned __int128 q = (unsigned __int128)split(z, &ez) << 73; /* 126 bits */
        ez -= 73;
        int minus = signbit(z) != 0, by = e - ez;
        if (by < 0 || (by == 0 && p < q)) { /* p the one with the greater exponent */
            unsigned __int128 t = p;
            p = q, q = t;
            int n = neg;
            neg = minus, minus = n;
            e = ez;
            by = -by;
        }
        if (by > 127) q = 1;
        else if (by) q = q >> by | ((q & (((unsigned __int128)1 << by) - 1)) != 0);
        if (neg == minus) p += q;
        else if (p >= q) p -= q;
        else p = q - p, neg = minus;
        if (p == 0) return x * y + z; /* exactly 0, its sign the rounding's */
    }
    int top = p >> 64 ? 127 - __builtin_clzll((uint64_t)(p >> 64)) : 63 - __builtin_clzll((uint64_t)p);
    /* the bits of the result: 53, fewer for a subnormal */
    int drop = top - 52;
    if (e + drop < -1074) drop = -1074 - e;
    uint64_t m;
    if (drop > 127) m = 0;
    else if (drop <= 0) m = (uint64_t)p << -drop;
    else {
        unsigned __int128 half = (unsigned __int128)1 << (drop - 1), rest = p & (half * 2 - 1);
        m = (uint64_t)(p >> drop);
        m += rest > half || (rest == half && (m & 1));
    }
    e += drop;
    /* m * 2^e: a carry into bit 53 (or 52, of a subnormal) goes on into the exponent */
    uint64_t u = m >> 52 ? m + ((uint64_t)(e + 1074) << 52) : m;
    if (m >> 52 && e + 1074 >= 2046) u = 0x7ffULL << 52;
    if (u > 0x7ffULL << 52) u = 0x7ffULL << 52;
    return of_bits(u | (uint64_t)neg << 63);
}

/* the product is exact in a double; the sum is rounded to odd there (its
 * last bit set when anything was lost), so that rounding it again to a
 * float is the one rounding */
WEAK float fmaf(float x, float y, float z) {
    double p = (double)x * y, s = p + z, b = s - p, lost = (p - (s - b)) + (z - b);
    uint64_t u = bits_of(s);
    if (isfinite(s) && lost != 0 && !(u & 1)) s = of_bits((lost > 0) == (s > 0) ? u + 1 : u - 1);
    return (float)s;
}
#endif

/* what a compiler calls for `__builtin_nanf` of a text it does not read */
WEAK float nanf(const char *tag) { (void)tag; return NAN; }

/* and for a 128-bit shift it leaves out of line (compiler-rt's names) */
typedef union {
    unsigned __int128 all;
    uint64_t half[2]; /* the low one first */
} Wide;
WEAK unsigned __int128 __lshrti3(unsigned __int128 a, int by) {
    Wide w = {a};
    if (by & 64) w.half[0] = w.half[1] >> (by & 63), w.half[1] = 0;
    else if (by) w.half[0] = w.half[0] >> by | w.half[1] << (64 - by), w.half[1] >>= by;
    return w.all;
}
WEAK __int128 __ashlti3(__int128 a, int by) {
    Wide w = {(unsigned __int128)a};
    if (by & 64) w.half[1] = w.half[0] << (by & 63), w.half[0] = 0;
    else if (by) w.half[1] = w.half[1] << by | w.half[0] >> (64 - by), w.half[0] <<= by;
    return (__int128)w.all;
}

WEAK double frexp(double x, int *exponent) {
    *exponent = 0;
    if (!isfinite(x) || x == 0) return x;
    int e = 0;
    if (!(bits_of(x) >> 52 & 0x7ff)) x *= 0x1p64, e = -64;
    uint64_t u = bits_of(x);
    *exponent = e + (int)(u >> 52 & 0x7ff) - 1022;
    return of_bits((u & ~(0x7ffULL << 52)) | 1022ULL << 52);
}

WEAK double ldexp(double x, int n) {
    /* steps that leave x its 53 bits (2^-969 of a normal value has them all
     * where the last step makes a subnormal): one rounding, the last */
    for (int i = 0; i < 2 && n > 1023; i++) x *= 0x1p1023, n -= 1023;
    for (int i = 0; i < 2 && n < -1022; i++) x *= 0x1p-969, n += 969;
    if (n > 1023) n = 1023;
    if (n < -1022) n = -1022;
    return x * of_bits((uint64_t)(1023 + n) << 52);
}

/* exact: the remainder of the significands, a bit of the quotient at a time */
WEAK double fmod(double x, double y) {
    const uint64_t one = 1ULL << 52, inf = 0x7ffULL << 52;
    uint64_t a = bits_of(x), b = bits_of(y) & ~(1ULL << 63), sign = a & 1ULL << 63;
    a ^= sign;
    if (!b || a >= inf || b > inf) return (x * y) / (x * y);
    if (a < b) return x;
    int ea = (int)(a >> 52), eb = (int)(b >> 52);
    a &= one - 1;
    b &= one - 1;
    if (ea) a |= one;
    else for (ea = 1; a < one; ea--) a <<= 1;
    if (eb) b |= one;
    else for (eb = 1; b < one; eb--) b <<= 1;
    for (; ea > eb; ea--) {
        if (a >= b) a -= b;
        a <<= 1;
    }
    if (a >= b) a -= b;
    if (a) {
        for (; a < one; eb--) a <<= 1;
        a = eb > 0 ? (a - one) | (uint64_t)eb << 52 : a >> (1 - eb);
    }
    return of_bits(a | sign);
}

/* ----- one core, no task ----- */

WEAK size_t pat_usable_size(void *p) { (void)p; return 0; }

WEAK void pat_core_lock(void) {}
WEAK void pat_core_unlock(void) {}

/* The boxes outside core.c, each kind by the hooks of the part of the runtime
 * that makes it. The program makes an Arc and an Atomic by itself: theirs are
 * here. */
__attribute__((weak)) const PatExt *pat_ext[EXT_KINDS];
static const PatExt *ext_of(void *box) {
    switch (((Obj *)box)->tag) {
    case TAG_GEN: return pat_ext[EXT_GEN];
    case TAG_TASK: return pat_ext[EXT_TASK];
    case TAG_FUTURE: return pat_ext[EXT_FUTURE];
    case TAG_CHAN: return pat_ext[EXT_CHAN];
    case TAG_MUTEX:
    case TAG_RWLOCK:
    case TAG_GUARD: return pat_ext[EXT_LOCK];
    }
    return NULL;
}
WEAK void pat_ext_drop(void *box) {
    const PatExt *e = ext_of(box);
    if (e) e->drop(box);
    else if (((Obj *)box)->tag == TAG_ARC && SYNC_W(box)[4] == 'b') pat_release((void *)(intptr_t)SYNC_W(box)[3]);
}
WEAK void pat_ext_display(void *box, Out *to) {
    const PatExt *e = ext_of(box);
    if (e) e->display(box, to);
    else if (((Obj *)box)->tag == TAG_ARC) arc_display(box, to);
    else if (((Obj *)box)->tag == TAG_ATOMIC) out_fmt(to, "Atomic(%lld)", (long long)((Obj *)box)->u.i);
}
WEAK void *pat_ext_method(void *box, const char *name, Slot *args) {
    const PatExt *e = ext_of(box);
    return e ? e->method(box, name, args) : NULL;
}
WEAK int pat_ext_is_iterator(void *box) {
    const PatExt *e = ext_of(box);
    return e && e->is_iterator(box);
}
WEAK void *pat_ext_next(void *box) {
    const PatExt *e = ext_of(box);
    return e ? e->next(box) : NULL;
}

/* the console, for the runtime and for a program of a target that has tasks */
WEAK void pat_console_put(int64_t which, const char *p, int64_t n) {
    if (pat_tasks) pat_tasks->print(which, p, n);
    else pat_console_write(which, p, n);
}

/* no boundary stops a panic: context.c's takes its place in a program that
 * has contexts */
__attribute__((weak)) void pat_panic_caught(char *text) { (void)text; }

/* ----- the program's start and end ----- */

void pat_init(void);
Word pat_top(void);
Word pat_main(void);
extern int64_t pat_main_throws;

WEAK int pat_ptr_debug_flag(void) { return 0; }
WEAK void pat_exit(int64_t code) {
    pat_ending();
    pat_exit_now(code);
}

/* the initialization: the runtime's tables, the program's registrations,
 * its modules' top-level statements. Once, at the first call; one made
 * meanwhile (by a top-level statement, through C) does nothing. */
WEAK void pat_ensure_init(void) {
    static int done;
    if (done) return;
    done = 1;
    pat_core_init();
    pat_init();
    pat_release(p_of(pat_top()));
}

/* the program from its start to its end, as an executable's `main` runs
 * it: the initialization, unless done, and its `main`, an error that
 * leaves `main` reported. Gives the exit code. */
WEAK int64_t pat_start(void) {
    pat_ensure_init();
    void *r = p_of(pat_main());
    Obj *v = (Obj *)r;
    if (pat_main_throws && v && v->tag == TAG_ENUM) {
        EnumData *ed = (EnumData *)v->u.e;
        void *payload = ed->npayload > 0 ? ed->payload[0].p : NULL;
        if (strcmp(ed->variant, "Err") == 0) pat_raise_obj(payload ? payload : pat_box_none());
        v = (Obj *)payload;
    }
    if (pat_tasks) pat_tasks->finish();
    int64_t code = v && v->tag == TAG_INT ? v->u.i & 0xff : 0;
    pat_release(r);
    pat_ending();
    return code;
}
