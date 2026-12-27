/* pat runtime: the text the value model writes (runtime.c includes this;
 * the C library's memory and string functions are all it calls): a
 * growable buffer, which display and the messages of errors fill, and a
 * formatter of the conversions they use. Every function is static: each
 * file compiled alone inlines them, and a program sees no name of theirs.
 */
#ifndef PAT_RUNTIME_TEXT_H
#define PAT_RUNTIME_TEXT_H

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

/* Where text goes: a malloc'd buffer that grows (out_open), a buffer of a
 * given size, the text cut to it (out_into), or a function given each
 * piece as it is written (`sink`: standard error, whose text shows at
 * once, between what a value's own methods write). `p` holds n bytes and a
 * NUL. */
typedef struct Out {
    char *p;
    size_t n, cap;
    int fixed; /* p stays as it is: what is over its room is left out */
    void (*sink)(const char *s, size_t n);
} Out;

/* an empty growing buffer; 0 without memory for it */
static inline int out_open(Out *o) {
    o->n = 0;
    o->cap = 128;
    o->fixed = 0;
    o->sink = NULL;
    o->p = (char *)malloc(o->cap);
    if (!o->p) return 0;
    o->p[0] = 0;
    return 1;
}

/* the text of a growing buffer to keep: its memory cut to it, the caller's
 * to free */
static inline char *out_take(Out *o) {
    char *p = (char *)realloc(o->p, o->n + 1);
    return p ? p : o->p;
}

/* out_put's other path: the text is over the room, or there is a sink. A
 * buffer that finds no memory to grow keeps the text it has room for. */
static void out_put_slow(Out *o, const char *s, size_t n) {
    if (o->sink) { o->sink(s, n); return; }
    if (!o->fixed) {
        size_t cap = (o->n + n + 1) * 2;
        char *p = (char *)realloc(o->p, cap);
        if (p) { o->p = p; o->cap = cap; }
        else o->fixed = 1;
    }
    if (o->cap == 0) return;
    if (n > o->cap - 1 - o->n) n = o->cap - 1 - o->n;
    memcpy(o->p + o->n, s, n);
    o->n += n;
    o->p[o->n] = 0;
}

/* n bytes */
static inline void out_put(Out *o, const char *s, size_t n) {
    if (n >= o->cap - o->n) { out_put_slow(o, s, n); return; }
    memcpy(o->p + o->n, s, n);
    o->n += n;
    o->p[o->n] = 0;
}

/* a C string */
static inline void out_str(Out *o, const char *s) { out_put(o, s, strlen(s)); }

/* the digits of v in base 8, 10 or 16, the last at t[23]: where the first is */
static inline int text_digits(char *t, uint64_t v, unsigned base, const char *set) {
    int k = 24;
    if (base == 10) do { t[--k] = (char)('0' + v % 10); v /= 10; } while (v);
    else { int by = base == 16 ? 4 : 3; do { t[--k] = set[v & (base - 1)]; v >>= by; } while (v); }
    return k;
}

/* an integer in decimal */
static inline void out_uint(Out *o, uint64_t v) {
    char t[24];
    int k = text_digits(t, v, 10, NULL);
    out_put(o, t + k, (size_t)(24 - k));
}
static inline void out_int(Out *o, int64_t v) {
    char t[24];
    int k = text_digits(t, v < 0 ? 0 - (uint64_t)v : (uint64_t)v, 10, NULL);
    if (v < 0) t[--k] = '-';
    out_put(o, t + k, (size_t)(24 - k));
}

/* C's printf for %s %.*s %c %d %lld %llu %llx %llX %llo %%, without flags
 * or widths (tests/text_format.rs compares each with snprintf, and reads
 * that runtime.c uses no other) */
static void out_vfmt(Out *o, const char *f, va_list ap) {
    for (;;) {
        const char *q = f;
        while (*q && *q != '%') q++;
        if (q > f) out_put(o, f, (size_t)(q - f));
        if (!*q) return;
        f = q + 1;
        int most = -1, wide = 0;
        if (f[0] == '.' && f[1] == '*') { most = va_arg(ap, int); f += 2; }
        while (*f == 'l') { wide = 1; f++; }
        switch (*f) {
            case 's': {
                const char *s = va_arg(ap, const char *);
                if (!s) s = "(null)";
                size_t n = 0;
                if (most < 0) n = strlen(s);
                else while (n < (size_t)most && s[n]) n++;
                out_put(o, s, n);
                break;
            }
            case 'c': {
                char c = (char)va_arg(ap, int);
                out_put(o, &c, 1);
                break;
            }
            case 'd': out_int(o, wide ? va_arg(ap, long long) : va_arg(ap, int)); break;
            case 'u': case 'x': case 'X': case 'o': {
                uint64_t v = wide ? va_arg(ap, unsigned long long) : va_arg(ap, unsigned);
                char t[24];
                int k = text_digits(t, v, *f == 'u' ? 10 : *f == 'o' ? 8 : 16, *f == 'X' ? "0123456789ABCDEF" : "0123456789abcdef");
                out_put(o, t + k, (size_t)(24 - k));
                break;
            }
            case '%': out_put(o, "%", 1); break;
            default: out_put(o, "%", 1); f = q + 1; continue; /* as it is written */
        }
        f++;
    }
}

/* a sink is given a call's text in one piece */
__attribute__((format(printf, 2, 3))) static void out_fmt(Out *o, const char *f, ...) {
    va_list ap;
    va_start(ap, f);
    Out whole;
    if (o->sink && out_open(&whole)) {
        out_vfmt(&whole, f, ap);
        o->sink(whole.p, whole.n);
        free(whole.p);
    } else {
        out_vfmt(o, f, ap);
    }
    va_end(ap);
}

/* snprintf's text into b, of n bytes */
__attribute__((format(printf, 3, 4))) static void out_into(char *b, size_t n, const char *f, ...) {
    va_list ap;
    va_start(ap, f);
    Out o = { b, 0, n, 1, NULL };
    if (n) b[0] = 0;
    out_vfmt(&o, f, ap);
    va_end(ap);
}

#endif /* PAT_RUNTIME_TEXT_H */
