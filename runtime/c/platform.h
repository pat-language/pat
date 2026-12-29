/* pat runtime: what the platform layer (platform.c) and std.dataframe's
 * kernels (dataframe.c) share beyond internal.h: the system's headers, and
 * the types and globals of threads, locks, channels, tasks and coroutines.
 * core.c, which knows no operating system, does not include this. */
#ifndef PAT_RUNTIME_PLATFORM_H
#define PAT_RUNTIME_PLATFORM_H

#include <stdio.h>
#include <pthread.h>
#ifndef __wasi__
#include <setjmp.h>
#endif
#include <unistd.h>
#include <errno.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <time.h>
#include <regex.h>
#include <locale.h>
#ifndef __wasi__
#include <zlib.h>
#include <dlfcn.h>
#include <netdb.h>
#include <poll.h>
#include <sys/mman.h>
#if defined(__linux__) && defined(__GLIBC__)
#include <malloc.h>
#endif
#include <sys/socket.h>
#include <sys/un.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <arpa/inet.h>
#endif
#include "internal.h"

/* wasm with tasks, channels, async and generators (PAT_WASM_CORO,
 * src/codegen/wasm.rs): one thread, its contexts switched by Binaryen's
 * asyncify (platform.c, the coroutines section). The pool's threads are
 * green threads there, so the pthread calls below are the green ones:
 * a mutex or a condition waited on lets the other green threads run. */
#if defined(__wasi__) && defined(PAT_WASM_CORO)
#include <poll.h>
int gt_create(pthread_t *th, const pthread_attr_t *attr, void *(*fn)(void *), void *arg);
int gt_detach(pthread_t th);
int gt_attr_init(pthread_attr_t *a);
int gt_attr_destroy(pthread_attr_t *a);
int gt_attr_setstacksize(pthread_attr_t *a, size_t n);
int gt_mutex_init(pthread_mutex_t *m, const pthread_mutexattr_t *a);
int gt_mutex_destroy(pthread_mutex_t *m);
int gt_mutex_lock(pthread_mutex_t *m);
int gt_mutex_unlock(pthread_mutex_t *m);
int gt_cond_init(pthread_cond_t *c, const pthread_condattr_t *a);
int gt_cond_destroy(pthread_cond_t *c);
int gt_cond_wait(pthread_cond_t *c, pthread_mutex_t *m);
int gt_cond_timedwait(pthread_cond_t *c, pthread_mutex_t *m, const struct timespec *until);
int gt_cond_signal(pthread_cond_t *c);
int gt_cond_broadcast(pthread_cond_t *c);
int gt_rwlock_init(pthread_rwlock_t *l, const pthread_rwlockattr_t *a);
int gt_rwlock_rdlock(pthread_rwlock_t *l);
int gt_rwlock_wrlock(pthread_rwlock_t *l);
int gt_rwlock_unlock(pthread_rwlock_t *l);
#define pthread_create gt_create
#define pthread_detach gt_detach
#define pthread_attr_init gt_attr_init
#define pthread_attr_destroy gt_attr_destroy
#define pthread_attr_setstacksize gt_attr_setstacksize
#define pthread_mutex_init gt_mutex_init
#define pthread_mutex_destroy gt_mutex_destroy
#define pthread_mutex_lock gt_mutex_lock
#define pthread_mutex_unlock gt_mutex_unlock
#define pthread_cond_init gt_cond_init
#define pthread_cond_destroy gt_cond_destroy
#define pthread_cond_wait gt_cond_wait
#define pthread_cond_timedwait gt_cond_timedwait
#define pthread_cond_signal gt_cond_signal
#define pthread_cond_broadcast gt_cond_broadcast
#define pthread_rwlock_init gt_rwlock_init
#define pthread_rwlock_rdlock gt_rwlock_rdlock
#define pthread_rwlock_wrlock gt_rwlock_wrlock
#define pthread_rwlock_unlock gt_rwlock_unlock
/* a panic boundary (the native code's jmp_buf): a panic under it gives
 * it the message and switches to the context it names (platform.c) */
typedef struct PatCatch PatCatch;
extern PatCatch *t_catch;
_Noreturn void pat_catch_panic(const char *msg);
#endif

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
void pat_coro_main(Coro *c);
void pat_coro_switch(void **save, void *to);

/* the panic capture inside a pool task (platform.c sets t_panic_jmp, and
 * pat_panic_end longjmps back to the pool loop) */
#ifndef __wasi__
extern PAT_TLS jmp_buf *t_panic_jmp;
#endif
extern PAT_TLS char *t_panic_msg;

#endif /* PAT_RUNTIME_PLATFORM_H */
