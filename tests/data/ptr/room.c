/* The `calloc` of a program that has little memory left
 * (tests/pat_cli.rs, containers_without_memory_panic). */
#include <stdlib.h>
#include <string.h>

static size_t g_left = (size_t)-1;

void room_left(long long n) { g_left = (size_t)n; }

void *calloc(size_t n, size_t w) {
    size_t bytes;
    if (__builtin_mul_overflow(n, w, &bytes) || bytes > g_left) return 0;
    if (g_left != (size_t)-1) g_left -= bytes;
    void *p = malloc(bytes);
    if (p) memset(p, 0, bytes);
    return p;
}
