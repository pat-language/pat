/* The section `tasks` (sections.txt): where a program with tasks waits
 * (green.c), and what the other sections ask of tasks once there are some
 * (internal.h, PatTasks). */
#include "../tasks.h"
#include "streams.h"
#include <stdio.h>

int64_t pat_sys_ready(GtThing *things, int64_t n, int64_t until);
int64_t pat_sys_clock(void);
int64_t pat_sys_write(int64_t file, const char *bytes, int64_t n);

#define E_INTERRUPTED 4 /* Linux's number */

int64_t gt_now(void) { return pat_sys_clock(); }

/* one call of `ready`: how many of the n things are there, or its error */
int64_t pat_system_waits(GtThing *things, int64_t n, int64_t until) {
    int64_t there;
    do there = pat_sys_ready(things, n, until);
    while (there == -E_INTERRUPTED);
    return there;
}

void pat_wait_failed(int64_t error) {
    char text[128];
    snprintf(text, sizeof text, "RuntimeError: waiting failed: %s (os error %lld)", strerror((int)-error), (long long)-error);
    pat_panic_msg(text);
}

static void wait_for(int64_t kind, int64_t which) {
    if (gt_alone()) return;
    GtThing it = { kind, which, 0 };
    if (gt_place) gt_place(1);
    gt_wait(NULL, &it, 1, -1);
    if (gt_place) gt_place(-1);
}

static int look(int64_t kind, int64_t which) {
    if (gt_alone()) return 1;
    GtThing it = { kind, which, 0 };
    int64_t there = pat_system_waits(&it, 1, 0);
    if (there < 0) pat_wait_failed(there);
    return there != 0;
}

/* Standard output and standard error, a piece at a time while other tasks
 * run: one call's bytes stay together. What `write` refuses is
 * pat_console_write's, whole. */
static void print(int64_t which, const char *p, int64_t n) {
    static GtMutex room[2];
    int out = which == CONSOLE_OUT;
    if (n > 0 && !gt_alone()) {
        gt_mutex_lock(&room[out]);
        while (n > 0) {
            int64_t file = out ? OWN_OUTPUT : OWN_ERRORS;
            wait_for(GT_WRITE, file);
            int64_t done = pat_sys_write(file, p, n < PAGE ? n : PAGE);
            if (done <= 0 || done > n) break;
            p += done;
            n -= done;
        }
        if (n > 0) pat_console_write(which, p, n);
        gt_mutex_unlock(&room[out]);
        return;
    }
    pat_console_write(which, p, n);
}

static void lock(void *l) { gt_mutex_lock((GtMutex *)l); }
static void unlock(void *l) { gt_mutex_unlock((GtMutex *)l); }

const PatTasks pat_green_tasks = { wait_for, look, print, lock, unlock, pat_tasks_finish };
