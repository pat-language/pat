/* The section `process` (sections.txt): std.process's start_process with
 * `pipes = false`, wait() and poll(). */
#include "../internal.h"
#include "streams.h"

#define E_CANNOT_SEEK 29 /* Linux's number */
#define RUNNING (-4096)  /* pat_sys_poll's, of a child that has not ended */

int64_t pat_sys_start(const char *texts, int64_t n, int64_t input, int64_t output, int64_t errors);
int64_t pat_sys_wait(int64_t child);
int64_t pat_sys_poll(int64_t child);
int64_t pat_sys_back(int64_t file, int64_t n);

/* `count` texts, each ended by a zero, and the numbers of the child's
 * input, output and errors at io; io[0] becomes the child's number. 0, or
 * the errno. */
int64_t pat_proc_start(const char *args, int64_t count, int64_t *io) {
    int64_t n = 0;
    while (count-- > 0) n += (int64_t)strlen(args + n) + 1;
    int64_t child = pat_sys_start(args, n, io[0], io[1], io[2]);
    if (child < 0) return -child;
    io[0] = child;
    return 0;
}

/* Move a file that is read back by n bytes: 0, -1 for one that cannot go
 * back, or the errno. Standard input is whatever this program was started
 * with: it goes back when it can. */
int64_t pat_stream_back(int64_t file, int64_t n) {
    int64_t r = pat_sys_back(file, n);
    if (r >= 0) return 0;
    return r == -E_CANNOT_SEEK || file == OWN_STREAM ? -1 : -r;
}

/* the system's status as it is; -1 for no such child, as platform.c's */
int64_t pat_proc_wait(int64_t child) {
    if (pat_tasks) pat_tasks->wait_for(GT_CHILD, child);
    int64_t status = pat_sys_wait(child);
    return status < 0 ? -1 : status;
}

/* the same without waiting; -2 while the child runs */
int64_t pat_proc_poll(int64_t child) {
    int64_t status = pat_sys_poll(child);
    return status == RUNNING ? -2 : status < 0 ? -1 : status;
}
