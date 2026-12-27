/* pat runtime for compiled programs: std.dataframe's kernels (called from
 * runtime/std/dataframe.pat and runtime/std/parquet.pat), over the value
 * model of runtime.c; both share internal.h.
 */

#include "internal.h"
#include <stdatomic.h>

/* a panic never returns (runtime.c, pat_panic_take): said here, so that the
 * kernels' loops keep no path after one when this file is compiled alone */
_Noreturn void pat_panic_msg(const char *msg);
_Noreturn void pat_int_overflow(void);

/* ----- std.dataframe's C kernels (called from runtime/std/dataframe.pat) -----
 *
 * The safe API stays in pat; these are the unsafe inner loops, polars-style:
 * whole-column vectorizable kernels over the runtime's ListData buffers,
 * invoked per chunk from the task pool. A list box word is the Obj*; its
 * u.l is the ListData (items/len/cap/kind at 0/8/16/24). Scalar lists
 * ('i' int64, 'f' double bits, 'o' bool 0/1) hold payloads inline in the
 * 8-byte slots; 'b' lists hold counted references.
 *
 * Op codes (shared with __df_op in dataframe.pat): 1..5 arithmetic
 * (+ - * / %), 6..11 comparisons (< <= > >= == !=), 12..13 and/or. */
enum {
    DF_ADD = 1, DF_SUB, DF_MUL, DF_DIV, DF_MOD,
    DF_LT, DF_LE, DF_GT, DF_GE, DF_EQ, DF_NE,
    DF_AND, DF_OR
};

/* the rt-table convention: boxed arguments, a boxed result */
void *pat_native(void) { return pat_box_bool(1); }

static ListData *df_ld(int64_t w) { return (ListData *)((Obj *)w)->u.l; }

static double df_slot_f(Slot s) { double d; memcpy(&d, &s.i, 8); return d; }

static void df_set_f(Slot *s, double d) { memcpy(&s->i, &d, 8); }

/* a fresh scalar list of length n, owned by the caller (its box word) */
void *pat_df_list_new(char kind, int64_t n) {
    Obj *o = (Obj *)box(TAG_LIST);
    ListData *ld = (ListData *)calloc(1, sizeof(ListData));
    int64_t cap = n > 0 ? n : 1;
    ld->items = (Slot *)calloc((size_t)cap, sizeof(Slot));
    ld->len = n;
    ld->cap = cap;
    ld->kind = kind;
    o->u.l = ld;
    return o;
}

/* like pat_df_list_new but the items are not zeroed: for the dataframe
 * kernels whose output list is fully written before anyone reads it
 * (a 10M-entry list is 80MB of calloc otherwise) */
void *pat_df_list_new_nz(char kind, int64_t n) {
    Obj *o = (Obj *)box(TAG_LIST);
    ListData *ld = (ListData *)calloc(1, sizeof(ListData));
    int64_t cap = n > 0 ? n : 1;
    ld->items = (Slot *)malloc((size_t)cap * sizeof(Slot));
    if (!ld || !ld->items) pat_panic_msg("out of memory");
    ld->len = n;
    ld->cap = cap;
    ld->kind = kind;
    o->u.l = ld;
    return o;
}

static int df_cmp_i(int64_t op, int64_t x, int64_t y) {
    switch (op) {
        case DF_LT: return x < y;
        case DF_LE: return x <= y;
        case DF_GT: return x > y;
        case DF_GE: return x >= y;
        case DF_EQ: return x == y;
        default: return x != y;
    }
}

static int df_cmp_f(int64_t op, double x, double y) {
    switch (op) {
        case DF_LT: return x < y;
        case DF_LE: return x <= y;
        case DF_GT: return x > y;
        case DF_GE: return x >= y;
        case DF_EQ: return x == y;
        default: return x != y;
    }
}

static double df_get_f(char kind, Slot *items, int64_t i) {
    if (kind == 'f') return df_slot_f(items[i]);
    return (double)items[i].i;
}

/* out[i] = a[i] op b[i]; packed = op | kl<<8 | kr<<16 | ko<<24 (the
 * interpreter's FFI caps a call at 6 integer-class arguments) */
void pat_df_binop(int64_t packed, int64_t la, int64_t lb, int64_t ow, int64_t n) {
    int64_t op = packed & 0xff;
    char kl = (char)((packed >> 8) & 0xff), kr = (char)((packed >> 16) & 0xff), ko = (char)((packed >> 24) & 0xff);
    ListData *A = df_ld(la), *B = df_ld(lb), *O = df_ld(ow);
    Slot *a = A->items, *b = B->items, *o = O->items;
    if (ko == 'o') {
        if (kl == 'o' && kr == 'o') {
            for (int64_t i = 0; i < n; i++) {
                int64_t x = a[i].i != 0, y = b[i].i != 0, r;
                switch (op) {
                    case DF_AND: r = x && y; break;
                    case DF_OR: r = x || y; break;
                    case DF_EQ: r = x == y; break;
                    default: r = x != y; break;
                }
                o[i].i = r;
            }
        } else if (kl == 'f' || kr == 'f') {
            for (int64_t i = 0; i < n; i++) o[i].i = df_cmp_f(op, df_get_f(kl, a, i), df_get_f(kr, b, i));
        } else {
            for (int64_t i = 0; i < n; i++) o[i].i = df_cmp_i(op, a[i].i, b[i].i);
        }
        O->len = n;
        return;
    }
    if (ko == 'f') {
        for (int64_t i = 0; i < n; i++) {
            double x = df_get_f(kl, a, i), y = df_get_f(kr, b, i), r;
            switch (op) {
                case DF_ADD: r = x + y; break;
                case DF_SUB: r = x - y; break;
                case DF_MUL: r = x * y; break;
                default: r = x / y; break;
            }
            df_set_f(&o[i], r);
        }
    } else {
        for (int64_t i = 0; i < n; i++) {
            int64_t x = a[i].i, y = b[i].i, r = 0;
            switch (op) {
                case DF_ADD: if (__builtin_add_overflow(x, y, &r)) pat_int_overflow(); break;
                case DF_SUB: if (__builtin_sub_overflow(x, y, &r)) pat_int_overflow(); break;
                case DF_MUL: if (__builtin_mul_overflow(x, y, &r)) pat_int_overflow(); break;
                default:
                    if (y == 0) pat_panic_msg("RuntimeError: division by zero");
                    r = pat_mod_int(x, y);
                    break;
            }
            o[i].i = r;
        }
    }
    O->len = n;
}

/* out[i] = a[i] op scalar (left != 0: scalar op a[i]); si/sf are the scalar
 * as int64 (int result path) or double (float result path); bit 32 of
 * packed marks a float scalar, which an int column compares as doubles */
void pat_df_scalar(int64_t packed, int64_t la, int64_t si, double sf, int64_t ow, int64_t n) {
    int64_t op = packed & 0xff;
    char kc = (char)((packed >> 8) & 0xff), ko = (char)((packed >> 16) & 0xff);
    int64_t left = (packed >> 24) & 0xff;
    int64_t sflt = (packed >> 32) & 1;
    ListData *A = df_ld(la), *O = df_ld(ow);
    Slot *a = A->items, *o = O->items;
    if (ko == 'o') {
        if (kc == 'o') {
            int64_t v = si != 0;
            for (int64_t i = 0; i < n; i++) {
                int64_t x = left ? v : (a[i].i != 0), y = left ? (a[i].i != 0) : v, r;
                switch (op) {
                    case DF_AND: r = x && y; break;
                    case DF_OR: r = x || y; break;
                    case DF_EQ: r = x == y; break;
                    default: r = x != y; break;
                }
                o[i].i = r;
            }
        } else if (kc == 'f') {
            for (int64_t i = 0; i < n; i++) {
                double x = left ? sf : df_slot_f(a[i]), y = left ? df_slot_f(a[i]) : sf;
                o[i].i = df_cmp_f(op, x, y);
            }
        } else if (sflt) {
            for (int64_t i = 0; i < n; i++) {
                double v = (double)a[i].i, x = left ? sf : v, y = left ? v : sf;
                o[i].i = df_cmp_f(op, x, y);
            }
        } else {
            for (int64_t i = 0; i < n; i++) {
                int64_t x = left ? si : a[i].i, y = left ? a[i].i : si;
                o[i].i = df_cmp_i(op, x, y);
            }
        }
        O->len = n;
        return;
    }
    if (ko == 'f') {
        for (int64_t i = 0; i < n; i++) {
            double x = left ? sf : df_get_f(kc, a, i), y = left ? df_get_f(kc, a, i) : sf, r;
            switch (op) {
                case DF_ADD: r = x + y; break;
                case DF_SUB: r = x - y; break;
                case DF_MUL: r = x * y; break;
                default: r = x / y; break;
            }
            df_set_f(&o[i], r);
        }
    } else {
        for (int64_t i = 0; i < n; i++) {
            int64_t x = left ? si : a[i].i, y = left ? a[i].i : si, r = 0;
            switch (op) {
                case DF_ADD: if (__builtin_add_overflow(x, y, &r)) pat_int_overflow(); break;
                case DF_SUB: if (__builtin_sub_overflow(x, y, &r)) pat_int_overflow(); break;
                case DF_MUL: if (__builtin_mul_overflow(x, y, &r)) pat_int_overflow(); break;
                default:
                    if (y == 0) pat_panic_msg("RuntimeError: division by zero");
                    r = pat_mod_int(x, y);
                    break;
            }
            o[i].i = r;
        }
    }
    O->len = n;
}

/* the base-offset indices of the mask's true cells; the output list's
 * length is set to the match count and returned */
int64_t pat_df_select(int64_t mw, int64_t ow, int64_t n, int64_t base) {
    ListData *M = df_ld(mw), *O = df_ld(ow);
    int64_t c = 0;
    for (int64_t i = 0; i < n; i++)
        if (M->items[i].i) O->items[c++].i = base + i;
    O->len = c;
    return c;
}

/* out[i] = src[idx[i]]; 'b' (boxed, e.g. str) elements are retained */
/* the [lo, hi) range of a gather into a preallocated output (parallel);
 * the storage kind and the result are words, as runtime/std/dataframe.pat
 * declares them (the wasm target checks the signature): 0 */
int64_t pat_df_gather_into(int64_t k, int64_t sw, int64_t iw, int64_t ow, int64_t lo, int64_t hi) {
    ListData *S = df_ld(sw), *I = df_ld(iw), *O = df_ld(ow);
    if (k == 'b') {
        for (int64_t i = lo; i < hi; i++) {
            int64_t j = I->items[i].i;
            Obj *e = (Obj *)S->items[j].p;
            pat_retain(e);
            O->items[i].p = e;
        }
        return 0;
    }
    int64_t i = lo;
    for (; i + 8 <= hi; i += 8) {
        int64_t j0 = I->items[i + 0].i, j1 = I->items[i + 1].i;
        int64_t j2 = I->items[i + 2].i, j3 = I->items[i + 3].i;
        int64_t j4 = I->items[i + 4].i, j5 = I->items[i + 5].i;
        int64_t j6 = I->items[i + 6].i, j7 = I->items[i + 7].i;
        O->items[i + 0] = S->items[j0];
        O->items[i + 1] = S->items[j1];
        O->items[i + 2] = S->items[j2];
        O->items[i + 3] = S->items[j3];
        O->items[i + 4] = S->items[j4];
        O->items[i + 5] = S->items[j5];
        O->items[i + 6] = S->items[j6];
        O->items[i + 7] = S->items[j7];
    }
    for (; i < hi; i++) O->items[i] = S->items[I->items[i].i];
    return 0;
}

void pat_df_gather(char k, int64_t sw, int64_t iw, int64_t ow, int64_t n) {
    ListData *S = df_ld(sw), *I = df_ld(iw), *O = df_ld(ow);
    if (k == 'b') {
        for (int64_t i = 0; i < n; i++) {
            int64_t j = I->items[i].i;
            Obj *e = (Obj *)S->items[j].p;
            pat_retain(e);
            O->items[i].p = e;
        }
    } else {
        /* 8 independent loads in flight: random gathers are latency-bound,
         * so unrolling exposes memory-level parallelism (NEON has no
         * 64-bit gather) */
        int64_t i = 0;
        for (; i + 8 <= n; i += 8) {
            int64_t j0 = I->items[i + 0].i, j1 = I->items[i + 1].i;
            int64_t j2 = I->items[i + 2].i, j3 = I->items[i + 3].i;
            int64_t j4 = I->items[i + 4].i, j5 = I->items[i + 5].i;
            int64_t j6 = I->items[i + 6].i, j7 = I->items[i + 7].i;
            O->items[i + 0] = S->items[j0];
            O->items[i + 1] = S->items[j1];
            O->items[i + 2] = S->items[j2];
            O->items[i + 3] = S->items[j3];
            O->items[i + 4] = S->items[j4];
            O->items[i + 5] = S->items[j5];
            O->items[i + 6] = S->items[j6];
            O->items[i + 7] = S->items[j7];
        }
        for (; i < n; i++) O->items[i] = S->items[I->items[i].i];
    }
    O->len = n;
}

/* the [lo, hi) range of a gather whose index -1 is a missing cell, as
 * read_df stores one: NaN in a float output (an int source's values are
 * converted), "" in a str one: 0 */
int64_t pat_df_gather_na(int64_t k, int64_t sw, int64_t iw, int64_t ow, int64_t lo, int64_t hi) {
    ListData *S = df_ld(sw), *I = df_ld(iw), *O = df_ld(ow);
    if (k == 'b') {
        Obj *none = (Obj *)box_str_n((char *)calloc(1, 1), 0, -1);
        for (int64_t i = lo; i < hi; i++) {
            int64_t j = I->items[i].i;
            Obj *e = j < 0 ? none : (Obj *)S->items[j].p;
            pat_retain(e);
            O->items[i].p = e;
        }
        pat_release(none);
        return 0;
    }
    for (int64_t i = lo; i < hi; i++) {
        int64_t j = I->items[i].i;
        df_set_f(&O->items[i], j < 0 ? NAN : df_get_f((char)k, S->items, j));
    }
    return 0;
}

/* out[i] = a[i], or f[i] where a[i] is missing (NaN, or "" for a str);
 * packed = a's kind | f's kind << 8 | one << 16 (one: f is one cell, for
 * every row) */
void pat_df_fillna(int64_t packed, int64_t aw, int64_t fw, int64_t ow, int64_t n) {
    char ka = (char)(packed & 0xff), kf = (char)((packed >> 8) & 0xff);
    int64_t step = ((packed >> 16) & 1) ? 0 : 1;
    ListData *A = df_ld(aw), *F = df_ld(fw), *O = df_ld(ow);
    if (ka == 'b') {
        for (int64_t i = 0; i < n; i++) {
            Obj *e = (Obj *)A->items[i].p;
            if (str_meta(e)->bytes == 0) e = (Obj *)F->items[i * step].p;
            pat_retain(e);
            O->items[i].p = e;
        }
        return;
    }
    for (int64_t i = 0; i < n; i++) {
        double x = df_slot_f(A->items[i]);
        df_set_f(&O->items[i], x != x ? df_get_f(kf, F->items, i * step) : x);
    }
}

/* a bool per cell of a: whether it is missing (is_na), or for a bool list
 * with neg its negation */
void pat_df_flags(int64_t k, int64_t aw, int64_t ow, int64_t n, int64_t neg) {
    ListData *A = df_ld(aw), *O = df_ld(ow);
    for (int64_t i = 0; i < n; i++) {
        if (neg) O->items[i].i = A->items[i].i == 0;
        else if (k == 'f') O->items[i].i = isnan(df_slot_f(A->items[i])) != 0;
        else if (k == 'b') O->items[i].i = str_meta((Obj *)A->items[i].p)->bytes == 0;
        else O->items[i].i = 0;
    }
}

/* a float's bits mapped to a uint64 with the same order (-0.0 is 0.0) */
static uint64_t df_sortable_f(double d) {
    uint64_t u;
    d += 0.0;
    memcpy(&u, &d, 8);
    return (u & 0x8000000000000000ULL) ? ~u : (u | 0x8000000000000000ULL);
}

/* LSD radix sort of (key, idx) pairs by key (stable, so ties keep the
 * idx order): 4 passes of 16 bits over the sortable key bits */
static void df_radix_sort(uint64_t *keys, int64_t *idx, int64_t n) {
    uint64_t *tk = (uint64_t *)malloc((size_t)(n > 0 ? n : 1) * 8);
    int64_t *ti = (int64_t *)malloc((size_t)(n > 0 ? n : 1) * 8);
    uint64_t *cnt = (uint64_t *)malloc(65536 * 8);
    if (!tk || !ti || !cnt) pat_panic_msg("out of memory");
    uint64_t *ck = keys, *tk2 = tk;
    int64_t *ci = idx, *ti2 = ti;
    for (int pass = 0; pass < 4; pass++) {
        int shift = pass * 16;
        memset(cnt, 0, 65536 * 8);
        for (int64_t i = 0; i < n; i++) cnt[(ck[i] >> shift) & 0xffff]++;
        uint64_t sum = 0;
        for (int64_t d = 0; d < 65536; d++) { uint64_t c = cnt[d]; cnt[d] = sum; sum += c; }
        for (int64_t i = 0; i < n; i++) {
            uint64_t d = (ck[i] >> shift) & 0xffff;
            tk2[cnt[d]] = ck[i];
            ti2[cnt[d]] = ci[i];
            cnt[d]++;
        }
        /* ping-pong: no copy back; 4 passes (even) end in keys/idx */
        uint64_t *sw = ck; ck = tk2; tk2 = sw;
        int64_t *si = ci; ci = ti2; ti2 = si;
    }
    free(tk); free(ti); free(cnt);
}

/* `p.parse_float(i, j)` (std.ptr; runtime/core/str.pat's __ptr_parse_float):
 * the float n bytes spell, all of them — [+-] digits [. [digits]] or
 * [+-] . digits, then an optional [eE] [+-] digits; or [+-] inf, infinity
 * or nan in any case (nan: the quiet NaN, of either sign) — as its bits;
 * anything else (the empty range, a blank, `NA`) gives PARSE_NONE, a
 * signaling NaN no text gives. The value is correctly rounded, float(s)'s:
 * at most 19 significant digits making an integer below 2^53, times or
 * over a power of ten up to 10^22, both exact, round once (Clinger's fast
 * path); at most 19 digits and a power of ten up to 10^27 either way go
 * through span_wide's exact 128-bit product or quotient (not on wasm32,
 * whose libc lacks the 128-bit division); the others are strtod's on a
 * NUL-terminated copy (on the stack below 128 bytes). */
#define PARSE_NONE ((int64_t)0x7ff0000000000001LL)

static int span_word(const uint8_t *t, int64_t n, const char *w) {
    int64_t k = (int64_t)strlen(w);
    if (n != k) return 0;
    for (int64_t i = 0; i < n; i++)
        if ((t[i] | 0x20) != (uint8_t)w[i]) return 0;
    return 1;
}

#if defined(__SIZEOF_INT128__) && !defined(__wasi__)
/* w * 10^k, w below 10^19 and |k| <= 27, correctly rounded: 10^k is
 * 5^k * 2^k and 5^27 fits 64 bits, so w * 5^k is an exact 128-bit product
 * and w / 5^k a 128-bit quotient of at least 63 bits with a remainder;
 * the top 53 bits are rounded to nearest, ties to even, the bits below
 * and the remainder deciding. No subnormal or overflow in that range. */
static double span_wide(uint64_t w, int64_t k) {
    uint64_t p5 = 1;
    for (int64_t i = 0; i < (k < 0 ? -k : k); i++) p5 *= 5;
    unsigned __int128 q;
    int64_t e;
    int sticky = 0;
    if (k >= 0) {
        q = (unsigned __int128)w * p5;
        e = k;
    } else {
        int s = __builtin_clzll(w) + 63; /* w << s has 127 bits */
        unsigned __int128 a = (unsigned __int128)w << s;
        q = a / p5;
        sticky = a % p5 != 0;
        e = k - s;
    }
    uint64_t hi = (uint64_t)(q >> 64), lo = (uint64_t)q;
    int len = hi ? 128 - __builtin_clzll(hi) : 64 - __builtin_clzll(lo);
    if (len <= 53) return ldexp((double)lo, (int)e); /* exact (k >= 0 only) */
    int sh = len - 53;
    uint64_t m = (uint64_t)(q >> sh);
    unsigned __int128 rem = q & ((((unsigned __int128)1) << sh) - 1), half = ((unsigned __int128)1) << (sh - 1);
    if (rem > half || (rem == half && (sticky || (m & 1)))) m++;
    return ldexp((double)m, (int)(e + sh)); /* m == 2^53 is exact too */
}
#endif

int64_t pat_parse_float_span(const uint8_t *t, int64_t n) {
    static const double p10[23] = {1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11,
                                   1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22};
    if (n <= 0) return PARSE_NONE;
    int64_t i = 0;
    int neg = 0;
    if (t[0] == '+' || t[0] == '-') { neg = t[0] == '-'; i = 1; }
    uint64_t w = 0;
    int64_t nd = 0, sig = 0, scale = 0;
    int dropped = 0;
    while (i < n && t[i] >= '0' && t[i] <= '9') {
        int d = t[i] - '0';
        nd++;
        if (sig < 19) { if (w || d) { w = w * 10 + (uint64_t)d; sig++; } }
        else { dropped = 1; scale++; }
        i++;
    }
    if (i < n && t[i] == '.') {
        i++;
        while (i < n && t[i] >= '0' && t[i] <= '9') {
            int d = t[i] - '0';
            nd++;
            if (sig < 19) { if (w || d) { w = w * 10 + (uint64_t)d; sig++; } scale--; }
            else dropped = 1;
            i++;
        }
    }
    if (nd == 0) {
        /* the bits themselves: float("-nan") has the sign bit set */
        if (span_word(t + i, n - i, "inf") || span_word(t + i, n - i, "infinity"))
            return neg ? (int64_t)0xfff0000000000000ULL : (int64_t)0x7ff0000000000000LL;
        if (span_word(t + i, n - i, "nan"))
            return neg ? (int64_t)0xfff8000000000000ULL : (int64_t)0x7ff8000000000000LL;
        return PARSE_NONE;
    }
    if (i < n && (t[i] == 'e' || t[i] == 'E')) {
        i++;
        int eneg = 0;
        if (i < n && (t[i] == '+' || t[i] == '-')) { eneg = t[i] == '-'; i++; }
        int64_t e = 0, ed = 0;
        while (i < n && t[i] >= '0' && t[i] <= '9') {
            if (e < 100000) e = e * 10 + (t[i] - '0');
            ed++;
            i++;
        }
        if (ed == 0) return PARSE_NONE;
        scale += eneg ? -e : e;
    }
    if (i != n) return PARSE_NONE;
    double v;
    if (w == 0) {
        v = 0.0;
    } else if (!dropped && w <= ((uint64_t)1 << 53) && scale >= -22 && scale <= 22) {
        v = scale < 0 ? (double)w / p10[-scale] : (double)w * p10[scale];
#if defined(__SIZEOF_INT128__) && !defined(__wasi__)
    } else if (!dropped && scale >= -27 && scale <= 27) {
        v = span_wide(w, scale);
#endif
    } else {
        char stack[128];
        char *s = n < (int64_t)sizeof stack ? stack : (char *)malloc((size_t)n + 1);
        if (!s) pat_panic_msg("out of memory");
        memcpy(s, t, (size_t)n);
        s[n] = 0;
        v = strtod(neg ? s + 1 : s, NULL);
        if (s != stack) free(s);
    }
    if (neg) v = -v;
    int64_t b;
    memcpy(&b, &v, 8);
    return b;
}

/* a per-call interner over field spans: open addressing, FNV-1a key */
typedef struct { uint64_t h; uint32_t len; void *box; } CsvStrEnt;
#define CSV_INTERN_SHARDS 64
typedef struct { CsvStrEnt *tab; int64_t cap; int64_t used; pthread_mutex_t mu; } CsvInternTab;
typedef struct { CsvInternTab tabs[CSV_INTERN_SHARDS]; const char *t; } CsvIntern;

/* a word-wise hash (wyhash-style): 8 bytes at a time, so short strings
 * hash ~8x faster than byte-wise FNV; used for the CSV interner and the
 * gids/join tables */
static inline uint64_t df_mix64(uint64_t x) {
    x ^= x >> 33; x *= 0xff51afd7ed558ccdULL;
    x ^= x >> 33; x *= 0xc4ceb9fe1a85ec53ULL;
    x ^= x >> 33;
    return x;
}

static uint64_t df_hash_str(const char *v, int64_t n) {
    uint64_t h = 0x9e3779b97f4a7c15ULL ^ (uint64_t)n * 0x9e3779b97f4a7c15ULL;
    int64_t i = 0;
    for (; i + 8 <= n; i += 8) {
        uint64_t w;
        memcpy(&w, v + i, 8);
        h = df_mix64(h ^ w);
    }
    if (i < n) {
        uint64_t w = 0;
        memcpy(&w, v + i, (size_t)(n - i));
        h = df_mix64(h ^ w);
    }
    return h;
}

static void csv_intern_grow(CsvInternTab *in) {
    int64_t ncap = in->cap * 2;
    CsvStrEnt *nt = (CsvStrEnt *)calloc((size_t)ncap, sizeof(CsvStrEnt));
    for (int64_t i = 0; i < in->cap; i++) {
        if (in->tab[i].box) {
            uint64_t h = in->tab[i].h;
            int64_t j = (int64_t)(h & (uint64_t)(ncap - 1));
            while (nt[j].box) j = (j + 1) & (ncap - 1);
            nt[j] = in->tab[i];
        }
    }
    free(in->tab);
    in->tab = nt;
    in->cap = ncap;
}

/* the interned box for a value string (creating it on first sight); the
 * entry compares against the stored box's own bytes, so the caller's
 * pointer may be a transient scratch buffer */
static void *csv_intern_get(CsvIntern *in, const char *v, int64_t n) {
    uint64_t h = df_hash_str(v, n);
    /* shard by hash: equal values always land in the same shard, so they
     * share one box and box-pointer identity stays global to the read */
    CsvInternTab *t = &in->tabs[h & (CSV_INTERN_SHARDS - 1)];
    pthread_mutex_lock(&t->mu);
    if ((t->used + 1) * 10 >= t->cap * 7) csv_intern_grow(t);
    int64_t j = (int64_t)(h & (uint64_t)(t->cap - 1));
    while (t->tab[j].box) {
        Obj *b = (Obj *)t->tab[j].box;
        if (t->tab[j].h == h && str_meta(b)->bytes == n && memcmp(b->u.s, v, (size_t)n) == 0) {
            pat_retain(b);
            pthread_mutex_unlock(&t->mu);
            return b;
        }
        j = (j + 1) & (t->cap - 1);
    }
    char *buf = (char *)malloc((size_t)n + 1);
    memcpy(buf, v, (size_t)n);
    buf[n] = 0;
    Obj *b = (Obj *)box_str_n(buf, n, -1);
    b->rc = RC_PINNED; /* interned = shared: immortal, retain/release are no-ops */
    t->tab[j].h = h;
    t->tab[j].len = (uint32_t)n;
    t->tab[j].box = b;
    t->used++;
    pthread_mutex_unlock(&t->mu);
    return b;
}

/* ----- std.dataframe's table reader (read_df's compiled path) -----
 *
 * pandas' C tokenizer at read_csv's defaults (quoting QUOTE_MINIMAL,
 * doublequote, skip_blank_lines): a record ends at an unquoted \n, \r\n
 * or lone \r; a field that starts with '"' is quoted: it runs to the
 * next lone '"' ("" inside is a quote; separators and line breaks inside
 * are text), and what follows the closing quote up to the separator or
 * the line end is appended to it; a '"' inside an unquoted field is
 * text; a line of blanks (' ' and '\t' other than the separator) is
 * skipped as an empty line is. The text is the whole file, read into one
 * buffer; read_df cuts it into chunks at record starts. Each chunk is
 * tokenized twice: once to count its records and classify each kept
 * column's fields (pat_df_tab_scan), once to write its cells into the
 * frame's columns at the chunk's first row (pat_df_tab_build). No field
 * span is kept between the passes. */

typedef struct {
    uint8_t sep;
    int64_t nna, namax;   /* the NA words, their longest length */
    char **na;
    int64_t *nalen;
    int has_empty_na;     /* "" is an NA word */
    uint64_t short_na[9][24]; /* the NA words of 1 to 8 bytes, little-endian in a word, by length */
    int nshort[9];
    uint8_t na_first[256]; /* the first bytes of the NA words */
    uint8_t stop[256];    /* the bytes that end an unquoted field: the separator, \n, \r */
    int64_t ncols_all;    /* the header's fields (the first record's) */
    int64_t ncols;        /* the kept columns */
    int64_t *kept;        /* their field numbers */
    int64_t kindsw, outsw; /* the build's column kinds and lists (list[int] box words) */
} TabCfg;

typedef struct {
    int64_t nrows;
    int64_t err;          /* the first record longer than the header: its field count (0: none) */
    int64_t err_row;      /* its row, in the chunk */
    int64_t open_quote;   /* a quote left open at the chunk's end */
    int64_t bad_utf8;     /* a str cell that is not UTF-8 (set by the build) */
    uint8_t *fl;          /* per kept column: TAB_INT .. TAB_VAL */
    uint8_t *mode;        /* per kept column: what vals keeps (TAB_M_*) */
    int64_t **vals;       /* per kept column: its cells, while they are numbers or bools */
    int64_t vcap;         /* the rows vals have room for */
    int64_t ncols;        /* the kept columns */
    uint8_t *negz;        /* per kept column kept as ints: a -0 among them */
} TabChunk;

enum { TAB_INT = 1, TAB_FLOAT = 2, TAB_BOOL = 4, TAB_NA = 8, TAB_VAL = 16 };

typedef struct { char *b; int64_t n, cap; } TabArena;

static void tab_put(TabArena *a, const char *s, int64_t n) {
    if (n <= 0) return;
    if (a->n + n > a->cap) {
        int64_t c = a->cap ? a->cap : 256;
        while (a->n + n > c) c *= 2;
        a->b = (char *)realloc(a->b, (size_t)c);
        if (!a->b) pat_panic_msg("out of memory");
        a->cap = c;
    }
    memcpy(a->b + a->n, s, (size_t)n);
    a->n += n;
}

#define TAB_BLANK(c, sep) (((c) == ' ' || (c) == '\t') && (uint8_t)(c) != (sep))

/* SWAR: the bytes of x equal to b, as their high bits (exact at the lowest) */
static inline uint64_t tab_hasb(uint64_t x, uint8_t b) {
    uint64_t y = x ^ ((uint64_t)b * 0x0101010101010101ULL);
    return (y - 0x0101010101010101ULL) & ~y & 0x8080808080808080ULL;
}

/* the end of an unquoted field from p: the first separator, \n or \r, or
 * hi; byte by byte for the first 8 bytes (most fields are short), then
 * eight bytes at a time */
static inline int64_t tab_field_end(const char *t, int64_t p, int64_t hi, uint8_t sep, const uint8_t *stop) {
    int64_t e = p + 8 < hi ? p + 8 : hi;
    while (p < e) {
        if (stop[(uint8_t)t[p]]) return p;
        p++;
    }
    while (p + 8 <= hi) {
        uint64_t w;
        memcpy(&w, t + p, 8);
        uint64_t m = tab_hasb(w, sep) | tab_hasb(w, '\n') | tab_hasb(w, '\r');
        if (m) return p + (__builtin_ctzll(m) >> 3);
        p += 8;
    }
    while (p < hi) {
        if (stop[(uint8_t)t[p]]) return p;
        p++;
    }
    return hi;
}

/* One record from *pp (< hi): each field's place, fs[k] its offset in t
 * (or -(offset + 1) in the arena, for a quoted field) and fn[k] its
 * length, for the first cap fields (field k at k * stride); *pp moves
 * past the record's line
 * break. A quoted field's text is appended to the arena (the caller
 * empties it). Returns the field count, -1 for a blank line (passed over), -2
 * for a quote left open at hi. */
static int64_t tab_record(const char *t, int64_t *pp, int64_t hi, uint8_t sep, const uint8_t *stop, int64_t *fs, int64_t *fn, int64_t cap, int64_t stride, TabArena *ar) {
    int64_t p = *pp;
    char c = t[p];
    if (c == '\n') { *pp = p + 1; return -1; }
    if (c == '\r') {
        p++;
        if (p < hi && t[p] == '\n') p++;
        *pp = p;
        return -1;
    }
    if (TAB_BLANK(c, sep)) {
        int64_t q = p;
        while (q < hi && TAB_BLANK(t[q], sep)) q++;
        if (q == hi || t[q] == '\n' || t[q] == '\r') {
            if (q < hi && t[q] == '\r') {
                q++;
                if (q < hi && t[q] == '\n') q++;
            } else if (q < hi) q++;
            *pp = q;
            return -1;
        }
    }
    int64_t nf = 0;
    while (1) {
        int64_t s, n, q;
        if (p < hi && t[p] == '"') {
            int64_t a0 = ar->n;
            p++;
            while (1) {
                const char *h = (const char *)memchr(t + p, '"', (size_t)(hi - p));
                if (!h) { *pp = hi; return -2; }
                int64_t at = h - t;
                tab_put(ar, t + p, at - p);
                if (at + 1 < hi && t[at + 1] == '"') {
                    tab_put(ar, "\"", 1);
                    p = at + 2;
                    continue;
                }
                p = at + 1;
                break;
            }
            q = tab_field_end(t, p, hi, sep, stop);
            tab_put(ar, t + p, q - p);
            s = -(a0 + 1);
            n = ar->n - a0;
        } else {
            q = tab_field_end(t, p, hi, sep, stop);
            s = p;
            n = q - p;
        }
        if (nf < cap) { fs[nf * stride] = s; fn[nf * stride] = n; }
        nf++;
        if (q >= hi) { *pp = hi; return nf; }
        char d = t[q];
        if ((uint8_t)d == sep) {
            p = q + 1;
            if (p >= hi) {
                /* a separator at the end of the text: an empty last field */
                if (nf < cap) { fs[nf * stride] = p; fn[nf * stride] = 0; }
                nf++;
                *pp = hi;
                return nf;
            }
            continue;
        }
        q++;
        if (d == '\r' && q < hi && t[q] == '\n') q++;
        *pp = q;
        return nf;
    }
}

static inline const char *tab_at(const char *t, const TabArena *ar, int64_t s) {
    return s >= 0 ? t + s : ar->b + (-s - 1);
}

static inline int tab_is_na(const TabCfg *c, const char *v, int64_t n) {
    if (n == 0) return c->has_empty_na;
    if (n > c->namax) return 0;
    if (n <= 8) {
        int k = c->nshort[n];
        if (k == 0 || !c->na_first[(uint8_t)v[0]]) return 0;
        uint64_t w = 0;
        for (int64_t i = 0; i < n; i++) w |= (uint64_t)(uint8_t)v[i] << (8 * i);
        for (int i = 0; i < k; i++)
            if (c->short_na[n][i] == w) return 1;
        if (k < 24) return 0;
    }
    for (int64_t k = 0; k < c->nna; k++)
        if (c->nalen[k] == n && memcmp(c->na[k], v, (size_t)n) == 0) return 1;
    return 0;
}

static inline int tab_space(char ch) {
    return ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r' || ch == '\f' || ch == '\v';
}

/* the span without the blanks around it (pandas' numeric conversions skip them) */
static inline void tab_trim(const char **v, int64_t *n) {
    const char *a = *v;
    int64_t m = *n;
    while (m > 0 && tab_space(a[0])) { a++; m--; }
    while (m > 0 && tab_space(a[m - 1])) m--;
    *v = a;
    *n = m;
}

/* 1: [+-] digits within int64 (the value in *out); 2: [+-] digits beyond it; 0: not an int */
static int tab_int(const char *v, int64_t n, int64_t *out) {
    int64_t i = 0;
    int neg = 0;
    if (n == 0) return 0;
    if (v[0] == '+' || v[0] == '-') { neg = v[0] == '-'; i = 1; }
    if (i == n) return 0;
    uint64_t acc = 0;
    int big = 0;
    for (; i < n; i++) {
        char ch = v[i];
        if (ch < '0' || ch > '9') return 0;
        uint64_t d = (uint64_t)(ch - '0');
        if (acc > (UINT64_MAX - d) / 10) big = 1;
        else acc = acc * 10 + d;
    }
    if (big || acc > (neg ? (uint64_t)1 << 63 : (uint64_t)INT64_MAX)) return 2;
    *out = neg ? (int64_t)(0 - acc) : (int64_t)acc;
    return 1;
}

/* true or false in any case (no blank around): 1 with the value in *out */
static int tab_bool(const char *v, int64_t n, int *out) {
    if (n == 4 && (v[0] | 32) == 't' && (v[1] | 32) == 'r' && (v[2] | 32) == 'u' && (v[3] | 32) == 'e') { *out = 1; return 1; }
    if (n == 5 && (v[0] | 32) == 'f' && (v[1] | 32) == 'a' && (v[2] | 32) == 'l' && (v[3] | 32) == 's' && (v[4] | 32) == 'e') { *out = 0; return 1; }
    return 0;
}

/* whether a trimmed span is a float by pat_parse_float_span's grammar
 * ([+-] digits [. [digits]] or [+-] . digits, then [eE] [+-] digits; or
 * [+-] inf, infinity or nan in any case), without its value */
static int tab_float_ok(const char *v, int64_t n) {
    int64_t i = 0;
    if (n == 0) return 0;
    if (v[0] == '+' || v[0] == '-') i = 1;
    if (i == n) return 0;
    char c0 = v[i] | 32;
    if (c0 == 'i' || c0 == 'n') return pat_parse_float_span((const uint8_t *)v, n) != PARSE_NONE;
    int64_t digits = 0;
    while (i < n && v[i] >= '0' && v[i] <= '9') { i++; digits++; }
    if (i < n && v[i] == '.') {
        i++;
        while (i < n && v[i] >= '0' && v[i] <= '9') { i++; digits++; }
    }
    if (digits == 0) return 0;
    if (i < n && (v[i] == 'e' || v[i] == 'E')) {
        i++;
        if (i < n && (v[i] == '+' || v[i] == '-')) i++;
        int64_t ed = 0;
        while (i < n && v[i] >= '0' && v[i] <= '9') { i++; ed++; }
        if (ed == 0) return 0;
    }
    return i == n;
}

/* the reader's settings: the separator, the NA words (a list[str]), the
 * header's field count and the kept field numbers (a list[int]; 0: all) */
int64_t pat_df_tab_cfg(int64_t sep, int64_t naw, int64_t ncols_all, int64_t keepw) {
    TabCfg *c = (TabCfg *)calloc(1, sizeof(TabCfg));
    if (!c) pat_panic_msg("out of memory");
    c->sep = (uint8_t)sep;
    ListData *N = df_ld(naw);
    c->nna = N->len;
    c->na = (char **)malloc((size_t)(N->len + 1) * sizeof(char *));
    c->nalen = (int64_t *)malloc((size_t)(N->len + 1) * sizeof(int64_t));
    for (int64_t k = 0; k < N->len; k++) {
        Obj *b = (Obj *)N->items[k].p;
        c->na[k] = b->u.s;
        c->nalen[k] = str_meta(b)->bytes;
        if (c->nalen[k] == 0) c->has_empty_na = 1;
        if (c->nalen[k] > c->namax) c->namax = c->nalen[k];
        int64_t n = c->nalen[k];
        if (n >= 1) c->na_first[(uint8_t)c->na[k][0]] = 1;
        if (n >= 1 && n <= 8 && c->nshort[n] < 24) {
            uint64_t w = 0;
            memcpy(&w, c->na[k], (size_t)n);
            c->short_na[n][c->nshort[n]++] = w;
        }
    }
    c->stop[c->sep] = 1;
    c->stop['\n'] = 1;
    c->stop['\r'] = 1;
    c->ncols_all = ncols_all;
    if (keepw) {
        ListData *K = df_ld(keepw);
        c->ncols = K->len;
        c->kept = (int64_t *)malloc((size_t)(K->len + 1) * sizeof(int64_t));
        for (int64_t k = 0; k < K->len; k++) c->kept[k] = K->items[k].i;
    } else {
        c->ncols = ncols_all;
        c->kept = (int64_t *)malloc((size_t)(ncols_all + 1) * sizeof(int64_t));
        for (int64_t k = 0; k < ncols_all; k++) c->kept[k] = k;
    }
    return (int64_t)c;
}

void pat_df_tab_cfg_free(int64_t cw) {
    TabCfg *c = (TabCfg *)cw;
    free(c->na); free(c->nalen); free(c->kept); free(c);
}

/* The first record at or after lo, before hi: its fields as a new
 * list[str] (NULL when there is none, a quote is left open or a field is
 * not UTF-8: *end tells, -1, -2 or -3); *end gets the offset past it. */
void *pat_df_tab_first(int64_t sep, int64_t tp, int64_t lo, int64_t hi, int64_t *end) {
    const char *t = (const char *)tp;
    uint8_t stop[256] = {0};
    stop[(uint8_t)sep] = stop['\n'] = stop['\r'] = 1;
    *end = 0;
    int64_t p = lo, nf = -1;
    TabArena ar = {0};
    int64_t cap = 64;
    int64_t *fs = NULL, *fn = NULL;
    while (1) {
        free(fs); free(fn);
        fs = (int64_t *)malloc((size_t)cap * 8);
        fn = (int64_t *)malloc((size_t)cap * 8);
        p = lo;
        nf = -1;
        ar.n = 0;
        while (p < hi && (nf = tab_record(t, &p, hi, (uint8_t)sep, stop, fs, fn, cap, 1, &ar)) == -1) {}
        if (nf <= cap) break;
        cap = nf;
    }
    void *out = NULL;
    if (nf == -2) *end = -2;
    else if (nf < 0) *end = -1;
    else {
        out = pat_df_list_new('b', nf);
        ListData *O = df_ld((int64_t)out);
        for (int64_t k = 0; k < nf; k++) {
            const char *v = tab_at(t, &ar, fs[k]);
            if (!pat_utf8_valid((const uint8_t *)v, fn[k])) { *end = -3; break; }
            char *b = (char *)malloc((size_t)fn[k] + 1);
            memcpy(b, v, (size_t)fn[k]);
            b[fn[k]] = 0;
            O->items[k].p = box_str_n(b, fn[k], -1);
        }
        if (*end != -3) *end = p;
    }
    free(fs); free(fn); free(ar.b);
    return out;
}

/* Record starts that cut [lo, hi) into chunks of about `approx` bytes:
 * the offsets into the list[int] ow (lo first, hi last). Without a quote
 * in the text a record starts past each \n; with one, the records are
 * followed from lo (a quoted field may hold line breaks). sepq is the
 * separator's byte plus 256 when the text holds a quote. */
void pat_df_tab_bounds(int64_t sepq, int64_t tp, int64_t lo, int64_t hi, int64_t approx, int64_t ow) {
    int64_t sep = sepq & 255, quoted = sepq >> 8;
    const char *t = (const char *)tp;
    uint8_t stop[256] = {0};
    stop[(uint8_t)sep] = stop['\n'] = stop['\r'] = 1;
    ListData *O = df_ld(ow);
    int64_t n = 0;
    int64_t cap = (hi - lo) / (approx > 0 ? approx : 1) + 3;
    if (O->cap < cap) {
        O->items = (Slot *)realloc(O->items, (size_t)cap * sizeof(Slot));
        if (!O->items) pat_panic_msg("out of memory");
        O->cap = cap;
    }
    O->items[n++].i = lo;
    if (!quoted) {
        int64_t p = lo;
        while (p + approx < hi) {
            const char *h = (const char *)memchr(t + p + approx, '\n', (size_t)(hi - p - approx));
            if (!h || h + 1 - t >= hi) break;
            p = h + 1 - t;
            O->items[n++].i = p;
        }
    } else {
        TabArena ar = {0};
        int64_t p = lo, next = lo + approx;
        while (p < hi) {
            ar.n = 0;
            if (tab_record(t, &p, hi, (uint8_t)sep, stop, NULL, NULL, 0, 1, &ar) == -2) break;
            if (p >= next && p < hi) {
                O->items[n++].i = p;
                next = p + approx;
            }
        }
        free(ar.b);
    }
    O->items[n++].i = hi;
    O->len = n;
}

/* What a chunk's pass 1 keeps of a kept column besides its flags: its
 * cells while they are numbers or bools (TAB_M_INT int64, TAB_M_FLOAT
 * double bits, NaN for a missing field, TAB_M_BOOL 0/1), so a numeric
 * table is tokenized once; TAB_M_TEXT once a field is neither (the
 * build tokenizes the chunk again for that column). */
enum { TAB_M_UNSET = 0, TAB_M_INT, TAB_M_FLOAT, TAB_M_BOOL, TAB_M_TEXT };

/* field classes */
enum { TAB_C_NA = 0, TAB_C_INT, TAB_C_FLOAT, TAB_C_BOOL, TAB_C_OTHER };

#define TAB_NAN_BITS ((int64_t)0x7ff8000000000000LL)

/* a field's class and value (*iv for an int and a bool, *fv's bits for a
 * float when want_float; for an int, *fv is 1 when it is a negative zero,
 * `-0`, whose float is -0.0) */
static inline int tab_class(const TabCfg *c, const char *v, int64_t n, int want_float, int64_t *iv, int64_t *fv) {
    if (tab_is_na(c, v, n)) return TAB_C_NA;
    const char *w = v;
    int64_t m = n;
    tab_trim(&w, &m);
    int r = tab_int(w, m, iv);
    if (r == 1) {
        *fv = *iv == 0 && w[0] == '-';
        return TAB_C_INT;
    }
    if (r == 2) return TAB_C_OTHER;
    if (want_float) {
        int64_t b = m > 0 ? pat_parse_float_span((const uint8_t *)w, m) : PARSE_NONE;
        if (b != PARSE_NONE) { *fv = b; return TAB_C_FLOAT; }
    } else if (tab_float_ok(w, m)) return TAB_C_FLOAT;
    int b;
    if (tab_bool(v, n, &b)) { *iv = b; return TAB_C_BOOL; }
    return TAB_C_OTHER;
}

static inline void tab_flag(uint8_t *f, int cls) {
    switch (cls) {
    case TAB_C_NA: *f |= TAB_NA; return;
    case TAB_C_INT: *f = (uint8_t)((*f | TAB_VAL) & ~TAB_BOOL); return;
    case TAB_C_FLOAT: *f = (uint8_t)((*f | TAB_VAL) & ~(TAB_INT | TAB_BOOL)); return;
    case TAB_C_BOOL: *f = (uint8_t)((*f | TAB_VAL) & ~(TAB_INT | TAB_FLOAT)); return;
    default: *f = (uint8_t)((*f | TAB_VAL) & ~7); return;
    }
}

static void tab_grow(TabChunk *k, int64_t nc, int64_t need) {
    if (need <= k->vcap) return;
    int64_t cap = k->vcap ? k->vcap : 256;
    while (cap < need) cap *= 2;
    for (int64_t j = 0; j < nc; j++) {
        if (k->mode[j] == TAB_M_TEXT) continue;
        k->vals[j] = (int64_t *)realloc(k->vals[j], (size_t)cap * 8);
        if (!k->vals[j]) pat_panic_msg("out of memory");
    }
    k->vcap = cap;
}

/* the records a block holds, at most: a block's fields fill about 64K
 * spans, kept field by field (field k of the block's record i at
 * k * R + i), so a column's fields of the block are read in a row */
static int64_t tab_block_rows(int64_t cap) {
    int64_t R = 65536 / cap;
    if (R < 8) R = 8;
    if (R > 256) R = 256;
    return R;
}

/* Pass 1 over the records of [lo, hi): count them, classify the kept
 * columns' fields, keep the cells of the columns that are numbers or
 * bools so far; returns the chunk (pat_df_tab_* read it). Records are
 * tokenized a block at a time, then each column's fields of the block
 * handled in a row. */
int64_t pat_df_tab_scan(int64_t cw, int64_t tp, int64_t lo, int64_t hi) {
    const TabCfg *c = (const TabCfg *)cw;
    const char *t = (const char *)tp;
    int64_t nc = c->ncols;
    TabChunk *k = (TabChunk *)calloc(1, sizeof(TabChunk));
    if (!k) pat_panic_msg("out of memory");
    k->fl = (uint8_t *)malloc((size_t)(nc + 1));
    k->mode = (uint8_t *)calloc((size_t)(nc + 1), 1);
    k->vals = (int64_t **)calloc((size_t)(nc + 1), sizeof(int64_t *));
    k->negz = (uint8_t *)calloc((size_t)(nc + 1), 1);
    if (!k->fl || !k->mode || !k->vals || !k->negz) pat_panic_msg("out of memory");
    for (int64_t j = 0; j < nc; j++) k->fl[j] = TAB_INT | TAB_FLOAT | TAB_BOOL;
    k->ncols = nc;
    int64_t cap = c->ncols_all + 1;
    int64_t R = tab_block_rows(cap);
    int64_t *fs = (int64_t *)malloc((size_t)(R * cap) * 8), *fn = (int64_t *)malloc((size_t)(R * cap) * 8);
    int64_t *nfs = (int64_t *)malloc((size_t)R * 8);
    if (!fs || !fn || !nfs) pat_panic_msg("out of memory");
    TabArena ar = {0};
    int64_t p = lo, row = 0;
    while (p < hi) {
        int64_t r = 0;
        ar.n = 0;
        while (r < R && p < hi) {
            int64_t nf = tab_record(t, &p, hi, c->sep, c->stop, fs + r, fn + r, cap, R, &ar);
            if (nf == -1) continue;
            if (nf == -2) { k->open_quote = 1; break; }
            if (nf > c->ncols_all && k->err == 0) { k->err = nf; k->err_row = row + r; }
            nfs[r++] = nf;
        }
        if (r == 0) break;
        tab_grow(k, nc, row + r);
        for (int64_t j = 0; j < nc; j++) {
            int64_t src = c->kept[j];
            uint8_t *f = &k->fl[j];
            int64_t *o = k->vals[j];
            for (int64_t i = 0; i < r; i++) {
                const char *v = "";
                int64_t n = 0;
                int cls = TAB_C_NA;
                int64_t iv = 0, fv = 0;
                int mode = k->mode[j];
                if (src < nfs[i]) {
                    v = tab_at(t, &ar, fs[src * R + i]);
                    n = fn[src * R + i];
                    cls = tab_class(c, v, n, mode != TAB_M_TEXT && mode != TAB_M_BOOL, &iv, &fv);
                }
                tab_flag(f, cls);
                if (mode == TAB_M_TEXT) continue;
                int64_t at = row + i;
                if (mode == TAB_M_UNSET) {
                    /* the column's first field (row 0): a missing one starts a float column */
                    mode = cls == TAB_C_INT ? TAB_M_INT : cls == TAB_C_FLOAT || cls == TAB_C_NA ? TAB_M_FLOAT : cls == TAB_C_BOOL ? TAB_M_BOOL : TAB_M_TEXT;
                    k->mode[j] = (uint8_t)mode;
                    if (mode == TAB_M_TEXT) { free(k->vals[j]); k->vals[j] = NULL; o = NULL; continue; }
                }
                if (mode == TAB_M_INT) {
                    if (cls == TAB_C_INT) {
                        o[at] = iv;
                        k->negz[j] |= (uint8_t)fv;
                        continue;
                    }
                    if ((cls == TAB_C_NA || cls == TAB_C_FLOAT) && k->negz[j]) {
                        /* a -0 kept as the int 0 is -0.0 in a float column: from the text */
                        k->mode[j] = TAB_M_TEXT;
                        free(k->vals[j]); k->vals[j] = NULL; o = NULL;
                        continue;
                    }
                    if (cls == TAB_C_NA || cls == TAB_C_FLOAT) {
                        /* the ints so far as doubles: (double)x rounds as x's text parses */
                        for (int64_t q = 0; q < at; q++) { double d = (double)o[q]; memcpy(&o[q], &d, 8); }
                        k->mode[j] = mode = TAB_M_FLOAT;
                        if (cls == TAB_C_FLOAT) {
                            o[at] = fv;
                            continue;
                        }
                    } else {
                        k->mode[j] = TAB_M_TEXT;
                        free(k->vals[j]); k->vals[j] = NULL; o = NULL;
                        continue;
                    }
                }
                if (mode == TAB_M_FLOAT) {
                    if (cls == TAB_C_NA) { o[at] = TAB_NAN_BITS; continue; }
                    if (cls == TAB_C_FLOAT) { o[at] = fv; continue; }
                    if (cls == TAB_C_INT) {
                        double d = fv ? -0.0 : (double)iv;
                        memcpy(&o[at], &d, 8);
                        continue;
                    }
                    k->mode[j] = TAB_M_TEXT;
                    free(k->vals[j]); k->vals[j] = NULL; o = NULL;
                    continue;
                }
                if (mode == TAB_M_BOOL) {
                    if (cls == TAB_C_BOOL) { o[at] = iv; continue; }
                    k->mode[j] = TAB_M_TEXT;
                    free(k->vals[j]); k->vals[j] = NULL; o = NULL;
                    continue;
                }
            }
        }
        row += r;
        if (k->open_quote) break;
    }
    k->nrows = row;
    free(fs); free(fn); free(nfs); free(ar.b);
    return (int64_t)k;
}

int64_t pat_df_tab_nrows(int64_t kw) { return ((TabChunk *)kw)->nrows; }
int64_t pat_df_tab_flags(int64_t kw, int64_t j) { return ((TabChunk *)kw)->fl[j]; }
/* the chunk's error: 0; the field count of its first record longer than
 * the header (its row in the chunk in err_row); -2 a quote left open;
 * -3 a str cell not UTF-8 */
int64_t pat_df_tab_err(int64_t kw) {
    TabChunk *k = (TabChunk *)kw;
    if (k->open_quote) return -2;
    if (k->bad_utf8) return -3;
    return k->err;
}
int64_t pat_df_tab_err_row(int64_t kw) { return ((TabChunk *)kw)->err_row; }
void pat_df_tab_free(int64_t kw) {
    TabChunk *k = (TabChunk *)kw;
    if (k->vals) {
        for (int64_t j = 0; k->mode && j < k->ncols; j++) free(k->vals[j]);
        free(k->vals);
    }
    free(k->fl);
    free(k->mode);
    free(k->negz);
    free(k);
}

/* the build's columns: their kinds (a list[int] of 105 int, 102 float,
 * 111 bool, 98 str) and lists (a list[int] of the lists' box words) */
void pat_df_tab_cfg_cols(int64_t cw, int64_t kindsw, int64_t outsw) {
    TabCfg *c = (TabCfg *)cw;
    c->kindsw = kindsw;
    c->outsw = outsw;
}

/* whether pass 1 kept a column's cells in a form its kind takes */
static inline int tab_kept_fits(int mode, int negz, int64_t kind) {
    return (kind == 105 && mode == TAB_M_INT) || (kind == 102 && ((mode == TAB_M_INT && !negz) || mode == TAB_M_FLOAT)) || (kind == 111 && mode == TAB_M_BOOL);
}

/* whether a chunk's build tokenizes its text again (a str column, or a
 * column pass 1 stopped keeping): the text is freed before the build
 * when no chunk does (kinds: a list[int] of the column kinds) */
int64_t pat_df_tab_needs_text(int64_t cw, int64_t kw, int64_t kindsw) {
    const TabCfg *c = (const TabCfg *)cw;
    TabChunk *k = (TabChunk *)kw;
    ListData *KD = df_ld(kindsw);
    for (int64_t j = 0; j < c->ncols; j++)
        if (k->nrows > 0 && !tab_kept_fits(k->mode[j], k->negz[j], KD->items[j].i)) return 1;
    return 0;
}

/* Pass 2 of [lo, hi): each kept column's cells into its list at rows
 * base.. (the lists pat_df_tab_cfg_cols gave): the cells pass 1 kept are
 * copied (ints made doubles in a float column); the other columns'
 * (str, and those pass 1 stopped keeping) come from the text tokenized
 * again, a block of records at a time. An NA cell is NaN in a float
 * column and "" in a str column. The chunk's kept cells are freed. */
void pat_df_tab_build(int64_t cw, int64_t kw, int64_t tp, int64_t lo, int64_t hi, int64_t base) {
    const TabCfg *c = (const TabCfg *)cw;
    int64_t kindsw = c->kindsw, outsw = c->outsw;
    TabChunk *ck = (TabChunk *)kw;
    const char *t = (const char *)tp;
    ListData *KD = df_ld(kindsw), *OD = df_ld(outsw);
    int64_t nc = c->ncols;
    int64_t *kind = (int64_t *)malloc((size_t)(nc + 1) * 8);
    Slot **out = (Slot **)malloc((size_t)(nc + 1) * sizeof(Slot *));
    int64_t *todo = (int64_t *)malloc((size_t)(nc + 1) * 8);
    int64_t ntodo = 0;
    int any_str = 0;
    for (int64_t j = 0; j < nc; j++) {
        kind[j] = KD->items[j].i;
        out[j] = df_ld(OD->items[j].i)->items + base;
        int mode = ck->mode[j];
        if (ck->nrows > 0 && tab_kept_fits(mode, ck->negz[j], kind[j])) {
            int64_t *v = ck->vals[j];
            if (kind[j] == 102 && mode == TAB_M_INT) {
                for (int64_t i = 0; i < ck->nrows; i++) df_set_f(&out[j][i], (double)v[i]);
            } else {
                memcpy(out[j], v, (size_t)ck->nrows * 8);
            }
        } else if (ck->nrows > 0) {
            todo[ntodo++] = j;
            if (kind[j] == 98) any_str = 1;
        }
        free(ck->vals[j]);
        ck->vals[j] = NULL;
    }
    free(ck->vals);
    ck->vals = NULL;
    if (ntodo > 0) {
        CsvIntern in;
        memset(&in, 0, sizeof(in));
        if (any_str) {
            for (int i = 0; i < CSV_INTERN_SHARDS; i++) {
                in.tabs[i].tab = (CsvStrEnt *)calloc(1 << 10, sizeof(CsvStrEnt));
                in.tabs[i].cap = 1 << 10;
                pthread_mutex_init(&in.tabs[i].mu, NULL);
            }
        }
        in.t = t;
        int64_t cap = c->ncols_all + 1;
        int64_t R = tab_block_rows(cap);
        int64_t *fs = (int64_t *)malloc((size_t)(R * cap) * 8), *fn = (int64_t *)malloc((size_t)(R * cap) * 8);
        int64_t *nfs = (int64_t *)malloc((size_t)R * 8);
        if (!fs || !fn || !nfs) pat_panic_msg("out of memory");
        TabArena ar = {0};
        int64_t p = lo, row = 0;
        while (p < hi && row < ck->nrows) {
            int64_t r = 0;
            ar.n = 0;
            while (r < R && p < hi && row + r < ck->nrows) {
                int64_t nf = tab_record(t, &p, hi, c->sep, c->stop, fs + r, fn + r, cap, R, &ar);
                if (nf == -1) continue;
                if (nf < 0) break;
                nfs[r++] = nf;
            }
            if (r == 0) break;
            for (int64_t u = 0; u < ntodo; u++) {
                int64_t j = todo[u];
                int64_t src = c->kept[j];
                Slot *o = out[j] + row;
                for (int64_t i = 0; i < r; i++) {
                    const char *v = "";
                    int64_t n = 0;
                    int na = 1;
                    if (src < nfs[i]) {
                        v = tab_at(t, &ar, fs[src * R + i]);
                        n = fn[src * R + i];
                        na = tab_is_na(c, v, n);
                    }
                    switch (kind[j]) {
                    case 105: {
                        const char *w = v;
                        int64_t m = n;
                        tab_trim(&w, &m);
                        int64_t x = 0;
                        tab_int(w, m, &x);
                        o[i].i = x;
                        break;
                    }
                    case 102: {
                        if (na) { o[i].i = TAB_NAN_BITS; break; }
                        const char *w = v;
                        int64_t m = n;
                        tab_trim(&w, &m);
                        o[i].i = pat_parse_float_span((const uint8_t *)w, m);
                        break;
                    }
                    case 111: {
                        int b = 0;
                        tab_bool(v, n, &b);
                        o[i].i = b;
                        break;
                    }
                    default:
                        if (na) n = 0;
                        else if (!pat_utf8_valid((const uint8_t *)v, n)) { ck->bad_utf8 = 1; n = 0; }
                        o[i].p = csv_intern_get(&in, v, n);
                    }
                }
            }
            row += r;
        }
        free(fs); free(fn); free(nfs); free(ar.b);
        if (any_str) {
            for (int i = 0; i < CSV_INTERN_SHARDS; i++) {
                pthread_mutex_destroy(&in.tabs[i].mu);
                free(in.tabs[i].tab);
            }
        }
    }
    free(kind); free(out); free(todo);
}

/* Read [at, at + n) of a file into buf with pread (the parallel read of
 * read_df: one call per block, in tasks). Returns the bytes read, -1 on
 * an error. */
int64_t pat_df_tab_pread(const char *path, int64_t buf, int64_t at, int64_t n) {
    int fd = open(path, O_RDONLY);
    if (fd < 0) return -1;
    int64_t got = pat_pread_full(fd, (uint8_t *)buf, n, at);
    close(fd);
    return got;
}

/* whether [lo, hi) holds a '"' */
int64_t pat_df_tab_has_quote(int64_t tp, int64_t lo, int64_t hi) {
    return memchr((const char *)tp + lo, '"', (size_t)(hi - lo)) != NULL;
}

/* concatenate part lists (their box words in the list[int] parts_word)
 * into ow; 'b' elements are retained */
void pat_df_concat(int64_t ow, int64_t parts_word, int64_t nparts) {
    ListData *O = df_ld(ow);
    ListData *P = df_ld(parts_word);
    char kind = O->kind;
    int64_t at = 0;
    for (int64_t k = 0; k < nparts && k < P->len; k++) {
        ListData *S = df_ld(P->items[k].i);
        for (int64_t i = 0; i < S->len; i++) {
            if (kind == 'b') {
                Obj *e = (Obj *)S->items[i].p;
                pat_retain(e);
                O->items[at].p = e;
            } else {
                O->items[at] = S->items[i];
            }
            at++;
        }
    }
    O->len = at;
}

/* ----- group-by (agg) kernels ----- */

enum { AGG_SUM = 0, AGG_MEAN, AGG_COUNT, AGG_MIN, AGG_MAX, AGG_MEDIAN, AGG_SD, AGG_VAR };

static uint64_t df_fnv(const char *v, int64_t n) {
    uint64_t h = 1469598103934665603ULL;
    for (int64_t i = 0; i < n; i++) { h ^= (unsigned char)v[i]; h *= 1099511628211ULL; }
    return h;
}

/* a group-id table: open addressing, hk[j] == 0 marks an empty slot and
 * keys are stored as h+1, so zero hashes stay distinct. It starts small
 * and doubles on load: low-cardinality keys keep a table that fits in
 * L1 instead of a row-count-sized one. */
typedef struct {
    char k;
    int64_t cap, ng;
    uint64_t *hk;   /* per slot: key (h+1) */
    int64_t *gv;    /* per slot: local gid */
    Obj **hs;       /* per slot: str box when k == 'b' or 'B' */
    uint64_t *lh;   /* per local gid: key (insertion order) */
    Obj **ls;       /* per local gid: str box */
    int64_t *lc;    /* per local gid: row count, when has_lc */
    int64_t *gc;    /* per global gid: row count (merge's M only) */
    int has_lc;     /* lc was counted (low-cardinality chunk) */
    int64_t ones;   /* the gid of the key ~0 (an int -1), whose h + 1 is the
                     * empty slot's mark; -1: not seen */
} GidTab;

static void gidtab_init(GidTab *T, char k, int64_t cap) {
    int isb = (k == 'b' || k == 'B');
    T->k = k;
    T->cap = cap;
    T->ng = 0;
    T->hk = (uint64_t *)calloc((size_t)cap, 8);
    T->gv = (int64_t *)malloc((size_t)cap * 8);
    T->lh = (uint64_t *)malloc((size_t)cap * 8);
    /* hs is per slot (indexed by j), ls per local gid (indexed by ng):
     * two arrays, they would clobber each other if aliased */
    T->ls = isb ? (Obj **)calloc((size_t)cap, sizeof(Obj *)) : NULL;
    T->hs = isb ? (Obj **)calloc((size_t)cap, sizeof(Obj *)) : NULL;
    T->lc = (int64_t *)calloc((size_t)cap, 8);
    T->gc = NULL;
    T->has_lc = 0;
    T->ones = -1;
    if (!T->hk || !T->gv || !T->lh || !T->lc || (isb && (!T->ls || !T->hs))) pat_panic_msg("out of memory");
}

static void gidtab_grow(GidTab *T) {
    int64_t ncap = T->cap * 2;
    uint64_t *nhk = (uint64_t *)calloc((size_t)ncap, 8);
    int64_t *ngv = (int64_t *)malloc((size_t)ncap * 8);
    Obj **nhs = T->hs ? (Obj **)calloc((size_t)ncap, sizeof(Obj *)) : NULL;
    if (!nhk || !ngv || (T->hs && !nhs)) pat_panic_msg("out of memory");
    for (int64_t j = 0; j < T->cap; j++) {
        if (T->hk[j] == 0) continue;
        uint64_t key = T->hk[j];
        int64_t j2 = (int64_t)((key - 1) & (uint64_t)(ncap - 1));
        while (nhk[j2] != 0) j2 = (j2 + 1) & (ncap - 1);
        nhk[j2] = key;
        ngv[j2] = T->gv[j];
        if (nhs) nhs[j2] = T->hs[j];
    }
    free(T->hk); free(T->gv); if (T->hs) free(T->hs);
    T->hk = nhk; T->gv = ngv; T->hs = nhs;
    T->cap = ncap;
    T->lh = (uint64_t *)realloc(T->lh, (size_t)ncap * 8);
    if (T->ls) T->ls = (Obj **)realloc(T->ls, (size_t)ncap * sizeof(Obj *));
    int64_t ocap = T->cap;
    T->lc = (int64_t *)realloc(T->lc, (size_t)ncap * 8);
    memset(T->lc + ocap, 0, (size_t)(ncap - ocap) * 8);
    if (T->gc) {
        T->gc = (int64_t *)realloc(T->gc, (size_t)ncap * 8);
        memset(T->gc + ocap, 0, (size_t)(ncap - ocap) * 8);
    }
    if (!T->lh || !T->lc || (T->hs && !T->ls) || (T->gc && !T->gc)) pat_panic_msg("out of memory");
}

/* the key hash for row i of key list K (k its storage kind) */
static uint64_t gid_hash(char k, ListData *K, int64_t i, Obj **psv) {
    Obj *sv = NULL;
    uint64_t h;
    if (k == 'b') {
        Obj *e = (Obj *)K->items[i].p;
        h = df_hash_str(e->u.s, str_meta(e)->bytes);
        sv = e;
    } else if (k == 'B') {
        /* interned: the box pointer is the identity */
        sv = (Obj *)K->items[i].p;
        h = (uint64_t)(uintptr_t)sv * 0x9E3779B97F4A7C15ULL;
    } else if (k == 'f') {
        double d = df_slot_f(K->items[i]);
        memcpy(&h, &d, 8);
        if (h == 0x8000000000000000ULL) h = 0; /* -0.0 == 0.0 */
    } else {
        h = (uint64_t)K->items[i].i;
    }
    *psv = sv;
    return h;
}

/* the row's gid in T: the existing slot's, or a fresh one (the table
 * grows when loaded past 70%) */
static int64_t gidtab_gid(GidTab *T, uint64_t h, Obj *sv) {
    uint64_t key = h + 1; /* hk[j] == 0 marks an empty slot */
    if (key == 0) {
        if (!T->hs) { /* the key -1: beside the table */
            if (T->ones >= 0) return T->ones;
            if ((T->ng + 1) * 10 >= T->cap * 7) gidtab_grow(T);
            T->lh[T->ng] = key;
            T->ones = T->ng++;
            return T->ones;
        }
        h--; /* a str's hash: its neighbour's (the texts are compared) */
        key = h + 1;
    }
    int64_t j = (int64_t)(h & (uint64_t)(T->cap - 1));
    for (;;) {
        if (T->hk[j] == 0) {
            if ((T->ng + 1) * 10 >= T->cap * 7) {
                gidtab_grow(T);
                j = (int64_t)(h & (uint64_t)(T->cap - 1));
                continue;
            }
            int64_t g = T->ng;
            T->gv[j] = g;
            T->hk[j] = key;
            if (T->hs) T->hs[j] = sv;
            T->lh[g] = key;
            if (T->ls) T->ls[g] = sv;
            T->ng = g + 1;
            return g;
        }
        if (T->hk[j] == key && (!T->hs || (T->k == 'B' ? (T->hs[j] == sv) : (str_meta(T->hs[j])->bytes == str_meta(sv)->bytes &&
            memcmp(T->hs[j]->u.s, sv->u.s, (size_t)str_meta(sv)->bytes) == 0)))) {
            return T->gv[j];
        }
        j = (j + 1) & (T->cap - 1);
    }
}

static void gidtab_free(GidTab *T) {
    free(T->hk); free(T->gv); free(T->lh); free(T->hs); free(T->ls);
    free(T->lc); free(T->gc);
}

/* a table capacity for an estimated distinct count (load <= 2/3) */
static int64_t gidtab_cap_for(int64_t est) {
    int64_t cap = 16;
    while (cap < est + est / 2 + 1) cap <<= 1;
    return cap;
}

/* estimate a chunk's distinct key count from a sample of its first rows */
static int64_t gidtab_est_distinct(char k, ListData *K, ListData *S, int64_t lo, int64_t hi) {
    int64_t n = hi - lo;
    if (n <= 0) return 0;
    int64_t ns = n < 2048 ? n : 2048;
    GidTab T;
    gidtab_init(&T, k, gidtab_cap_for(ns)); /* the sample cannot exceed ns distinct */
    for (int64_t i = lo; i < lo + ns; i++) {
        int64_t ri = S ? S->items[i].i : i;
        Obj *sv = NULL;
        uint64_t h = gid_hash(k, K, ri, &sv);
        gidtab_gid(&T, h, sv);
    }
    int64_t est = T.ng * n / ns;
    gidtab_free(&T);
    return est;
}

/* assign a group id per row of the key column (first-seen order) into
 * the preallocated int list gw; returns the group count.
 * k: the key list's storage kind ('i', 'f', 'o' payload, 'b' str boxes) */
int64_t pat_df_gids(char k, int64_t kw, int64_t gw) {
    ListData *K = df_ld(kw), *G = df_ld(gw);
    int64_t n = K->len;
    GidTab T;
    gidtab_init(&T, k, gidtab_cap_for(gidtab_est_distinct(k, K, NULL, 0, n)));
    for (int64_t i = 0; i < n; i++) {
        Obj *sv = NULL;
        uint64_t h = gid_hash(k, K, i, &sv);
        G->items[i].i = gidtab_gid(&T, h, sv);
    }
    int64_t ng = T.ng;
    gidtab_free(&T);
    return ng;
}

/* the group buffer: one int list of length ng+1+n where items[0..ng]
 * are the group offsets (group g's rows are items[ng+1+offs[g] ..
 * ng+1+offs[g+1])) and items[ng+1..] the row indices, group by group.
 * Returns the new list's box word. */

/* the group buffer from per-row gids: buf[0..ng] are the groups' start
 * offsets, buf[ng+1 + t] the row indices (used for high-cardinality
 * merges, where per-group counting in the tables is not worth it).
 * Returns the new list's box word. */
int64_t pat_df_group_flat(int64_t gw, int64_t ng, int64_t selw) {
    ListData *G = df_ld(gw);
    ListData *S = selw ? df_ld(selw) : NULL;
    int64_t n = G->len;
    int64_t ow = (int64_t)pat_df_list_new_nz('i', ng + 1 + n);
    ListData *O = df_ld(ow);
    int64_t *cur = (int64_t *)calloc((size_t)(ng + 1), 8);
    if (!cur) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < n; i++) cur[G->items[i].i + 1]++;
    for (int64_t g = 1; g <= ng; g++) cur[g] += cur[g - 1];
    for (int64_t g = 0; g <= ng; g++) O->items[g].i = cur[g];
    int64_t *pos = (int64_t *)malloc((size_t)(ng + 1) * 8);
    if (!pos) pat_panic_msg("out of memory");
    memcpy(pos, cur, (size_t)(ng + 1) * 8);
    for (int64_t i = 0; i < n; i++) {
        int64_t g = G->items[i].i;
        O->items[ng + 1 + pos[g]++].i = S ? S->items[i].i : i;
    }
    free(cur); free(pos);
    return ow;
}

/* firsts[g] = group g's first row. Returns the new list's box word. */
int64_t pat_df_firsts(int64_t bw, int64_t ng) {
    ListData *B = df_ld(bw);
    int64_t ow = (int64_t)pat_df_list_new_nz('i', ng);
    ListData *O = df_ld(ow);
    for (int64_t g = 0; g < ng; g++)
        O->items[g].i = B->items[ng + 1 + B->items[g].i].i;
    return ow;
}

/* the k-th smallest (from 0) of x[0..n), no NaN: x is partitioned
 * around it (quickselect) */
static double df_kth(double *x, int64_t n, int64_t k) {
    int64_t lo = 0, hi = n - 1;
    while (lo < hi) {
        double a = x[lo], b = x[lo + (hi - lo) / 2], c = x[hi];
        double p = a < b ? (b < c ? b : (a < c ? c : a)) : (a < c ? a : (b < c ? c : b));
        int64_t i = lo, j = hi;
        while (i <= j) {
            while (x[i] < p) i++;
            while (p < x[j]) j--;
            if (i <= j) { double t = x[i]; x[i] = x[j]; x[j] = t; i++; j--; }
        }
        if (k <= j) hi = j;
        else if (k >= i) lo = i;
        else break;
    }
    return x[k];
}

/* the median of x[0..n), no NaN: the middle value, the mean of the two
 * middle ones for an even n; NaN for none */
static double df_median(double *x, int64_t n) {
    if (n == 0) return NAN;
    double hi = df_kth(x, n, n / 2);
    if (n % 2 == 1) return hi;
    double lo = x[0]; /* the largest below the middle */
    for (int64_t i = 1; i < n / 2; i++) if (x[i] > lo) lo = x[i];
    return (lo + hi) / 2.0;
}

/* the sample variance of x[0..n) (n - 1), std.stats' variance: the sum of
 * the squared distances to the mean, in order; NaN below two values. No
 * fused multiply-add: every mode gives the same bits. */
#if defined(__GNUC__) && !defined(__clang__)
__attribute__((optimize("fp-contract=off")))
#endif
static double df_variance(const double *x, int64_t n) {
    if (n < 2) return NAN;
    double m = 0.0, acc = 0.0;
    for (int64_t i = 0; i < n; i++) m += x[i];
    m /= (double)n;
    for (int64_t i = 0; i < n; i++) {
        double d = x[i] - m;
        double q = d * d;
        acc += q;
    }
    return acc / (double)(n - 1);
}

/* aggregate the arg list over the groups [glo, ghi) of the group
 * buffer; packed = arg storage kind | op<<8 (AGG_*). Returns the
 * result list's box word ('i', 'f' or 'b' for str min/max). */
int64_t pat_df_agg_groups(int64_t aw, int64_t bw, int64_t ng, int64_t packed, int64_t glo, int64_t ghi) {
    char ak = (char)(packed & 0xff);
    int op = (int)((packed >> 8) & 0xff);
    ListData *A = df_ld(aw), *B = df_ld(bw);
    int64_t m = ghi - glo;
    char rk = (op == AGG_COUNT) ? 'i' : (ak == 'f') ? 'f' : (ak == 'b') ? 'b' : (op == AGG_MEAN || op >= AGG_MEDIAN) ? 'f' : 'i';
    int64_t ow = (int64_t)pat_df_list_new_nz(rk, m);
    ListData *O = df_ld(ow);
    if (op >= AGG_MEDIAN) {
        /* each group's values gathered (NaN skipped), then reduced */
        int64_t most = 1;
        for (int64_t g = glo; g < ghi; g++) {
            int64_t c = B->items[g + 1].i - B->items[g].i;
            if (c > most) most = c;
        }
        double *x = (double *)malloc((size_t)most * sizeof(double));
        if (!x) pat_panic_msg("out of memory");
        for (int64_t g = glo; g < ghi; g++) {
            int64_t k = 0;
            for (int64_t t = B->items[g].i; t < B->items[g + 1].i; t++) {
                double v = df_get_f(ak, A->items, B->items[ng + 1 + t].i);
                if (!isnan(v)) x[k++] = v;
            }
            double r = op == AGG_MEDIAN ? df_median(x, k) : df_variance(x, k);
            df_set_f(&O->items[g - glo], op == AGG_SD ? sqrt(r) : r);
        }
        free(x);
        return ow;
    }
    for (int64_t g = glo; g < ghi; g++) {
        int64_t o0 = B->items[g].i, o1 = B->items[g + 1].i;
        int64_t j = g - glo;
        if (op == AGG_COUNT) {
            /* a float column counts its non-NaN cells (pandas' count) */
            int64_t c = o1 - o0;
            if (ak == 'f')
                for (int64_t t = o0; t < o1; t++)
                    if (isnan(df_slot_f(A->items[B->items[ng + 1 + t].i]))) c--;
            O->items[j].i = c;
            continue;
        }
        if (ak == 'b') {
            Obj *acc = (Obj *)A->items[B->items[ng + 1 + o0].i].p;
            for (int64_t t = o0 + 1; t < o1; t++) {
                Obj *e = (Obj *)A->items[B->items[ng + 1 + t].i].p;
                int c = strcmp(e->u.s, acc->u.s);
                if ((op == AGG_MIN && c < 0) || (op == AGG_MAX && c > 0)) acc = e;
            }
            pat_retain(acc);
            O->items[j].p = acc;
            continue;
        }
        if (ak == 'f') {
            /* NaN cells are skipped (pandas): the sum of none is 0, the
             * mean, min and max of none NaN */
            double acc = (op == AGG_SUM) ? 0.0 : NAN;
            int64_t k = 0;
            for (int64_t t = o0; t < o1; t++) {
                double x = df_slot_f(A->items[B->items[ng + 1 + t].i]);
                if (isnan(x)) continue;
                if (k == 0 && op != AGG_SUM) acc = (op == AGG_MEAN) ? 0.0 : x;
                k++;
                if (op == AGG_SUM || op == AGG_MEAN) acc += x;
                else if (op == AGG_MIN) { if (x < acc) acc = x; }
                else { if (x > acc) acc = x; }
            }
            if (op == AGG_MEAN && k > 0) acc /= (double)k;
            double *d = (double *)&O->items[j].i;
            *d = acc;
            continue;
        }
        /* 'i' or 'o' payload: sum/min/max in int64, mean in double */
        if (op == AGG_MEAN) {
            double accf = 0.0;
            for (int64_t t = o0; t < o1; t++) accf += (double)A->items[B->items[ng + 1 + t].i].i;
            if (o1 > o0) accf /= (double)(o1 - o0);
            double *d = (double *)&O->items[j].i;
            *d = accf;
            continue;
        }
        int64_t acci = A->items[B->items[ng + 1 + o0].i].i;
        for (int64_t t = o0 + 1; t < o1; t++) {
            int64_t x = A->items[B->items[ng + 1 + t].i].i;
            if (op == AGG_SUM) { if (__builtin_add_overflow(acci, x, &acci)) pat_int_overflow(); }
            else if (op == AGG_MIN) { if (x < acci) acci = x; }
            else { if (x > acci) acci = x; }
        }
        O->items[j].i = acci;
    }
    return ow;
}

/* concatenate a list of same-kind scalar lists into one new list.
 * Returns the new list's box word. */
int64_t pat_df_list_concat(int64_t pw) {
    ListData *P = df_ld(pw);
    int64_t total = 0;
    for (int64_t k = 0; k < P->len; k++) total += df_ld(P->items[k].i)->len;
    char kind = P->len > 0 ? df_ld(P->items[0].i)->kind : 'i';
    int64_t ow = (int64_t)pat_df_list_new_nz(kind, total);
    ListData *O = df_ld(ow);
    int64_t at = 0;
    for (int64_t k = 0; k < P->len; k++) {
        ListData *S = df_ld(P->items[k].i);
        for (int64_t i = 0; i < S->len; i++) {
            if (kind == 'b') {
                Obj *e = (Obj *)S->items[i].p;
                pat_retain(e);
                O->items[at].p = e;
            } else {
                O->items[at] = S->items[i];
            }
            at++;
        }
    }
    return ow;
}

/* ----- sort-range and merge kernels (the native path of DataFrame.sort) ----- */

/* a key cell's sort bits, for ascending unsigned order in both
 * directions: NaN is all ones (last, ascending or descending), -0.0 is
 * 0.0, a descending key's bits are inverted. A str's are its first 8
 * bytes: two equal ones are told apart by df_row_cmp. */
static inline uint64_t df_keybits(char k, Slot s, int desc) {
    uint64_t u;
    if (k == 'f') {
        double d = df_slot_f(s);
        if (d != d) return ~0ULL;
        u = df_sortable_f(d);
    } else if (k == 'b') {
        Obj *e = (Obj *)s.p;
        int64_t n = str_meta(e)->bytes;
        u = 0;
        for (int i = 0; i < 8; i++) u = (u << 8) | (i < n ? (uint8_t)e->u.s[i] : 0);
    } else {
        u = (uint64_t)s.i ^ 0x8000000000000000ULL;
    }
    return desc ? ~u : u;
}

/* the order of rows a and b of the key list K, whose sort bits are ka and
 * kb: negative when a comes first, 0 for equal keys */
static inline int df_row_cmp(char k, ListData *K, uint64_t ka, int64_t a, uint64_t kb, int64_t b, int desc) {
    if (ka != kb) return ka < kb ? -1 : 1;
    if (k != 'b') return 0;
    Obj *x = (Obj *)K->items[a].p, *y = (Obj *)K->items[b].p;
    if (x == y) return 0;
    int64_t nx = str_meta(x)->bytes, ny = str_meta(y)->bytes;
    int c = memcmp(x->u.s, y->u.s, (size_t)(nx < ny ? nx : ny));
    if (c == 0) c = nx < ny ? -1 : nx > ny;
    return desc ? -c : c;
}

/* a stable merge sort of (bits, row) pairs by df_row_cmp, for str keys:
 * runs of 8 by insertion, then merged; keys/idx hold the result */
static void df_merge_sort(char k, ListData *K, uint64_t *keys, int64_t *idx, int64_t n, int desc) {
    for (int64_t lo = 0; lo < n; lo += 8) {
        int64_t hi = lo + 8 < n ? lo + 8 : n;
        for (int64_t i = lo + 1; i < hi; i++) {
            uint64_t kb = keys[i];
            int64_t r = idx[i], j = i;
            while (j > lo && df_row_cmp(k, K, keys[j - 1], idx[j - 1], kb, r, desc) > 0) {
                keys[j] = keys[j - 1]; idx[j] = idx[j - 1];
                j--;
            }
            keys[j] = kb; idx[j] = r;
        }
    }
    if (n <= 8) return;
    uint64_t *tk = (uint64_t *)malloc((size_t)n * 8);
    int64_t *ti = (int64_t *)malloc((size_t)n * 8);
    if (!tk || !ti) pat_panic_msg("out of memory");
    uint64_t *ck = keys, *ok = tk;
    int64_t *ci = idx, *oi = ti;
    for (int64_t w = 8; w < n; w *= 2) {
        for (int64_t lo = 0; lo < n; lo += 2 * w) {
            int64_t mid = lo + w < n ? lo + w : n, hi = lo + 2 * w < n ? lo + 2 * w : n;
            int64_t i = lo, j = mid;
            for (int64_t at = lo; at < hi; at++) {
                int b = i >= mid || (j < hi && df_row_cmp(k, K, ck[i], ci[i], ck[j], ci[j], desc) > 0);
                int64_t f = b ? j++ : i++;
                ok[at] = ck[f]; oi[at] = ci[f];
            }
        }
        uint64_t *sk = ck; ck = ok; ok = sk;
        int64_t *si = ci; ci = oi; oi = si;
    }
    if (ck != keys) {
        memcpy(keys, ck, (size_t)n * 8);
        memcpy(idx, ci, (size_t)n * 8);
    }
    free(tk); free(ti);
}

/* sort key[lo..lo+n), NaN last and equal keys in row order, ascending or
 * descending: the new list of global indices. Returns its box word. */
int64_t pat_df_sort_range(int64_t k, int64_t kw, int64_t lo, int64_t n, int64_t desc) {
    ListData *K = df_ld(kw);
    int64_t ow = (int64_t)pat_df_list_new_nz('i', n);
    ListData *O = df_ld(ow);
    uint64_t *keys = (uint64_t *)malloc((size_t)(n > 0 ? n : 1) * 8);
    int64_t *idx = (int64_t *)malloc((size_t)(n > 0 ? n : 1) * 8);
    if (!keys || !idx) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < n; i++) {
        idx[i] = lo + i;
        keys[i] = df_keybits(k, K->items[lo + i], (int)desc);
    }
    if (k == 'b') df_merge_sort(k, K, keys, idx, n, (int)desc);
    else df_radix_sort(keys, idx, n);
    for (int64_t i = 0; i < n; i++) O->items[i].i = idx[i];
    free(keys); free(idx);
    return ow;
}

typedef struct { uint64_t kb; int64_t idx; int64_t part; } df_heap_ent;

/* does a win over b? The key's order, equal keys in row order (the parts
 * are row ranges): a stable merge */
static int df_heap_wins(char k, ListData *K, df_heap_ent a, df_heap_ent b, int desc) {
    int c = df_row_cmp(k, K, a.kb, a.idx, b.kb, b.idx, desc);
    return c ? c < 0 : a.idx < b.idx;
}

static void df_heap_sift(char k, ListData *K, df_heap_ent *h, int64_t hn, int64_t i, int desc) {
    for (;;) {
        int64_t l = 2 * i + 1, r = 2 * i + 2, w = i;
        if (l < hn && df_heap_wins(k, K, h[l], h[w], desc)) w = l;
        if (r < hn && df_heap_wins(k, K, h[r], h[w], desc)) w = r;
        if (w == i) return;
        df_heap_ent t = h[i]; h[i] = h[w]; h[w] = t;
        i = w;
    }
}

/* k-way merge of the sorted global-index lists in parts (a list of int
 * lists, each a row range's pat_df_sort_range) by the key column, into
 * the preallocated ow (length n). */
void pat_df_merge(int64_t k, int64_t partsw, int64_t kw, int64_t ow, int64_t n, int64_t desc) {
    ListData *P = df_ld(partsw), *K = df_ld(kw), *O = df_ld(ow);
    (void)n;
    int d = (int)desc;
    int64_t np = P->len;
    df_heap_ent *h = (df_heap_ent *)malloc((size_t)(np > 0 ? np : 1) * sizeof(df_heap_ent));
    int64_t *pos = (int64_t *)calloc((size_t)(np > 0 ? np : 1), 8);
    if (!h || !pos) pat_panic_msg("out of memory");
    int64_t hn = 0;
    for (int64_t p = 0; p < np; p++) {
        ListData *S = df_ld(P->items[p].i);
        if (S->len > 0) {
            h[hn].kb = df_keybits(k, K->items[S->items[0].i], d);
            h[hn].idx = S->items[0].i;
            h[hn].part = p;
            hn++;
        }
    }
    for (int64_t i = hn / 2 - 1; i >= 0; i--) df_heap_sift(k, K, h, hn, i, d);
    int64_t at = 0;
    while (hn > 0) {
        df_heap_ent top = h[0];
        O->items[at].i = top.idx;
        at++;
        int64_t p = top.part;
        ListData *S = df_ld(P->items[p].i);
        pos[p]++;
        if (pos[p] < S->len) {
            h[0].kb = df_keybits(k, K->items[S->items[pos[p]].i], d);
            h[0].idx = S->items[pos[p]].i;
            h[0].part = p;
        } else {
            h[0] = h[--hn];
        }
        if (hn > 0) df_heap_sift(k, K, h, hn, 0, d);
    }
    O->len = at;
    free(h); free(pos);
}

/* ----- hash join kernels (the native path of DataFrame.join) ----- */

typedef struct {
    char k;
    int64_t cap, n;
    uint64_t *hk;     /* per slot: the key bits (or str hash) */
    int64_t *head;    /* per slot: first right row with the key, -1 empty */
    int64_t *nxt;     /* per right row: next row with the same key, -1 */
    Obj **hs;         /* per slot: the str key box when k == 'b' */
} JoinTab;

static void **g_join_tabs = NULL;
static int64_t g_join_n = 0, g_join_cap = 0;
static pthread_mutex_t g_join_mu = PTHREAD_MUTEX_INITIALIZER;

/* the hash and (for str) box of list L's row i */
static uint64_t df_join_key(char k, ListData *L, int64_t i, Obj **sv) {
    if (k == 'b') {
        Obj *e = (Obj *)L->items[i].p;
        *sv = e;
        return df_hash_str(e->u.s, str_meta(e)->bytes);
    }
    if (k == 'f') {
        double d = df_slot_f(L->items[i]);
        uint64_t h;
        memcpy(&h, &d, 8);
        if (h == 0x8000000000000000ULL) h = 0;
        if (d != d) h = 0x7ff8000000000000ULL; /* a NaN key matches a NaN key */
        *sv = NULL;
        return h;
    }
    *sv = NULL;
    return (uint64_t)L->items[i].i;
}

static int df_join_slot_eq(JoinTab *T, int64_t j, uint64_t h, Obj *sv) {
    if (T->head[j] < 0 || T->hk[j] != h) return 0;
    if (T->k != 'b') return 1;
    Obj *b = T->hs[j];
    return str_meta(b)->bytes == str_meta(sv)->bytes &&
           memcmp(b->u.s, sv->u.s, (size_t)str_meta(sv)->bytes) == 0;
}

/* build the right side's hash table; returns a handle */
int64_t pat_df_join_build(char k, int64_t rw) {
    ListData *R = df_ld(rw);
    int64_t n = R->len;
    int64_t cap = 16;
    while (cap < n + n / 4 + 1) cap <<= 1;
    JoinTab *T = (JoinTab *)calloc(1, sizeof(JoinTab));
    if (!T) pat_panic_msg("out of memory");
    T->k = k; T->cap = cap; T->n = n;
    T->hk = (uint64_t *)calloc((size_t)cap, 8);
    T->head = (int64_t *)malloc((size_t)cap * 8);
    T->nxt = (int64_t *)malloc((size_t)(n > 0 ? n : 1) * 8);
    if (k == 'b') T->hs = (Obj **)calloc((size_t)cap, sizeof(Obj *));
    if (!T->hk || !T->head || !T->nxt || (k == 'b' && !T->hs)) pat_panic_msg("out of memory");
    for (int64_t j = 0; j < cap; j++) T->head[j] = -1;
    for (int64_t i = 0; i < n; i++) {
        Obj *sv = NULL;
        uint64_t h = df_join_key(k, R, i, &sv);
        int64_t j = (int64_t)(h & (uint64_t)(cap - 1));
        for (;;) {
            if (T->head[j] < 0) {
                T->head[j] = i; T->hk[j] = h;
                if (T->hs) T->hs[j] = sv;
                T->nxt[i] = -1;
                break;
            }
            if (df_join_slot_eq(T, j, h, sv)) {
                T->nxt[i] = T->head[j]; /* insert at head; probe re-reverses */
                T->head[j] = i;
                break;
            }
            j = (j + 1) & (cap - 1);
        }
    }
    pthread_mutex_lock(&g_join_mu);
    int64_t hnd;
    for (hnd = 0; hnd < g_join_n; hnd++) if (!g_join_tabs[hnd]) break;
    if (hnd == g_join_n) {
        if (g_join_n == g_join_cap) {
            g_join_cap = g_join_cap ? g_join_cap * 2 : 8;
            g_join_tabs = (void **)realloc(g_join_tabs, (size_t)g_join_cap * sizeof(void *));
            if (!g_join_tabs) pat_panic_msg("out of memory");
            for (int64_t j = g_join_n; j < g_join_cap; j++) g_join_tabs[j] = NULL;
        }
        g_join_n++;
    }
    g_join_tabs[hnd] = T;
    pthread_mutex_unlock(&g_join_mu);
    return hnd;
}

void pat_df_join_free(int64_t h) {
    pthread_mutex_lock(&g_join_mu);
    JoinTab *T = (JoinTab *)g_join_tabs[h];
    g_join_tabs[h] = NULL;
    pthread_mutex_unlock(&g_join_mu);
    if (!T) return;
    free(T->hk); free(T->head); free(T->nxt); free(T->hs); free(T);
}

/* probe the left rows [lo, hi) against the table; returns a 2-element
 * box list [lp, rp] of the matching index pairs (left row, right row),
 * in left-row order and, per left row, right-row order. With keep, a
 * left row without a match gives the pair (row, -1).
 * hpack = handle | key kind << 32 | keep << 40 */
int64_t pat_df_join_probe(int64_t hpack, int64_t lw, int64_t lo, int64_t hi) {
    int64_t hnd = hpack & 0xffffffffLL;
    char k = (char)((hpack >> 32) & 0xff);
    int keep = (int)((hpack >> 40) & 1);
    JoinTab *T = (JoinTab *)g_join_tabs[hnd];
    ListData *L = df_ld(lw);
    /* one pass: the output is capped by the chunk's row count */
    int64_t cap = hi - lo;
    int64_t lpw = (int64_t)pat_df_list_new_nz('i', cap > 0 ? cap : 1);
    int64_t rpw = (int64_t)pat_df_list_new_nz('i', cap > 0 ? cap : 1);
    ListData *LP = df_ld(lpw), *RP = df_ld(rpw);
    int64_t at = 0;
    for (int64_t i = lo; i < hi; i++) {
        Obj *sv = NULL;
        uint64_t h = df_join_key(k, L, i, &sv);
        int64_t j = (int64_t)(h & (uint64_t)(T->cap - 1));
        int64_t slot = -1;
        for (;;) {
            if (T->head[j] < 0) break;
            if (df_join_slot_eq(T, j, h, sv)) { slot = j; break; }
            j = (j + 1) & (T->cap - 1);
        }
        if (slot < 0 && !keep) continue;
        int64_t c = slot < 0;
        for (int64_t t = slot < 0 ? -1 : T->head[slot]; t >= 0; t = T->nxt[t]) c++;
        if (at + c > cap) {
            while (at + c > cap) cap *= 2;
            LP->items = (Slot *)realloc(LP->items, (size_t)cap * sizeof(Slot));
            RP->items = (Slot *)realloc(RP->items, (size_t)cap * sizeof(Slot));
            LP->cap = cap;
            RP->cap = cap;
            if (!LP->items || !RP->items) pat_panic_msg("out of memory");
        }
        int64_t p = at + c - 1; /* head-inserted chain: emit reversed */
        if (slot < 0) {
            LP->items[p].i = i;
            RP->items[p].i = -1;
        }
        for (int64_t t = slot < 0 ? -1 : T->head[slot]; t >= 0; t = T->nxt[t]) {
            LP->items[p].i = i;
            RP->items[p].i = t;
            p--;
        }
        at += c;
    }
    LP->len = at;
    RP->len = at;
    int64_t ow = (int64_t)pat_df_list_new_nz('b', 2);
    ListData *O = df_ld(ow);
    pat_retain((Obj *)lpw);
    pat_retain((Obj *)rpw);
    O->items[0].p = (void *)lpw;
    O->items[1].p = (void *)rpw;
    return ow;
}

int64_t pat_df_share_col(int64_t w) {
    pat_retain((Obj *)w);
    return w;
}

int64_t pat_df_share_cols(int64_t cw) {
    ListData *C = df_ld(cw);
    int64_t ow = (int64_t)pat_df_list_new_nz('b', C->len);
    ListData *O = df_ld(ow);
    for (int64_t i = 0; i < C->len; i++) {
        Obj *e = (Obj *)C->items[i].p;
        pat_retain(e);
        O->items[i].p = e;
    }
    return ow;
}

/* out[p] = sel[idx[p]]: compose two row selections (a filter/sort/head on
 * an already-selected frame). Returns the new 'i' list's box word. */
int64_t pat_df_compose_into(int64_t sw, int64_t iw, int64_t ow, int64_t lo, int64_t hi) {
    ListData *S = df_ld(sw), *I = df_ld(iw), *O = df_ld(ow);
    for (int64_t p = lo; p < hi; p++) O->items[p].i = S->items[I->items[p].i].i;
    return 0;
}

int64_t pat_df_compose(int64_t sw, int64_t iw) {
    ListData *I = df_ld(iw);
    int64_t ow = (int64_t)pat_df_list_new_nz('i', I->len);
    pat_df_compose_into(sw, iw, ow, 0, I->len);
    return ow;
}

/* a before b in a full sort's order: the key's, equal keys in row order */
static inline int topk_before(char k, ListData *K, uint64_t ka, int64_t ia, uint64_t kb, int64_t ib, int desc) {
    int c = df_row_cmp(k, K, ka, ia, kb, ib, desc);
    return c ? c < 0 : ia < ib;
}

/* qsort's comparator reads the keys here: per thread (two tasks may sort
 * at once) */
static __thread uint64_t *g_topk_bits;
static __thread ListData *g_topk_keys;
static __thread char g_topk_kind;
static __thread int g_topk_desc;
static int topk_cmp(const void *pa, const void *pb) {
    int64_t a = *(const int64_t *)pa, b = *(const int64_t *)pb;
    return topk_before(g_topk_kind, g_topk_keys, g_topk_bits[a], a, g_topk_bits[b], b, g_topk_desc) ? -1 : 1;
}

/* top-k: the k best key indices in sorted-head order — the first k of a
 * full sort. One pass: quickselect at k with the sort's comparator, then
 * qsort the k survivors. Returns the new 'i' list's box word. */
int64_t pat_df_topk(int64_t k, int64_t kw, int64_t kk, int64_t desc) {
    ListData *K = df_ld(kw);
    int64_t n = K->len;
    int64_t top = kk;
    if (top > n) top = n;
    if (top < 0) top = 0;
    int64_t ow = (int64_t)pat_df_list_new_nz('i', top);
    ListData *O = df_ld(ow);
    if (top == 0) return ow;
    uint64_t *bits = (uint64_t *)malloc((size_t)n * 8);
    int64_t *idx = (int64_t *)malloc((size_t)n * 8);
    if (!bits || !idx) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < n; i++) { bits[i] = df_keybits(k, K->items[i], (int)desc); idx[i] = i; }
    int64_t lo = 0, hi = n - 1;
    while (lo < hi) {
        int64_t mid = lo + (hi - lo) / 2;
        uint64_t pb = bits[idx[mid]];
        int64_t pi = idx[mid];
        int64_t i = lo, j = hi;
        while (i <= j) {
            while (topk_before(k, K, bits[idx[i]], idx[i], pb, pi, (int)desc)) i++;
            while (topk_before(k, K, pb, pi, bits[idx[j]], idx[j], (int)desc)) j--;
            if (i <= j) { int64_t t = idx[i]; idx[i] = idx[j]; idx[j] = t; i++; j--; }
        }
        if (top - 1 <= j) hi = j;
        else if (top - 1 >= i) lo = i;
        else break;
    }
    g_topk_bits = bits;
    g_topk_keys = K;
    g_topk_kind = k;
    g_topk_desc = (int)desc;
    qsort(idx, (size_t)top, sizeof(int64_t), topk_cmp);
    for (int64_t t = 0; t < top; t++) O->items[t].i = idx[t];
    free(bits); free(idx);
    return ow;
}

/* ----- the Arrow C Data Interface + parquet stream driving -----
 * The structs are the ABI-stable Arrow C Data Interface layouts. The
 * stream itself comes from the parquet shim (runtime/parquet-shim, linked
 * only into programs that use std.parquet); these helpers only call
 * through the stream's function pointers, so they reference no shim
 * symbol and compile into every program. */

typedef struct ArrowSchema {
    const char *format;
    const char *name;
    const char *metadata;
    int64_t flags;
    int64_t n_children;
    struct ArrowSchema **children;
    struct ArrowSchema *dictionary;
    void (*release)(struct ArrowSchema *);
    void *private_data;
} ArrowSchema;

typedef struct ArrowArray {
    int64_t length, null_count, offset, n_buffers, n_children;
    const void **buffers;
    struct ArrowArray **children;
    struct ArrowArray *dictionary;
    void (*release)(struct ArrowArray *);
    void *private_data;
} ArrowArray;

typedef struct ArrowArrayStream {
    int (*get_schema)(struct ArrowArrayStream *, ArrowSchema *);
    int (*get_next)(struct ArrowArrayStream *, ArrowArray *);
    const char *(*get_last_error)(struct ArrowArrayStream *);
    void (*release)(struct ArrowArrayStream *);
    void *private_data;
} ArrowArrayStream;

/* the stream's schema as a heap ArrowSchema (release it with
 * pat_arrow_schema_release); 0 on error */
int64_t pat_arrow_stream_schema(int64_t stream) {
    ArrowArrayStream *S = (ArrowArrayStream *)stream;
    ArrowSchema *sc = (ArrowSchema *)calloc(1, sizeof(ArrowSchema));
    if (!sc) pat_panic_msg("out of memory");
    if (!S || !S->get_schema || S->get_schema(S, sc) != 0) {
        free(sc);
        return 0;
    }
    return (int64_t)sc;
}

int64_t pat_arrow_schema_nchildren(int64_t sw) {
    return sw ? ((ArrowSchema *)sw)->n_children : 0;
}

/* field i as a 2-element box list [format, name] (str boxes) */
int64_t pat_arrow_schema_field(int64_t sw, int64_t i) {
    ArrowSchema *S = (ArrowSchema *)sw;
    ArrowSchema *c = S->children[i];
    int64_t ow = (int64_t)pat_df_list_new('b', 2);
    ListData *O = df_ld(ow);
    O->items[0].p = pat_box_str(c->format ? c->format : "");
    O->items[1].p = pat_box_str(c->name ? c->name : "");
    return ow;
}

void pat_arrow_schema_release(int64_t sw) {
    ArrowSchema *S = (ArrowSchema *)sw;
    if (S) {
        if (S->release) S->release(S);
        free(S);
    }
}

/* the next record batch (its children are the columns), or 0 at the end
 * of the stream; release a batch with pat_arrow_batch_release */
int64_t pat_arrow_stream_next(int64_t stream) {
    ArrowArrayStream *S = (ArrowArrayStream *)stream;
    if (!S || !S->get_next) return 0;
    ArrowArray *b = (ArrowArray *)calloc(1, sizeof(ArrowArray));
    if (!b) pat_panic_msg("out of memory");
    if (S->get_next(S, b) != 0 || !b->release) {
        free(b);
        return 0;
    }
    return (int64_t)b;
}

int64_t pat_arrow_batch_len(int64_t bw) { return ((ArrowArray *)bw)->length; }

int64_t pat_arrow_col(int64_t bw, int64_t i) { return (int64_t)((ArrowArray *)bw)->children[i]; }

void pat_arrow_batch_release(int64_t bw) {
    ArrowArray *b = (ArrowArray *)bw;
    if (b) {
        if (b->release) b->release(b);
        free(b);
    }
}

void pat_arrow_stream_release(int64_t stream) {
    ArrowArrayStream *S = (ArrowArrayStream *)stream;
    if (S) {
        if (S->release) S->release(S);
        free(S);
    }
}

/* a sharded string interner for the arrow import: repeated values (the
 * usual case for parquet string columns) share one box */
#define ARSTR_SHARDS 64
typedef struct { uint64_t h; void *box; } AStrEnt;
typedef struct {
    _Atomic int64_t cap;      /* stored after tab on grow (seq_cst) */
    _Atomic(AStrEnt *) tab;   /* replaced on grow; the old table leaks */
    int64_t used;             /* under mu */
    pthread_mutex_t mu;       /* the insert path only */
} AStrTab;
static AStrTab g_astr[ARSTR_SHARDS];
static _Atomic int g_astr_init = 0;
static pthread_mutex_t g_astr_init_mu = PTHREAD_MUTEX_INITIALIZER;

/* the fast path probes without the lock: cap is loaded before tab, so a
 * stale (smaller) cap with a fresh tab is safe, and seq_cst makes a fresh
 * cap imply a fresh tab; a miss falls through to the locked insert */
static void *arrow_str_intern(const char *v, int64_t n) {
    if (!atomic_load_explicit(&g_astr_init, memory_order_acquire)) {
        pthread_mutex_lock(&g_astr_init_mu);
        if (!atomic_load_explicit(&g_astr_init, memory_order_relaxed)) {
            for (int i = 0; i < ARSTR_SHARDS; i++) {
                AStrEnt *t = (AStrEnt *)calloc(1 << 12, sizeof(AStrEnt));
                if (!t) pat_panic_msg("out of memory");
                atomic_store_explicit(&g_astr[i].tab, t, memory_order_seq_cst);
                atomic_store_explicit(&g_astr[i].cap, (int64_t)(1 << 12), memory_order_seq_cst);
                pthread_mutex_init(&g_astr[i].mu, NULL);
            }
            atomic_store_explicit(&g_astr_init, 1, memory_order_release);
        }
        pthread_mutex_unlock(&g_astr_init_mu);
    }
    uint64_t h = df_hash_str(v, n);
    AStrTab *T = &g_astr[h & (ARSTR_SHARDS - 1)];
    int64_t cap = atomic_load_explicit(&T->cap, memory_order_seq_cst);
    AStrEnt *tab = atomic_load_explicit(&T->tab, memory_order_seq_cst);
    int64_t j = (int64_t)(h & (uint64_t)(cap - 1));
    while (tab[j].box) {
        Obj *b = (Obj *)tab[j].box;
        if (tab[j].h == h && str_meta(b)->bytes == n && memcmp(b->u.s, v, (size_t)n) == 0) {
            pat_retain(b);
            return b;
        }
        j = (j + 1) & (cap - 1);
    }
    pthread_mutex_lock(&T->mu);
    cap = atomic_load_explicit(&T->cap, memory_order_seq_cst);
    tab = atomic_load_explicit(&T->tab, memory_order_seq_cst);
    if ((T->used + 1) * 10 >= cap * 7) {
        int64_t ncap = cap * 2;
        AStrEnt *nt = (AStrEnt *)calloc((size_t)ncap, sizeof(AStrEnt));
        if (!nt) pat_panic_msg("out of memory");
        for (int64_t i = 0; i < cap; i++) {
            if (!tab[i].box) continue;
            int64_t j2 = (int64_t)(tab[i].h & (uint64_t)(ncap - 1));
            while (nt[j2].box) j2 = (j2 + 1) & (ncap - 1);
            nt[j2] = tab[i];
        }
        atomic_store_explicit(&T->tab, nt, memory_order_seq_cst);
        atomic_store_explicit(&T->cap, ncap, memory_order_seq_cst);
        tab = nt;
        cap = ncap;
    }
    j = (int64_t)(h & (uint64_t)(cap - 1));
    while (tab[j].box) {
        Obj *b = (Obj *)tab[j].box;
        if (tab[j].h == h && str_meta(b)->bytes == n && memcmp(b->u.s, v, (size_t)n) == 0) {
            pat_retain(b);
            pthread_mutex_unlock(&T->mu);
            return b;
        }
        j = (j + 1) & (cap - 1);
    }
    char *buf = (char *)malloc((size_t)n + 1);
    if (!buf) pat_panic_msg("out of memory");
    memcpy(buf, v, (size_t)n);
    buf[n] = 0;
    Obj *b = (Obj *)box_str_n(buf, n, -1);
    b->rc = RC_PINNED; /* immortal, like a string literal: retain/release are no-ops */
    tab[j].h = h;
    tab[j].box = b;
    T->used++;
    pthread_mutex_unlock(&T->mu);
    return b;
}

/* import the column array aw into the list ow at [base, base+length);
 * fmtw is the schema field's format string box — its first byte selects
 * the buffer layout ('l' int64, 'i' int32, 'g' double, 'f' float32,
 * 'b' bool bits, 'u'/'U'/'z'/'Z' utf8/binary with 4/8-byte offsets).
 * The rows [lo, hi) are within the column and [base + lo, base + hi)
 * within the list, else -4; a string's offsets run forward within the
 * column's data (from its first offset to its last), else -3.
 * returns 0 ok, -1 nulls present, -2 unsupported layout */
int64_t pat_arrow_col_import(int64_t aw, int64_t fmtw, int64_t ow, int64_t base, int64_t lo, int64_t hi) {
    ArrowArray *A = (ArrowArray *)aw;
    ListData *O = df_ld(ow);
    const char *f = ((Obj *)fmtw)->u.s;
    char k = f[0];
    int64_t n = hi - lo, off = A->offset;
    if (lo < 0 || hi < lo || hi > A->length || off < 0 || base < 0 || base + hi > O->len) return -4;
    if (A->null_count != 0) return -1;
    if (k == 'l' || k == 'i' || k == 'g' || k == 'f' || k == 'b') {
        if (A->n_buffers < 2) return -2;
        const char *d = (const char *)A->buffers[1];
        if (k == 'l') {
            const int64_t *v = (const int64_t *)d;
            for (int64_t i = 0; i < n; i++) O->items[base + lo + i].i = v[off + lo + i];
        } else if (k == 'i') {
            const int32_t *v = (const int32_t *)d;
            for (int64_t i = 0; i < n; i++) O->items[base + lo + i].i = v[off + lo + i];
        } else if (k == 'g') {
            const double *v = (const double *)d;
            for (int64_t i = 0; i < n; i++) df_set_f(&O->items[base + lo + i], v[off + lo + i]);
        } else if (k == 'f') {
            const float *v = (const float *)d;
            for (int64_t i = 0; i < n; i++) df_set_f(&O->items[base + lo + i], (double)v[off + lo + i]);
        } else {
            const uint8_t *v = (const uint8_t *)d;
            for (int64_t i = 0; i < n; i++) {
                int64_t b = off + lo + i;
                O->items[base + lo + i].i = (v[b >> 3] >> (b & 7)) & 1;
            }
        }
        return 0;
    }
    if (k == 'u' || k == 'z' || k == 'U' || k == 'Z') {
        if (A->n_buffers < 3) return -2;
        const char *data = (const char *)A->buffers[2];
        int64_t small = k == 'u' || k == 'z';
        const int32_t *o32 = (const int32_t *)A->buffers[1];
        const int64_t *o64 = (const int64_t *)A->buffers[1];
        /* the column's data runs from its first offset to its last */
        int64_t first = small ? o32[off] : o64[off];
        int64_t last = small ? o32[off + A->length] : o64[off + A->length];
        for (int64_t i = 0; i < n; i++) {
            int64_t o0 = small ? o32[off + lo + i] : o64[off + lo + i];
            int64_t o1 = small ? o32[off + lo + i + 1] : o64[off + lo + i + 1];
            if (o0 < first || o1 < o0 || o1 > last) return -3;
            O->items[base + lo + i].p = arrow_str_intern(data + o0, o1 - o0);
        }
        return 0;
    }
    return -2;
}

/* import all columns of the batch bw, rows [lo, hi), into the lists ows
 * at [base+lo, base+hi); fmtsw/owsw are box lists of the per-column
 * format strings and output list words (one per column, else -4).
 * returns 0 ok, else pat_arrow_col_import's code */
int64_t pat_arrow_batch_import(int64_t bw, int64_t fmtsw, int64_t owsw, int64_t base, int64_t lo, int64_t hi) {
    ArrowArray *B = (ArrowArray *)bw;
    ListData *F = df_ld(fmtsw), *W = df_ld(owsw);
    if (B->n_children != F->len || B->n_children != W->len) return -4;
    for (int64_t c = 0; c < B->n_children; c++) {
        int64_t rc = pat_arrow_col_import((int64_t)B->children[c], (int64_t)F->items[c].p, W->items[c].i, base, lo, hi);
        if (rc != 0) return rc;
    }
    return 0;
}

/* ----- parquet write (drives the shim's pat_shim_parquet_write) ----- */

typedef struct {
    const char *name;
    char fmt;              /* 'l' int64, 'g' f64, 'U' large-utf8, 'b' bool bitmap */
    int64_t len;
    const void *values;    /* 'l'/'g': the cells; 'b': the bitmap; 'U': the string data */
    const void *offsets;   /* 'U': the i64 offsets (len + 1) */
    int64_t data_len;      /* 'U': the string data's byte length */
} PatParquetCol;

/* one allocation: the header, then the column descriptors (so a descriptors
 * pointer converts back to its header by subtracting sizeof the header) */
typedef struct {
    int64_t n;
    char **namebufs;
    void **owned;
    PatParquetCol cols[];
} PatParquetPrep;

/* build the write descriptors for the columns. namesw/kindsw/colsw:
 * per-column name boxes, storage-kind bytes and column list words.
 * Returns the descriptors' pointer (pass it to the shim's
 * pat_shim_parquet_write, then free it with pat_df_parquet_free). */
int64_t pat_df_parquet_prep(int64_t namesw, int64_t kindsw, int64_t colsw) {
    ListData *N = df_ld(namesw), *K = df_ld(kindsw), *C = df_ld(colsw);
    int64_t n = N->len;
    PatParquetPrep *P = (PatParquetPrep *)malloc(sizeof(PatParquetPrep) + (size_t)(n > 0 ? n : 1) * sizeof(PatParquetCol));
    P->n = n;
    P->namebufs = (char **)calloc((size_t)(n > 0 ? n : 1), sizeof(char *));
    P->owned = (void **)calloc((size_t)(n > 0 ? n : 1) * 2, sizeof(void *));
    if (!P->namebufs || !P->owned) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < n; i++) {
        Obj *nm = (Obj *)N->items[i].p;
        int64_t nl = str_meta(nm)->bytes;
        char *nb = (char *)malloc((size_t)nl + 1);
        if (!nb) pat_panic_msg("out of memory");
        memcpy(nb, nm->u.s, (size_t)nl);
        nb[nl] = 0;
        P->namebufs[i] = nb;
        PatParquetCol *pc = &P->cols[i];
        pc->name = nb;
        char k = (char)K->items[i].i;
        ListData *L = df_ld(C->items[i].i);
        int64_t len = L->len;
        pc->len = len;
        if (k == 'i') {
            pc->fmt = 'l';
            pc->values = len > 0 ? (const void *)&L->items[0] : NULL;
        } else if (k == 'f') {
            pc->fmt = 'g';
            pc->values = len > 0 ? (const void *)&L->items[0] : NULL;
        } else if (k == 'o') {
            /* bool: pack the 0/1 payloads into a bitmap */
            pc->fmt = 'b';
            uint8_t *bm = (uint8_t *)calloc((size_t)((len + 7) / 8) + 1, 1);
            if (!bm) pat_panic_msg("out of memory");
            for (int64_t j = 0; j < len; j++)
                if (L->items[j].i) bm[j >> 3] |= (uint8_t)(1u << (j & 7));
            pc->values = bm;
            P->owned[2 * i] = bm;
        } else {
            /* 'b': str boxes -> i64 offsets + one data buffer */
            pc->fmt = 'U';
            int64_t *offs = (int64_t *)malloc((size_t)(len + 1) * 8);
            if (!offs) pat_panic_msg("out of memory");
            int64_t total = 0;
            for (int64_t j = 0; j < len; j++) total += str_meta((Obj *)L->items[j].p)->bytes;
            uint8_t *data = (uint8_t *)malloc((size_t)(total > 0 ? total : 1));
            if (!data) pat_panic_msg("out of memory");
            int64_t off = 0;
            for (int64_t j = 0; j < len; j++) {
                Obj *e = (Obj *)L->items[j].p;
                int64_t b = str_meta(e)->bytes;
                if (b > 0) memcpy(data + off, e->u.s, (size_t)b);
                offs[j] = off;
                off += b;
            }
            offs[len] = off;
            pc->offsets = offs;
            pc->values = data;
            pc->data_len = total;
            P->owned[2 * i] = offs;
            P->owned[2 * i + 1] = data;
        }
    }
    return (int64_t)P->cols;
}

/* free a descriptors pointer from pat_df_parquet_prep */
void pat_df_parquet_free(int64_t colsp) {
    if (!colsp) return;
    PatParquetPrep *P = (PatParquetPrep *)((char *)colsp - sizeof(PatParquetPrep));
    for (int64_t i = 0; i < P->n; i++) free(P->namebufs[i]);
    for (int64_t i = 0; i < 2 * P->n; i++) free(P->owned[i]);
    free(P->namebufs); free(P->owned); free(P);
}

/* ----- parallel gid assignment (agg's native path) -----
 * Phase A (per row chunk, parallel): a local key->local-gid table; the
 * chunk's rows get local gids. Phase B (serial over chunks in row order):
 * merge into a global table, preserving first-seen order exactly (chunks
 * are row ranges and each local table is in first-seen order, so the
 * concatenation is globally first-seen ordered). Phase C is folded into
 * B: remap each chunk's rows through the chunk's local->global map. */



static void **g_gid_tabs = NULL;
static int64_t g_gid_n = 0, g_gid_cap = 0;
static pthread_mutex_t g_gid_mu = PTHREAD_MUTEX_INITIALIZER;

static int64_t df_gid_register(void *t) {
    pthread_mutex_lock(&g_gid_mu);
    int64_t hnd;
    for (hnd = 0; hnd < g_gid_n; hnd++) if (!g_gid_tabs[hnd]) break;
    if (hnd == g_gid_n) {
        if (g_gid_n == g_gid_cap) {
            g_gid_cap = g_gid_cap ? g_gid_cap * 2 : 8;
            g_gid_tabs = (void **)realloc(g_gid_tabs, (size_t)g_gid_cap * sizeof(void *));
            if (!g_gid_tabs) pat_panic_msg("out of memory");
            for (int64_t j = g_gid_n; j < g_gid_cap; j++) g_gid_tabs[j] = NULL;
        }
        g_gid_n++;
    }
    g_gid_tabs[hnd] = t;
    pthread_mutex_unlock(&g_gid_mu);
    return hnd;
}

static void *df_gid_take(int64_t h) {
    pthread_mutex_lock(&g_gid_mu);
    void *t = g_gid_tabs[h];
    g_gid_tabs[h] = NULL;
    pthread_mutex_unlock(&g_gid_mu);
    return t;
}

/* phase A: local gids for the rows [lo, hi) into gw; returns a handle */
int64_t pat_df_gids_local(char k, int64_t kw, int64_t selw, int64_t lo, int64_t hi, int64_t gw) {
    ListData *K = df_ld(kw), *G = df_ld(gw), *S = selw ? df_ld(selw) : NULL;
    GidTab *T = (GidTab *)calloc(1, sizeof(GidTab));
    if (!T) pat_panic_msg("out of memory");
    int64_t est = gidtab_est_distinct(k, K, S, lo, hi);
    gidtab_init(T, k, gidtab_cap_for(est));
    /* count rows per local gid only for low-cardinality chunks: the
     * increment is a random access, costly when most rows are distinct */
    T->has_lc = est <= 65536;
    for (int64_t i = lo; i < hi; i++) {
        int64_t ri = S ? S->items[i].i : i; /* view row -> storage row */
        Obj *sv = NULL;
        uint64_t h = gid_hash(k, K, ri, &sv);
        int64_t g = gidtab_gid(T, h, sv);
        G->items[i].i = g;
        if (T->has_lc) T->lc[g]++;
    }
    return df_gid_register(T);
}

/* phase B+C: merge the chunk tables (handles in row order, chflat the
 * interleaved (lo, hi) ranges) into gw with global first-seen gids;
 * returns the global group count */
int64_t pat_df_gids_merge(int64_t hword, int64_t cword, int64_t gw, int64_t selw) {
    ListData *H = df_ld(hword), *C = df_ld(cword), *G = df_ld(gw);
    ListData *S = selw ? df_ld(selw) : NULL;
    int64_t nch = H->len;
    int64_t n = G->len;
    char k = 0;
    if (nch > 0) {
        int64_t h0 = (H->kind == 'b') ? ((Obj *)H->items[0].p)->u.i : H->items[0].i;
        GidTab *T0 = (GidTab *)g_gid_tabs[h0];
        k = T0 ? T0->k : 'i';
    }
    int64_t ng_est = 0;
    for (int64_t c = 0; c < nch; c++) {
        int64_t hnd = (H->kind == 'b') ? ((Obj *)H->items[c].p)->u.i : H->items[c].i;
        GidTab *T0 = (GidTab *)g_gid_tabs[hnd];
        if (T0) ng_est += T0->ng;
    }
    int64_t fused = ng_est <= 65536; /* low-card: count in the tables and
                                       * scatter the buffer in pass 2 */
    GidTab M;
    gidtab_init(&M, k, gidtab_cap_for(ng_est));
    if (fused) {
        M.gc = (int64_t *)calloc((size_t)M.cap, 8);
        if (!M.gc) pat_panic_msg("out of memory");
    }
    /* pass 1: merge the chunk tables (first-seen order), count rows per
     * global gid, keep each chunk's local->global remap */
    int64_t **remaps = (int64_t **)malloc((size_t)(nch > 0 ? nch : 1) * sizeof(int64_t *));
    if (!remaps) pat_panic_msg("out of memory");
    for (int64_t c = 0; c < nch; c++) {
        int64_t hnd = (H->kind == 'b') ? ((Obj *)H->items[c].p)->u.i : H->items[c].i;
        GidTab *T = (GidTab *)df_gid_take(hnd);
        if (!T) {
            remaps[c] = NULL;
            continue;
        }
        remaps[c] = (int64_t *)malloc((size_t)(T->ng > 0 ? T->ng : 1) * 8);
        if (!remaps[c]) pat_panic_msg("out of memory");
        for (int64_t g = 0; g < T->ng; g++) {
            uint64_t key = T->lh[g]; /* stored h+1; gidtab_gid adds it back */
            Obj *sv = T->ls ? T->ls[g] : NULL;
            int64_t gg = gidtab_gid(&M, key - 1, sv);
            remaps[c][g] = gg;
            if (fused && T->has_lc) M.gc[gg] += T->lc[g];
        }
        int64_t lo0 = C->items[2 * c].i, hi0 = C->items[2 * c + 1].i;
        if (fused && !T->has_lc) {
            for (int64_t r = lo0; r < hi0 && r < n; r++) M.gc[remaps[c][G->items[r].i]]++;
        }
        if (!fused) {
            /* high-cardinality: remap row_gid in place; the buffer is
             * built by pat_df_group_flat afterwards */
            for (int64_t r = lo0; r < hi0 && r < n; r++) G->items[r].i = remaps[c][G->items[r].i];
        }
        gidtab_free(T);
        free(T);
    }
    int64_t ng = M.ng;
    int64_t bw;
    if (fused) {
        /* the group buffer, laid out as group_flat makes it: buf[0..ng]
         * are the groups' start offsets, buf[ng+1 + t] the rows */
        bw = (int64_t)pat_df_list_new_nz('i', ng + 1 + n);
        ListData *B = df_ld(bw);
        int64_t *pos = (int64_t *)malloc((size_t)(ng + 1) * 8);
        if (!pos) pat_panic_msg("out of memory");
        int64_t acc = 0;
        for (int64_t g = 0; g <= ng; g++) {
            B->items[g].i = acc;
            pos[g] = acc;
            if (g < ng) acc += M.gc[g];
        }
        /* pass 2: scatter each chunk's rows into the buffer */
        for (int64_t c = 0; c < nch; c++) {
            if (!remaps[c]) continue;
            int64_t lo = C->items[2 * c].i, hi = C->items[2 * c + 1].i;
            for (int64_t r = lo; r < hi && r < n; r++) {
                int64_t gg = remaps[c][G->items[r].i];
                B->items[ng + 1 + pos[gg]++].i = S ? S->items[r].i : r;
            }
            free(remaps[c]);
        }
        free(pos);
    } else {
        for (int64_t c = 0; c < nch; c++) free(remaps[c]);
        bw = (int64_t)pat_df_list_new_nz('i', 0); /* empty: pat runs group_flat */
    }
    free(remaps);
    gidtab_free(&M);
    /* return [ [ng], buf ] */
    int64_t ngw = (int64_t)pat_df_list_new_nz('i', 1);
    df_ld(ngw)->items[0].i = ng;
    int64_t ow = (int64_t)pat_df_list_new('b', 2);
    ListData *O = df_ld(ow);
    O->items[0].p = (void *)ngw;
    O->items[1].p = (void *)bw;
    return ow;
}
