/* pat runtime: green threads.
 * The pool's threads, on the one thread: one runs until it waits, then the
 * next one that can runs. Nothing preempts, so a lock is a flag and a queue.
 * A thread waits in a queue (for a lock, for a condition), in the system (for
 * a file, a child, a time), or in both. When every thread waits, the program
 * waits in the system, in one call for everything its threads wait for; with
 * nothing there to wait for, that is a deadlock, and the main thread's
 * panic. */
#include "tasks.h"

#ifdef PAT_ONE_THREAD

#ifndef PAT_FREESTANDING
#include <poll.h>
#include <time.h>
#endif

/* the stack of a pool thread, as on the systems that have threads: a join
 * runs the task it waits for on the joiner's stack */
#ifdef PAT_ASYNCIFY
#define GT_STACK (4u << 20)
#else
#define GT_STACK (8u << 20)
#endif

static GThread g_main; /* the program's own thread */
GThread *gt_cur = &g_main;
static GtQueue g_ready; /* those that can run, the first to run first */

void (*gt_place)(int by);
int (*gt_queued)(void);

/* ----- queues ----- */

static void queue_add(GtQueue *q, GThread *g) {
    g->next = NULL;
    g->prev = q->tail;
    if (q->tail) q->tail->next = g;
    else q->head = g;
    q->tail = g;
}

static void queue_remove(GtQueue *q, GThread *g) {
    if (g->prev) g->prev->next = g->next;
    else q->head = g->next;
    if (g->next) g->next->prev = g->prev;
    else q->tail = g->prev;
}

/* ----- the threads that wait in the system -----
 * Those with things to ask about, in the order they came, and those with a
 * time, the first to come first (of one time, in the order they came). */

static GThread *g_asks, *g_asks_last, *g_timed, *g_timed_last;
static int64_t g_things; /* how many things they ask about */

static void system_add(GThread *g) {
    if (g->n > 0) {
        g->asks_next = NULL;
        g->asks_prev = g_asks_last;
        if (g_asks_last) g_asks_last->asks_next = g;
        else g_asks = g;
        g_asks_last = g;
        g_things += g->n;
    }
    if (g->until >= 0) {
        GThread *before = g_timed_last;
        while (before && before->until > g->until) before = before->timed_prev;
        g->timed_prev = before;
        g->timed_next = before ? before->timed_next : g_timed;
        if (g->timed_next) g->timed_next->timed_prev = g;
        else g_timed_last = g;
        if (before) before->timed_next = g;
        else g_timed = g;
    }
}

static void system_remove(GThread *g) {
    if (g->n > 0) {
        if (g->asks_prev) g->asks_prev->asks_next = g->asks_next;
        else g_asks = g->asks_next;
        if (g->asks_next) g->asks_next->asks_prev = g->asks_prev;
        else g_asks_last = g->asks_prev;
        g_things -= g->n;
    }
    if (g->until >= 0) {
        if (g->timed_prev) g->timed_prev->timed_next = g->timed_next;
        else g_timed = g->timed_next;
        if (g->timed_next) g->timed_next->timed_prev = g->timed_prev;
        else g_timed_last = g->timed_prev;
    }
}

/* a thread that waits can run, whatever it waited in: what ended it */
static void wait_ends(GThread *g, int64_t came) {
    if (g->in) queue_remove(g->in, g);
    g->in = NULL;
    system_remove(g);
    g->n = 0;
    g->until = -1;
    g->came = came;
    queue_add(&g_ready, g);
}

#ifndef PAT_FREESTANDING
int64_t gt_now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (int64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

/* wait until one of the n things is there or until the time: how many are, or
 * a negative error */
static int64_t system_waits(GtThing *things, int64_t n, int64_t until) {
    struct pollfd p[GT_ASK_MOST];
    for (int64_t i = 0; i < n; i++) p[i] = (struct pollfd){ (int)things[i].which, things[i].kind == GT_READ ? POLLIN : POLLOUT, 0 };
    int ms = -1;
    if (until >= 0) {
        int64_t left = (until - gt_now() + 999999) / 1000000;
        ms = left <= 0 ? 0 : left > 1000000000 ? 1000000000 : (int)left;
    }
    int r = poll(p, (nfds_t)n, ms);
    if (r < 0 && errno != EINTR) return -errno;
    for (int64_t i = 0; i < n; i++) things[i].there = r > 0 && p[i].revents != 0;
    return r > 0 ? r : 0;
}
static void wait_failed(int64_t error) { (void)error; pat_panic_msg("poll failed"); }
#else
#define system_waits pat_system_waits /* freestanding/tasks.c */
#define wait_failed pat_wait_failed
#endif

/* Ask about `count` of the threads' things, from the one of that place on:
 * wait until one is there or until the time; how many are, or a negative
 * error. */
static int64_t ask(int64_t from, int64_t count, int64_t until) {
    static GtThing asked[GT_ASK_MOST];
    for (int back = 0; back < 2; back++) {
        int64_t at = 0;
        for (GThread *g = g_asks; g && at < from + count; g = g->asks_next)
            for (int64_t i = 0; i < g->n; i++, at++) {
                if (at < from || at >= from + count) continue;
                if (back) {
                    g->things[i].there = asked[at - from].there != 0;
                } else {
                    asked[at - from] = g->things[i];
                    asked[at - from].there = 0;
                }
            }
        if (back) break;
        int64_t r = system_waits(asked, count, until);
        if (r <= 0) return r;
    }
    int64_t there = 0;
    for (int64_t i = 0; i < count; i++) there += asked[i].there != 0;
    return there;
}

/* a wait that is asked about in slices goes over the others this often */
#define SLICE_NS 10000000

/* gt_wait's `came` for a wait that nothing ends, and from there down for one
 * that the system refused, by the error */
#define DEADLOCK (-2)
#define REFUSED(error) (DEADLOCK + (error))

/* The program looks at what its threads wait for (`waits` 0), or waits until
 * something is there or a time comes; those threads can then run: the ones
 * whose time has come, the first time first, then the ones whose things are
 * there, in the order they came. An error of the wait is the main thread's
 * panic (that of a look is said by the next wait). */
static void system_ask(int waits) {
    static int64_t turn;
    int64_t error = 0;
    int64_t until = !waits ? 0 : g_timed ? g_timed->until : -1;
    for (GThread *g = g_asks; g; g = g->asks_next)
        for (int64_t i = 0; i < g->n; i++) g->things[i].there = 0;
    if (g_things <= GT_ASK_MOST) {
        if (g_things || waits) error = ask(0, g_things, until);
    } else {
        for (;;) {
            int64_t there = 0;
            for (int64_t at = 0; at < g_things && error >= 0; at += GT_ASK_MOST) {
                error = ask(at, g_things - at < GT_ASK_MOST ? g_things - at : GT_ASK_MOST, 0);
                if (error > 0) there += error;
            }
            if (error < 0) break;
            int64_t now = gt_now();
            if (there || !waits || (until >= 0 && now >= until)) break;
            int64_t to = until >= 0 && until < now + SLICE_NS ? until : now + SLICE_NS;
            int64_t at = turn++ * GT_ASK_MOST;
            if (at >= g_things) at = 0, turn = 1;
            error = ask(at, g_things - at < GT_ASK_MOST ? g_things - at : GT_ASK_MOST, to);
            if (error) break;
        }
    }
    if (error < 0 && waits) {
        wait_ends(&g_main, REFUSED(error));
        return;
    }
    if (g_timed) {
        int64_t now = gt_now();
        while (g_timed && g_timed->until <= now) wait_ends(g_timed, 0);
    }
    for (GThread *g = g_asks, *next; g; g = next) {
        next = g->asks_next;
        int64_t there = 0;
        for (int64_t i = 0; i < g->n; i++) there += g->things[i].there;
        if (there) wait_ends(g, there);
    }
}

/* system_ask, once a thread has waited in the system: a program whose threads
 * never do is linked without it. (Not static: clang would make a flag of it
 * and call system_ask by its name.) */
void (*gt_ask)(int waits);

/* ----- the switch ----- */

static GThread *g_ended; /* its stack is given back by the next one that runs */

/* stacks of threads that ended, kept for the next ones */
#define KEPT 2
static void *g_kept[KEPT];
static int g_nkept;

static void ended_free(void) {
    GThread *g = g_ended;
    if (!g) return;
    g_ended = NULL;
    if (g_nkept < KEPT) g_kept[g_nkept++] = g->block;
    else pat_context_free(g->block, GT_STACK);
    free(g->held);
    free(g);
}

/* the running thread stops: it is in a queue, or it waits in the system, or
 * it ended. The next one that can run does, with what the native code keeps
 * for it. */
static void switch_out(void) {
    static unsigned turns;
    /* those that wait in the system have their turn too while others always
     * can run */
    if (g_ready.head && (g_asks || g_timed) && ++turns % 64 == 0) gt_ask(0);
    while (!g_ready.head) {
        if (g_asks || g_timed) gt_ask(1);
        else wait_ends(&g_main, DEADLOCK);
    }
    GThread *n = g_ready.head;
    queue_remove(&g_ready, n);
    GThread *me = gt_cur;
    if (n == me) return;
#ifdef PAT_FREESTANDING
    /* the text of a panic whose drops run is the program's one place for it */
    char *text = NULL;
    if (t_in_panic_walk && (text = (char *)malloc(PAT_PANIC_TEXT))) memcpy(text, pat_panic_text, PAT_PANIC_TEXT);
#endif
    me->held = t_held;
    me->nheld = t_nheld;
    me->capheld = t_capheld;
    me->exec = t_exec;
    me->gen = pat_gen_swap(n->gen);
#ifdef PAT_ASYNCIFY
    me->catchp = t_catch;
    t_catch = (PatCatch *)n->catchp;
#else
    me->catchp = t_panic_jmp;
    t_panic_jmp = (jmp_buf *)n->catchp;
#endif
    me->panic_msg = t_panic_msg;
    me->frames = t_frames;
    me->floor = t_frames_floor;
    me->in_panic_walk = t_in_panic_walk;
    me->unwinding = t_unwinding;
    t_held = (GuardData **)n->held;
    t_nheld = n->nheld;
    t_capheld = n->capheld;
    t_exec = (Exec *)n->exec;
    t_panic_msg = n->panic_msg;
    t_frames = (PatFrame *)n->frames;
    t_frames_floor = (PatFrame *)n->floor;
    t_in_panic_walk = n->in_panic_walk;
    t_unwinding = n->unwinding;
    gt_cur = n;
    pat_coro_switch(&me->sp, n->sp);
    ended_free();
#ifdef PAT_FREESTANDING
    if (text) {
        memcpy(pat_panic_text, text, PAT_PANIC_TEXT);
        free(text);
    }
#endif
}

/* after a wait: a deadlock or an error is said here, on the stack of the main thread */
static int64_t waited(void) {
    GThread *me = gt_cur;
    if (me->came <= DEADLOCK) {
        while (me->places > 0) gt_place(-1);
        if (me->came < DEADLOCK) wait_failed(me->came - DEADLOCK);
        pat_panic_msg("deadlock: every task is waiting and nothing can wake one");
    }
    return me->came;
}

int64_t gt_wait(GtQueue *q, GtThing *things, int64_t n, int64_t until) {
    GThread *me = gt_cur;
    me->things = things;
    me->n = n;
    me->until = until;
    me->in = q;
    if (q) queue_add(q, me);
    system_add(me);
    if (n > 0 || until >= 0) gt_ask = system_ask;
    switch_out();
    return waited();
}

void gt_wait_in(GtQueue *q) {
    GThread *me = gt_cur;
    me->n = 0;
    me->until = -1;
    me->in = q;
    queue_add(q, me);
    switch_out();
    waited();
}

void gt_wake_first(GtQueue *q) { wait_ends(q->head, -1); }

int gt_alone(void) { return !g_ready.head && !g_asks && !g_timed && !(gt_queued && gt_queued()); }

void gt_yield(void) {
    static unsigned turns;
    /* (those that wait in the system are looked at once in a while) */
    if (!g_ready.head && (g_asks || g_timed) && ++turns % 64 == 0) gt_ask(0);
    if (!g_ready.head) return;
    queue_add(&g_ready, gt_cur);
    switch_out();
}

void gt_turn(void) {
    static unsigned turns;
    if (++turns % 64) return;
    if (!g_ready.head && (g_asks || g_timed)) gt_ask(0);
    gt_yield();
}

/* ----- threads ----- */

static void thread_entry(void *a) {
    ended_free();
    GThread *g = (GThread *)a;
    g->fn(g->arg);
    g_ended = g;
    switch_out();
}

/* 0, or -1 when there is no memory for one more */
int gt_create(GThread **th, const void *attr, void *(*fn)(void *), void *arg) {
    (void)attr;
    GThread *g = (GThread *)calloc(1, sizeof(GThread));
    if (!g) return -1;
    g->fn = fn;
    g->arg = arg;
    g->until = -1;
    g->block = g_nkept ? g_kept[--g_nkept] : pat_context_alloc(GT_STACK);
    if (!g->block) {
        free(g);
        return -1;
    }
    g->sp = pat_context_on(g->block, pat_context_bytes(GT_STACK), thread_entry, g);
    queue_add(&g_ready, g);
    *th = g;
#ifdef PAT_FREESTANDING
    pat_tasks = &pat_green_tasks;
#endif
    return 0;
}

/* ----- locks and conditions -----
 * A thread that waits for a lock gives its place in the pool up, as one that
 * joins a task does: the task that is to let it go may be queued. */

static void lock_wait(GtQueue *q) {
    if (gt_place) gt_place(1);
    gt_wait_in(q);
    if (gt_place) gt_place(-1);
}

void gt_mutex_wait(GtMutex *m) { lock_wait(&m->waiters); }

int gt_cond_wait(GtCond *c, GtMutex *m) {
    gt_mutex_unlock(m);
    gt_wait_in(&c->waiters);
    gt_mutex_lock(m);
    return 0;
}

int gt_cond_timedwait(GtCond *c, GtMutex *m, int64_t until) {
    gt_mutex_unlock(m);
    int64_t came = gt_wait(&c->waiters, NULL, 0, until);
    gt_mutex_lock(m);
    return came == 0;
}

/* a reader comes in while others read, whoever waits to write */
int gt_rwlock_rdlock(GtRwlock *l) {
    if (l->readers < 0) {
        gt_cur->writes = 0;
        lock_wait(&l->waiters); /* counted by the thread that woke it */
    } else {
        l->readers++;
    }
    return 0;
}

int gt_rwlock_wrlock(GtRwlock *l) {
    if (l->readers != 0) {
        gt_cur->writes = 1;
        lock_wait(&l->waiters);
    } else {
        l->readers = -1;
    }
    return 0;
}

/* let go for good, it goes to the first that waits: a writer alone, or a
 * reader and every other reader that waits */
int gt_rwlock_unlock(GtRwlock *l) {
    if (l->readers < 0) l->readers = 0;
    else if (l->readers > 0) l->readers--;
    GThread *g = l->waiters.head;
    if (l->readers != 0 || !g) return 0;
    if (g->writes) {
        l->readers = -1;
        wait_ends(g, -1);
        return 0;
    }
    for (GThread *next; g; g = next) {
        next = g->next;
        if (g->writes) continue;
        l->readers++;
        wait_ends(g, -1);
    }
    return 0;
}

#endif /* PAT_ONE_THREAD */
