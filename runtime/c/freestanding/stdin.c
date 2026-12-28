/* The section `stdin` (sections.txt): standard input, under the `File` of
 * runtime/std/fs.pat. */
#include "../internal.h"

int64_t pat_sys_stdin(char *to, int64_t n);

extern int64_t (*pat_stream_source)(char *to, int64_t n); /* streams.c */

/* the word fs.pat keeps standard input's reader in: a program that reads
 * asks for it first */
int64_t *pat_stdin_cell(void) {
    static int64_t cell;
    pat_stream_source = pat_sys_stdin;
    return &cell;
}
