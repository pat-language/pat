/* The section `pipes` (sections.txt): std.process's start_process with pipes,
 * pipe(), fdopen() and close_fd(). */
#include "../internal.h"
#include "streams.h"

/* what pat_proc_start_piped is asked to make: a pipe */
#define NEW_PIPE (-1)

#define E_NO_MEMORY 12 /* Linux's number */

int64_t pat_sys_pipe(int64_t *ends);
int64_t pat_sys_close(int64_t file);
int64_t pat_proc_start(const char *args, int64_t count, int64_t *io); /* process.c */

/* out: the end to read, the end to write. 0, or the errno. */
int64_t pat_pipe(int64_t *out) {
    int64_t r = pat_sys_pipe(out);
    return r < 0 ? -r : 0;
}

/* 0, or the errno */
int64_t pat_close_fd(int64_t number) {
    int64_t r = number < 0 ? -E_BAD_FILE : pat_sys_close(number);
    return r < 0 ? -r : 0;
}

/* The system has no word on a number before it is used: the first read, write
 * or close of one that is not open has the error. */
int64_t pat_fd_check(int64_t number) { (void)number; return 0; }

void *pat_fdopen(int64_t number, const char *mode) {
    Stream *s = pat_stream_new(mode[0] != 'r');
    if (s) pat_stream_has(s, number);
    return s;
}

/* As platform.c's: `count` texts, each ended by a zero, and at io the
 * child's input, output and errors: a file's number, OWN_STREAM or NEW_PIPE.
 * io[0] becomes the child's number, io[1] to io[3] this program's ends of the
 * pipes, -1 for a stream without one. The child's ends are closed here once
 * it has started, every end when it does not start. 0, or the errno. */
int64_t pat_proc_start_piped(const char *args, int64_t count, int64_t *io) {
    int64_t its[3], made[3] = {-1, -1, -1}, ours[3] = {-1, -1, -1}, e = 0;
    pat_files_settle();
    for (int i = 0; i < 3 && !e; i++) {
        its[i] = io[i];
        if (io[i] != NEW_PIPE) continue;
        int64_t ends[2];
        e = pat_pipe(ends);
        if (e) break;
        its[i] = made[i] = ends[i > 0];
        ours[i] = ends[i == 0];
    }
    if (!e) e = pat_proc_start(args, count, its);
    for (int i = 0; i < 3; i++) {
        if (made[i] >= 0) pat_sys_close(made[i]);
        if (e && ours[i] >= 0) pat_sys_close(ours[i]);
    }
    if (e) return e;
    io[0] = its[0];
    for (int i = 0; i < 3; i++) io[1 + i] = ours[i];
    return 0;
}

/* The same, io[1] to io[3] the streams of a `Process`, 0 for none. Their
 * memory is had before anything starts. */
int64_t pat_proc_open(const char *args, int64_t count, int64_t *io) {
    Stream *s[3] = {NULL, NULL, NULL};
    int64_t e = 0;
    for (int i = 0; i < 3; i++)
        if (io[i] == NEW_PIPE && !(s[i] = pat_stream_new(i == 0))) e = E_NO_MEMORY;
    if (!e) e = pat_proc_start_piped(args, count, io);
    for (int i = 0; i < 3; i++) {
        if (e && s[i]) pat_stream_free(s[i]);
        if (e) continue;
        if (s[i]) pat_stream_has(s[i], io[1 + i]);
        io[1 + i] = (int64_t)(intptr_t)s[i];
    }
    return e;
}
