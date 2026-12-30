/* pat runtime: tasks, std.sync's locks and channels (pool.c), the async
 * executor (executor.c) and the green threads of a build that has one thread
 * (green.c): what they share, and what platform.c asks of them. */
#ifndef PAT_RUNTIME_TASKS_H
#define PAT_RUNTIME_TASKS_H

#include "platform.h"
#include "context.h"

/* std.sync (runtime/std/sync.pat has the rest): an Arc, an Rc, a Mutex, an
 * RwLock and a guard are boxes whose words after the box's three are
 * written by the library: the value and its storage kind (98: a box),
 * then a Mutex's or RwLock's LockData; a guard's lock box (retained) and
 * its GuardData. The C layer keeps the pthread locks, the holds a panic
 * releases (poisoning the lock), and the boxes' destruction. */
typedef struct {
    pthread_mutex_t m;
    pthread_rwlock_t rw;
    /* a task panicked while holding it (a mutex, or an rwlock for
     * writing): the value may be half-updated; set and read under the
     * lock */
    int poisoned;
} LockData;

typedef struct {
    LockData *lock;
    int kind;     /* 0 mutex, 1 read, 2 write */
    int released;
} GuardData;

/* a sync box's words */
#define SYNC_W(o) ((int64_t *)(o))

/* what the task, future and channel boxes hold */
typedef struct TaskData {
    void *tramp;
    Slot *caps;
    Slot *args;
    int64_t nargs;
    int state;   /* 0 queued, 1 running, 2 done */
    int joined;
    void *outcome; /* the Result when the work returned */
    char *panic;   /* the message when the work panicked */
    int unboxed;   /* the Task value is gone: reap the task when done */
    int registered; /* in the registry (submitted to the pool) */
    pthread_cond_t *waiter; /* the joiner's own condition, while it waits */
    struct TaskData *next;     /* queue links (doubly linked) */
    struct TaskData *prev;
    struct TaskData *all_next; /* registry links (spawn order) */
    struct TaskData *all_prev;
    const char *site; /* the spawn's place, `file:line` (static) */
    int detached;     /* detach() ended the handle: the task runs on */
} TaskData;

typedef struct {
    void *tramp;
    Slot *args;
    int64_t nargs;
} FutureData;

typedef struct {
    pthread_mutex_t m;
    pthread_cond_t can_recv; /* an item queued, or the close */
    pthread_cond_t can_send; /* room made, or the close */
    int64_t *ring;
    int64_t size; /* the ring's slots */
    int64_t head, len;
    int64_t bound;
    int closed;
    char kind;
} ChanData;

typedef struct Coro {
    void *sp;              /* the saved stack pointer while switched out */
    PatFrame *frames; /* the panic frames of its stack, while switched out */
    void *stack;           /* the mapping (guard page first) */
    size_t stack_size;
    void *fut;             /* the future it runs (retained) */
    void *result;          /* its Result when done */
    int done;
    int pending;           /* gather: children still running */
    struct Coro *parent;   /* gather, a spawn_local handle's await: the
                              coroutine waiting for this one */
    int local;             /* started by spawn_local */
    int handle_alive;      /* spawn_local: its handle is still held */
    int awaited;           /* spawn_local: its handle was awaited */
    int detached;          /* spawn_local: its handle was detached */
    const char *site;      /* spawn_local: its call's place, `file:line` */
    struct Coro *next;     /* ready queue link */
#if defined(__SANITIZE_ADDRESS__)
    void *fake_stack;
#endif
} Coro;

/* ----- pool.c ----- */

/* the guards this thread holds, innermost last: a task's panic
 * releases them (run_task), poisoning the locks it could have left
 * half-updated */
extern PAT_TLS GuardData **t_held;
extern PAT_TLS int64_t t_nheld, t_capheld;

#ifdef PAT_CONTEXTS

/* has the task ended? */
int pat_task_done(TaskData *t);
/* wait for the task: its Result, retained; its panic goes on here */
void *pat_task_outcome(TaskData *t);
/* the program's end: every task ends, the failures nobody saw are said */
void pat_tasks_finish(void);

/* ----- executor.c ----- */

/* the async executor of this thread (see the executor section) */
typedef struct Exec Exec;
extern PAT_TLS Exec *t_exec;

/* run a future here, on the current stack: its Result */
void *pat_future_drive(void *fut);
/* a future's drop, a spawn_local handle's included */
void pat_future_free(FutureData *fd);
void pat_future_detach(void *fut);

/* the monotonic clock, in seconds */
double pat_mono_now(void);
/* a leaf operation waits for a socket (`events`: POLLIN, POLLOUT), or for
 * fd2 to be readable when it is not -1: the running coroutine is suspended
 * meanwhile, or the thread where there is none */
void aio_wait_fd2(int fd, int events, int fd2);
void aio_wait_fd(int fd, int events);
#ifdef PAT_POSIX
/* the same for `seconds` at most: 1 when it is ready, 0 when the time ran
 * out */
int aio_wait_fd_for(int fd, int events, double seconds);
#endif

/* ----- green.c ----- */

#ifdef PAT_ONE_THREAD
/* a green thread: a pool thread on this one, with what the native code
 * keeps per thread (swapped in when it runs) */
typedef struct GThread {
    void *sp;                  /* the context it is in (a coroutine of its own, maybe) */
    void *(*fn)(void *);
    void *arg;
    struct GThread *next;      /* the ready queue, or a condition's waiters */
    pthread_cond_t join_cv;    /* task_wait's own condition */
    int join_cv_ready;
    /* the thread-locals, while it is switched out */
    void *held, *exec, *gen, *catchp, *frames, *floor;
    int64_t nheld, capheld;
    char *panic_msg;
} GThread;

extern GThread *gt_cur;       /* the running one */
extern GThread *gt_ready_head; /* those that can run, the first to run first */
/* the others that can run have their turn */
void gt_yield(void);
#endif

/* ----- platform.c ----- */

#if defined(PAT_LIB) && !defined(PAT_JIT)
/* A library's thread that runs its initialization, or a task the
 * initialization started: an exported function it calls (through C)
 * goes on with what is initialized so far, as a program's top-level
 * statement does, rather than wait for the end of the initialization. */
extern PAT_TLS int t_in_init;
#endif

#endif /* PAT_CONTEXTS */

#endif /* PAT_RUNTIME_TASKS_H */
