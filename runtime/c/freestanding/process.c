/* The section `process` (sections.txt): std.process's start_process with
 * `pipes = false`, and wait(). */
#include "../internal.h"
#include "streams.h"

int64_t pat_sys_start(const char *texts, int64_t n, int64_t input, int64_t output, int64_t errors);
int64_t pat_sys_wait(int64_t child);

/* `count` texts, each ended by a zero: out[0] becomes the child's number.
 * 0, or the errno. */
int64_t pat_proc_start(const char *args, int64_t count, int64_t *out) {
    int64_t n = 0;
    while (count-- > 0) n += (int64_t)strlen(args + n) + 1;
    int64_t child = pat_sys_start(args, n, OWN_STREAM, OWN_STREAM, OWN_STREAM);
    if (child < 0) return -child;
    out[0] = child;
    return 0;
}

/* the system's status as it is; -1 for no such child, as platform.c's */
int64_t pat_proc_wait(int64_t child) {
    int64_t status = pat_sys_wait(child);
    return status < 0 ? -1 : status;
}
