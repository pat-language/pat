/* Green threads' locks and conditions, as C sees them (runtime/c/green.h):
 * what a program of tests/freestanding_target.rs asks for by name. */
#include "../../runtime/c/tasks.h"

static GtMutex g_lock;
static GtCond g_cond, g_done;
static int g_events[16], g_n, g_ended;
static void event(int e) { g_events[g_n++] = e; }

static void *wakes(void *arg) {
    gt_wait(NULL, NULL, 0, gt_now() + (int64_t)(intptr_t)arg);
    gt_mutex_lock(&g_lock);
    event(2);
    pthread_cond_signal(&g_cond);
    /* the lock is still held: the waiter goes on once it is free */
    gt_wait(NULL, NULL, 0, gt_now() + 1000);
    event(3);
    gt_mutex_unlock(&g_lock);
    g_ended++;
    pthread_cond_broadcast(&g_done);
    return NULL;
}

/* A wait with a limit: the limit first, then a signal before it, then the
 * limit of a wait that a signal comes too late for. The events as digits. */
int64_t condition_with_a_limit(void) {
    GThread *t;
    int64_t from = gt_now();
    gt_mutex_lock(&g_lock);
    if (gt_cond_timedwait(&g_cond, &g_lock, from + 5000000) != 0 && gt_now() >= from + 5000000 && g_lock.held) event(1);
    if (gt_create(&t, NULL, wakes, (void *)(intptr_t)1000000)) return -1;
    if (gt_cond_timedwait(&g_cond, &g_lock, gt_now() + 900000000) == 0 && gt_now() < from + 100000000 && g_lock.held) event(4);
    if (gt_create(&t, NULL, wakes, (void *)(intptr_t)50000000)) return -1;
    if (gt_cond_timedwait(&g_cond, &g_lock, gt_now() + 2000000) != 0) event(5);
    while (g_ended < 2) gt_cond_wait(&g_done, &g_lock);
    event(6);
    gt_mutex_unlock(&g_lock);
    int64_t all = 0;
    for (int i = 0; i < g_n; i++) all = all * 10 + g_events[i];
    return all;
}

static GtRwlock g_rw;
static void *reader(void *arg) {
    gt_rwlock_rdlock(&g_rw);
    event((int)(intptr_t)arg);
    gt_yield();
    gt_rwlock_unlock(&g_rw);
    return NULL;
}
static void *writer(void *arg) {
    gt_rwlock_wrlock(&g_rw);
    event((int)(intptr_t)arg);
    gt_yield();
    if (g_rw.readers != -1) event(9);
    gt_rwlock_unlock(&g_rw);
    return NULL;
}

/* A writer that lets go: the first that waits is next, a writer alone, or
 * every reader. */
int64_t readers_and_writers(void) {
    GThread *t;
    g_n = 0;
    gt_rwlock_wrlock(&g_rw);
    void *(*const what[])(void *) = {writer, reader, writer, reader, reader};
    for (int i = 0; i < 5; i++)
        if (gt_create(&t, NULL, what[i], (void *)(intptr_t)(i + 1))) return -1;
    gt_yield(); /* they all wait */
    gt_rwlock_unlock(&g_rw);
    for (int i = 0; i < 20; i++) gt_yield();
    if (g_rw.readers != 0) event(8);
    int64_t all = 0;
    for (int i = 0; i < g_n; i++) all = all * 10 + g_events[i];
    return all;
}
