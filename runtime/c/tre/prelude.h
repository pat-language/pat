/* What musl's TRE (runtime/vendor/tre) takes from its C library, on
 * Windows: included before each of its files (build.rs). Windows's
 * wchar_t and wint_t have 16 bits and its C library reads text in the
 * system's code page: a character has 32 bits here, text is UTF-8, and
 * the character classes are the interpreter's (src/interp/sci.rs,
 * `tre_is_class`). */
#ifndef PAT_TRE_PRELUDE_H
#define PAT_TRE_PRELUDE_H

/* the system's headers first: they keep their own types */
#include <assert.h>
#include <ctype.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>
#include <wctype.h>

#define hidden
#define CHARCLASS_NAME_MAX 14
#define RE_DUP_MAX 255
/* an integer of a pointer's size to TRE, which aligns its memory to it */
#define long long long

#define wchar_t int32_t
#define wint_t uint32_t
#define wctype_t int

int pat_tre_mbtowc(int32_t *c, const char *s, size_t n);
int pat_tre_class(const char *name);
int pat_tre_is_class(uint32_t c, int class_id);
uint32_t pat_tre_other_case(uint32_t c, int upper);

#undef mbtowc
#undef iswalnum
#undef iswlower
#undef iswupper
#undef towlower
#undef towupper
#undef iswctype
#undef wctype
#define mbtowc pat_tre_mbtowc
#define wctype pat_tre_class
#define iswctype pat_tre_is_class
#define iswalnum(c) pat_tre_is_class(c, 1)
#define iswlower(c) pat_tre_is_class(c, 7)
#define iswupper(c) pat_tre_is_class(c, 11)
#define towlower(c) pat_tre_other_case(c, 0)
#define towupper(c) pat_tre_other_case(c, 1)

#endif
