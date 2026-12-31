/* pat runtime: std.sync's locks, atomics and channels, the thread pool and
 * its tasks (`spawn`, `join`, `par_map`), and what the value model asks of
 * their boxes. Threads, mutexes and conditions are pthread's, or the green
 * ones of green.c where one thread runs everything (platform.h). */
#include "tasks.h"

/* ----- std.sync's platform layer (runtime/std/sync.pat has the rest) ----- */

/* a lock: a mutex (rw 0) or an rwlock (rw 1) */
int64_t pat_lock_new(int64_t rw) {
    LockData *ld = (LockData *)calloc(1, sizeof(LockData));
    if (!ld) pat_panic_msg("out of memory");
    EXT_MADE(EXT_LOCK, pat_lock_ext);
    if (rw) pthread_rwlock_init(&ld->rw, NULL);
    else pthread_mutex_init(&ld->m, NULL);
    return (int64_t)(intptr_t)ld;
}

/* an Atomic's value (the word at `a`), every operation sequentially
 * consistent */
int64_t pat_atomic_load(int64_t a) {
    return __atomic_load_n((int64_t *)(intptr_t)a, __ATOMIC_SEQ_CST);
}

void pat_atomic_store(int64_t a, int64_t v) {
    __atomic_store_n((int64_t *)(intptr_t)a, v, __ATOMIC_SEQ_CST);
}

/* add(d): the value before; an overflow panics, the value unchanged */
int64_t pat_atomic_add(int64_t a, int64_t d) {
    int64_t *w = (int64_t *)(intptr_t)a;
    int64_t old = __atomic_load_n(w, __ATOMIC_SEQ_CST), sum;
    do {
        if (__builtin_add_overflow(old, d, &sum)) pat_panic_msg("RuntimeError: integer overflow");
    } while (!__atomic_compare_exchange_n(w, &old, sum, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST));
    return old;
}

/* compare_exchange(expected, new): 1 when the value was `expected` (and
 * is now `new`) */
int64_t pat_atomic_cas(int64_t a, int64_t expected, int64_t v) {
    return __atomic_compare_exchange_n((int64_t *)(intptr_t)a, &expected, v, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST);
}

PAT_TLS GuardData **t_held = NULL;
PAT_TLS int64_t t_nheld = 0, t_capheld = 0;

static void lock_unlock(LockData *ld, int kind) {
    if (kind == 0) pthread_mutex_unlock(&ld->m);
    else pthread_rwlock_unlock(&ld->rw);
}

/* lock / read / write: block until acquired, return the hold; a
 * poisoned lock panics instead */
int64_t pat_lock_acquire(int64_t lock, int64_t kind) {
    LockData *ld = (LockData *)(intptr_t)lock;
    if (kind == 0) pthread_mutex_lock(&ld->m);
    else if (kind == 1) pthread_rwlock_rdlock(&ld->rw);
    else pthread_rwlock_wrlock(&ld->rw);
    if (ld->poisoned) {
        lock_unlock(ld, (int)kind);
        pat_panic_msg("PoisonError: a task panicked while holding the lock");
    }
    GuardData *gd = (GuardData *)calloc(1, sizeof(GuardData));
    if (!gd) pat_panic_msg("out of memory");
    gd->lock = ld;
    gd->kind = (int)kind;
    if (t_nheld == t_capheld) {
        t_capheld = t_capheld ? t_capheld * 2 : 8;
        t_held = (GuardData **)realloc(t_held, (size_t)t_capheld * sizeof(GuardData *));
        if (!t_held) pat_panic_msg("out of memory");
    }
    t_held[t_nheld++] = gd;
    return (int64_t)(intptr_t)gd;
}

/* a guard's drop: unlock (once) */
static void guard_release(GuardData *gd) {
    if (gd->released) return;
    gd->released = 1;
    /* released by the panic walk (pat_panic_msg runs the frames' drops
     * before the task boundary): poison like guards_release_on_panic,
     * which will not see the guard again */
    if (t_in_panic_walk && gd->kind != 1) gd->lock->poisoned = 1;
    for (int64_t i = t_nheld - 1; i >= 0; i--) {
        if (t_held[i] == gd) {
            memmove(&t_held[i], &t_held[i + 1], (size_t)(t_nheld - 1 - i) * sizeof(GuardData *));
            t_nheld--;
            break;
        }
    }
    lock_unlock(gd->lock, gd->kind);
}

/* a panic unwound past the guards taken since `mark`: release them,
 * poisoning a mutex or a write-locked rwlock */
static void guards_release_on_panic(int64_t mark) {
    while (t_nheld > mark) {
        GuardData *gd = t_held[--t_nheld];
        if (gd->released) continue;
        gd->released = 1;
        if (gd->kind != 1) gd->lock->poisoned = 1;
        lock_unlock(gd->lock, gd->kind);
    }
}

#ifdef PAT_CONTEXTS

/* ----- tasks & futures: the thread pool (Phase 7) -----
 * `spawn` submits the work (a trampoline + its arguments) to an M:N
 * pool of worker threads (PAT_THREADS, default: the CPU count, started
 * on the first spawn). `join` / `await` / `block_on` wait for the
 * outcome: a waiting thread runs the task it waits for if that task is
 * still queued (join-first), else gives its place in the pool up — with
 * tasks queued and no worker idle, a temporary worker stands in for it
 * while it waits (pool_wait_begin; no more stand-ins than waiters) — so a pool
 * saturated by tasks that join other tasks cannot deadlock, and a
 * waiting thread never runs on its stack a task that could wait for
 * the waiter's own next step. The outcome is the trampoline's Result (Ok = the value,
 * Err = the raised error) or a captured panic (the worker's
 * pat_panic_end longjmps back to the pool loop; join re-panics on the
 * joining thread) — join/await re-raise on the original channel. A
 * task's handle is ended by join or detach (task_unbox panics at the
 * release of one neither joined nor detached, but while unwinding): at
 * program end every task is drained and a failed task never joined is
 * reported on stderr (never swallowed).
 * Futures are driven inline (an async call builds the Future; await /
 * block_on call the trampoline) — there is no async I/O to suspend on
 * yet, so the state-machine transform is not needed. */


static pthread_mutex_t g_pool_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_work_cv = PTHREAD_COND_INITIALIZER; /* work queued: the permanent workers */
static pthread_cond_t g_linger_cv = PTHREAD_COND_INITIALIZER; /* work queued: the lingering temporary ones */
static pthread_cond_t g_done_cv = PTHREAD_COND_INITIALIZER; /* a task completed */
static TaskData *g_q_head = NULL, *g_q_tail = NULL;
static TaskData *g_all_head = NULL, *g_all_tail = NULL;
static int g_pool_started = 0;
/* the program's end drains the tasks: none is reclaimed from then on (the
 * drain walks the registry and waits on each; a task freed as it
 * finished would be read after its free) */
static int g_draining = 0;
static long g_pool_threads = 0; /* set_threads(n); 0: PAT_THREADS or the CPU count */

/* a spawned expression that evaluates to a Future (`spawn
 * async_fn(...)`) — the task drives it to completion (inside the task:
 * its errors and panics are the task's outcome), like the interpreter */
static void *drive_if_future(void *outcome) {
    Obj *ro = (Obj *)outcome;
    if (!ro || ro->tag != TAG_ENUM) return outcome;
    EnumData *ed = (EnumData *)ro->u.e;
    if (ed->vid != VID_OK || ed->npayload < 1) return outcome;
    Obj *v = (Obj *)ed->payload[0].p;
    /* a task that returns none has a null payload */
    if (!v || v->tag != TAG_FUTURE) return outcome;
    void *driven = pat_future_drive(v);
    pat_release(outcome);
    return driven;
}

/* did the task's work fail (an Err outcome or a panic)? */
static int task_failed(TaskData *t) {
    if (t->panic) return 1;
    Obj *ro = (Obj *)t->outcome;
    if (ro && ro->tag == TAG_ENUM) {
        EnumData *ed = (EnumData *)ro->u.e;
        if (ed->vid == VID_ERR) return 1;
    }
    return 0;
}

/* reclaim a finished task: unlink it from the registry (g_pool_mu
 * held) and free it. Its arguments and outcome are released by the
 * caller AFTER unlocking (an outcome may hold a Task whose destruction
 * takes the lock again): they are returned in *args / *outcome. */
static void task_unlink_locked(TaskData *t, Slot **args, int64_t *nargs, void **outcome) {
    if (t->registered) {
        if (t->all_prev) t->all_prev->all_next = t->all_next; else g_all_head = t->all_next;
        if (t->all_next) t->all_next->all_prev = t->all_prev; else g_all_tail = t->all_prev;
    }
    *args = t->args;
    *nargs = t->nargs;
    *outcome = t->outcome;
    pat_panic_text_free(t->panic);
    free(t);
}

static void task_release_contents(Slot *args, int64_t nargs, void *outcome) {
    for (int64_t i = 0; i < nargs; i++) pat_release(args[i].p);
    free(args);
    pat_release(outcome);
}

#ifdef PAT_FREESTANDING
/* the text of a panic that a boundary caught, a copy: the core's own is the
 * next panic's too (it stays that one when there is no memory for another) */
static char *panic_text_kept(char *text) {
    char *copy = strdup(text);
    return copy ? copy : text;
}
#else
#define panic_text_kept(text) (text)
#endif

/* call_closure_catching(f, args, nargs, msg) — a framework's boundary
 * (a server's request, as main and the REPL are the program's): the
 * call's outcome as pat_call_closure gives it, or NULL with *msg set to
 * the panic's message (malloc'd: the caller frees it) when the call
 * panicked. The locks the call took are released and the executor
 * restored, as a task's panic does; the values the call held are not
 * dropped (the jump skips their scopes). */
#ifdef PAT_ASYNCIFY
typedef struct {
    void *f, *out;
    Slot *args;
    int64_t nargs;
} ClosureCall;

static void closure_call_body(void *a) {
    ClosureCall *cc = (ClosureCall *)a;
    cc->out = pat_call_closure(cc->f, cc->args, cc->nargs);
}

void *pat_call_closure_catching(void *f, Slot *args, int64_t nargs, char **msg) {
    int64_t saved_held = t_nheld;
    Exec *saved_exec = t_exec;
    ClosureCall cc = { f, NULL, args, nargs };
    if (pat_catch_call(closure_call_body, &cc, msg)) {
        guards_release_on_panic(saved_held);
        t_exec = saved_exec;
        return NULL;
    }
    return cc.out;
}
#else
void *pat_call_closure_catching(void *f, Slot *args, int64_t nargs, char **msg) {
    jmp_buf jb;
    jmp_buf *saved_jmp = t_panic_jmp;
    char *saved_msg = t_panic_msg;
    int64_t saved_held = t_nheld;
    Exec *saved_exec = t_exec;
    PatFrame *saved_frames = t_frames, *saved_floor = t_frames_floor;
    int saved_unwinding = t_unwinding;
    void *out = NULL;
    *msg = NULL;
    t_panic_jmp = &jb;
    t_frames_floor = saved_frames; /* a panic's walk stops here */
    t_unwinding = 0;
    if (setjmp(jb) == 0) {
        out = pat_call_closure(f, args, nargs);
    } else {
        *msg = panic_text_kept(t_panic_msg);
        guards_release_on_panic(saved_held);
        t_exec = saved_exec;
        out = NULL;
    }
    t_panic_jmp = saved_jmp;
    t_frames = saved_frames;
    t_frames_floor = saved_floor;
    t_panic_msg = saved_msg;
    t_unwinding = saved_unwinding;
    return out;
}
#endif

#ifdef PAT_ASYNCIFY
static void run_task_body(void *a) {
    TaskData *t = (TaskData *)a;
    PatTrampFn tr = (PatTrampFn)t->tramp;
    t->outcome = drive_if_future(p_of(tr(t->caps, t->args, t->nargs)));
}
#endif

/* the pool threads running a task popped by their worker loop and not
 * yet done with it (g_pool_mu held; see pool_quiet_check) */
static long g_pool_busy = 0;
static void pool_quiet_check(void);

/* run a task; `worker`: popped by a pool thread's worker loop (not run
 * inline by a joiner), which counted the thread busy. Returns 1 when the
 * thread still holds the task's contents to release (a detached task
 * reaped here): it stays busy until it has released them. */
static int run_task(TaskData *t, int worker) {
#ifdef PAT_ASYNCIFY
    int64_t saved_held = t_nheld;
    Exec *saved_exec = t_exec;
    char *msg;
    if (pat_catch_call(run_task_body, t, &msg)) {
        t->panic = msg;
        guards_release_on_panic(saved_held);
        t_exec = saved_exec;
    }
#else
    jmp_buf jb;
    jmp_buf *saved_jmp = t_panic_jmp;
    char *saved_msg = t_panic_msg;
    int64_t saved_held = t_nheld;
    Exec *saved_exec = t_exec;
    PatFrame *saved_frames = t_frames, *saved_floor = t_frames_floor;
    int saved_unwinding = t_unwinding;
    t_panic_jmp = &jb;
    /* a panic's walk stops here: a joiner running the task inline keeps
     * its values (it panics again with the task's message) */
    t_frames_floor = saved_frames;
    t_unwinding = 0;
    if (setjmp(jb) == 0) {
        PatTrampFn tr = (PatTrampFn)t->tramp;
        t->outcome = drive_if_future(p_of(tr(t->caps, t->args, t->nargs)));
    } else {
        t->panic = panic_text_kept(t_panic_msg);
        guards_release_on_panic(saved_held);
        t_exec = saved_exec; /* the panic left a coroutine's executor */
    }
    t_panic_jmp = saved_jmp;
    t_panic_msg = saved_msg;
    t_frames = saved_frames;
    t_frames_floor = saved_floor;
    t_unwinding = saved_unwinding;
#endif
    pthread_mutex_lock(&g_pool_mu);
    t->state = 2;
#ifdef PAT_ONE_THREAD
    pthread_cond_broadcast(&t->ended);
#else
    if (t->waiter) pthread_cond_signal(t->waiter);
#endif
    pthread_cond_broadcast(&g_done_cv);
    /* a detached task (its value already gone) that succeeded is
     * reclaimed now; a failed one stays for the end-of-program report */
    Slot *args = NULL;
    void *outcome = NULL;
    int64_t nargs = 0;
    int reap = t->unboxed && !task_failed(t) && !g_draining;
    if (reap) task_unlink_locked(t, &args, &nargs, &outcome);
    /* a worker that releases nothing more is done with the task here,
     * under the lock its joiner takes to see the task's end: what it
     * did to the task's boxes happens before that joiner's next count
     * operation (pool_quiet_check). Past this unlock it touches no box
     * until it pops another task. */
    if (worker && !reap) g_pool_busy--;
    pthread_mutex_unlock(&g_pool_mu);
    if (reap) task_release_contents(args, nargs, outcome);
    return worker && reap;
}

/* unlink a queued task (g_pool_mu held) and mark it running */
static void queue_take(TaskData *t) {
    if (t->prev) t->prev->next = t->next; else g_q_head = t->next;
    if (t->next) t->next->prev = t->prev; else g_q_tail = t->prev;
    t->next = NULL;
    t->prev = NULL;
    t->state = 1;
}

/* the oldest queued task (workers: FIFO), or NULL */
static TaskData *queue_pop(void) {
    TaskData *t = g_q_head;
    if (t) queue_take(t);
    return t;
}

/* the threads of the pool not running a task (g_pool_mu held): the
 * workers waiting for work, and those just started */
static long g_pool_idle = 0;
/* the temporary workers among them lingering on g_linger_cv: the rest
 * of the idle threads either wait on g_work_cv (permanent workers) or
 * look at the queue before they wait */
static long g_pool_lingering = 0;

/* the threads waiting with their place given up (in join for a task
 * another thread runs, in a channel's send or recv), and the temporary
 * workers standing in for them (g_pool_mu held): there are never more
 * stand-ins than waiters, so the threads running tasks stay at
 * set_threads's count plus the threads outside the pool */
static long g_pool_waiting = 0;
static long g_pool_temps = 0;

static int pool_add_worker(int temporary);

/* A thread about to wait (g_pool_mu held) gives its place up: with
 * tasks queued and no thread of the pool idle, a temporary worker
 * stands in for it (an idle one is woken to take the queued work). */
static void pool_wait_begin(void) {
    g_pool_waiting++;
    if (!g_q_head) return;
    if (g_pool_idle > 0) {
        pthread_cond_broadcast(&g_work_cv);
        if (g_pool_lingering) pthread_cond_broadcast(&g_linger_cv);
    } else if (g_pool_temps < g_pool_waiting) {
        /* no thread to spare (the system's limit): the waiter waits
         * without a stand-in, as it did before stand-ins */
        g_pool_temps++;
        if (pool_add_worker(1) != 0) g_pool_temps--;
    }
}

/* the waiter takes its place back (g_pool_mu held): its stand-in
 * finishes the task it runs, then stops */
static void pool_wait_end(void) {
    g_pool_waiting--;
}

#ifndef PAT_ONE_THREAD
/* the same for a wait outside this file: 1 as it begins, -1 as it ends */
void pat_pool_wait(int by) {
    pthread_mutex_lock(&g_pool_mu);
    if (by > 0) pool_wait_begin();
    else pool_wait_end();
    pthread_mutex_unlock(&g_pool_mu);
}
#endif

#ifdef PAT_ONE_THREAD
/* gt_place, once there is a pool: a green thread waits for a lock, for a
 * channel or in the system. Each thread knows how many places it gave up: one
 * that a deadlock takes out of its wait has them back. */
static void place_by(int by) {
    gt_cur->places += by;
    if (by > 0) pool_wait_begin();
    else pool_wait_end();
}
static int pool_queued(void) { return g_q_head != NULL; }
GtQueue *pat_task_ends = &g_done_cv.waiters;
#endif

/* ----- plain counts while the pool is idle -----
 * The counts and free lists are shared (g_atomic_rc 1: atomic counts,
 * per-thread free lists) from a task's submission until the pool is
 * idle again: no task queued and no pool thread running one or
 * releasing what one held (g_pool_busy 0). The thread outside the pool
 * then sets g_atomic_rc back to 0, holding g_pool_mu, at the points
 * where it regains control with that lock in hand: the end of a join
 * (task_wait: join, await, block_on, par_map's joins, the program's
 * drain), a Task value's drop (task_unbox: par_map's), the end of a
 * wait on a channel (chan_wait). task_submit sets it to 1 under the
 * same lock before it queues the task. Why this is sound:
 *
 * 1. A pool thread is done with a task's boxes before it stops
 *    counting as busy: g_pool_busy goes up where pool_worker pops the
 *    task and down in run_task's last critical section, after the
 *    trampoline ran, its outcome was stored and a panic's guards were
 *    released; a detached task reaped there releases its arguments
 *    and outcome after that unlock, so its thread stays busy until it
 *    has (pool_worker's next lock). A failed detached task, or any task
 *    once g_draining is set, is not reaped: it stays in the registry
 *    for the end-of-program report, nothing released. A temporary
 *    worker counts the same way, and starts or ends (lingering, then
 *    exiting) without touching a box. A thread waiting in a join or on
 *    a channel, and a task run on a joiner's stack, are inside the
 *    pool thread's own task: still busy. Idle pool threads hold no box
 *    (the runtime's thread-locals cache only names and pointers to
 *    descriptors) and touch none until they pop a task.
 * 2. A task run inline on the outside thread's stack (join-first) is
 *    that thread's own work: it never made a pool thread busy, and a
 *    switch made inside it (a join it does) is right for the same
 *    reason as anywhere: no other thread is touching a box.
 * 3. Only the thread outside the pool switches (t_pool_thread is set
 *    by pool_worker), and there is one: the program's (C main, or the
 *    `pat` process's thread that calls pat_jit_run / pat_jit_repl).
 *    The pool's workers are the runtime's only threads; the parquet
 *    shim's decoders and wgpu's own threads never call into it, and no
 *    foreign code is handed a pat function to call. A library
 *    (PAT_LIB without PAT_JIT) may be called from any thread: it keeps
 *    atomic counts from the start and never switches. Nor does the
 *    WASI build's green-thread pool (PAT_ONE_THREAD): one OS thread.
 * 4. Free lists: a pool thread only ever sees 1 (below), so it uses its
 *    own t_fl and never g_fl; the outside thread uses g_fl while the
 *    flag is 0 and its t_fl while 1. g_fl is that thread's alone. A box
 *    freed into one list and handed out by another thread's is plain
 *    memory reuse, ordered as malloc's: the box reached the second
 *    thread through the pool lock, a channel's or an Arc's.
 * 5. g_memstats' counters are updated atomically or not under the same
 *    flag, with the same argument.
 * 6. The flag itself (read without a lock by code inlined into the
 *    program): every write is the outside thread's. A write of 0 needs
 *    g_pool_busy 0 and no task queued; then no pool thread runs until
 *    a task is queued, and the first to be queued is the outside
 *    thread's (a pool thread submits only from a task), which writes 1
 *    first: task_submit writes only when it reads 0, so a pool
 *    thread's submission reads 1 and writes nothing. A pool thread
 *    reads the flag only between popping a task and its last critical
 *    section in run_task (or pool_worker's next lock), both under
 *    g_pool_mu, and every write is made under g_pool_mu while no pool
 *    thread is in such an interval: each write happens before or after
 *    each pool thread's read in the lock's order, and the outside
 *    thread's own reads are sequenced with its writes. No access to
 *    the flag races, so it is read as a plain int (its writes are
 *    relaxed atomic stores for code generation's sake: internal.h,
 *    flag_set); and every count
 *    operation of a pool thread on a box happens before the outside
 *    thread's lock acquisition that observes g_pool_busy 0, hence
 *    before its plain count operations. */
#if !defined(PAT_ONE_THREAD) && !(defined(PAT_LIB) && !defined(PAT_JIT))
static PAT_TLS int t_pool_thread = 0;
#endif

/* g_pool_mu held: switch the counts back to plain when the pool is idle
 * and this thread is the one outside it (see above) */
static void pool_quiet_check(void) {
#if !defined(PAT_ONE_THREAD) && !(defined(PAT_LIB) && !defined(PAT_JIT))
    if (g_atomic_rc && !t_pool_thread && g_pool_busy == 0 && !g_q_head) flag_set(0);
#endif
}

/* A worker: runs the queued tasks, the oldest first. A permanent one
 * (set_threads's count) then waits for more. A temporary one runs them
 * while it stands in for a waiter (no more stand-ins than waiters); out
 * of work or of a waiter to stand in for, it lingers a millisecond (a
 * thread that waits again soon reuses it rather than starting one),
 * then ends, so the pool returns to its size.
 * Wakes: a task queued while a permanent worker is idle wakes one.
 * Permanent workers wait on g_work_cv, lingering temporary ones on
 * g_linger_cv. Keep them apart: a lingering worker declines a task
 * while there are more stand-ins than waiters, so on one shared
 * condition the task's one signal could reach it and be spent while a
 * permanent worker slept beside the task (until the next submission or
 * join, forever for a thread polling for the task's effect).
 * task_submit signals g_work_cv while a permanent worker may be idle
 * (g_pool_idle > g_pool_lingering: the other idle threads look at the
 * queue before they wait), else g_linger_cv; a waiter giving its place
 * up (pool_wait_begin) wakes both. */
static void *pool_worker(void *arg) {
    int temporary = arg != NULL;
#ifdef _WIN32
    pat_win_thread();
#endif
#if !defined(PAT_ONE_THREAD) && !(defined(PAT_LIB) && !defined(PAT_JIT))
    t_pool_thread = 1;
#endif
#if defined(PAT_LIB) && !defined(PAT_JIT)
    /* (a pool thread started after the initialization never asks) */
    t_in_init = 1;
#endif
    pthread_mutex_lock(&g_pool_mu);
    for (;;) {
        if (temporary) {
#ifdef PAT_ONE_THREAD
            int64_t until = 0;
#define UNTIL until
#else
            struct timespec until;
#define UNTIL &until
#endif
            int lingering = 0;
            while (!g_q_head || g_pool_temps > g_pool_waiting) {
                if (!lingering) {
#ifdef PAT_ONE_THREAD
                    until = gt_now() + 1000000;
#else
                    clock_gettime(CLOCK_REALTIME, &until);
                    until.tv_nsec += 1000000;
                    if (until.tv_nsec >= 1000000000) {
                        until.tv_sec++;
                        until.tv_nsec -= 1000000000;
                    }
#endif
                    lingering = 1;
                    g_pool_lingering++;
                }
                if (pthread_cond_timedwait(&g_linger_cv, &g_pool_mu, UNTIL) != 0
                    && (!g_q_head || g_pool_temps > g_pool_waiting)) {
                    g_pool_lingering--;
                    g_pool_idle--;
                    g_pool_temps--;
                    pthread_mutex_unlock(&g_pool_mu);
                    return NULL;
                }
            }
            if (lingering) g_pool_lingering--;
        } else {
            while (!g_q_head) pthread_cond_wait(&g_work_cv, &g_pool_mu);
        }
        TaskData *t = queue_pop();
        g_pool_idle--;
        g_pool_busy++;
        pthread_mutex_unlock(&g_pool_mu);
        int releasing = run_task(t, 1);
        pthread_mutex_lock(&g_pool_mu);
        /* a reaped task's contents are released (run_task): done */
        if (releasing) g_pool_busy--;
        g_pool_idle++;
    }
    return NULL;
}

/* one more worker (g_pool_mu held), idle until it takes a task; it gets
 * the main thread's stack size (8 MB): a join runs the task it waits
 * for on the joiner's stack. 0, or -1 when the system starts no more
 * threads (the caller decides; nothing changed) */
static int pool_add_worker(int temporary) {
    pthread_attr_t attr;
    pthread_attr_init(&attr);
    pthread_attr_setstacksize(&attr, 8u << 20);
    pthread_t th;
    int rc = pthread_create(&th, &attr, pool_worker, temporary ? (void *)1 : NULL);
    pthread_attr_destroy(&attr);
    if (rc != 0) return -1;
    pthread_detach(th);
    g_pool_idle++;
    return 0;
}

/* start the workers (g_pool_mu held): set_threads(n)'s n, else
 * PAT_THREADS, else the CPU count */
static void pool_start(void) {
    if (g_pool_started) return;
    g_pool_started = 1;
    long n = g_pool_threads;
#ifndef PAT_FREESTANDING
    const char *env = getenv("PAT_THREADS");
    if (n <= 0 && env && *env) n = atol(env);
    if (n <= 0) n = sysconf(_SC_NPROCESSORS_ONLN);
#endif
    if (n < 1) n = 1;
#ifdef PAT_ONE_THREAD
    gt_place = place_by;
    gt_queued = pool_queued;
#else
    /* from here on, the counts are shared between threads */
    flag_set(1);
#endif
    /* fewer workers than asked when the system starts no more; none
     * is a panic, the lock released first */
    long started = 0;
    for (long i = 0; i < n; i++) started += pool_add_worker(0) == 0;
    if (started == 0) {
        pthread_mutex_unlock(&g_pool_mu);
        pat_panic_msg("RuntimeError: cannot start the thread pool (no thread could be created)");
    }
}

/* set_threads(n): the pool's size, before its first task (std.task) */
void pat_set_threads(int64_t n) {
    if (n < 1) pat_panic_msg("RuntimeError: set_threads: the thread count must be at least 1");
    pthread_mutex_lock(&g_pool_mu);
    int started = g_pool_started;
    if (!started) g_pool_threads = (long)n;
    pthread_mutex_unlock(&g_pool_mu);
    if (started) pat_panic_msg("set_threads: the thread pool has started");
}

/* submit work to the pool (the argument array is copied: the caller's
 * is on its stack) */
static TaskData *task_submit(void *tramp, Slot *caps, Slot *args, int64_t nargs) {
    TaskData *t = (TaskData *)calloc(1, sizeof(TaskData));
    if (!t) pat_panic_msg("out of memory");
    t->tramp = tramp;
    t->caps = caps;
    t->nargs = nargs;
    t->args = (Slot *)malloc((size_t)(nargs > 0 ? nargs : 1) * sizeof(Slot));
    if (!t->args) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < nargs; i++) t->args[i] = slot_ptr(pat_retain(args[i].p));
    pthread_mutex_lock(&g_pool_mu);
    pool_start();
    /* counts shared again before the task can reach a pool thread (see
     * pool_quiet_check); written only when 0, which only the thread
     * outside the pool can see here */
#ifndef PAT_ONE_THREAD
    if (!g_atomic_rc) flag_set(1);
#endif
    t->prev = g_q_tail;
    if (g_q_tail) g_q_tail->next = t; else g_q_head = t;
    g_q_tail = t;
    t->registered = 1;
    t->all_prev = g_all_tail;
    if (g_all_tail) g_all_tail->all_next = t; else g_all_head = t;
    g_all_tail = t;
    /* wake a thread that will take it (see pool_worker's wakes): a
     * permanent worker while one may be idle, else a lingering one */
    if (g_pool_idle > g_pool_lingering) pthread_cond_signal(&g_work_cv);
    else if (g_pool_lingering) pthread_cond_signal(&g_linger_cv);
    pthread_mutex_unlock(&g_pool_mu);
    return t;
}

/* wait for a task to complete, running queued tasks meanwhile */
#ifndef PAT_ONE_THREAD
/* a joining thread's own condition (TaskData.waiter) */
static PAT_TLS pthread_cond_t t_join_cv;
static PAT_TLS int t_join_cv_ready = 0;
#endif

static void task_wait(TaskData *t) {
    pthread_mutex_lock(&g_pool_mu);
    while (t->state != 2) {
        if (t->state == 0) {
            /* join-first: the task waited for runs here */
            queue_take(t);
            pthread_mutex_unlock(&g_pool_mu);
            run_task(t, 0);
            pthread_mutex_lock(&g_pool_mu);
        } else {
#ifdef PAT_ONE_THREAD
            place_by(1);
            pthread_cond_wait(&t->ended, &g_pool_mu);
            place_by(-1);
#else
            pool_wait_begin();
            /* the first joiner waits on its own condition, woken by
             * this task's end alone */
            if (!t->waiter) {
                if (!t_join_cv_ready) {
                    pthread_cond_init(&t_join_cv, NULL);
                    t_join_cv_ready = 1;
                }
                t->waiter = &t_join_cv;
            }
            pthread_cond_wait(t->waiter == &t_join_cv ? &t_join_cv : &g_done_cv, &g_pool_mu);
            pool_wait_end();
#endif
        }
    }
#ifndef PAT_ONE_THREAD
    if (t->waiter == &t_join_cv) t->waiter = NULL;
#endif
    pool_quiet_check();
    pthread_mutex_unlock(&g_pool_mu);
}

int pat_task_done(TaskData *t) {
    pthread_mutex_lock(&g_pool_mu);
    int done = t->state == 2;
    pthread_mutex_unlock(&g_pool_mu);
    return done;
}

/* join: the outcome IS the method's Result (Ok -> value, Err -> raise);
 * a captured panic re-panics here, on the joining thread */
void *pat_task_outcome(TaskData *t) {
    task_wait(t);
    t->joined = 1;
    if (t->panic) pat_panic_msg(t->panic);
    return pat_retain(t->outcome);
}

/* the Task value's destruction: a finished task is reclaimed (joined,
 * or detached and successful); a running or failed detached one stays
 * registered until the end-of-program drain */
__attribute__((noinline)) static void task_unbox(TaskData *t) {
    /* a handle neither joined nor detached, let go on a normal path, is
     * a bug the checker could not see (a handle in a container): the
     * task is detached, then the program panics, naming its spawn. An
     * error or a panic unwinding lets it go detached (spec/stdlib.md) */
    int dropped = !t->joined && !t->detached && !t_in_panic_walk && !t_unwinding;
    const char *site = t->site;
    pthread_mutex_lock(&g_pool_mu);
    t->unboxed = 1;
    Slot *args = NULL;
    void *outcome = NULL;
    int64_t nargs = 0;
    int reap = t->state == 2 && (t->joined || !task_failed(t)) && !g_draining;
    if (reap) task_unlink_locked(t, &args, &nargs, &outcome);
    pool_quiet_check();
    pthread_mutex_unlock(&g_pool_mu);
    if (reap) task_release_contents(args, nargs, outcome);
    if (dropped) {
        char msg[512];
        out_into(msg, sizeof msg, "RuntimeError: the task spawned at %s was dropped without join() or detach()", site ? site : "?");
        pat_panic_msg(msg);
    }
}

static void *box_task(TaskData *td) {
    EXT_MADE(EXT_TASK, pat_task_ext);
    Obj *o = box(TAG_TASK);
    o->u.t = td;
    return o;
}

void *pat_task_join(void *task) {
    Obj *o = (Obj *)task;
    if (o->tag != TAG_TASK) pat_panic_msg("TypeError: join() on non-task");
    return pat_task_outcome((TaskData *)o->u.t);
}

/* detach(): the handle ends without waiting; the task runs on, and a
 * failure is reported at the program's end (the handle's release, at its
 * scope's end, lets the task go) */
void pat_task_detach(void *task) {
    Obj *o = (Obj *)task;
    if (o->tag != TAG_TASK) pat_panic_msg("TypeError: detach() on non-task");
    ((TaskData *)o->u.t)->detached = 1;
}

/* ----- std.sync's channels (runtime/std/sync.pat has the rest) -----
 * A channel is a mutex, two condition variables and a ring of the
 * items' words (their storage kind: a box's or a scalar's bits), with a
 * bound (0: none) and a close flag. A thread that must wait — `recv` on
 * an empty open channel, `send` on a full one — gives its place in the
 * pool up as a join does (pool_wait_begin), so workers blocked on an
 * empty channel never starve the task that fills it. sync.pat writes and reads the item between reserve and
 * commit, take and taken: the channel stays locked meanwhile. */

int64_t pat_chan_new(int64_t bound, int64_t kind) {
    if (bound < 0) pat_panic_msg("RuntimeError: Channel: the capacity must be at least 0");
    ChanData *ch = (ChanData *)calloc(1, sizeof(ChanData));
    if (!ch) pat_panic_msg("out of memory");
    EXT_MADE(EXT_CHAN, pat_chan_ext);
    pthread_mutex_init(&ch->m, NULL);
    pthread_cond_init(&ch->can_recv, NULL);
    pthread_cond_init(&ch->can_send, NULL);
    ch->bound = bound;
    ch->kind = (char)kind;
    return (int64_t)(intptr_t)ch;
}

/* wait on `cv` (ch->m held), the thread's place in the pool given up
 * meanwhile (pool_wait_begin) */
static void chan_wait(ChanData *ch, pthread_cond_t *cv) {
#ifdef PAT_ONE_THREAD
    if (gt_place) gt_place(1);
    pthread_cond_wait(cv, &ch->m);
    if (gt_place) gt_place(-1);
#else
    pthread_mutex_lock(&g_pool_mu);
    pool_wait_begin();
    pthread_mutex_unlock(&g_pool_mu);
    pthread_cond_wait(cv, &ch->m);
    pthread_mutex_lock(&g_pool_mu);
    pool_wait_end();
    pool_quiet_check();
    pthread_mutex_unlock(&g_pool_mu);
#endif
}

/* Where one thread runs everything, a send or a recv that has nothing to
 * wait for is a function of its own: asyncify makes one that may wait
 * slower throughout. */
#ifdef PAT_ONE_THREAD
#define MAY_WAIT __attribute__((noinline))
#else
#define MAY_WAIT
#endif

/* send: wait while full; the slot to write the item to (the channel
 * stays locked until pat_chan_commit). A closed channel panics. */
MAY_WAIT static int64_t chan_reserve(ChanData *ch) {
    pthread_mutex_lock(&ch->m);
    while (!ch->closed && ch->bound > 0 && ch->len >= ch->bound) chan_wait(ch, &ch->can_send);
    if (ch->closed) {
        pthread_mutex_unlock(&ch->m);
        pat_panic_msg("RuntimeError: send on a closed channel");
    }
    if (ch->len == ch->size) {
        int64_t size = ch->size ? ch->size * 2 : 8;
        int64_t *ring = (int64_t *)malloc((size_t)size * sizeof(int64_t));
        if (!ring) pat_panic_msg("out of memory");
        for (int64_t i = 0; i < ch->len; i++) ring[i] = ch->ring[(ch->head + i) % ch->size];
        free(ch->ring);
        ch->ring = ring;
        ch->size = size;
        ch->head = 0;
    }
    return (int64_t)(intptr_t)&ch->ring[(ch->head + ch->len) % ch->size];
}

int64_t pat_chan_reserve(int64_t c) {
    ChanData *ch = (ChanData *)(intptr_t)c;
#ifdef PAT_ONE_THREAD
    if (!ch->m.held && !ch->closed && (ch->bound <= 0 || ch->len < ch->bound) && ch->len < ch->size) {
        ch->m.held = 1;
        return (int64_t)(intptr_t)&ch->ring[(ch->head + ch->len) % ch->size];
    }
#endif
    return chan_reserve(ch);
}

void pat_chan_commit(int64_t c) {
    ChanData *ch = (ChanData *)(intptr_t)c;
    ch->len++;
    pthread_cond_broadcast(&ch->can_recv);
    pthread_mutex_unlock(&ch->m);
}

/* recv (block 1) / try_recv (block 0): the oldest item's slot to read
 * (the channel stays locked until pat_chan_taken), or 0 when there is
 * none to give: closed and drained, or empty for try_recv */
MAY_WAIT static int64_t chan_take(ChanData *ch, int64_t block) {
    pthread_mutex_lock(&ch->m);
    while (block && ch->len == 0 && !ch->closed) chan_wait(ch, &ch->can_recv);
    if (ch->len == 0) {
        pthread_mutex_unlock(&ch->m);
        return 0;
    }
    return (int64_t)(intptr_t)&ch->ring[ch->head];
}

int64_t pat_chan_take(int64_t c, int64_t block) {
    ChanData *ch = (ChanData *)(intptr_t)c;
#ifdef PAT_ONE_THREAD
    if (!ch->m.held && ch->len > 0) {
        ch->m.held = 1;
        return (int64_t)(intptr_t)&ch->ring[ch->head];
    }
#endif
    return chan_take(ch, block);
}

void pat_chan_taken(int64_t c) {
    ChanData *ch = (ChanData *)(intptr_t)c;
    ch->head = (ch->head + 1) % ch->size;
    ch->len--;
    pthread_cond_broadcast(&ch->can_send);
    pthread_mutex_unlock(&ch->m);
}

void pat_chan_close(int64_t c) {
    ChanData *ch = (ChanData *)(intptr_t)c;
    pthread_mutex_lock(&ch->m);
    ch->closed = 1;
    pthread_cond_broadcast(&ch->can_recv);
    pthread_cond_broadcast(&ch->can_send);
    pthread_mutex_unlock(&ch->m);
}

int64_t pat_chan_len(int64_t c) {
    ChanData *ch = (ChanData *)(intptr_t)c;
    pthread_mutex_lock(&ch->m);
    int64_t n = ch->len;
    pthread_mutex_unlock(&ch->m);
    return n;
}

/* the channel box's destruction: the items still queued are released */
static void chan_free(ChanData *ch) {
    if (ch->kind == 'b') {
        for (int64_t i = 0; i < ch->len; i++) pat_release((void *)(intptr_t)ch->ring[(ch->head + i) % ch->size]);
    }
    free(ch->ring);
    pthread_mutex_destroy(&ch->m);
    pthread_cond_destroy(&ch->can_recv);
    pthread_cond_destroy(&ch->can_send);
    free(ch);
}

/* spawn: the work (a trampoline + its arguments — a lifted `__spawnN`
 * function over the captured variables, or an async function) runs on
 * the pool; the trampoline's Result is the task's outcome */
void *pat_spawn_async(void *tramp, Slot *args, int64_t nargs, const char *site) {
    TaskData *t = task_submit(tramp, NULL, args, nargs);
    t->site = site;
    return box_task(t);
}

/* par_map: one pool task per element; the results are joined in
 * order — the first worker error (in element order) is par_map's Err,
 * a worker panic re-panics here */
void *pat_par_map(void *xs, void *f) {
    Obj *o = (Obj *)xs;
    if (o->tag != TAG_LIST) pat_panic_msg("TypeError: par_map() on non-list");
    Obj *fo = (Obj *)f;
    if (fo->tag != TAG_FUNCTION) pat_panic_msg("TypeError: par_map() expects a function");
    ClosureData *cd = (ClosureData *)fo->u.fn;
    ListData *ld = (ListData *)o->u.l;
    int64_t n = ld->len;
    TaskData **tasks = (TaskData **)malloc((size_t)(n > 0 ? n : 1) * sizeof(TaskData *));
    if (!tasks) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < n; i++) {
        int fresh;
        Slot one[1] = { slot_ptr(list_item_box(ld, i, &fresh)) };
        tasks[i] = task_submit(cd->tramp, cd->caps, one, 1);
        if (fresh) pat_release(one[0].p);
    }
    Obj *out = (Obj *)pat_list_new();
    void *failed = NULL;
    for (int64_t i = 0; i < n; i++) {
        void *r = pat_task_outcome(tasks[i]);
        task_unbox(tasks[i]);
        if (failed) {
            /* the remaining tasks are joined too (never detached) */
            pat_release(r);
            continue;
        }
        Obj *ro = (Obj *)r;
        if (ro->tag == TAG_ENUM) {
            EnumData *ed = (EnumData *)ro->u.e;
            if (ed->vid == VID_ERR) {
                failed = r;
                continue;
            }
        }
        list_take(out, pat_unwrap_or_pass(r));
        pat_release(r);
    }
    free(tasks);
    if (failed) {
        pat_release(out);
        return failed;
    }
    return pat_result_ok(out);
}

/* program end: drain every task, then report the failed detached ones
 * (spawn order) — a failure is never swallowed */
void pat_tasks_finish(void) {
    pthread_mutex_lock(&g_pool_mu);
    g_draining = 1;
    pthread_mutex_unlock(&g_pool_mu);
    for (TaskData *t = g_all_head; t; t = t->all_next) task_wait(t);
    console_put(CONSOLE_ERR, NULL, 0);
    for (TaskData *t = g_all_head; t; t = t->all_next) {
        if (t->joined) continue;
        if (t->panic) {
            static const char what[] = "detached task failed: panic: ";
            console_put(CONSOLE_ERR_MORE, what, sizeof what - 1);
            console_put(CONSOLE_ERR_MORE, t->panic, (int64_t)strlen(t->panic));
            console_put(CONSOLE_ERR_MORE, "\n", 1);
            continue;
        }
        Obj *ro = (Obj *)t->outcome;
        if (ro && ro->tag == TAG_ENUM) {
            EnumData *ed = (EnumData *)ro->u.e;
            if (ed->vid == VID_ERR) {
                pat_error_report("detached task failed: ", ed->npayload > 0 ? ed->payload[0].p : pat_box_none());
            }
        }
    }
}

#else /* __wasi__ */

/* set_threads(n): WASI runs spawned work inline, on its one thread */
void pat_set_threads(int64_t n) {
    if (n < 1) pat_panic_msg("RuntimeError: set_threads: the thread count must be at least 1");
}

/* yield_now(): WASI has no coroutines to give a turn to */
void pat_yield_now(void) {}

/* par_map: WASI calls f on each element in turn, on its one thread; as
 * on the pool, every element is computed and the first error in element
 * order is par_map's Err (a panic ends the program, as everywhere on
 * WASI) */
void *pat_par_map(void *xs, void *f) {
    Obj *o = (Obj *)xs;
    if (o->tag != TAG_LIST) pat_panic_msg("TypeError: par_map() on non-list");
    Obj *fo = (Obj *)f;
    if (fo->tag != TAG_FUNCTION) pat_panic_msg("TypeError: par_map() expects a function");
    ClosureData *cd = (ClosureData *)fo->u.fn;
    ListData *ld = (ListData *)o->u.l;
    int64_t n = ld->len;
    Obj *out = (Obj *)pat_list_new();
    void *failed = NULL;
    for (int64_t i = 0; i < n; i++) {
        int fresh;
        Slot one[1] = { slot_ptr(list_item_box(ld, i, &fresh)) };
        void *r = p_of(((PatTrampFn)cd->tramp)(cd->caps, one, 1));
        if (fresh) pat_release(one[0].p);
        if (failed) {
            pat_release(r);
            continue;
        }
        Obj *ro = (Obj *)r;
        if (ro->tag == TAG_ENUM && ((EnumData *)ro->u.e)->vid == VID_ERR) {
            failed = r;
            continue;
        }
        list_take(out, pat_unwrap_or_pass(r));
        pat_release(r);
    }
    if (failed) {
        pat_release(out);
        return failed;
    }
    return pat_result_ok(out);
}

/* call_closure_catching: WASI has no unwinding: a panic ends the
 * program, as everywhere else on WASI */
void *pat_call_closure_catching(void *f, Slot *args, int64_t nargs, char **msg) {
    *msg = NULL;
    return pat_call_closure(f, args, nargs);
}

#endif /* __wasi__ */

/* ----- what the value model asks of the kinds above (internal.h) -----
 * A part for each kind. With an operating system pat_ext_* are here;
 * without one freestanding/support.c has them, and a kind is known to them
 * once there is a box of it (pat_ext), so that a program is linked with the
 * kinds it uses. */

static void lock_drop(void *box) {
    Obj *o = (Obj *)box;
    int64_t *w = SYNC_W(o);
    if (o->tag == TAG_GUARD) {
        GuardData *gd = (GuardData *)(intptr_t)w[4];
        guard_release(gd);
        free(gd);
        pat_release((void *)(intptr_t)w[3]);
        return;
    }
    if (w[4] == 'b') pat_release((void *)(intptr_t)w[3]);
    LockData *ld = (LockData *)(intptr_t)w[5];
    if (o->tag == TAG_MUTEX) pthread_mutex_destroy(&ld->m);
    else pthread_rwlock_destroy(&ld->rw);
    free(ld);
}

/* a lock's value; a guard's, its lock's value */
static void lock_display(void *box, Out *to) {
    Obj *x = (Obj *)box;
    void *holder = x->tag == TAG_GUARD ? (void *)(intptr_t)SYNC_W(x)[3] : box;
    int fresh;
    void *v = sync_value_box(holder, &fresh);
    if (x->tag != TAG_GUARD) out_str(to, x->tag == TAG_MUTEX ? "Mutex(" : "RwLock(");
    display_to_stream(v, to);
    if (x->tag != TAG_GUARD) out_str(to, ")");
    if (fresh) pat_release(v);
}

#ifdef PAT_CONTEXTS
static void chan_drop(void *box) {
    int64_t c = ((Obj *)box)->u.i;
    if (c) chan_free((ChanData *)(intptr_t)c);
}

static void chan_display(void *box, Out *to) { out_fmt(to, "Channel(%lld)", (long long)pat_chan_len(((Obj *)box)->u.i)); }

static void *task_method(void *box, const char *name, Slot *args) {
    (void)args;
    if (strcmp(name, "join") == 0) return pat_task_join(box);
    if (strcmp(name, "detach") == 0) {
        pat_task_detach(box);
        return pat_result_ok(pat_box_none());
    }
    return NULL;
}
#endif

#ifdef PAT_FREESTANDING

static void *no_method(void *box, const char *name, Slot *args) { return (void)box, (void)name, (void)args, NULL; }
static int no_iterator(void *box) { return (void)box, 0; }
static void *no_next(void *box) { return (void)box, NULL; }
static void task_drop(void *box) { task_unbox((TaskData *)((Obj *)box)->u.t); }
static void task_display(void *box, Out *to) { (void)box, out_str(to, "<task>"); }

const PatExt pat_lock_ext = { lock_drop, lock_display, no_method, no_iterator, no_next };
const PatExt pat_chan_ext = { chan_drop, chan_display, no_method, no_iterator, no_next };
const PatExt pat_task_ext = { task_drop, task_display, task_method, no_iterator, no_next };

#else

/* what a box holds, let go on the thread that released it last (core.c,
 * destroy: the count is pinned meanwhile, and the box freed after).
 * task_unbox and pat_future_free are calls: their panic text's buffer
 * stays out of a guard's drop */
void pat_ext_drop(void *box) {
    Obj *o = (Obj *)box;
    switch (o->tag) {
#ifdef PAT_CONTEXTS
    case TAG_TASK: task_unbox((TaskData *)o->u.t); break;
    case TAG_FUTURE: pat_future_free((FutureData *)o->u.fu); break;
    case TAG_GEN: pat_gen_free(o->u.gen); break;
    case TAG_CHAN: chan_drop(box); break;
#endif
    case TAG_ARC:
        if (SYNC_W(o)[4] == 'b') pat_release((void *)(intptr_t)SYNC_W(o)[3]);
        break;
    case TAG_MUTEX:
    case TAG_RWLOCK:
    case TAG_GUARD: lock_drop(box); break;
    }
}

void pat_ext_display(void *box, Out *to) {
    Obj *x = (Obj *)box;
    switch (x->tag) {
#ifdef PAT_CONTEXTS
    case TAG_CHAN: chan_display(box, to); break;
#endif
    case TAG_TASK: out_str(to, "<task>"); break;
    case TAG_FUTURE: out_str(to, "<future>"); break;
    case TAG_GEN: out_str(to, "<generator>"); break;
    case TAG_ATOMIC: out_fmt(to, "Atomic(%lld)", (long long)pat_atomic_load((int64_t)(intptr_t)&x->u.i)); break;
    case TAG_ARC: arc_display(box, to); break;
    case TAG_GUARD:
    case TAG_MUTEX:
    case TAG_RWLOCK: lock_display(box, to); break;
    }
}

void *pat_ext_method(void *box, const char *name, Slot *args) {
#ifdef PAT_CONTEXTS
    switch (((Obj *)box)->tag) {
    case TAG_GEN: return pat_gen_method(box, name, args);
    case TAG_TASK: return task_method(box, name, args);
    case TAG_FUTURE: return pat_future_method(box, name, args);
    }
#endif
    return NULL;
}

int pat_ext_is_iterator(void *box) {
#ifdef PAT_CONTEXTS
    return ((Obj *)box)->tag == TAG_GEN;
#else
    return 0;
#endif
}

void *pat_ext_next(void *box) {
#ifdef PAT_CONTEXTS
    return pat_gen_next(box);
#else
    return NULL;
#endif
}

#endif
