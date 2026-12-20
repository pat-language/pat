/* The C library's `regex_t` as the interpreter's std.re sees it
 * (src/interp/sci.rs): its size and its `re_nsub`, read by the C
 * compiler that knows the system's layout (it differs between C
 * libraries and between their versions), linked into the crate with
 * std.math's library. */
#include <regex.h>
#include <stddef.h>

/* the bytes a regex_t takes */
size_t pat_interp_regex_size(void) { return sizeof(regex_t); }

/* the number of groups of a compiled pattern */
size_t pat_interp_regex_nsub(const void *re) { return ((const regex_t *)re)->re_nsub; }

/* the bytes a regmatch_t takes (its two regoff_t) */
size_t pat_interp_regmatch_size(void) { return sizeof(regmatch_t); }
