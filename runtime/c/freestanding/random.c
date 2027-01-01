/* The section `random` (sections.txt): the getentropy() that random_bytes of
 * runtime/std/crypto.pat calls, for 1 to 256 bytes. */
#include <stdint.h>

int64_t pat_sys_random(uint8_t *to, int64_t n);

/* 0 when all n bytes are there, else -1 */
int32_t pat_random_getentropy(uint8_t *to, int64_t n) { return pat_sys_random(to, n) == 0 ? 0 : -1; }
