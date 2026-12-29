/* The section `stdin` (sections.txt): standard input, under the `File` of
 * runtime/std/fs.pat. */
#include "../internal.h"
#include "streams.h"

int64_t pat_sys_read(int64_t file, uint8_t *to, int64_t n);

/* the word fs.pat keeps standard input's reader in */
int64_t *pat_stdin_cell(void) {
    static int64_t cell;
    pat_stream_source = pat_sys_read;
    return &cell;
}
