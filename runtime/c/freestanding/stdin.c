/* The section `stdin` (sections.txt): standard input, under the `File` of
 * runtime/std/fs.pat. */
#include "../internal.h"

int64_t pat_sys_stdin(char *to, int64_t n);

/* the word fs.pat keeps standard input's reader in */
int64_t *pat_stdin_cell(void) {
    static int64_t cell;
    return &cell;
}

/* the only File that reads here is standard input's */
int64_t pat_stream_read(int64_t fd, uint8_t *to, int64_t n) {
    (void)fd;
    int64_t got = pat_sys_stdin((char *)to, n);
    return got > n ? n : got;
}
