/* The characters of musl's TRE on Windows (prelude.h): UTF-8 text, with the
 * classes and cases of Unicode (classes.h). */
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include "classes.h"

/* POSIX's classes, numbered from 1 */
int pat_tre_class(const char *name) {
    static const char *const names[] = { "alnum", "alpha", "blank", "cntrl", "digit", "graph", "lower", "print", "punct", "space", "upper", "xdigit" };
    for (int i = 0; i < 12; i++)
        if (strcmp(names[i], name) == 0) return i + 1;
    return 0;
}

/* whether c is in a class: an odd number of its edges are at or before c */
static int within(const uint32_t *edges, size_t n, uint32_t c) {
    size_t lo = 0, hi = n;
    while (lo < hi) {
        size_t mid = (lo + hi) / 2;
        if (edges[mid] <= c) lo = mid + 1;
        else hi = mid;
    }
    return lo & 1;
}
#define IN(edges) within(edges, sizeof edges / sizeof edges[0], c)

int pat_tre_is_class(uint32_t c, int class_id) {
    if (c > 0x10FFFF || (c >= 0xD800 && c <= 0xDFFF)) return 0;
    switch (class_id) {
    case 1: return IN(alnum);
    case 2: return IN(alpha);
    case 3: return c == '\t' || (IN(space) && !IN(cntrl));
    case 4: return IN(cntrl);
    case 5: return c >= '0' && c <= '9';
    case 6: return !IN(cntrl) && !IN(space);
    case 7: return IN(lower);
    case 8: return !IN(cntrl);
    case 9: return !IN(cntrl) && !IN(space) && !IN(alnum);
    case 10: return IN(space);
    case 11: return IN(upper);
    case 12: return (c >= '0' && c <= '9') || ((c | 32) >= 'a' && (c | 32) <= 'f');
    }
    return 0;
}

/* c in upper case, or in lower case, where that is one character */
uint32_t pat_tre_other_case(uint32_t c, int upper) {
    const CaseRun *runs = upper ? to_upper : to_lower;
    size_t lo = 0, hi = upper ? sizeof to_upper / sizeof to_upper[0] : sizeof to_lower / sizeof to_lower[0];
    while (lo < hi) {
        size_t mid = (lo + hi) / 2;
        const CaseRun *r = &runs[mid];
        if (c > r->last) lo = mid + 1;
        else if (c < r->first) hi = mid;
        else return (c - r->first) % r->step ? c : c + (uint32_t)r->by;
    }
    return c;
}

/* mbtowc of UTF-8 text: the bytes of the character at s (at most n), 0 for
 * a NUL, -1 when they are not one. */
int pat_tre_mbtowc(int32_t *c, const char *s, size_t n) {
    const uint8_t *b = (const uint8_t *)s;
    if (!s) return 0;
    if (n == 0) return -1;
    if (b[0] < 0x80) {
        *c = b[0];
        return b[0] != 0;
    }
    int k = b[0] >= 0xF0 ? 3 : b[0] >= 0xE0 ? 2 : 1;
    static const uint32_t least[] = { 0, 0x80, 0x800, 0x10000 };
    if (b[0] < 0xC2 || b[0] > 0xF4 || n < (size_t)k + 1) return -1;
    uint32_t v = b[0] & (0x3F >> k);
    for (int i = 1; i <= k; i++) {
        if ((b[i] & 0xC0) != 0x80) return -1;
        v = v << 6 | (b[i] & 0x3F);
    }
    if (v < least[k] || v > 0x10FFFF || (v >= 0xD800 && v <= 0xDFFF)) return -1;
    *c = (int32_t)v;
    return k + 1;
}
