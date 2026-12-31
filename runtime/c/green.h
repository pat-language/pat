/* pat runtime: green threads (green.c), the threads of a build where one
 * thread runs everything (PAT_ONE_THREAD, context.h): the types and the
 * functions that stand under pthread's names there, and the one place where
 * the whole program waits for its system. It needs no header of an
 * operating system. */
#ifndef PAT_RUNTIME_GREEN_H
#define PAT_RUNTIME_GREEN_H

#include <stddef.h>
#include <stdint.h>

typedef struct GThread GThread;

/* the threads that wait for one thing, the first to have come first */
typedef struct {
    GThread *head, *tail;
} GtQueue;

/* a lock goes from the thread that lets it go straight to the first of those
 * that wait for it */
typedef struct {
    int held;
    GtQueue waiters;
} GtMutex;

typedef struct {
    GtQueue waiters;
} GtCond;

typedef struct {
    int readers; /* how many hold it; -1: a writer does */
    GtQueue waiters;
} GtRwlock;

/* what a thread waits for in the system: a file to read (GT_READ) or to write
 * (GT_WRITE), or a child's end (GT_CHILD), its number, and 1 once it is
 * there. The entry of `ready` in freestanding/sections.txt. */
typedef struct {
    int64_t kind, which, there;
} GtThing;
enum { GT_READ, GT_WRITE, GT_CHILD };
#define GT_ASK_MOST 128 /* the most entries the system is asked about in one call */

/* a green thread: its context, its place in a queue and in the list of those
 * that wait in the system, and what the native code keeps for each thread,
 * while another one runs */
struct GThread {
    void *sp;                  /* the context it is in (a coroutine of its own, maybe) */
    void *block;               /* its own context's memory; NULL for the main thread */
    void *(*fn)(void *);
    void *arg;
    GThread *next, *prev;      /* the ready queue, or the queue `in` */
    GtQueue *in;               /* the queue it waits in, or NULL */
    int writes;                /* waiting for an rwlock: to write */
    /* in the system: `n` things and a time (gt_now's, -1: none) */
    GtThing *things;
    int64_t n, until;
    GThread *asks_next, *asks_prev, *timed_next, *timed_prev;
    int64_t came;              /* what ended its wait (gt_wait) */
    int64_t places;            /* its places in the pool given up (pool.c) */
    void *held, *exec, *gen, *catchp, *frames, *floor;
    int64_t nheld, capheld;
    char *panic_msg;
    int in_panic_walk, unwinding;
};

extern GThread *gt_cur; /* the running one */

/* nanoseconds of a clock that never goes back */
int64_t gt_now(void);

/* The running thread waits until another one takes it out of the queue `q`
 * (NULL: none), until one of the n things is there, or until the time `until`
 * (-1: none), whichever comes first: the others run meanwhile, and when none
 * can, the program waits in the system, once for everything its threads wait
 * for. Gives -1 when it was taken out of the queue, 0 when the time came, or
 * how many of its things are there, each marked. When nothing can end any
 * thread's wait, the main thread panics: a deadlock. */
int64_t gt_wait(GtQueue *q, GtThing *things, int64_t n, int64_t until);
/* the same without the system, for a program that never waits there */
void gt_wait_in(GtQueue *q);
/* the threads of a queue can run: the first, or all of them */
void gt_wake_first(GtQueue *q);
static inline void gt_wake(GtQueue *q) {
    if (q->head) gt_wake_first(q);
}
static inline void gt_wake_all(GtQueue *q) {
    while (q->head) gt_wake_first(q);
}
/* no other thread can run and none waits in the system: a call that waits
 * there stops nobody else */
int gt_alone(void);
/* the threads that can run have a turn, then this one goes on */
void gt_yield(void);
/* the same once in a while, for a thread that goes on without waiting */
void gt_turn(void);

/* set once there is a pool (pool.c): the running thread gives its place in
 * it up (1) before it waits, and takes it back (-1) */
extern void (*gt_place)(int by);
/* set once there is a pool: are tasks queued? */
extern int (*gt_queued)(void);

int gt_create(GThread **th, const void *attr, void *(*fn)(void *), void *arg);
void gt_mutex_wait(GtMutex *m); /* until a held lock is this thread's */
static inline int gt_mutex_lock(GtMutex *m) {
    if (m->held) gt_mutex_wait(m);
    else m->held = 1;
    return 0;
}
static inline int gt_mutex_unlock(GtMutex *m) {
    if (m->waiters.head) gt_wake_first(&m->waiters); /* held for that one now */
    else m->held = 0;
    return 0;
}
int gt_cond_wait(GtCond *c, GtMutex *m);
/* `until` is a time of gt_now; not 0 once it has come */
int gt_cond_timedwait(GtCond *c, GtMutex *m, int64_t until);
int gt_rwlock_rdlock(GtRwlock *l);
int gt_rwlock_wrlock(GtRwlock *l);
int gt_rwlock_unlock(GtRwlock *l);

/* pthread's names for them. A lock of zeros is a free one, and has nothing to
 * give back. */
#undef PTHREAD_MUTEX_INITIALIZER
#undef PTHREAD_COND_INITIALIZER
#undef PTHREAD_RWLOCK_INITIALIZER
#define PTHREAD_MUTEX_INITIALIZER { 0, { NULL, NULL } }
#define PTHREAD_COND_INITIALIZER { { NULL, NULL } }
#define PTHREAD_RWLOCK_INITIALIZER { 0, { NULL, NULL } }
#define pthread_t GThread *
#define pthread_mutex_t GtMutex
#define pthread_cond_t GtCond
#define pthread_rwlock_t GtRwlock
#define pthread_attr_t int
#define pthread_create gt_create
#define pthread_detach(th) ((void)(th))
#define pthread_attr_init(a) ((void)(a))
#define pthread_attr_destroy(a) ((void)(a))
#define pthread_attr_setstacksize(a, n) ((void)(a), (void)(n))
#define pthread_mutex_init(m, a) ((void)(*(m) = (GtMutex)PTHREAD_MUTEX_INITIALIZER))
#define pthread_mutex_destroy(m) ((void)(m))
#define pthread_mutex_lock gt_mutex_lock
#define pthread_mutex_unlock gt_mutex_unlock
#define pthread_cond_init(c, a) ((void)(*(c) = (GtCond)PTHREAD_COND_INITIALIZER))
#define pthread_cond_destroy(c) ((void)(c))
#define pthread_cond_wait gt_cond_wait
#define pthread_cond_timedwait gt_cond_timedwait
#define pthread_cond_signal(c) gt_wake(&(c)->waiters)
#define pthread_cond_broadcast(c) gt_wake_all(&(c)->waiters)
#define pthread_rwlock_init(l, a) ((void)(*(l) = (GtRwlock)PTHREAD_RWLOCK_INITIALIZER))
#define pthread_rwlock_destroy(l) ((void)(l))
#define pthread_rwlock_rdlock gt_rwlock_rdlock
#define pthread_rwlock_wrlock gt_rwlock_wrlock
#define pthread_rwlock_unlock gt_rwlock_unlock

#endif /* PAT_RUNTIME_GREEN_H */
