/* The characters of musl's TRE on Windows (prelude.h): UTF-8 text, and the
 * classes by the function the interpreter gives (`pat_tre_classes`). */
#include <stddef.h>
#include <stdint.h>
#include <string.h>

/* whether c is in the class `class_id` of `names` */
static int (*is_class)(uint32_t c, int32_t class_id);
/* c in upper case, or in lower case */
static uint32_t (*other_case)(uint32_t c, int32_t upper);

void pat_tre_classes(int (*is)(uint32_t, int32_t), uint32_t (*other)(uint32_t, int32_t)) {
    is_class = is;
    other_case = other;
}

/* POSIX's classes, numbered from 1 */
int pat_tre_class(const char *name) {
    static const char *const names[] = { "alnum", "alpha", "blank", "cntrl", "digit", "graph", "lower", "print", "punct", "space", "upper", "xdigit" };
    for (int i = 0; i < 12; i++)
        if (strcmp(names[i], name) == 0) return i + 1;
    return 0;
}

int pat_tre_is_class(uint32_t c, int class_id) { return class_id && is_class(c, class_id); }

uint32_t pat_tre_other_case(uint32_t c, int upper) { return other_case(c, upper); }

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
