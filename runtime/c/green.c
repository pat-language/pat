/* pat runtime: green threads.
 * The pool's threads, on the one thread: one runs until it waits (a
 * condition, a held mutex), then the next ready one runs. Nothing
 * preempts, so a mutex is a flag, waited for by letting the others
 * run. Everyone waiting with nobody ready is a deadlock, reported. */
#include "tasks.h"

#ifdef PAT_ONE_THREAD

GThread *gt_cur;
GThread *gt_ready_head;
static GThread *gt_ready_tail;

static void gt_ready(GThread *g) {
    g->next = NULL;
    if (gt_ready_tail) gt_ready_tail->next = g;
    else gt_ready_head = g;
    gt_ready_tail = g;
}

/* the running green thread stops (it is queued somewhere, or waits):
 * the next ready one runs, its thread-locals swapped in */
static void gt_switch_out(void) {
    GThread *n = gt_ready_head;
    if (!n) pat_panic_msg("deadlock: every task is waiting and nothing can wake one");
    gt_ready_head = n->next;
    if (!gt_ready_head) gt_ready_tail = NULL;
    GThread *me = gt_cur;
    if (n == me) return;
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
    t_held = (GuardData **)n->held;
    t_nheld = n->nheld;
    t_capheld = n->capheld;
    t_exec = (Exec *)n->exec;
    t_panic_msg = n->panic_msg;
    t_frames = (PatFrame *)n->frames;
    t_frames_floor = (PatFrame *)n->floor;
    gt_cur = n;
    pat_coro_switch(&me->sp, n->sp);
}

void gt_yield(void) {
    gt_ready(gt_cur);
    gt_switch_out();
}

static void gt_entry(void *a) {
    GThread *g = (GThread *)a;
    g->fn(g->arg);
    /* ended: never runs again */
    gt_switch_out();
}

int gt_create(pthread_t *th, const pthread_attr_t *attr, void *(*fn)(void *), void *arg) {
    (void)attr;
    GThread *g = (GThread *)calloc(1, sizeof(GThread));
    if (!g) return ENOMEM;
    g->fn = fn;
    g->arg = arg;
    g->sp = pat_context_new(4u << 20, gt_entry, g);
    gt_ready(g);
    if (th) *th = (pthread_t)(uintptr_t)g;
    return 0;
}

int gt_detach(pthread_t th) { (void)th; return 0; }
int gt_attr_init(pthread_attr_t *a) { (void)a; return 0; }
int gt_attr_destroy(pthread_attr_t *a) { (void)a; return 0; }
int gt_attr_setstacksize(pthread_attr_t *a, size_t n) { (void)a; (void)n; return 0; }

/* a mutex: its first int is 1 while held */
int gt_mutex_init(pthread_mutex_t *m, const pthread_mutexattr_t *a) { (void)a; memset(m, 0, sizeof *m); return 0; }
int gt_mutex_destroy(pthread_mutex_t *m) { (void)m; return 0; }

int gt_mutex_lock(pthread_mutex_t *m) {
    int *held = (int *)m;
    while (*held) gt_yield();
    *held = 1;
    return 0;
}

int gt_mutex_unlock(pthread_mutex_t *m) {
    *(int *)m = 0;
    return 0;
}

/* a condition: its waiters, first to last */
typedef struct {
    GThread *head, *tail;
} GtCond;

int gt_cond_init(pthread_cond_t *c, const pthread_condattr_t *a) { (void)a; memset(c, 0, sizeof *c); return 0; }
int gt_cond_destroy(pthread_cond_t *c) { (void)c; return 0; }

int gt_cond_wait(pthread_cond_t *c, pthread_mutex_t *m) {
    GtCond *q = (GtCond *)c;
    GThread *me = gt_cur;
    me->next = NULL;
    if (q->tail) q->tail->next = me;
    else q->head = me;
    q->tail = me;
    gt_mutex_unlock(m);
    gt_switch_out();
    gt_mutex_lock(m);
    return 0;
}

/* a wait with a deadline: the others run once, then it times out (the
 * pool's temporary workers linger so; nothing here needs the time) */
int gt_cond_timedwait(pthread_cond_t *c, pthread_mutex_t *m, const struct timespec *until) {
    (void)c;
    (void)until;
    gt_mutex_unlock(m);
    gt_yield();
    gt_mutex_lock(m);
    return ETIMEDOUT;
}

int gt_cond_signal(pthread_cond_t *c) {
    GtCond *q = (GtCond *)c;
    GThread *g = q->head;
    if (g) {
        q->head = g->next;
        if (!q->head) q->tail = NULL;
        gt_ready(g);
    }
    return 0;
}

int gt_cond_broadcast(pthread_cond_t *c) {
    GtCond *q = (GtCond *)c;
    while (q->head) gt_cond_signal(c);
    return 0;
}

/* an rwlock: its first int counts the readers, -1 a writer */
int gt_rwlock_init(pthread_rwlock_t *l, const pthread_rwlockattr_t *a) { (void)a; memset(l, 0, sizeof *l); return 0; }

int gt_rwlock_rdlock(pthread_rwlock_t *l) {
    int *n = (int *)l;
    while (*n < 0) gt_yield();
    (*n)++;
    return 0;
}

int gt_rwlock_wrlock(pthread_rwlock_t *l) {
    int *n = (int *)l;
    while (*n != 0) gt_yield();
    *n = -1;
    return 0;
}

int gt_rwlock_unlock(pthread_rwlock_t *l) {
    int *n = (int *)l;
    if (*n < 0) *n = 0;
    else if (*n > 0) (*n)--;
    return 0;
}

#endif /* PAT_ONE_THREAD */
