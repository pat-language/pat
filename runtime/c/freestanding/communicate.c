/* std.process's run_process over the sections `process`, `pipes` and `tasks`
 * (sections.txt): the exchange with a child on pipes. It waits for several
 * things at once, with green.c, whether the program has tasks or not. */
#include "../internal.h"
#include "streams.h"

int64_t pat_sys_read(int64_t file, uint8_t *to, int64_t n);
int64_t pat_sys_write(int64_t file, const char *bytes, int64_t n);
int64_t pat_sys_close(int64_t file);
int64_t pat_proc_wait(int64_t child); /* process.c */

/* an output of the child, malloc'd */
typedef struct {
    uint8_t *p;
    int64_t n, room;
} Output;

/* its next bytes: how many, 0 at the end, or an error */
static int64_t take(Output *to, int64_t file) {
    if (to->room - to->n < PAGE) {
        to->room = to->room ? to->room * 2 : 2 * PAGE;
        to->p = realloc(to->p, (size_t)to->room);
        if (!to->p) pat_panic_msg("out of memory");
    }
    int64_t got = pat_sys_read(file, to->p + to->n, PAGE);
    if (got > PAGE) got = PAGE;
    if (got > 0) to->n += got;
    return got;
}

static void shut(int64_t *file) {
    if (*file >= 0) pat_sys_close(*file);
    *file = -1;
}

/* As platform.c's, without a time limit: io[0] to io[2] are this program's
 * ends of the child's input, output and errors, all closed here, io[3] and
 * io[4] the address and the length of its input. Each end is served as it is
 * ready, so that neither side waits for the other; what the child does not
 * read is dropped. out: its status, then the address and the length of its
 * output, and of its errors. 0, or the errno of a read that failed: the child
 * is then left to itself, its pipes closed. */
int64_t pat_proc_communicate(int64_t child, const int64_t *io, int64_t *out) {
    int64_t file[3] = {io[0], io[1], io[2]}, left = io[4], error = 0;
    const char *input = (const char *)(intptr_t)io[3];
    Output got[3] = {{NULL, 0, 0}, {NULL, 0, 0}, {NULL, 0, 0}};
    if (!left) shut(&file[0]);
    while (!error) {
        GtThing things[3];
        int64_t n = 0;
        int of[3];
        for (int i = 0; i < 3; i++) {
            if (file[i] < 0) continue;
            things[n] = (GtThing){i ? GT_READ : GT_WRITE, file[i], 0};
            of[n++] = i;
        }
        if (!n) break;
        if (gt_place) gt_place(1);
        gt_wait(NULL, things, n, -1);
        if (gt_place) gt_place(-1);
        for (int64_t k = 0; k < n; k++) {
            int i = of[k];
            if (!things[k].there) continue;
            if (i) {
                int64_t done = take(&got[i], file[i]);
                if (done < 0) error = -done;
                if (done == 0) shut(&file[i]);
            } else {
                int64_t done = pat_sys_write(file[0], input, left < PAGE ? left : PAGE);
                if (done > 0) input += done, left -= done;
                if (done <= 0 || left <= 0) shut(&file[0]);
            }
        }
    }
    for (int i = 0; i < 3; i++) shut(&file[i]);
    if (error) {
        free(got[1].p);
        free(got[2].p);
        return error;
    }
    out[0] = pat_proc_wait(child);
    for (int i = 1; i < 3; i++) {
        out[2 * i - 1] = (int64_t)(intptr_t)got[i].p;
        out[2 * i] = got[i].n;
    }
    return 0;
}
