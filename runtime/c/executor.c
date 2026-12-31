/* pat runtime: futures and the event loop they run on (`async def`,
 * `await`, `block_on`, `gather`, `sleep`, `spawn_local`), and std.future's
 * Event. */
#include "tasks.h"

#ifdef PAT_CONTEXTS

PAT_TLS Exec *t_exec = NULL;

void *pat_future_new(void *tramp, Slot *args, int64_t nargs) {
    EXT_MADE(EXT_FUTURE, pat_future_ext);
    Obj *o = box(TAG_FUTURE);
    FutureData *fd = (FutureData *)malloc(sizeof(FutureData));
    if (!fd) pat_panic_msg("out of memory");
    fd->tramp = tramp;
    fd->nargs = nargs;
    fd->args = (Slot *)malloc((size_t)(nargs > 0 ? nargs : 1) * sizeof(Slot));
    if (!fd->args) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < nargs; i++) fd->args[i] = slot_ptr(pat_retain(args[i].p));
    o->u.fu = fd;
    return o;
}

/* drive a future: call the async function's trampoline (async functions
 * are always Result-returning) — inline, on the current stack */
void *pat_future_drive(void *fut) {
    Obj *o = (Obj *)fut;
    if (o->tag != TAG_FUTURE) pat_panic_msg("TypeError: cannot drive non-future");
    FutureData *fd = (FutureData *)o->u.fu;
    PatTrampFn tramp = (PatTrampFn)fd->tramp;
    return p_of(tramp(NULL, fd->args, fd->nargs));
}

/* ----- the async executor: stackful coroutines over an event loop -----
 * `block_on(fut)` runs `fut` as the root coroutine of an executor (one
 * per thread) and loops: run the ready coroutines in FIFO order; when
 * none is ready, wait (poll, or gt_wait where one thread runs everything)
 * for the earliest timer or a watched socket and wake the coroutines it
 * concerns (expired timers first, by deadline then registration; then
 * sockets in registration order).
 * `await` runs a future inline, on the current coroutine's stack; only
 * `gather` starts coroutines (one per future, run concurrently), and
 * only the leaf operations (sleep, socket reads/writes/accepts,
 * connects) suspend: they register what they wait for and switch back
 * to the scheduler. Each coroutine has its own stack (context.h), given
 * back when it finishes. */

typedef struct Waiter {
    Coro *coro;
    int64_t seq;
    double deadline;       /* a timer: the monotonic time it fires at */
    int fd, events;        /* a socket wait: the fd and POLLIN/POLLOUT */
    int fd2;               /* a second fd that wakes it when readable (-1: none) */
#ifdef PAT_ONE_THREAD
    TaskData *task;        /* a pool task's end */
#endif
    int paired;            /* one of a socket wait and a timer of one coroutine
                            * (aio_wait_fd_for): the first to fire wakes it,
                            * the other goes */
    struct Waiter *next;
} Waiter;

struct Exec {
    Coro *current;         /* the running coroutine (NULL: the scheduler) */
    void *sched_sp;        /* the scheduler's saved stack pointer */
    PatFrame *frames;      /* the scheduler's panic frames, while a coroutine runs */
    Coro *rq_head, *rq_tail;
    Waiter *timers;        /* sorted by (deadline, seq) */
    Waiter *fds;           /* in registration order */
#ifdef PAT_ONE_THREAD
    Waiter *joins;         /* the tasks its coroutines wait for, in registration order */
#endif
    int64_t seq;
    uint64_t id;           /* unique among the executors (std.future's Event) */
    Exec *outer;           /* the executor this one's block_on was called in */
};

void *pat_await(void *v);

#ifdef PAT_ONE_THREAD
double pat_mono_now(void) { return (double)gt_now() / 1e9; }

/* a time of pat_mono_now as one of gt_now, not before it (a microsecond is
 * more than a double's step there); -1 is none */
static int64_t gt_time(double at) { return at < 9e9 ? (int64_t)(at * 1e9) + 1000 : -1; }
#else
double pat_mono_now(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec + (double)ts.tv_nsec / 1e9;
}
#endif

static void coro_main(void *a);

static Coro *coro_new(void *fut) {
    Coro *c = (Coro *)calloc(1, sizeof(Coro));
    if (!c) pat_panic_msg("out of memory");
    c->stack_size = CORO_STACK_SIZE;
    c->stack = pat_stack_take();
    c->fut = pat_retain(fut);
    c->sp = pat_context_on(c->stack, CORO_STACK_SIZE, coro_main, c);
    return c;
}

static void coro_free(Coro *c) {
    if (c->stack) pat_stack_give(c->stack);
    if (c->result) pat_release(c->result);
    pat_release(c->fut);
    free(c);
}

static void exec_ready(Exec *ex, Coro *c) {
    c->next = NULL;
    if (ex->rq_tail) ex->rq_tail->next = c;
    else ex->rq_head = c;
    ex->rq_tail = c;
}

/* switch from the scheduler to a coroutine, until it suspends or ends */
static void exec_run(Exec *ex, Coro *c) {
    ex->current = c;
    ex->frames = t_frames;
    t_frames = c->frames;
#if defined(__SANITIZE_ADDRESS__)
    void *fake = NULL;
    __sanitizer_start_switch_fiber(&fake, (char *)c->stack, c->stack_size);
#endif
    pat_coro_switch(&ex->sched_sp, c->sp);
#if defined(__SANITIZE_ADDRESS__)
    __sanitizer_finish_switch_fiber(fake, NULL, NULL);
#endif
    t_frames = ex->frames;
    ex->current = NULL;
}

/* suspend the current coroutine: back to the scheduler (it resumes when
 * what it registered wakes it) */
static void coro_suspend(void) {
    Exec *ex = t_exec;
    Coro *c = ex->current;
    c->frames = t_frames;
    t_frames = ex->frames;
#if defined(__SANITIZE_ADDRESS__)
    __sanitizer_start_switch_fiber(&c->fake_stack, NULL, 0);
#endif
    pat_coro_switch(&c->sp, ex->sched_sp);
#if defined(__SANITIZE_ADDRESS__)
    __sanitizer_finish_switch_fiber(c->fake_stack, NULL, NULL);
#endif
}

/* a spawn_local future that failed with nobody to await it: reported on
 * stderr, as a failed detached task is at the program's end */
static void local_report(Coro *c) {
    Obj *ro = (Obj *)c->result;
    if (c->awaited || !ro || ro->tag != TAG_ENUM) return;
    EnumData *ed = (EnumData *)ro->u.e;
    if (ed->vid != VID_ERR) return;
    console_put(CONSOLE_ERR, NULL, 0);
    pat_error_report("detached future failed: ", ed->npayload > 0 ? ed->payload[0].p : pat_box_none());
}

/* a coroutine's body: drive its future (or wait for a task), then hand
 * the result over and leave for good */
static void coro_main(void *a) {
    Coro *c = (Coro *)a;
#if defined(__SANITIZE_ADDRESS__)
    __sanitizer_finish_switch_fiber(NULL, NULL, NULL);
#endif
    c->result = pat_await(c->fut);
    c->done = 1;
    if (c->local && !c->handle_alive) local_report(c);
    Exec *ex = t_exec;
    if (c->parent && --c->parent->pending == 0) exec_ready(ex, c->parent);
    c->frames = t_frames;
    t_frames = ex->frames;
#if defined(__SANITIZE_ADDRESS__)
    __sanitizer_start_switch_fiber(NULL, NULL, 0);
#endif
    pat_coro_switch(&c->sp, ex->sched_sp);
}

static Waiter *exec_add_timer(Exec *ex, Coro *c, double deadline) {
    Waiter *w = (Waiter *)calloc(1, sizeof(Waiter));
    if (!w) pat_panic_msg("out of memory");
    w->coro = c;
    w->deadline = deadline;
    w->seq = ex->seq++;
    w->fd = -1;
    Waiter **at = &ex->timers;
    while (*at && ((*at)->deadline < deadline || ((*at)->deadline == deadline && (*at)->seq < w->seq))) at = &(*at)->next;
    w->next = *at;
    *at = w;
    return w;
}

static Waiter *exec_add_fd(Exec *ex, Coro *c, int fd, int events, int fd2) {
    Waiter *w = (Waiter *)calloc(1, sizeof(Waiter));
    if (!w) pat_panic_msg("out of memory");
    w->coro = c;
    w->fd = fd;
    w->events = events;
    w->fd2 = fd2;
    w->seq = ex->seq++;
    Waiter **at = &ex->fds;
    while (*at) at = &(*at)->next;
    *at = w;
    return w;
}

#ifdef PAT_ONE_THREAD
static void exec_add_join(Exec *ex, Coro *c, TaskData *t) {
    Waiter *w = (Waiter *)calloc(1, sizeof(Waiter));
    if (!w) pat_panic_msg("out of memory");
    w->coro = c;
    w->task = t;
    Waiter **at = &ex->joins;
    while (*at) at = &(*at)->next;
    *at = w;
}

/* the coroutines whose task has ended can run */
static void exec_joins(Exec *ex) {
    Waiter **at = &ex->joins;
    while (*at) {
        Waiter *w = *at;
        if (pat_task_done(w->task)) {
            *at = w->next;
            exec_ready(ex, w->coro);
            free(w);
        } else {
            at = &w->next;
        }
    }
}

/* the sockets as gt_wait has them */
typedef GtThing Watched;
#define WATCH(w, number, events) ((w).which = (number), (w).kind = (events) == EXEC_READ ? GT_READ : GT_WRITE)
#define IS_THERE(w) ((w).there != 0)
#else
typedef struct pollfd Watched;
#define WATCH(w, number, want) ((w).fd = (number), (w).events = (short)(want))
#define IS_THERE(w) ((w).revents != 0)
#endif
#ifdef PAT_FREESTANDING
#define EXEC_READ 1
#define EXEC_WRITE 2
#else
#define EXEC_READ POLLIN
#endif

/* wait for the earliest timer or a watched socket, then wake: expired
 * timers (in order), then ready sockets (in registration order) */
static void exec_wait(Exec *ex) {
#ifdef PAT_ONE_THREAD
    /* (a task may have ended while this thread waited elsewhere) */
    exec_joins(ex);
    if (ex->rq_head) return;
    if (!ex->timers && !ex->fds && !ex->joins) pat_panic_msg("deadlock: every future is waiting and nothing can wake one");
#else
    if (!ex->timers && !ex->fds) pat_panic_msg("deadlock: every future is waiting and nothing can wake one");
#endif
    int nfds = 0;
    for (Waiter *w = ex->fds; w; w = w->next) nfds += w->fd2 >= 0 ? 2 : 1;
    Watched *watched = (Watched *)calloc((size_t)(nfds > 0 ? nfds : 1), sizeof(Watched));
    if (!watched) pat_panic_msg("out of memory");
    int i = 0;
    for (Waiter *w = ex->fds; w; w = w->next) {
        WATCH(watched[i], w->fd, w->events);
        i++;
        if (w->fd2 >= 0) {
            WATCH(watched[i], w->fd2, EXEC_READ);
            i++;
        }
    }
#ifdef PAT_ONE_THREAD
    /* the pool's green threads run while this one waits, and a task's end
     * wakes it when a coroutine waits for one */
    if (gt_place) gt_place(1);
    int64_t r = gt_wait(ex->joins ? pat_task_ends : NULL, watched, nfds, ex->timers ? gt_time(ex->timers->deadline) : -1);
    if (gt_place) gt_place(-1);
    exec_joins(ex);
#else
    int timeout = -1;
    if (ex->timers) {
        double ms = (ex->timers->deadline - pat_mono_now()) * 1000.0;
        timeout = ms <= 0 ? 0 : (int)ms + 1;
    }
    int r = poll(watched, (nfds_t)nfds, timeout);
    if (r < 0 && errno != EINTR) pat_panic_msg("poll failed");
#endif
    double now = ex->timers ? pat_mono_now() : 0;
    while (ex->timers && ex->timers->deadline <= now) {
        Waiter *w = ex->timers;
        ex->timers = w->next;
        /* a paired timer: its socket wait is cancelled (the poll's
         * results still line up with the list: it is freed below) */
        if (w->paired)
            for (Waiter *f = ex->fds; f; f = f->next)
                if (f->coro == w->coro && f->paired) f->coro = NULL;
        exec_ready(ex, w->coro);
        free(w);
    }
    Waiter **at = &ex->fds;
    i = 0;
    while (*at) {
        Waiter *w = *at;
        int n = w->fd2 >= 0 ? 2 : 1;
        if (!w->coro) {
            *at = w->next;
            free(w);
        } else if (r > 0 && (IS_THERE(watched[i]) || (n == 2 && IS_THERE(watched[i + 1])))) {
            *at = w->next;
            /* a paired socket wait: its timer goes */
            if (w->paired) {
                Waiter **t = &ex->timers;
                while (*t) {
                    if ((*t)->coro == w->coro && (*t)->paired) {
                        Waiter *gone = *t;
                        *t = gone->next;
                        free(gone);
                    } else {
                        t = &(*t)->next;
                    }
                }
            }
            exec_ready(ex, w->coro);
            free(w);
        } else {
            at = &w->next;
        }
        i += n;
    }
    free(watched);
}

/* the event loop of a root future: run until it is done */
static uint64_t g_exec_ids = 0;

static void *exec_block_on(void *fut) {
    Exec ex;
    memset(&ex, 0, sizeof ex);
    Exec *saved = t_exec;
    ex.id = __atomic_add_fetch(&g_exec_ids, 1, __ATOMIC_RELAXED);
    ex.outer = saved;
    t_exec = &ex;
    Coro *root = coro_new(fut);
    exec_ready(&ex, root);
    while (!root->done) {
        if (ex.rq_head) {
            Coro *c = ex.rq_head;
            ex.rq_head = c->next;
            if (!ex.rq_head) ex.rq_tail = NULL;
            exec_run(&ex, c);
            /* a spawn_local coroutine nobody holds is freed once it ends */
            if (c->done && c->local && !c->handle_alive) coro_free(c);
#ifdef PAT_ONE_THREAD
            gt_turn();
#endif
        } else {
            exec_wait(&ex);
        }
    }
    void *result = root->result;
    root->result = NULL;
    coro_free(root);
    t_exec = saved;
    return result;
}

/* ----- std.future's Event (runtime/std/future.pat has the rest) -----
 * A flag and the coroutines waiting for it, each with its executor's id.
 * `set` wakes the waiters of the running executor; a waiter of an
 * executor that ended is let go (it never runs again); one of an outer
 * executor (a block_on called from a future) panics: that loop is not
 * running. An Event is not Send (its handle is a pointer): another
 * thread cannot reach it. */
typedef struct EvWaiter {
    Coro *coro;
    uint64_t exec_id;
    struct EvWaiter *next;
} EvWaiter;

typedef struct EventData {
    int set;
    EvWaiter *waiters;     /* in registration order */
} EventData;

void *pat_future_event_new(void) {
    EventData *e = (EventData *)calloc(1, sizeof(EventData));
    if (!e) pat_panic_msg("out of memory");
    return e;
}

void pat_future_event_free(void *ev) {
    EventData *e = (EventData *)ev;
    while (e->waiters) {
        EvWaiter *w = e->waiters;
        e->waiters = w->next;
        free(w);
    }
    free(e);
}

/* is an executor running on this thread (the current one or an outer)? */
static Exec *exec_live(uint64_t id) {
    for (Exec *x = t_exec; x; x = x->outer)
        if (x->id == id) return x;
    return NULL;
}

void pat_future_event_set(void *ev) {
    EventData *e = (EventData *)ev;
    Exec *ex = t_exec;
    for (EvWaiter *w = e->waiters; w; w = w->next) {
        Exec *x = exec_live(w->exec_id);
        if (x && x != ex)
            pat_panic_msg("RuntimeError: Event.set(): a future of an outer event loop waits on it (set it from that loop)");
    }
    e->set = 1;
    EvWaiter *w = e->waiters;
    e->waiters = NULL;
    while (w) {
        EvWaiter *next = w->next;
        if (ex && w->exec_id == ex->id) exec_ready(ex, w->coro);
        free(w);
        w = next;
    }
}

void pat_future_event_clear(void *ev) { ((EventData *)ev)->set = 0; }

int64_t pat_future_event_is_set(void *ev) { return ((EventData *)ev)->set; }

/* the body of `await event.wait()`: at once when it is set, else the
 * running coroutine waits until `set` wakes it */
void pat_future_event_wait(void *ev) {
    EventData *e = (EventData *)ev;
    if (e->set) return;
    Exec *ex = t_exec;
    if (!ex || !ex->current) pat_panic_msg("RuntimeError: deadlock: Event.wait() outside an event loop, and nothing can set the event");
    EvWaiter *w = (EvWaiter *)calloc(1, sizeof(EvWaiter));
    if (!w) pat_panic_msg("out of memory");
    w->coro = ex->current;
    w->exec_id = ex->id;
    EvWaiter **at = &e->waiters;
    while (*at) at = &(*at)->next;
    *at = w;
    coro_suspend();
}

/* yield_now(): the current coroutine to the back of the ready queue,
 * the others run first (std.future); outside an executor, nothing */
void pat_yield_now(void) {
    Exec *ex = t_exec;
#ifdef PAT_ONE_THREAD
    /* the pool's threads too: this one may wait for what a task does */
    if (gt_place) {
        gt_place(1);
        gt_yield();
        gt_place(-1);
    }
#endif
    if (!ex || !ex->current || !ex->rq_head) return;
#if defined(__SANITIZE_ADDRESS__)
    exec_ready(ex, ex->current);
    coro_suspend();
#else
    /* straight to the next ready coroutine, not through the scheduler:
     * one switch instead of two (the scheduler's loop takes the queue as
     * it finds it when a coroutine suspends or ends) */
    Coro *c = ex->current;
    Coro *n = ex->rq_head;
    ex->rq_head = n->next;
    if (!ex->rq_head) ex->rq_tail = NULL;
    exec_ready(ex, c);
    ex->current = n;
    c->frames = t_frames;
    t_frames = n->frames;
    pat_coro_switch(&c->sp, n->sp);
    t_frames = c->frames;
    ex->current = c;
#endif
}

#ifndef PAT_FREESTANDING
/* a leaf operation waits for a socket, or for fd2 to be readable when
 * it is not -1 (outside an executor: blocks on them) */
void aio_wait_fd2(int fd, int events, int fd2) {
    Exec *ex = t_exec;
    if (ex && ex->current) {
        exec_add_fd(ex, ex->current, fd, events, fd2);
        coro_suspend();
    } else {
        struct pollfd p[2] = { { fd, (short)events, 0 }, { fd2, POLLIN, 0 } };
        poll(p, fd2 >= 0 ? 2 : 1, -1);
    }
}

void aio_wait_fd(int fd, int events) { aio_wait_fd2(fd, events, -1); }

#ifdef PAT_POSIX
/* wait until a socket is ready or `seconds` have passed (no limit when
 * negative): 1 when it is ready, 0 when the time ran out. In an
 * executor, the coroutine waits on both (paired waiters: the first to
 * fire wakes it and removes the other); outside one, poll. */
int aio_wait_fd_for(int fd, int events, double seconds) {
    if (seconds < 0) {
        aio_wait_fd(fd, events);
        return 1;
    }
    double deadline = pat_mono_now() + seconds;
    Exec *ex = t_exec;
    for (;;) {
        struct pollfd p = { fd, (short)events, 0 };
        double left = deadline - pat_mono_now();
        if (!(ex && ex->current)) {
            int ms = left <= 0 ? 0 : (int)(left * 1000.0) + 1;
            int r = poll(&p, 1, ms);
            if (r > 0) return 1;
            if (r < 0 && errno == EINTR) continue;
            return 0;
        }
        if (poll(&p, 1, 0) > 0) return 1;
        if (left <= 0) return 0;
        exec_add_fd(ex, ex->current, fd, events, -1)->paired = 1;
        exec_add_timer(ex, ex->current, deadline)->paired = 1;
        coro_suspend();
    }
}
#endif
#else
/* The same for what the system knows by a number (freestanding/net.c): until
 * it can be read (`write` 0) or written (1), or until `deadline`, a time of
 * pat_mono_now (negative: none). The caller sees which it was. */
void aio_wait_number(int64_t number, int write, double deadline) {
    Exec *ex = t_exec;
    if (ex && ex->current) {
        Waiter *w = exec_add_fd(ex, ex->current, (int)number, write ? EXEC_WRITE : EXEC_READ, -1);
        if (deadline >= 0) {
            w->paired = 1;
            exec_add_timer(ex, ex->current, deadline)->paired = 1;
        }
        coro_suspend();
        return;
    }
    GtThing it = { write ? GT_WRITE : GT_READ, number, 0 };
    if (gt_place) gt_place(1);
    gt_wait(NULL, &it, 1, deadline < 0 ? -1 : gt_time(deadline));
    if (gt_place) gt_place(-1);
}
#endif /* PAT_FREESTANDING */

/* wait for a pool task without blocking the event loop: check it every
 * millisecond, or be woken by its end where one thread runs everything
 * (outside an executor: join it) */
static void *aio_task_outcome(TaskData *t) {
    Exec *ex = t_exec;
    if (ex && ex->current) {
        while (!pat_task_done(t)) {
#ifdef PAT_ONE_THREAD
            exec_add_join(ex, ex->current, t);
#else
            exec_add_timer(ex, ex->current, pat_mono_now() + 0.001);
#endif
            coro_suspend();
        }
    }
    return pat_task_outcome(t);
}

/* await/block_on: a Task yields its outcome (waiting for it); a Future
 * is driven — inline inside an executor, as the root of a new one
 * otherwise */
void *pat_await(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_TASK) return aio_task_outcome((TaskData *)o->u.t);
    if (o->tag == TAG_FUTURE) {
        if (t_exec && t_exec->current) return pat_future_drive(v);
        return exec_block_on(v);
    }
    char buf[256];
    out_into(buf, sizeof buf, "TypeError: cannot await %s", pat_type_name(v));
    pat_panic_msg(buf);
    return NULL;
}

void *pat_block_on(void *v) { return pat_await(v); }

/* sleep(seconds) -> Future[none]: suspend the coroutine until then */
static void *sleep_tramp_body(Slot *caps, Slot *args, int64_t nargs);
static Word sleep_tramp(Slot *caps, Slot *args, int64_t nargs) { return w_of(sleep_tramp_body(caps, args, nargs)); }
static void *sleep_tramp_body(Slot *caps, Slot *args, int64_t nargs) {
    (void)caps;
    (void)nargs;
    Obj *a = (Obj *)args[0].p;
    double secs = a->tag == TAG_FLOAT ? a->u.f : (double)a->u.i;
    Exec *ex = t_exec;
    if (secs > 0 && ex && ex->current) {
        exec_add_timer(ex, ex->current, pat_mono_now() + secs);
        coro_suspend();
    } else if (secs > 0) {
#ifdef PAT_ONE_THREAD
        if (gt_place) gt_place(1);
        gt_wait(NULL, NULL, 0, gt_time(pat_mono_now() + secs));
        if (gt_place) gt_place(-1);
#else
        struct timespec ts = { (time_t)secs, (long)((secs - (double)(time_t)secs) * 1e9) };
        nanosleep(&ts, NULL);
#endif
    }
    return pat_result_ok(pat_box_none());
}

void *pat_sleep(void *secs) {
    Slot args[1] = { slot_ptr(secs) };
    return pat_future_new((void *)sleep_tramp, args, 1);
}

/* gather(futures) -> Future[list[T]]: one coroutine per future, run
 * concurrently; the results in the futures' order, or the first error
 * (in that order) once all are done */
static void *gather_tramp_body(Slot *caps, Slot *args, int64_t nargs);
static Word gather_tramp(Slot *caps, Slot *args, int64_t nargs) { return w_of(gather_tramp_body(caps, args, nargs)); }
static void *gather_tramp_body(Slot *caps, Slot *args, int64_t nargs) {
    (void)caps;
    (void)nargs;
    ListData *ld = (ListData *)((Obj *)args[0].p)->u.l;
    int64_t n = ld->len;
    Exec *ex = t_exec;
    Coro **kids = (Coro **)calloc((size_t)(n > 0 ? n : 1), sizeof(Coro *));
    if (!kids) pat_panic_msg("out of memory");
    if (ex && ex->current) {
        Coro *self = ex->current;
        self->pending = (int)n;
        for (int64_t i = 0; i < n; i++) {
            kids[i] = coro_new(ld->items[i].p);
            kids[i]->parent = self;
            exec_ready(ex, kids[i]);
        }
        if (n > 0) coro_suspend();
    }
    void *out = pat_list_new();
    void *err = NULL;
    for (int64_t i = 0; i < n; i++) {
        void *r = kids[i] ? kids[i]->result : pat_await(ld->items[i].p);
        if (kids[i]) {
            kids[i]->result = NULL; /* handed over: r */
            coro_free(kids[i]);
        }
        EnumData *ed = (EnumData *)((Obj *)r)->u.e;
        if (ed->vid == VID_OK) {
            pat_list_append(out, ed->payload[0].p);
            pat_release(r);
        } else if (!err) {
            err = r;
        } else {
            pat_release(r);
        }
    }
    free(kids);
    if (err) {
        pat_release(out);
        return err;
    }
    return pat_result_ok(out);
}

void *pat_gather(void *futures) {
    Slot args[1] = { slot_ptr(futures) };
    return pat_future_new((void *)gather_tramp, args, 1);
}

/* spawn_local(fut) -> Future[T]: `fut` starts now as a coroutine of the
 * running event loop, beside the caller (asyncio's create_task); the
 * returned handle, awaited, waits for it and gives its result. Outside
 * an event loop `fut` runs to its end at once. The handle holds the
 * coroutine (its address, in an int box): its drop lets the coroutine
 * free itself once it ends (local_report: a failure nobody awaited). */
static void *local_tramp_body(Slot *caps, Slot *args, int64_t nargs);
static Word local_tramp(Slot *caps, Slot *args, int64_t nargs) { return w_of(local_tramp_body(caps, args, nargs)); }
static void *local_tramp_body(Slot *caps, Slot *args, int64_t nargs) {
    (void)caps;
    (void)nargs;
    Coro *c = (Coro *)(intptr_t)((Obj *)args[0].p)->u.i;
    if (!c->done) {
        Exec *ex = t_exec;
        if (!ex || !ex->current) pat_panic_msg("RuntimeError: a spawn_local future awaited outside its event loop");
        c->parent = ex->current;
        ex->current->pending = 1;
        coro_suspend();
    }
    c->awaited = 1;
    return pat_retain(c->result);
}

void *pat_spawn_local(void *fut, const char *site) {
    Exec *ex = t_exec;
    Coro *c;
    if (ex && ex->current) {
        c = coro_new(fut);
        c->local = 1;
        c->handle_alive = 1;
        c->site = site;
        exec_ready(ex, c);
    } else {
        c = (Coro *)calloc(1, sizeof(Coro));
        if (!c) pat_panic_msg("out of memory");
        c->fut = pat_retain(fut);
        c->local = 1;
        c->handle_alive = 1;
        c->site = site;
        c->result = pat_await(fut);
        c->done = 1;
    }
    void *addr = pat_box_int((int64_t)(intptr_t)c);
    Slot args[1] = { slot_ptr(addr) };
    void *h = pat_future_new((void *)local_tramp, args, 1);
    pat_release(addr);
    return h;
}

/* a future's drop: a spawn_local handle lets go of its coroutine (freed
 * now when it ended, else by the scheduler when it ends). Whether it was
 * one. */
__attribute__((noinline)) static int future_local_drop(FutureData *fd) {
    if (fd->tramp != (void *)local_tramp) return 0;
    Coro *c = (Coro *)(intptr_t)((Obj *)fd->args[0].p)->u.i;
    /* a handle neither awaited nor detached, let go on a normal path:
     * the future runs on, then the program panics (as a task's) */
    int dropped = !c->awaited && !c->detached && !t_in_panic_walk && !t_unwinding;
    const char *site = c->site;
    c->handle_alive = 0;
    if (c->done) {
        local_report(c);
        coro_free(c);
    }
    if (dropped) {
        char msg[512];
        out_into(msg, sizeof msg, "RuntimeError: the future started by spawn_local at %s was dropped without await or detach()", site ? site : "?");
        pat_panic_msg(msg);
    }
    return 1;
}

__attribute__((noinline)) void pat_future_free(FutureData *fd) {
    future_local_drop(fd);
    for (int64_t i = 0; i < fd->nargs; i++) pat_release(fd->args[i].p);
    free(fd->args);
    free(fd);
}

/* detach() on a future: a spawn_local handle ends without waiting, its
 * future runs on (a failure is reported when it ends); a future not
 * started is let go as it is (it never runs) */
void pat_future_detach(void *fut) {
    Obj *o = (Obj *)fut;
    if (o->tag != TAG_FUTURE) pat_panic_msg("TypeError: detach() on non-future");
    FutureData *fd = (FutureData *)o->u.fu;
    if (fd->tramp != (void *)local_tramp) return;
    ((Coro *)(intptr_t)((Obj *)fd->args[0].p)->u.i)->detached = 1;
}

/* the methods of a future's box (pool.c, pat_ext_method) */
void *pat_future_method(void *fut, const char *name, Slot *args) {
    (void)args;
    if (strcmp(name, "detach") != 0) return NULL;
    pat_future_detach(fut);
    return pat_result_ok(pat_box_none());
}

#ifdef PAT_FREESTANDING
static void future_drop(void *box) { pat_future_free((FutureData *)((Obj *)box)->u.fu); }
static void future_display(void *box, Out *to) { (void)box, out_str(to, "<future>"); }
static int no_iterator(void *box) { return (void)box, 0; }
static void *no_next(void *box) { return (void)box, NULL; }
const PatExt pat_future_ext = { future_drop, future_display, pat_future_method, no_iterator, no_next };
#endif

#endif /* PAT_CONTEXTS */
