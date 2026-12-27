/* The runtime's formatter (runtime/c/text.h) against the C library's
 * snprintf, for tests/text_format.rs: each conversion the runtime uses,
 * over edge cases and random values, written into a growing buffer, into
 * buffers of every size up to the text's (cut as snprintf cuts it) and
 * through a sink (one piece a call). Exit status 0 when every text is the
 * same; the count of texts compared on standard output. */
#include <limits.h>
#include <stdio.h>
#include "../../runtime/c/text.h"

static long compared, wrong;
static char sunk[1 << 16];
static size_t sunk_n;
static int pieces;
static void sink(const char *s, size_t n) {
    memcpy(sunk + sunk_n, s, n);
    sunk_n += n;
    pieces++;
}

static void same(const char *what, const char *fmt, const char *got, size_t n, const char *want, size_t wn) {
    compared++;
    if (n == wn && memcmp(got, want, n) == 0) return;
    if (wrong++ < 20) fprintf(stderr, "%s of \"%s\": %zu bytes `%.*s`, snprintf %zu `%.*s`\n", what, fmt, n, (int)n, got, wn, (int)wn, want);
}

/* `most` the largest buffer whose cut text is compared (the text's own
 * length and two more when it is shorter); the names end in `_`, out of
 * the arguments' way, which are evaluated more than once */
#define CHECK(most, ...) do { \
    static char want_[1 << 16], got_[1 << 16]; \
    int wn_ = snprintf(want_, sizeof want_, __VA_ARGS__); \
    Out o_; \
    if (!out_open(&o_)) abort(); \
    out_str(&o_, "<"); \
    out_fmt(&o_, __VA_ARGS__); \
    if (o_.p[o_.n]) wrong++; \
    same("a growing buffer", FIRST(__VA_ARGS__), o_.p + 1, o_.n - 1, want_, (size_t)wn_); \
    free(o_.p); \
    sunk_n = 0; pieces = 0; \
    Out s_ = { NULL, 0, 0, 0, sink }; \
    out_fmt(&s_, __VA_ARGS__); \
    if (pieces != 1) wrong++; \
    same("a sink", FIRST(__VA_ARGS__), sunk, sunk_n, want_, (size_t)wn_); \
    for (size_t k_ = 0; k_ <= (size_t)wn_ + 2 && k_ <= (most); k_++) { \
        memset(want_, '#', k_ + 2); \
        memset(got_, '#', k_ + 2); \
        snprintf(want_, k_, __VA_ARGS__); \
        out_into(got_, k_, __VA_ARGS__); \
        /* the bytes past the NUL stay as they were in both */ \
        size_t text_ = k_ ? strlen(want_) + 1 : 0; \
        same("a cut", FIRST(__VA_ARGS__), got_, text_, want_, text_); \
        if (got_[k_] != '#') wrong++; \
    } \
} while (0)
#define FIRST(...) FIRST_(__VA_ARGS__, 0)
#define FIRST_(f, ...) f

static void number(unsigned long long v) {
    CHECK(24, "%lld", (long long)v);
    CHECK(24, "%llu", v);
    CHECK(24, "%llx", v);
    CHECK(24, "%llX", v);
    CHECK(24, "%llo", v);
    CHECK(16, "%d", (int)v);
    CHECK(40, "%llue%d", v, (int)(v >> 7));
    CHECK(60, "range(%lld, %lld, %lld)", (long long)v, -(long long)(v >> 1), (long long)(v >> 9));
}

static unsigned long long rnd(void) {
    static unsigned long long x = 88172645463325252ull;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    return x;
}

int main(void) {
    const unsigned long long edges[] = { 0, 1, 7, 8, 9, 10, 15, 16, INT_MAX, (unsigned long long)INT_MAX + 1, UINT_MAX, LLONG_MAX, (unsigned long long)LLONG_MAX + 1, ULLONG_MAX, ULLONG_MAX - 1, (unsigned long long)INT_MIN };
    for (size_t i = 0; i < sizeof edges / sizeof *edges; i++) number(edges[i]);
    unsigned long long p = 1;
    for (int i = 0; i < 20; i++, p *= 10) { number(p); number(p - 1); number(0 - p); number(1 - p); }
    for (int i = 0; i < 64; i++) { number(1ull << i); number((1ull << i) - 1); number(0 - (1ull << i)); }
    /* random values of every length */
    for (int i = 0; i < 30000; i++) number(rnd() >> (rnd() & 63));

    static char big[40000];
    memset(big, 'x', sizeof big - 1);
    const char *texts[] = { "", "a", "ValueError", "%s %d %%", "\xc3\xa9t\xc3\xa9", "\xe6\x97\xa5\xe6\x9c\xac\xe8\xaa\x9e", "\xf0\x9f\x98\x80!", "\xff\xfe\x80", "line\nline\ttab\x01", "cut\0here", big };
    int n = sizeof texts / sizeof *texts;
    for (int i = 0; i < n; i++) {
        CHECK(400, "%s", texts[i]);
        CHECK(400, "ValueError: %s", texts[i]);
        CHECK(400, "TypeError: no operator `%s` for %s and %s", texts[i], texts[(i + 1) % (n - 1)], texts[(i + 2) % (n - 1)]);
        CHECK(400, "%s(\"%s\")", texts[i], texts[(i + 3) % (n - 1)]);
        for (int k = -1; k < 14; k++) CHECK(400, "%.*s: %s", k, texts[i], texts[(i + 1) % (n - 1)]);
        long long v = (long long)rnd();
        CHECK(400, "TypeError: dynamic call to `%s`: argument %lld is %s, expected %s", texts[i], v, "int", "str");
    }
    /* a text without a NUL, read no further than its precision */
    for (int k = 0; k <= 8; k++) {
        char *t = (char *)malloc(8);
        memcpy(t, "abcdefgh", 8);
        CHECK(400, "%.*s(", k, t);
        free(t);
    }
    for (int c = 0; c < 256; c++) CHECK(80, "Unknown format code '%c' for %s", c, "a float");
    CHECK(80, "%d%%", 42);
    CHECK(80, "%s", "100%");
    CHECK(80, "%%");

    /* pieces of every size, one after the other, against one text */
    static char all[1 << 20];
    size_t at = 0;
    Out o;
    if (!out_open(&o)) abort();
    while (at < sizeof all - 5000) {
        char t[4096];
        size_t k = rnd() % (rnd() & 15 ? 40 : sizeof t);
        for (size_t i = 0; i < k; i++) t[i] = (char)rnd();
        memcpy(all + at, t, k);
        at += k;
        out_put(&o, t, k);
        long long v = (long long)rnd();
        at += (size_t)sprintf(all + at, "%lld", v);
        out_int(&o, v);
        at += (size_t)sprintf(all + at, "%llu", (unsigned long long)v);
        out_uint(&o, (uint64_t)v);
    }
    o.p = out_take(&o);
    same("pieces", "", o.p, o.n + 1, all, at + 1);
    free(o.p);

    printf("%ld texts, %ld wrong\n", compared, wrong);
    return wrong != 0;
}
