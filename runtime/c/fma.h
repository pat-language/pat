/* fma and fmaf in integer arithmetic, rounded once, for an x86-64 processor
 * without the instruction: where the C library has none
 * (freestanding/support.c), or one that rounds twice (win_math.c). */
#ifndef PAT_FMA_H
#define PAT_FMA_H

#include <math.h>
#include <stdint.h>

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

#if !defined(__aarch64__) || defined(PAT_SOFT_FLOAT_FUNCTIONS)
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
static double fma_once(double x, double y, double z) {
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
static float fmaf_once(float x, float y, float z) {
    double p = (double)x * y, s = p + z, b = s - p, lost = (p - (s - b)) + (z - b);
    uint64_t u = bits_of(s);
    if (isfinite(s) && lost != 0 && !(u & 1)) s = of_bits((lost > 0) == (s > 0) ? u + 1 : u - 1);
    return (float)s;
}
#endif

#endif /* PAT_FMA_H */
