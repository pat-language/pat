/* The section `stdin` (sections.txt): standard input, under the `File` of
 * runtime/std/fs.pat. */
#include "../internal.h"
#include "streams.h"

int64_t pat_sys_read(int64_t file, uint8_t *to, int64_t n);

/* the words of standard input's reader, 0 before fs.pat has made it */
static int64_t g_words;
int64_t pat_stdin_words(void) {
    pat_stream_source = pat_sys_read;
    return g_words;
}
void pat_stdin_made(int64_t words) { g_words = words; }
