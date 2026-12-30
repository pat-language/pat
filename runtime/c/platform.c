/* pat runtime for compiled programs: the platform layer — what Pat
 * cannot express or must not depend on: the thread pool and the async
 * executor, the pthread locks and channels, sockets, files, zlib,
 * regex, libpython, argv, time, the C entry point, BLAS and the .npy
 * format. The dynamic value model (boxes, reference counts, the
 * collections, dispatch, printing) is core.c; both share internal.h.
 */
#include "platform.h"

#if !defined(__wasi__) && !defined(RTLD_DEFAULT)
/* glibc before 2.34 declares it only under _GNU_SOURCE (its value there) */
#define RTLD_DEFAULT ((void *)0)
#endif

/* ----- std.sync's platform layer (runtime/std/sync.pat has the rest) ----- */

/* a lock: a mutex (rw 0) or an rwlock (rw 1) */
int64_t pat_lock_new(int64_t rw) {
    LockData *ld = (LockData *)calloc(1, sizeof(LockData));
    if (!ld) pat_panic_msg("out of memory");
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

/* the guards this thread holds, innermost last: a task's panic
 * releases them (run_task), poisoning the locks it could have left
 * half-updated */
static PAT_TLS GuardData **t_held = NULL;
static PAT_TLS int64_t t_nheld = 0, t_capheld = 0;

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

/* the value of an Arc, an Rc, a Mutex or an RwLock as a box (*fresh:
 * the caller's to release) */
static void *sync_value_box(void *b, int *fresh) {
    int64_t *w = SYNC_W(b);
    if (w[4] == 'b') {
        *fresh = 0;
        return (void *)(intptr_t)w[3];
    }
    *fresh = 1;
    return box_of_bits((char)w[4], w[3]);
}


/* ----- the console and the end of the process -----
 * Standard output is the C library's stream: what a program prints is in
 * order with what the C functions it calls write there. */

/* a standard stream, for runtime/std/fs.pat: standard input (0), standard
 * output (1) or standard error (2) */
void *pat_stdio(int64_t which) { return which == 0 ? (void *)stdin : which == 2 ? (void *)stderr : (void *)stdout; }

/* Standard output refused what the program printed (`e`, the errno): its
 * reader has left, the disk is full. The program says so and ends, with
 * status 1. One started without a standard output goes on, as does one
 * whose output only asks to wait; in a library, standard output is the
 * host program's, and so is what follows from its errors. */
static void out_refused(int e) {
    clearerr(stdout);
#if !defined(PAT_LIB) || defined(PAT_JIT)
    if (e == EBADF || e == EAGAIN || e == EINTR) return;
#ifndef __wasi__
    static int ending = 0;
    if (__atomic_exchange_n(&ending, 1, __ATOMIC_ACQ_REL))
        for (;;) pause(); /* another task's print is ending the program */
#endif
    if (e == 0) e = EIO;
    fprintf(stderr, "error: print: %s (os error %d)\n", strerror(e), e);
    exit(1);
#else
    (void)e;
#endif
}

/* What was printed goes before a report on standard error, which is written
 * whatever comes of it: a refusal is kept for out_after_report
 * (glibc's next fflush would succeed, the text dropped). */
static int g_refused = 0;
static void out_before_report(void) {
    errno = 0;
    if (fflush(stdout)) __atomic_store_n(&g_refused, errno ? errno : EIO, __ATOMIC_RELAXED);
}

static void out_after_report(void) {
    int e = __atomic_exchange_n(&g_refused, 0, __ATOMIC_RELAXED);
    if (e) out_refused(e);
}

/* What was printed reaches standard output now, or the program ends. */
void pat_console_flush(void) {
    out_before_report();
    out_after_report();
}

void pat_console_write(int64_t which, const char *p, int64_t n) {
    errno = 0;
    if (which == CONSOLE_OUT) {
        if (fwrite(p, 1, (size_t)n, stdout) != (size_t)n) out_refused(errno);
        return;
    }
    if (which == CONSOLE_ERR) out_before_report();
    if (n) fwrite(p, 1, (size_t)n, stderr);
    /* (no byte: a report's text follows) */
    if (which == CONSOLE_ERR && n) out_after_report();
}

void pat_exit_now(int64_t code) { exit((int)code); }

#if defined(__APPLE__)
#include <malloc/malloc.h>
#elif defined(__wasi__)
#include <malloc.h>
#elif defined(__FreeBSD__)
#include <malloc_np.h>
#endif

/* the usable size of a malloc'd block (0: not known on this system) */
size_t pat_usable_size(void *p) {
#if defined(__APPLE__)
    return malloc_size(p);
#elif defined(__GLIBC__) || defined(__wasi__) || defined(__FreeBSD__)
    return malloc_usable_size(p);
#else
    (void)p;
    return 0;
#endif
}

/* the lock over core.c's class and variant tables */
static pthread_mutex_t g_core_mu = PTHREAD_MUTEX_INITIALIZER;
void pat_core_lock(void) { pthread_mutex_lock(&g_core_mu); }
void pat_core_unlock(void) { pthread_mutex_unlock(&g_core_mu); }

/* panic capture inside a pool task (see the tasks section): the
 * worker's pat_panic_end longjmps back to the pool loop with the
 * message; `join` re-panics on the joining thread */
#ifndef __wasi__
PAT_TLS jmp_buf *t_panic_jmp = NULL;
#endif
PAT_TLS char *t_panic_msg = NULL;

#ifdef PAT_JIT
/* `pat test`: the text a `@panics("...")` test expects in the message of
 * the panic that ends it (NULL: no such test). The process then succeeds
 * by that panic alone: any other end is a failure that says so, an
 * `exit(0)` too (atexit). */
static char *g_expected_panic = NULL;
static void unexpected_end(const char *what) {
    fflush(stdout);
    fprintf(stderr, "expected a panic whose message contains \"%s\": %s\n", g_expected_panic, what);
    fflush(stderr);
    _exit(1);
}
void pat_test_end(void) {
    if (g_expected_panic) unexpected_end("the test ended without it");
}
/* the panic that ends the test, reported: does its message hold the text? */
int pat_test_panicked(const char *message) {
    if (!g_expected_panic) return 0;
    if (!strstr(message, g_expected_panic)) unexpected_end("the panic says something else");
    g_expected_panic = NULL;
    return 1;
}
void pat_expect_panic(const char *text) {
    g_expected_panic = strdup(text);
    atexit(pat_test_end);
}
#endif

void pat_panic_end(char *text) {
#ifndef __wasi__
    if (t_panic_jmp) {
        t_panic_msg = text;
        longjmp(*t_panic_jmp, 1);
    }
#elif defined(PAT_WASM_CORO)
    if (t_catch) pat_catch_panic(text);
#endif
    fflush(stdout);
    fprintf(stderr, "panic: %s\n", text);
#ifdef PAT_JIT
    if (pat_test_panicked(text)) exit(0);
#endif
    pat_panic_text_free(text);
    exit(1);
}

/* ----- streams flushed and closed from several tasks -----
 * fflush(NULL) walks every stream, holding the stream list's lock while
 * it takes each stream's; fclose holds its stream's lock while it takes
 * the list's. A task flushing every stream (files_settle, before a file
 * is opened) and a task closing a stream wait on each other forever, so
 * both go through pat_files_settle and pat_fclose, one at a time, and
 * every stream is made under the same lock (pat_fopen below). */
#ifndef __wasi__
static pthread_mutex_t g_streams_mu = PTHREAD_MUTEX_INITIALIZER;
#define STREAMS_LOCK() pthread_mutex_lock(&g_streams_mu)
#define STREAMS_UNLOCK() pthread_mutex_unlock(&g_streams_mu)
#else
#define STREAMS_LOCK() ((void)0)
#define STREAMS_UNLOCK() ((void)0)
#endif

/* The streams open for writing, under the same lock, each with the errno of
 * a flush that failed when no write of its own was there to report it: in
 * *word when the stream is a File's (its error word, runtime/std/fs.pat),
 * else in err. The stream's next write or its close reports it. */
typedef struct Writer {
    FILE *f;
    int64_t *word;
    int64_t err;
    struct Writer *next;
} Writer;
static Writer *g_writers;

#if defined(__APPLE__) || defined(__FreeBSD__)
#define DROP_BUFFER(f) ((void)fpurge(f))
#else
#include <stdio_ext.h>
#define DROP_BUFFER(f) __fpurge(f)
#endif

/* After a failed write: what the buffer still holds goes, so that the
 * failure is one error on every system (the C libraries differ on what the
 * next flush does with it). */
static void drop_unwritten(FILE *f) {
    DROP_BUFFER(f);
    clearerr(f);
}

static Writer **writer_of(FILE *f) {
    Writer **at = &g_writers;
    while (*at && (*at)->f != f) at = &(*at)->next;
    return at;
}

/* Flush every stream. */
void pat_files_settle(void) {
    STREAMS_LOCK();
    for (Writer *w = g_writers; w; w = w->next) {
        errno = 0;
        if (fflush(w->f) == 0) continue;
        int64_t *kept = w->word ? w->word : &w->err;
        if (!*kept) *kept = errno ? errno : EIO;
        drop_unwritten(w->f);
    }
    errno = 0;
    int refused = fflush(stdout) ? (errno ? errno : EIO) : 0;
    fflush(NULL);
    STREAMS_UNLOCK();
    if (refused) out_refused(refused);
}

/* What a read asks for: a stream's descriptor; and the size of a File's
 * read buffer at first. */
int64_t pat_stream_number(void *f) { return fileno((FILE *)f); }
int64_t pat_stream_room(void) { return 65536; }

/* Whether a child can read a stream's file, or write it: 0, -3 when it is
 * open the other way, -2 when its descriptor is closed. */
int64_t pat_stream_can(void *f, int64_t writes) {
    int how = fcntl(fileno((FILE *)f), F_GETFL);
    if (how < 0) return -2;
    how &= O_ACCMODE;
    return how == O_RDWR || how == (writes ? O_WRONLY : O_RDONLY) ? 0 : -3;
}

/* Move a file that is read back by n bytes: 0, -1 for one that cannot go
 * back (a pipe, a socket, a terminal: macOS moves a terminal's position,
 * which means nothing), or the errno. */
int64_t pat_stream_back(int64_t fd, int64_t n) {
    struct stat st;
    if (fstat((int)fd, &st)) return errno;
    if (!S_ISREG(st.st_mode) && !S_ISBLK(st.st_mode)) return -1;
    return lseek((int)fd, -(off_t)n, SEEK_CUR) < 0 ? errno : 0;
}

/* A child was given the stream's file, which stays this process's too:
 * its descriptor. */
int64_t pat_stream_pass(void *f) { return pat_stream_number(f); }

/* A File over the stream: `word` is its error word, while it is open. Its
 * writes go through a buffer of 64 KiB (one system call a buffer). */
void pat_stream_watch(void *f, int64_t *word) {
    setvbuf((FILE *)f, NULL, _IOFBF, 65536);
    STREAMS_LOCK();
    Writer *w = *writer_of((FILE *)f);
    if (w) w->word = word;
    STREAMS_UNLOCK();
}

/* A File's write: 0, or the errno. */
int64_t pat_stream_write(void *f, const uint8_t *p, int64_t n) {
    if (fwrite(p, 1, (size_t)n, (FILE *)f) == (size_t)n) return 0;
    int64_t e = errno ? errno : EIO;
    drop_unwritten((FILE *)f);
    return e;
}

/* fdopen, never at the same time as pat_files_settle:
 * macOS's C library puts a new stream in the list before it sets the
 * stream's lock up, and a flush of every stream that meets it there
 * aborts (a corrupted mutex). errno is the call's. */
void *pat_fdopen(int32_t fd, const char *mode) {
    STREAMS_LOCK();
    FILE *f = fdopen(fd, mode);
    int e = errno;
    if (f && (mode[0] != 'r' || strchr(mode, '+'))) {
        Writer *w = (Writer *)calloc(1, sizeof *w);
        if (w) {
            w->f = f;
            w->next = g_writers;
            g_writers = w;
        }
    }
    STREAMS_UNLOCK();
    errno = e;
    return f;
}

/* fopen (modes r, w, a, with +, b, x and e). The file is opened before the
 * lock is taken: opening a named pipe waits for its other end, which
 * another task may be about to open. */
void *pat_fopen(const char *path, const char *mode) {
    int fl = strchr(mode, '+') ? O_RDWR : mode[0] == 'r' ? O_RDONLY : O_WRONLY;
    if (mode[0] == 'w') fl |= O_CREAT | O_TRUNC;
    else if (mode[0] == 'a') fl |= O_CREAT | O_APPEND;
    else if (mode[0] != 'r') { errno = EINVAL; return NULL; }
    if (strchr(mode, 'x')) fl |= O_EXCL;
#ifdef O_CLOEXEC
    if (strchr(mode, 'e')) fl |= O_CLOEXEC;
#endif
    int fd = open(path, fl, 0666);
    if (fd < 0) return NULL;
    FILE *f = pat_fdopen(fd, mode);
    if (!f) {
        int e = errno;
        close(fd);
        errno = e;
    }
    return f;
}

/* Close a stream, never at the same time as pat_files_settle: 0, the errno
 * of a write that failed (the last flush, or an earlier one not reported
 * yet), or the errno of the close itself, negated. */
int64_t pat_stream_close(void *f) {
    STREAMS_LOCK();
    int64_t kept = 0;
    Writer **at = writer_of((FILE *)f), *w = *at;
    if (w) {
        kept = w->word ? *w->word : w->err;
        *at = w->next;
        free(w);
        errno = 0;
        if (fflush((FILE *)f) != 0) {
            if (!kept) kept = errno ? errno : EIO;
            drop_unwritten((FILE *)f);
        }
    }
    errno = 0;
    int r = fclose((FILE *)f);
    int64_t e = r == 0 ? 0 : errno ? errno : EIO;
    STREAMS_UNLOCK();
    return kept ? kept : -e;
}

/* fclose, never at the same time as pat_files_settle: 0, or -1 and errno,
 * for a flush made earlier too. */
int32_t pat_fclose(void *f) {
    int64_t e = pat_stream_close(f);
    if (e == 0) return 0;
    errno = (int)(e > 0 ? e : -e);
    return -1;
}

#if !defined(__wasi__) || defined(PAT_WASM_CORO)

#ifdef PAT_WASM_CORO
/* ----- wasm: contexts switched by asyncify -----
 * Binaryen's asyncify pass (src/codegen/wasm.rs runs it on the linked
 * module) lets a call unwind the wasm call stack into a buffer and later
 * rewind it. A context is a buffer for that, a C shadow stack of its own
 * (the frames' memory in linear memory) and an entry function. Every
 * context runs from the base loop (co_base, left uninstrumented): a
 * switch unwinds the running context back to it, saving its shadow
 * stack pointer, and the base rewinds the next one into the point where
 * it unwound. On this, the native code's coroutines (pat_coro_switch)
 * and the green threads standing for the pool's threads. */

#define AS_IMPORT(n) __attribute__((import_module("asyncify"), import_name(#n)))
AS_IMPORT(start_unwind) void asyncify_start_unwind(void *data);
AS_IMPORT(stop_unwind) void asyncify_stop_unwind(void);
AS_IMPORT(start_rewind) void asyncify_start_rewind(void *data);
AS_IMPORT(stop_rewind) void asyncify_stop_rewind(void);

static void *co_get_sp(void) {
    void *sp;
    __asm__ volatile("global.get __stack_pointer\n\tlocal.set %0" : "=r"(sp));
    return sp;
}

static void co_set_sp(void *sp) { __asm__ volatile("local.get %0\n\tglobal.set __stack_pointer" ::"r"(sp)); }

/* the unwound frames of a context; asyncify reads its data through the
 * first two words (where to write next, where the buffer ends) */
#define CO_UNWIND_SIZE (256 * 1024)

typedef struct Ctx {
    struct {
        char *cur, *end;
    } ad;
    void (*entry)(void *);
    void *arg;
    void *sp;              /* its shadow stack pointer: its top until it runs, then where it unwound */
    int started, resuming;
    char unwound[];        /* CO_UNWIND_SIZE bytes, then its shadow stack */
} Ctx;

static Ctx *co_cur;        /* the running context */
static Ctx *co_next;       /* the one the base loop runs next */
static int co_unwinding;

/* a context over a block of `size` bytes (the context, its unwind
 * buffer, then its shadow stack up to the block's end) */
static Ctx *ctx_init(void *block, size_t size, void (*entry)(void *), void *arg) {
    Ctx *c = (Ctx *)block;
    memset(c, 0, sizeof(Ctx));
    c->ad.cur = c->unwound;
    c->ad.end = c->unwound + CO_UNWIND_SIZE;
    c->entry = entry;
    c->arg = arg;
    c->sp = (void *)(((uintptr_t)block + size) & ~(uintptr_t)15);
    return c;
}

static Ctx *ctx_new(size_t shadow, void (*entry)(void *), void *arg) {
    size_t size = sizeof(Ctx) + CO_UNWIND_SIZE + shadow;
    void *block = malloc(size);
    if (!block) pat_panic_msg("out of memory (a context)");
    return ctx_init(block, size, entry, arg);
}

/* switch from the running context to `to`, storing the running one in
 * *save; returns when something switches back to it */
__attribute__((noinline)) static void ctx_switch(Ctx **save, Ctx *to) {
    Ctx *c = co_cur;
    if (c->resuming) {
        /* rewound back here: the switch is over */
        c->resuming = 0;
        asyncify_stop_rewind();
        return;
    }
    if (save) *save = c;
    co_next = to;
    c->resuming = 1;
    c->ad.cur = c->unwound;
    c->sp = co_get_sp();
    co_unwinding = 1;
    asyncify_start_unwind(&c->ad);
}

/* the base loop: run contexts, the first one first, until it returns
 * (any other ends by switching away for good) */
__attribute__((noinline)) void co_base(Ctx *first) {
    void *base_sp = co_get_sp();
    co_next = first;
    while (co_next) {
        Ctx *c = co_next;
        co_next = NULL;
        co_cur = c;
        co_set_sp(c->sp);
        if (c->started) asyncify_start_rewind(&c->ad);
        c->started = 1;
        c->entry(c->arg);
        co_set_sp(base_sp);
        if (co_unwinding) {
            co_unwinding = 0;
            asyncify_stop_unwind();
        } else if (c == first) {
            return;
        } else {
            fprintf(stderr, "panic: a context returned\n");
            exit(1);
        }
    }
}

/* the native names over contexts: a coroutine's saved "stack pointer"
 * is its context */
void pat_coro_switch(void **save, void *to) { ctx_switch((Ctx **)save, (Ctx *)to); }

/* a green thread: a pool thread on this one, with what the native code
 * keeps per thread (swapped in when it runs) */
typedef struct GThread {
    Ctx *ctx;                  /* where it is (a coroutine of its own, maybe) */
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

static GThread *gt_cur;
static GThread *gt_ready_head, *gt_ready_tail;
static void gt_yield(void);

/* a panic boundary: a call run in a child context (pat_catch_call),
 * or a generator's body (its resumer catches) */
struct PatCatch {
    Ctx *waiter;               /* the context the panic switches to */
    char *msg;
    void (*fn)(void *);
    void *arg;
    PatCatch *outer;
    struct GenData *gen;       /* a generator's: it ends, its resumer re-panics */
};
PatCatch *t_catch = NULL;

static void catch_entry(void *a) {
    PatCatch *k = (PatCatch *)a;
    k->fn(k->arg);
    ctx_switch(NULL, k->waiter);
}

/* fn(arg) under a panic boundary: 0, or 1 with *msg the panic's message
 * (malloc'd); a panic abandons the child context, as longjmp abandons
 * the frames it skips */
static int pat_catch_call(void (*fn)(void *), void *arg, char **msg) {
    PatCatch k;
    memset(&k, 0, sizeof k);
    k.fn = fn;
    k.arg = arg;
    k.outer = t_catch;
    PatFrame *saved_frames = t_frames, *saved_floor = t_frames_floor;
    int saved_unwinding = t_unwinding;
    Ctx *child = ctx_new(4u << 20, catch_entry, &k);
    t_catch = &k;
    t_frames_floor = saved_frames; /* a panic's walk stops here */
    t_unwinding = 0;
    ctx_switch(&k.waiter, child);
    t_catch = k.outer;
    t_frames = saved_frames; /* a panic abandoned the child's frames */
    t_frames_floor = saved_floor;
    t_unwinding = saved_unwinding;
    free(child);
    *msg = k.msg;
    return k.msg != NULL;
}
#endif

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


/* the async executor of this thread (see the executor section) */
typedef struct Exec Exec;
static PAT_TLS Exec *t_exec = NULL;

/* a Future: an async function's trampoline + its arguments */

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

/* run a task on the current thread, capturing a panic in it */
static void *pat_future_drive(void *fut);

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

/* call_closure_catching(f, args, nargs, msg) — a framework's boundary
 * (a server's request, as main and the REPL are the program's): the
 * call's outcome as pat_call_closure gives it, or NULL with *msg set to
 * the panic's message (malloc'd: the caller frees it) when the call
 * panicked. The locks the call took are released and the executor
 * restored, as a task's panic does; the values the call held are not
 * dropped (the jump skips their scopes). */
#ifdef PAT_WASM_CORO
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
        *msg = t_panic_msg;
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

#ifdef PAT_WASM_CORO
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
#ifdef PAT_WASM_CORO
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
        t->panic = t_panic_msg;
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
    if (t->waiter) pthread_cond_signal(t->waiter);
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
 *    WASI build's green-thread pool (PAT_WASM_CORO): one OS thread.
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
#if !defined(PAT_WASM_CORO) && !(defined(PAT_LIB) && !defined(PAT_JIT))
static PAT_TLS int t_pool_thread = 0;
#endif

/* A library's thread that runs its initialization, or a task the
 * initialization started: an exported function it calls (through C)
 * goes on with what is initialized so far, as a program's top-level
 * statement does, rather than wait for the end of the initialization. */
#if defined(PAT_LIB) && !defined(PAT_JIT)
static PAT_TLS int t_in_init = 0;
#endif

/* g_pool_mu held: switch the counts back to plain when the pool is idle
 * and this thread is the one outside it (see above) */
static void pool_quiet_check(void) {
#if !defined(PAT_WASM_CORO) && !(defined(PAT_LIB) && !defined(PAT_JIT))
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
#if !defined(PAT_WASM_CORO) && !(defined(PAT_LIB) && !defined(PAT_JIT))
    t_pool_thread = 1;
#endif
#if defined(PAT_LIB) && !defined(PAT_JIT)
    /* (a pool thread started after the initialization never asks) */
    t_in_init = 1;
#endif
    pthread_mutex_lock(&g_pool_mu);
    for (;;) {
        if (temporary) {
            struct timespec until;
            int lingering = 0;
            while (!g_q_head || g_pool_temps > g_pool_waiting) {
                if (!lingering) {
                    clock_gettime(CLOCK_REALTIME, &until);
                    until.tv_nsec += 1000000;
                    if (until.tv_nsec >= 1000000000) {
                        until.tv_sec++;
                        until.tv_nsec -= 1000000000;
                    }
                    lingering = 1;
                    g_pool_lingering++;
                }
                if (pthread_cond_timedwait(&g_linger_cv, &g_pool_mu, &until) != 0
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
    const char *env = getenv("PAT_THREADS");
    if (n <= 0 && env && *env) n = atol(env);
    if (n <= 0) n = sysconf(_SC_NPROCESSORS_ONLN);
    if (n < 1) n = 1;
    /* from here on, the counts are shared between threads */
    flag_set(1);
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
    if (!g_atomic_rc) flag_set(1);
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
/* a joining thread's own condition (TaskData.waiter) */
#ifdef PAT_WASM_CORO
#define t_join_cv (gt_cur->join_cv)
#define t_join_cv_ready (gt_cur->join_cv_ready)
#else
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
        }
    }
    if (t->waiter == &t_join_cv) t->waiter = NULL;
    pool_quiet_check();
    pthread_mutex_unlock(&g_pool_mu);
}

/* join: the outcome IS the method's Result (Ok -> value, Err -> raise);
 * a captured panic re-panics here, on the joining thread */
static void *task_outcome(TaskData *t) {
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
        snprintf(msg, sizeof msg, "RuntimeError: the task spawned at %s was dropped without join() or detach()", site ? site : "?");
        pat_panic_msg(msg);
    }
}

static void *box_task(TaskData *td) {
    Obj *o = box(TAG_TASK);
    o->u.t = td;
    return o;
}

void *pat_task_join(void *task) {
    Obj *o = (Obj *)task;
    if (o->tag != TAG_TASK) pat_panic_msg("TypeError: join() on non-task");
    return task_outcome((TaskData *)o->u.t);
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
    pthread_mutex_lock(&g_pool_mu);
    pool_wait_begin();
    pthread_mutex_unlock(&g_pool_mu);
    pthread_cond_wait(cv, &ch->m);
    pthread_mutex_lock(&g_pool_mu);
    pool_wait_end();
    pool_quiet_check();
    pthread_mutex_unlock(&g_pool_mu);
}

/* send: wait while full; the slot to write the item to (the channel
 * stays locked until pat_chan_commit). A closed channel panics. */
int64_t pat_chan_reserve(int64_t c) {
    ChanData *ch = (ChanData *)(intptr_t)c;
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

void pat_chan_commit(int64_t c) {
    ChanData *ch = (ChanData *)(intptr_t)c;
    ch->len++;
    pthread_cond_broadcast(&ch->can_recv);
    pthread_mutex_unlock(&ch->m);
}

/* recv (block 1) / try_recv (block 0): the oldest item's slot to read
 * (the channel stays locked until pat_chan_taken), or 0 when there is
 * none to give: closed and drained, or empty for try_recv */
int64_t pat_chan_take(int64_t c, int64_t block) {
    ChanData *ch = (ChanData *)(intptr_t)c;
    pthread_mutex_lock(&ch->m);
    while (block && ch->len == 0 && !ch->closed) chan_wait(ch, &ch->can_recv);
    if (ch->len == 0) {
        pthread_mutex_unlock(&ch->m);
        return 0;
    }
    return (int64_t)(intptr_t)&ch->ring[ch->head];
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

void *pat_future_new(void *tramp, Slot *args, int64_t nargs) {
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
static void *pat_future_drive(void *fut) {
    Obj *o = (Obj *)fut;
    if (o->tag != TAG_FUTURE) pat_panic_msg("TypeError: cannot drive non-future");
    FutureData *fd = (FutureData *)o->u.fu;
    PatTrampFn tramp = (PatTrampFn)fd->tramp;
    return p_of(tramp(NULL, fd->args, fd->nargs));
}

/* ----- the async executor: stackful coroutines over an event loop -----
 * `block_on(fut)` runs `fut` as the root coroutine of an executor (one
 * per thread) and loops: run the ready coroutines in FIFO order; when
 * none is ready, wait (poll) for the earliest timer or a watched socket
 * and wake the coroutines it concerns (expired timers first, by
 * deadline then registration; then sockets in registration order).
 * `await` runs a future inline, on the current coroutine's stack; only
 * `gather` starts coroutines (one per future, run concurrently), and
 * only the leaf operations (sleep, socket reads/writes/accepts,
 * connects) suspend: they register what they wait for and switch back
 * to the scheduler. Each coroutine has its own mmap'ed stack (a guard
 * page below), freed when it finishes. */

#define CORO_STACK_SIZE (2 * 1024 * 1024)


typedef struct Waiter {
    Coro *coro;
    int64_t seq;
    double deadline;       /* a timer: the monotonic time it fires at */
    int fd, events;        /* a socket wait: the fd and POLLIN/POLLOUT */
    int fd2;               /* a second fd that wakes it when readable (-1: none) */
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
    int64_t seq;
    uint64_t id;           /* unique among the executors (std.future's Event) */
    Exec *outer;           /* the executor this one's block_on was called in */
};

/* the context switch: save the callee-saved registers on the current
 * stack, store its pointer in *save, load `to` and restore from it */
void pat_coro_switch(void **save, void *to);
void pat_coro_main(Coro *c);
void *pat_await(void *v);
#ifndef PAT_WASM_CORO
#if defined(__APPLE__)
#define CORO_SYM(n) "_" #n
#else
#define CORO_SYM(n) #n
#endif
#if defined(__aarch64__)
__asm__(
    ".text\n.p2align 2\n.globl " CORO_SYM(pat_coro_switch) "\n" CORO_SYM(pat_coro_switch) ":\n"
    "  sub sp, sp, #176\n"
    "  stp x19, x20, [sp, #0]\n  stp x21, x22, [sp, #16]\n  stp x23, x24, [sp, #32]\n"
    "  stp x25, x26, [sp, #48]\n  stp x27, x28, [sp, #64]\n  stp x29, x30, [sp, #80]\n"
    "  stp d8, d9, [sp, #96]\n  stp d10, d11, [sp, #112]\n  stp d12, d13, [sp, #128]\n  stp d14, d15, [sp, #144]\n"
    "  mov x2, sp\n  str x2, [x0]\n  mov sp, x1\n"
    "  ldp x19, x20, [sp, #0]\n  ldp x21, x22, [sp, #16]\n  ldp x23, x24, [sp, #32]\n"
    "  ldp x25, x26, [sp, #48]\n  ldp x27, x28, [sp, #64]\n  ldp x29, x30, [sp, #80]\n"
    "  ldp d8, d9, [sp, #96]\n  ldp d10, d11, [sp, #112]\n  ldp d12, d13, [sp, #128]\n  ldp d14, d15, [sp, #144]\n"
    "  add sp, sp, #176\n  ret\n"
    ".p2align 2\n" CORO_SYM(pat_coro_boot) ":\n"
    "  mov x0, x19\n  bl " CORO_SYM(pat_coro_main) "\n  brk #0\n"
    ".p2align 2\n" CORO_SYM(pat_gen_boot) ":\n"
    "  mov x0, x19\n  bl " CORO_SYM(pat_gen_main) "\n  brk #0\n");
#elif defined(__x86_64__)
__asm__(
    ".text\n.p2align 4\n.globl " CORO_SYM(pat_coro_switch) "\n" CORO_SYM(pat_coro_switch) ":\n"
    "  pushq %rbp\n  pushq %rbx\n  pushq %r12\n  pushq %r13\n  pushq %r14\n  pushq %r15\n"
    "  movq %rsp, (%rdi)\n  movq %rsi, %rsp\n"
    "  popq %r15\n  popq %r14\n  popq %r13\n  popq %r12\n  popq %rbx\n  popq %rbp\n  ret\n"
    ".p2align 4\n" CORO_SYM(pat_coro_boot) ":\n"
    "  movq %r12, %rdi\n  call " CORO_SYM(pat_coro_main) "\n  ud2\n"
    ".p2align 4\n" CORO_SYM(pat_gen_boot) ":\n"
    "  movq %r12, %rdi\n  call " CORO_SYM(pat_gen_main) "\n  ud2\n");
#else
#error "async coroutines: unsupported architecture (aarch64 and x86_64 only)"
#endif
extern char pat_coro_boot[] __asm__(CORO_SYM(pat_coro_boot));
extern char pat_gen_boot[] __asm__(CORO_SYM(pat_gen_boot));
#else
typedef struct GenData GenData;
void pat_gen_main(GenData *g);
static void co_coro_boot(void *c) { pat_coro_main((Coro *)c); }
static void co_gen_boot(void *g) { pat_gen_main((GenData *)g); }
#define pat_coro_boot co_coro_boot
#define pat_gen_boot co_gen_boot
#endif

#if defined(__SANITIZE_ADDRESS__)
void __sanitizer_start_switch_fiber(void **fake_stack_save, const void *bottom, size_t size);
void __sanitizer_finish_switch_fiber(void *fake_stack_save, const void **bottom_old, size_t *size_old);
#endif

static double mono_now(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec + (double)ts.tv_nsec / 1e9;
}

#ifndef PAT_WASM_CORO
/* the stacks of finished coroutines, kept for the thread's next ones (a
 * mapping, its guard page and its first faults cost more than a short
 * coroutine's run) */
#define CORO_STACK_CACHE 16
static PAT_TLS void *t_stacks[CORO_STACK_CACHE];
static PAT_TLS int t_nstacks = 0;

/* a coroutine stack (CORO_STACK_SIZE, a guard page below): a cached
 * one, else a new mapping */
static void *stack_take(void) {
    if (t_nstacks > 0) return t_stacks[--t_nstacks];
    size_t page = (size_t)sysconf(_SC_PAGESIZE);
    void *stack = mmap(NULL, CORO_STACK_SIZE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (stack == MAP_FAILED) pat_panic_msg("out of memory (coroutine stack)");
    mprotect(stack, page, PROT_NONE); /* the guard page: an overflow faults */
    return stack;
}

static void stack_give(void *stack) {
    if (t_nstacks < CORO_STACK_CACHE) t_stacks[t_nstacks++] = stack;
    else munmap(stack, CORO_STACK_SIZE);
}

/* the first frame of a stack: the first switch to it restores `arg`
 * (x19 / r12) and returns to `boot`, which calls the body with it */
static void *stack_first_frame(void *stack, void *arg, void *boot) {
    uintptr_t top = ((uintptr_t)stack + CORO_STACK_SIZE) & ~(uintptr_t)15;
#if defined(__aarch64__)
    void **frame = (void **)(top - 176);
    memset(frame, 0, 176);
    frame[0] = arg;                        /* x19 */
    frame[11] = boot;                      /* x30: where the first switch returns */
#else
    void **frame = (void **)(top - 56);
    memset(frame, 0, 56);
    frame[3] = arg;                        /* r12 */
    frame[6] = boot;                       /* the return address */
#endif
    return frame;
}

#else
/* the stacks of coroutines and generators: blocks holding a context
 * (stack_first_frame), its unwind buffer and its shadow stack, kept for
 * the next ones */
#define CORO_STACK_CACHE 16
static void *t_stacks[CORO_STACK_CACHE];
static int t_nstacks = 0;

static void *stack_take(void) {
    if (t_nstacks > 0) return t_stacks[--t_nstacks];
    void *stack = malloc(CORO_STACK_SIZE);
    if (!stack) pat_panic_msg("out of memory (coroutine stack)");
    return stack;
}

static void stack_give(void *stack) {
    if (t_nstacks < CORO_STACK_CACHE) t_stacks[t_nstacks++] = stack;
    else free(stack);
}

/* a context on the block, entering `boot` with `arg` */
static void *stack_first_frame(void *stack, void *arg, void *boot) {
    return ctx_init(stack, CORO_STACK_SIZE, (void (*)(void *))boot, arg);
}

#endif

static Coro *coro_new(void *fut) {
    Coro *c = (Coro *)calloc(1, sizeof(Coro));
    if (!c) pat_panic_msg("out of memory");
    c->stack_size = CORO_STACK_SIZE;
    c->stack = stack_take();
    c->fut = pat_retain(fut);
    c->sp = stack_first_frame(c->stack, c, (void *)pat_coro_boot);
    return c;
}

static void coro_free(Coro *c) {
    if (c->stack) stack_give(c->stack);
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
    out_before_report();
    pat_error_report("detached future failed: ", ed->npayload > 0 ? ed->payload[0].p : pat_box_none());
}

/* a coroutine's body: drive its future (or wait for a task), then hand
 * the result over and leave for good */
void pat_coro_main(Coro *c) {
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

/* wait for the earliest timer or a watched socket, then wake: expired
 * timers (in order), then ready sockets (in registration order) */
static void exec_wait(Exec *ex) {
    if (!ex->timers && !ex->fds) pat_panic_msg("deadlock: every future is waiting and nothing can wake one");
    int nfds = 0;
    for (Waiter *w = ex->fds; w; w = w->next) nfds += w->fd2 >= 0 ? 2 : 1;
    struct pollfd *pfds = (struct pollfd *)calloc((size_t)(nfds > 0 ? nfds : 1), sizeof(struct pollfd));
    int i = 0;
    for (Waiter *w = ex->fds; w; w = w->next) {
        pfds[i].fd = w->fd;
        pfds[i].events = (short)w->events;
        i++;
        if (w->fd2 >= 0) {
            pfds[i].fd = w->fd2;
            pfds[i].events = POLLIN;
            i++;
        }
    }
    int timeout = -1;
    if (ex->timers) {
        double ms = (ex->timers->deadline - mono_now()) * 1000.0;
        timeout = ms <= 0 ? 0 : (int)ms + 1;
    }
#ifdef PAT_WASM_CORO
    /* the pool's green threads run while this one would wait (a task a
     * future awaits progresses only then); then a look, not a wait */
    if (gt_ready_head) {
        gt_yield();
        timeout = 0;
    }
#endif
    int r = poll(pfds, (nfds_t)nfds, timeout);
    if (r < 0 && errno != EINTR) pat_panic_msg("poll failed");
    double now = mono_now();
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
        } else if (r > 0 && (pfds[i].revents || (n == 2 && pfds[i + 1].revents))) {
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
    free(pfds);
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

/* ----- generators (spec/types.md, Generators) -----
 * A generator runs its body (`__genbody_f`'s trampoline, src/mir_gen.rs)
 * on a coroutine stack of its own, taken at its first resume and given
 * back when the body ends. `next()` switches to it; a `yield` stores
 * the item and switches back. The item is the payload bits of the
 * item type's storage kind (a raw scalar), or an owned box ('b').
 * `throw(e)` and `close()` resume it with an error the `yield` raises
 * (close's is a GeneratorExit); a generator dropped while it waits at a
 * `yield` is closed, so its `finally` blocks run and its frames release
 * what they hold. A panic inside, under a panic boundary of the
 * resumer's (t_panic_jmp), ends the generator and panics again in the
 * resumer. */

enum { GEN_FRESH, GEN_SUSPENDED, GEN_RUNNING, GEN_DONE };

typedef struct GenData {
    void *tramp;
    Slot *args;
    int64_t nargs;
    char kind;             /* the items' storage kind */
    int state;
    void *sp;              /* its saved stack pointer while switched out */
    void *caller_sp;       /* the resumer's, while it runs */
    void *stack;           /* NULL until its first resume, after its end */
    int64_t item;          /* the last yield's item, until taken */
    int has_item;
    void *thrown;          /* the error its yield raises when resumed (owned) */
    void *error;           /* the error its body ended with (owned) */
    char *panic;           /* the message of a panic inside */
    struct GenData *prev;  /* the generator running when it was resumed */
    PatFrame *frames;      /* the resumer's panic frames, while it runs */
    PatFrame *sframes;     /* its own panic frames, while suspended */
#ifdef PAT_WASM_CORO
    PatCatch catchrec;     /* its panic boundary (pat_catch_panic ends it) */
#else
    jmp_buf jb;            /* its panic boundary (its body's start) */
#endif
#if defined(__SANITIZE_ADDRESS__)
    void *fake_stack;
    const void *caller_bottom;
    size_t caller_size;
#endif
} GenData;

/* the running generator of the thread */
static PAT_TLS GenData *t_gen;

void pat_gen_main(GenData *g);

void *pat_gen_new(void *tramp, Slot *args, int64_t nargs, int64_t kind) {
    Obj *o = box(TAG_GEN);
    GenData *g = (GenData *)calloc(1, sizeof(GenData));
    if (!g) pat_panic_msg("out of memory");
    g->tramp = tramp;
    g->nargs = nargs;
    g->kind = (char)kind;
    g->args = (Slot *)malloc((size_t)(nargs > 0 ? nargs : 1) * sizeof(Slot));
    if (!g->args) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < nargs; i++) g->args[i] = slot_ptr(pat_retain(args[i].p));
    g->state = GEN_FRESH;
    o->u.gen = g;
    return o;
}

/* the body, on the generator's stack: run to its end, then back to the
 * resumer for good */
void pat_gen_main(GenData *g) {
#if defined(__SANITIZE_ADDRESS__)
    __sanitizer_finish_switch_fiber(NULL, &g->caller_bottom, &g->caller_size);
#endif
#ifdef PAT_WASM_CORO
    {
#else
    if (setjmp(g->jb) == 0) {
#endif
        Obj *r = (Obj *)p_of(((PatTrampFn)g->tramp)(NULL, g->args, g->nargs));
        if (r && r->tag == TAG_ENUM) {
            EnumData *ed = (EnumData *)r->u.e;
            if (ed->vid == VID_ERR) g->error = pat_retain(ed->npayload > 0 ? ed->payload[0].p : pat_box_none());
        }
        if (r) pat_release(r);
#ifdef PAT_WASM_CORO
    }
#else
    } else {
        g->panic = t_panic_msg;
        t_panic_msg = NULL;
    }
#endif
    g->state = GEN_DONE;
    g->sframes = t_frames;
    t_frames = g->frames;
#if defined(__SANITIZE_ADDRESS__)
    __sanitizer_start_switch_fiber(NULL, g->caller_bottom, g->caller_size);
#endif
    pat_coro_switch(&g->sp, g->caller_sp);
}

/* run the generator until it yields (1: its item is ready), ends (0) or
 * fails (2: its error in g->error) */
static int gen_run(GenData *g) {
    if (g->state == GEN_RUNNING) pat_panic_msg("ValueError: generator already executing");
    if (g->state == GEN_DONE) return 0;
    if (g->has_item) {
        if (g->kind == 'b') pat_release((void *)(intptr_t)g->item);
        g->has_item = 0;
    }
    if (g->state == GEN_FRESH) {
        g->stack = stack_take();
        g->sp = stack_first_frame(g->stack, g, (void *)pat_gen_boot);
    }
    g->state = GEN_RUNNING;
    g->prev = t_gen;
    t_gen = g;
    /* its panic frames in, the resumer's out (pat_gen_yield and the
     * body's end swap them back; a panic ends here with the resumer's) */
    g->frames = t_frames;
    t_frames = g->sframes;
#ifdef PAT_WASM_CORO
    PatCatch *saved_catch = t_catch;
    g->catchrec.gen = g;
    t_catch = saved_catch ? &g->catchrec : NULL;
#else
    jmp_buf *saved_jmp = t_panic_jmp;
    t_panic_jmp = saved_jmp ? &g->jb : NULL;
#endif
#if defined(__SANITIZE_ADDRESS__)
    void *fake = NULL;
    __sanitizer_start_switch_fiber(&fake, (char *)g->stack, CORO_STACK_SIZE);
#endif
    pat_coro_switch(&g->caller_sp, g->sp);
#if defined(__SANITIZE_ADDRESS__)
    __sanitizer_finish_switch_fiber(fake, NULL, NULL);
#endif
#ifdef PAT_WASM_CORO
    t_catch = saved_catch;
#else
    t_panic_jmp = saved_jmp;
#endif
    t_frames = g->frames;
    t_gen = g->prev;
    if (g->state != GEN_DONE) return 1;
    stack_give(g->stack);
    g->stack = NULL;
    if (g->panic) {
        /* the resumer panics again with the text, which it now owns */
        char *m = g->panic;
        g->panic = NULL;
        pat_panic_take(m);
    }
    return g->error ? 2 : 0;
}

/* `yield item` in the running generator: back to its resumer; the error
 * to raise at the yield when it resumes (owned), or NULL */
void *pat_gen_yield(int64_t item) {
    GenData *g = t_gen;
    if (!g) pat_panic_msg("RuntimeError: yield outside a running generator");
    g->item = item;
    g->has_item = 1;
    g->state = GEN_SUSPENDED;
    g->sframes = t_frames;
    t_frames = g->frames;
#if defined(__SANITIZE_ADDRESS__)
    __sanitizer_start_switch_fiber(&g->fake_stack, g->caller_bottom, g->caller_size);
#endif
    pat_coro_switch(&g->sp, g->caller_sp);
#if defined(__SANITIZE_ADDRESS__)
    __sanitizer_finish_switch_fiber(g->fake_stack, &g->caller_bottom, &g->caller_size);
#endif
    void *e = g->thrown;
    g->thrown = NULL;
    return e;
}

static GenData *gen_of(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag != TAG_GEN) pat_panic_msg("TypeError: not a generator");
    return (GenData *)o->u.gen;
}

/* `for x in gen` (src/mir_gen.rs): 1 an item, 0 the end, 2 an error
 * (pat_gen_take_error) */
int64_t pat_gen_resume(void *gen) { return gen_run(gen_of(gen)); }

/* the error the generator ended with (owned) */
void *pat_gen_take_error(void *gen) {
    GenData *g = gen_of(gen);
    void *e = g->error;
    g->error = NULL;
    return e ? e : pat_exception_new("RuntimeError", NULL);
}

/* the item of the last yield: its payload bits, or an owned box */
int64_t pat_gen_value(void *gen) {
    GenData *g = gen_of(gen);
    g->has_item = 0;
    return g->item;
}

/* the storage kind of its items */
int64_t pat_gen_kind(void *gen) { return gen_of(gen)->kind; }

/* list(g) of a generator: Ok(its items until its end, in a list of its
 * items' storage kind), or Err(the error it ended with) */
void *pat_gen_list(void *gen) {
    void *l = pat_list_new();
    ListData *ld = (ListData *)((Obj *)l)->u.l;
    ld->kind = (char)pat_gen_kind(gen);
    for (;;) {
        int64_t st = pat_gen_resume(gen);
        if (st == 0) return pat_result_ok(l);
        if (st == 2) {
            pat_release(l);
            return pat_result_err(pat_gen_take_error(gen));
        }
        int64_t w = pat_gen_value(gen);
        list_grow(ld);
        ld->items[ld->len++] = ld->kind != 'b' ? slot_bits(w) : slot_ptr((void *)(intptr_t)w);
    }
}

/* the item as an owned box */
static void *gen_item_box(GenData *g) {
    g->has_item = 0;
    if (g->kind == 'b') return (void *)(intptr_t)g->item;
    return box_of_bits(g->kind, g->item);
}

/* a run's outcome as next() gives it: Ok(Some(item)), Ok(None) at the
 * end, Err(e) */
static void *gen_outcome(GenData *g, int st) {
    if (st == 1) {
        Slot one[1] = { slot_ptr(gen_item_box(g)) };
        return pat_result_ok(pat_enum_new("Option", "Some", one, 1));
    }
    if (st == 0) return pat_result_ok(pat_enum_new("Option", "None", NULL, 0));
    void *e = g->error;
    g->error = NULL;
    return pat_result_err(e);
}

static void *gen_next_result(void *gen) {
    GenData *g = gen_of(gen);
    return gen_outcome(g, gen_run(g));
}

/* close(): GeneratorExit raised at the yield it waits at; NULL, or the
 * other error it ended with (owned). Yielding again is a fault. */
static void *gen_close(GenData *g) {
    if (g->state == GEN_FRESH) g->state = GEN_DONE;
    if (g->state != GEN_SUSPENDED) return NULL;
    g->thrown = pat_exception_new("GeneratorExit", NULL);
    int st = gen_run(g);
    if (st == 1) pat_panic_msg("RuntimeError: generator ignored GeneratorExit");
    if (st == 0) return NULL;
    void *e = g->error;
    g->error = NULL;
    if (pat_error_is(e, "GeneratorExit")) {
        pat_release(e);
        return NULL;
    }
    return e;
}

/* the generator's methods (pat_call_method): a Result each */
static void *gen_method(void *recv, const char *name, Slot *args) {
    GenData *g = gen_of(recv);
    if (strcmp(name, "next") == 0) return gen_outcome(g, gen_run(g));
    if (strcmp(name, "throw") == 0) {
        void *e = args[0].p;
        /* a generator not started, or ended, raises it at once (and is
         * ended) */
        if (g->state == GEN_FRESH || g->state == GEN_DONE) {
            g->state = GEN_DONE;
            return pat_result_err(pat_retain(e));
        }
        g->thrown = pat_retain(e);
        return gen_outcome(g, gen_run(g));
    }
    if (strcmp(name, "close") == 0) {
        void *e = gen_close(g);
        return e ? pat_result_err(e) : pat_result_ok(pat_box_none());
    }
    return NULL;
}

/* the box's destruction: a generator waiting at a yield is closed first
 * (an error its close raises is reported, never swallowed) */
static void gen_free(void *gd) {
    GenData *g = (GenData *)gd;
    if (g->state == GEN_SUSPENDED) {
        void *e = gen_close(g);
        if (e) {
            out_before_report();
            pat_error_report("generator closed with an error: ", e);
            pat_release(e);
        }
    }
    /* (dropped by its own body while it runs: it stays) */
    if (g->state == GEN_RUNNING) return;
    if (g->has_item && g->kind == 'b') pat_release((void *)(intptr_t)g->item);
    if (g->thrown) pat_release(g->thrown);
    if (g->error) pat_release(g->error);
    if (g->stack) stack_give(g->stack);
    for (int64_t i = 0; i < g->nargs; i++) pat_release(g->args[i].p);
    free(g->args);
    free(g);
}

/* a leaf operation waits for a socket, or for fd2 to be readable when
 * it is not -1 (outside an executor: blocks on them) */
static void aio_wait_fd2(int fd, int events, int fd2) {
    Exec *ex = t_exec;
    if (ex && ex->current) {
        exec_add_fd(ex, ex->current, fd, events, fd2);
        coro_suspend();
    } else {
        struct pollfd p[2] = { { fd, (short)events, 0 }, { fd2, POLLIN, 0 } };
        poll(p, fd2 >= 0 ? 2 : 1, -1);
    }
}

static void aio_wait_fd(int fd, int events) { aio_wait_fd2(fd, events, -1); }

#ifndef __wasi__
/* wait until a socket is ready or `seconds` have passed (no limit when
 * negative): 1 when it is ready, 0 when the time ran out. In an
 * executor, the coroutine waits on both (paired waiters: the first to
 * fire wakes it and removes the other); outside one, poll. */
static int aio_wait_fd_for(int fd, int events, double seconds) {
    if (seconds < 0) {
        aio_wait_fd(fd, events);
        return 1;
    }
    double deadline = mono_now() + seconds;
    Exec *ex = t_exec;
    for (;;) {
        struct pollfd p = { fd, (short)events, 0 };
        double left = deadline - mono_now();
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

/* wait for a pool task without blocking the event loop: check it every
 * millisecond (outside an executor: join it) */
static void *aio_task_outcome(TaskData *t) {
    Exec *ex = t_exec;
    if (ex && ex->current) {
        for (;;) {
            pthread_mutex_lock(&g_pool_mu);
            int done = t->state == 2;
            pthread_mutex_unlock(&g_pool_mu);
            if (done) break;
            exec_add_timer(ex, ex->current, mono_now() + 0.001);
            coro_suspend();
        }
    }
    return task_outcome(t);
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
    snprintf(buf, sizeof buf, "TypeError: cannot await %s", pat_type_name(v));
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
        exec_add_timer(ex, ex->current, mono_now() + secs);
        coro_suspend();
    } else if (secs > 0) {
        struct timespec ts = { (time_t)secs, (long)((secs - (double)(time_t)secs) * 1e9) };
        nanosleep(&ts, NULL);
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
        snprintf(msg, sizeof msg, "RuntimeError: the future started by spawn_local at %s was dropped without await or detach()", site ? site : "?");
        pat_panic_msg(msg);
    }
    return 1;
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

#ifndef __wasi__
#include <sys/stat.h>
/* ----- std.net's platform layer (runtime/std/net.pat has the rest) -----
 * What differs between C libraries: resolving a host and opening a
 * socket (`getaddrinfo`, the socket addresses), making one non-blocking
 * without SIGPIPE, and errno. */

/* non-blocking, no SIGPIPE: the flags `send` takes on this socket */
int64_t pat_sock_prepare(int64_t fd) {
    fcntl((int)fd, F_SETFL, fcntl((int)fd, F_GETFL, 0) | O_NONBLOCK);
#ifdef SO_NOSIGPIPE
    int one = 1;
    setsockopt((int)fd, SOL_SOCKET, SO_NOSIGPIPE, &one, sizeof one);
#endif
#ifdef MSG_NOSIGNAL
    return MSG_NOSIGNAL;
#else
    return 0;
#endif
}

/* after a socket call failed: wait until the socket is ready (suspending
 * the running coroutine) and return 0 when it would have blocked, else
 * return errno */
int64_t pat_sock_wait(int64_t fd, int64_t write) {
    int e = errno;
    if (e != EAGAIN && e != EWOULDBLOCK && e != EINTR) return e;
    aio_wait_fd((int)fd, write ? POLLOUT : POLLIN);
    return 0;
}

/* `pat_sock_wait` up to a deadline, a pat_perf_counter time (negative:
 * none): -1 once it has passed. A deadline here, not the seconds left:
 * errno is read first, before the clock (or anything else) is */
int64_t pat_sock_wait_until(int64_t fd, int64_t write, double deadline) {
    int e = errno;
    if (e != EAGAIN && e != EWOULDBLOCK && e != EINTR) return e;
    int events = write ? POLLOUT : POLLIN;
    if (deadline < 0) {
        aio_wait_fd((int)fd, events);
        return 0;
    }
    double left = deadline - mono_now();
    return left > 0 && aio_wait_fd_for((int)fd, events, left) ? 0 : -1;
}

/* wait until a socket can be read (write 0) or written (1), for at
 * most `seconds` (no limit when negative), suspending the running
 * coroutine: 0 when it is ready, 1 when the time ran out. The caller
 * tried the operation first (std.net's TLS: mbedTLS said what it
 * waits for), so errno is not read. */
int64_t pat_sock_wait_for(int64_t fd, int64_t write, double seconds) {
    return aio_wait_fd_for((int)fd, write ? POLLOUT : POLLIN, seconds) ? 0 : 1;
}

static int64_t sock_open(const char *host, int64_t port, int64_t listener, double seconds);

/* a non-blocking socket to host:port: connected (waiting for the
 * connection), or bound and listening; -errno when that fails */
int64_t pat_sock_open(const char *host, int64_t port, int64_t listener) { return sock_open(host, port, listener, -1); }

/* a non-blocking socket connected to host:port, each address given at
 * most `seconds` to accept the connection (no limit when negative):
 * the descriptor, or -errno (ETIMEDOUT when the time ran out) */
int64_t pat_sock_connect_for(const char *host, int64_t port, double seconds) { return sock_open(host, port, 0, seconds); }

static int64_t sock_open(const char *host, int64_t port, int64_t listener, double seconds) {
    /* a TCP port is 0 to 65535 (getaddrinfo would read 65537 as 1 on
       some systems) */
    if (port < 0 || port > 65535) return -EINVAL;
    char ports[32];
    snprintf(ports, sizeof ports, "%lld", (long long)port);
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    if (listener) hints.ai_flags = AI_PASSIVE;
    if (getaddrinfo(host, ports, &hints, &res) != 0) return -ENOENT;
    int fd = -1, err = ECONNREFUSED;
    if (listener) {
        fd = socket(res->ai_family, res->ai_socktype, res->ai_protocol);
        int one = 1;
        if (fd < 0 || setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one) < 0 ||
            bind(fd, res->ai_addr, res->ai_addrlen) < 0 || listen(fd, 128) < 0) {
            err = errno;
            if (fd >= 0) close(fd);
            fd = -1;
        } else {
            pat_sock_prepare(fd);
        }
    } else {
        for (struct addrinfo *a = res; a; a = a->ai_next) {
            fd = socket(a->ai_family, a->ai_socktype, a->ai_protocol);
            if (fd < 0) {
                err = errno;
                continue;
            }
            pat_sock_prepare(fd);
            if (connect(fd, a->ai_addr, a->ai_addrlen) == 0) break;
            if (errno == EINPROGRESS) {
                if (!aio_wait_fd_for(fd, POLLOUT, seconds)) {
                    err = ETIMEDOUT;
                    close(fd);
                    fd = -1;
                    continue;
                }
                int so = 0;
                socklen_t len = sizeof so;
                getsockopt(fd, SOL_SOCKET, SO_ERROR, &so, &len);
                if (so == 0) break;
                err = so;
            } else {
                err = errno;
            }
            close(fd);
            fd = -1;
        }
    }
    freeaddrinfo(res);
    return fd < 0 ? -err : fd;
}

/* A non-blocking Unix domain stream socket at a path, connected or
 * bound and listening (an existing path is EADDRINUSE: the caller
 * removes a stale one). The descriptor, or -errno. */
int64_t pat_sock_open_unix(const char *path, int64_t listener) {
    struct sockaddr_un a;
    memset(&a, 0, sizeof a);
    a.sun_family = AF_UNIX;
    if (strlen(path) >= sizeof a.sun_path) return -ENAMETOOLONG;
    strcpy(a.sun_path, path);
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) return -errno;
    pat_sock_prepare(fd);
    if (listener) {
        if (bind(fd, (struct sockaddr *)&a, sizeof a) < 0 || listen(fd, 128) < 0) {
            int e = errno;
            close(fd);
            return -e;
        }
        return fd;
    }
    if (connect(fd, (struct sockaddr *)&a, sizeof a) == 0) return fd;
    int e = errno;
    if (e == EINPROGRESS || e == EAGAIN) {
        aio_wait_fd(fd, POLLOUT);
        int so = 0;
        socklen_t len = sizeof so;
        getsockopt(fd, SOL_SOCKET, SO_ERROR, &so, &len);
        if (so == 0) return fd;
        e = so;
    }
    close(fd);
    return -e;
}

/* A non-blocking Unix domain stream socket listening at a path with the
 * permission bits `mode` from its creation: bound in a new private
 * (0700) directory beside the path, given the mode there, then linked
 * into place (link, unlike rename, refuses an existing path, as bind
 * does: EADDRINUSE) and its temporary name removed. Nobody reaches it
 * before it has its mode, and the process's umask is left alone (a
 * change of it would race with every other thread creating a file).
 * The descriptor, or -errno. */
int64_t pat_sock_listen_unix_mode(const char *path, int64_t mode) {
    struct sockaddr_un a;
    if (strlen(path) >= sizeof a.sun_path) return -ENAMETOOLONG;
    const char *slash = strrchr(path, '/');
    size_t dlen = slash ? (size_t)(slash - path) + 1 : 0;
    /* <dir>/.patXXXXXX and <dir>/.patXXXXXX/s */
    char dir[sizeof a.sun_path + 16], tmp[sizeof dir + 2];
    memcpy(dir, path, dlen);
    strcpy(dir + dlen, ".patXXXXXX");
    if (strlen(dir) + 2 >= sizeof a.sun_path) return -ENAMETOOLONG;
    if (!mkdtemp(dir)) return -errno;
    snprintf(tmp, sizeof tmp, "%s/s", dir);
    memset(&a, 0, sizeof a);
    a.sun_family = AF_UNIX;
    strcpy(a.sun_path, tmp);
    int e = 0;
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) {
        e = errno;
        rmdir(dir);
        return -e;
    }
    pat_sock_prepare(fd);
    if (bind(fd, (struct sockaddr *)&a, sizeof a) < 0 || chmod(tmp, (mode_t)(mode & 07777)) < 0 || listen(fd, 128) < 0) {
        e = errno;
    } else if (link(tmp, path) < 0) {
        e = errno;
        if (e == EEXIST) e = EADDRINUSE;
        /* a file system without hard links: rename, after a look (the
         * one moment another process could create the path meanwhile) */
        else if (e == EPERM || e == ENOTSUP || e == EOPNOTSUPP) {
            struct stat st;
            if (lstat(path, &st) == 0) e = EADDRINUSE;
            else if (rename(tmp, path) < 0) e = errno;
            else e = 0;
        }
    }
    unlink(tmp);
    rmdir(dir);
    if (e) {
        close(fd);
        return -e;
    }
    return fd;
}

/* 1 when a socket is a Unix domain one, 0 when not, -errno */
int64_t pat_sock_is_unix(int64_t fd) {
    struct sockaddr_storage a;
    socklen_t len = sizeof a;
    memset(&a, 0, sizeof a);
    if (getsockname((int)fd, (struct sockaddr *)&a, &len) < 0) return -errno;
    return a.ss_family == AF_UNIX;
}

#if defined(__linux__) && !defined(SO_PEERCRED)
#define SO_PEERCRED 17
#endif

/* the user id of a connected Unix domain socket's peer (getpeereid on
 * the BSDs and macOS, SO_PEERCRED on Linux), or -errno */
int64_t pat_sock_peer_uid(int64_t fd) {
#if defined(__linux__)
    /* struct ucred, declared only under _GNU_SOURCE */
    struct { int32_t pid; uint32_t uid; uint32_t gid; } cr;
    socklen_t len = sizeof cr;
    if (getsockopt((int)fd, SOL_SOCKET, SO_PEERCRED, &cr, &len) < 0) return -errno;
    return (int64_t)cr.uid;
#else
    uid_t uid;
    gid_t gid;
    if (getpeereid((int)fd, &uid, &gid) < 0) return -errno;
    return (int64_t)uid;
#endif
}

/* a connected socket's address (peer 1: the other end's, 0: its own):
 * the host as text into `buf` (at least 128 bytes: a numeric IPv4 or
 * IPv6 address, a Unix domain socket's path, "" for an unnamed one) and
 * the port as the result (0 for a Unix domain socket), or -errno */
int64_t pat_sock_addr(int64_t fd, int64_t peer, uint8_t *buf) {
    struct sockaddr_storage a;
    socklen_t len = sizeof a;
    memset(&a, 0, sizeof a);
    buf[0] = 0;
    int r = peer ? getpeername((int)fd, (struct sockaddr *)&a, &len) : getsockname((int)fd, (struct sockaddr *)&a, &len);
    if (r < 0) return -errno;
    if (a.ss_family == AF_UNIX) {
        struct sockaddr_un *u = (struct sockaddr_un *)&a;
        size_t off = offsetof(struct sockaddr_un, sun_path);
        size_t n = len > off ? strnlen(u->sun_path, len - off) : 0;
        if (n > 127) n = 127;
        memcpy(buf, u->sun_path, n);
        buf[n] = 0;
        return 0;
    }
    char serv[16];
    int e = getnameinfo((struct sockaddr *)&a, len, (char *)buf, 128, serv, sizeof serv, NI_NUMERICHOST | NI_NUMERICSERV);
    if (e != 0) return -EINVAL;
    return atoll(serv);
}

/* std.process's getuid(): the real user id of this process */
int64_t pat_getuid(void) { return (int64_t)getuid(); }

#endif /* !__wasi__: std.net */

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
        void *r = task_outcome(tasks[i]);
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
static void pat_tasks_finish(void) {
    pthread_mutex_lock(&g_pool_mu);
    g_draining = 1;
    pthread_mutex_unlock(&g_pool_mu);
    for (TaskData *t = g_all_head; t; t = t->all_next) task_wait(t);
    out_before_report();
    for (TaskData *t = g_all_head; t; t = t->all_next) {
        if (t->joined) continue;
        if (t->panic) {
            fprintf(stderr, "detached task failed: panic: %s\n", t->panic);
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

#ifdef PAT_WASM_CORO
/* ----- wasm: green threads -----
 * The pool's threads, on the one thread: one runs until it waits (a
 * condition, a held mutex), then the next ready one runs. Nothing
 * preempts, so a mutex is a flag, waited for by letting the others
 * run. Everyone waiting with nobody ready is a deadlock, reported. */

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
    me->gen = t_gen;
    me->catchp = t_catch;
    me->panic_msg = t_panic_msg;
    me->frames = t_frames;
    me->floor = t_frames_floor;
    t_held = (GuardData **)n->held;
    t_nheld = n->nheld;
    t_capheld = n->capheld;
    t_exec = (Exec *)n->exec;
    t_gen = (GenData *)n->gen;
    t_catch = (PatCatch *)n->catchp;
    t_panic_msg = n->panic_msg;
    t_frames = (PatFrame *)n->frames;
    t_frames_floor = (PatFrame *)n->floor;
    gt_cur = n;
    ctx_switch(&me->ctx, n->ctx);
}

static void gt_yield(void) {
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
    g->ctx = ctx_new(4u << 20, gt_entry, g);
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

/* a panic under a boundary: a generator's ends the generator (its
 * resumer panics again); a call's hands its waiter the message. The
 * panicking context is never resumed. */
_Noreturn void pat_catch_panic(const char *msg) {
    PatCatch *k = t_catch;
    GenData *g = k->gen;
    if (g) {
        g->panic = strdup(msg);
        g->state = GEN_DONE;
        pat_coro_switch(&g->sp, g->caller_sp);
    } else {
        k->msg = strdup(msg);
        ctx_switch(NULL, k->waiter);
    }
    abort();
}

/* the program on the main green thread, from the base loop */
typedef struct {
    int argc;
    char **argv;
    Word (*mainf)(void);
    int64_t throws;
    int status;
} GtMain;

static int pat_run_program(int argc, char **argv, Word (*mainf)(void), int64_t throws);

static void gt_main_entry(void *a) {
    GtMain *m = (GtMain *)a;
    m->status = pat_run_program(m->argc, m->argv, m->mainf, m->throws);
}

static int gt_run_main(int argc, char **argv, Word (*mainf)(void), int64_t throws) {
    GtMain m = { argc, argv, mainf, throws, 0 };
    GThread *g = (GThread *)calloc(1, sizeof(GThread));
    if (!g) pat_panic_msg("out of memory");
    g->ctx = ctx_new(8u << 20, gt_main_entry, &m);
    gt_cur = g;
    co_base(g->ctx);
    return m.status;
}
#endif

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

/* ----- what the value model asks of the kinds above (internal.h) ----- */

/* On WASI without green threads there is no task, future, generator or
 * channel. */
#if !defined(__wasi__) || defined(PAT_WASM_CORO)
#define EXT_CORO 1
#endif

/* what a box holds, let go on the thread that released it last (core.c,
 * destroy: the count is pinned meanwhile, and the box freed after).
 * task_unbox and future_local_drop are calls: their panic text's buffer
 * stays out of a guard's drop */
void pat_ext_drop(void *box) {
    Obj *o = (Obj *)box;
    switch (o->tag) {
#ifdef EXT_CORO
    case TAG_TASK:
        task_unbox((TaskData *)o->u.t);
        break;
    case TAG_FUTURE: {
        FutureData *fd = (FutureData *)o->u.fu;
        future_local_drop(fd);
        for (int64_t i = 0; i < fd->nargs; i++) pat_release(fd->args[i].p);
        free(fd->args);
        free(fd);
        break;
    }
    case TAG_GEN:
        gen_free(o->u.gen);
        break;
    case TAG_CHAN:
        if (o->u.i) chan_free((ChanData *)(intptr_t)o->u.i);
        break;
#endif
    case TAG_ARC:
    case TAG_MUTEX:
    case TAG_RWLOCK: {
        int64_t *w = SYNC_W(o);
        if (w[4] == 'b') pat_release((void *)(intptr_t)w[3]);
        if (o->tag != TAG_ARC) {
            LockData *ld = (LockData *)(intptr_t)w[5];
            if (o->tag == TAG_MUTEX) pthread_mutex_destroy(&ld->m);
            else pthread_rwlock_destroy(&ld->rw);
            free(ld);
        }
        break;
    }
    case TAG_GUARD: {
        int64_t *w = SYNC_W(o);
        GuardData *gd = (GuardData *)(intptr_t)w[4];
        guard_release(gd);
        free(gd);
        pat_release((void *)(intptr_t)w[3]);
        break;
    }
    }
}

void pat_ext_display(void *box, Out *to) {
    Obj *x = (Obj *)box;
    switch (x->tag) {
#ifdef EXT_CORO
    case TAG_CHAN: out_fmt(to, "Channel(%lld)", (long long)pat_chan_len(x->u.i)); break;
#endif
    case TAG_TASK: out_str(to, "<task>"); break;
    case TAG_FUTURE: out_str(to, "<future>"); break;
    case TAG_GEN: out_str(to, "<generator>"); break;
    case TAG_ATOMIC: out_fmt(to, "Atomic(%lld)", (long long)pat_atomic_load((int64_t)(intptr_t)&x->u.i)); break;
    case TAG_GUARD:
    case TAG_ARC:
    case TAG_MUTEX:
    case TAG_RWLOCK: {
        /* a guard: its lock's value */
        void *holder = x->tag == TAG_GUARD ? (void *)(intptr_t)SYNC_W(x)[3] : (void *)x;
        int fresh;
        void *v = sync_value_box(holder, &fresh);
        if (x->tag == TAG_MUTEX || x->tag == TAG_RWLOCK) out_str(to, x->tag == TAG_MUTEX ? "Mutex(" : "RwLock(");
        display_to_stream(v, to);
        if (x->tag == TAG_MUTEX || x->tag == TAG_RWLOCK) out_str(to, ")");
        if (fresh) pat_release(v);
        break;
    }
    }
}

void *pat_ext_method(void *box, const char *name, Slot *args) {
#ifdef EXT_CORO
    switch (((Obj *)box)->tag) {
    case TAG_GEN: return gen_method(box, name, args);
    case TAG_TASK:
        if (strcmp(name, "join") == 0) return pat_task_join(box);
        if (strcmp(name, "detach") == 0) {
            pat_task_detach(box);
            return pat_result_ok(pat_box_none());
        }
        break;
    case TAG_FUTURE:
        if (strcmp(name, "detach") == 0) {
            pat_future_detach(box);
            return pat_result_ok(pat_box_none());
        }
        break;
    }
#endif
    return NULL;
}

int pat_ext_is_iterator(void *box) {
#ifdef EXT_CORO
    return ((Obj *)box)->tag == TAG_GEN;
#else
    return 0;
#endif
}

void *pat_ext_next(void *box) {
#ifdef EXT_CORO
    return gen_next_result(box);
#else
    return NULL;
#endif
}

/* ----- the stdlib's C helpers (std.fs is runtime/std/fs.pat) ----- */

/* unbox a boxed str argument */
static const char *str_arg(void *v, const char *what) {
    Obj *o = (Obj *)v;
    if (o->tag != TAG_STR) pat_panic_msg("TypeError: expected str");
    (void)what;
    return o->u.s;
}

/* Flush every stream before a file is opened, read, tested or removed
 * (runtime/std/fs.pat's module docstring says why). */
static void files_settle(void) { pat_files_settle(); }


/* ----- std.io ----- */

/* the word runtime/std/fs.pat keeps standard input's reader in */
int64_t *pat_stdin_cell(void) {
    static int64_t cell;
    return &cell;
}

#ifdef __linux__
#include <sys/ioctl.h>
/* a pty's master, whose reads give EIO once the program at the other side
 * has closed it */
static int is_pty_master(int fd) {
    unsigned int number;
    return ioctl(fd, TIOCGPTN, &number) == 0;
}
#else
static int is_pty_master(int fd) { (void)fd; return 0; }
#endif

/* what a File of runtime/std/fs.pat (and a plain file of std.gzip) reads
 * next: how many bytes, 0 at the end, or the errno of a failed read,
 * negated. A read that a signal interrupts starts again; a pty's master
 * ends when its other side is closed. */
int64_t pat_stream_read(int64_t fd, uint8_t *to, int64_t n) {
    for (;;) {
        ssize_t r = read((int)fd, to, (size_t)n);
        if (r >= 0) return (int64_t)r;
        if (errno == EINTR) continue;
        int e = errno ? errno : EIO; /* is_pty_master sets errno */
        if (e == EIO && is_pty_master((int)fd)) return 0;
        return -(int64_t)e;
    }
}


/* An array's extents as text in buf (cap bytes, NUL-terminated), each
 * followed by `sep`: "2, 3, " — less the last separator unless `keep`
 * is set, or a rank-1 array's (whose comma makes Python's tuple, "3,"),
 * whose space only goes. Returns the length, or -1 when the text does
 * not fit (nothing is written past buf). */
static int64_t extents_text(const ArrayData *ad, const char *sep, int keep, char *buf, size_t cap) {
    size_t at = 0;
    buf[0] = 0;
    for (int64_t d = 0; d < ad->rank; d++) {
        int n = snprintf(buf + at, cap - at, "%lld%s", (long long)ad->shape[d], sep);
        if (n < 0 || (size_t)n >= cap - at) {
            buf[0] = 0;
            return -1;
        }
        at += (size_t)n;
    }
    if (!keep && ad->rank > 0) {
        size_t drop = strlen(sep);
        if (ad->rank == 1) drop = drop > 1 ? drop - 1 : 0; /* (3,) */
        at -= drop;
        buf[at] = 0;
    }
    return (int64_t)at;
}

#ifndef __wasi__

/* ----- std.python: embedding libpython (loaded at run time) -----
 * libpython is dlopen'ed on the first call — from PAT_LIBPYTHON, else
 * from the candidates `python3` reports (sysconfig) — so a pat program
 * never links Python at build time. Errors are returned as the Python
 * exception's text (never printed): py_run / py_eval are
 * Result-returning. Python >= 3.12 (PyErr_GetRaisedException). */

typedef void *PyObj;
static void *g_py = NULL;
static void (*py_Initialize)(void);
static int (*py_IsInitialized)(void);
static PyObj (*py_ImportAddModule)(const char *);
static PyObj (*py_ModuleGetDict)(PyObj);
static PyObj (*py_RunString)(const char *, int, PyObj, PyObj);
static PyObj (*py_ObjectStr)(PyObj);
static const char *(*py_UnicodeAsUTF8)(PyObj);
static PyObj (*py_ErrGetRaised)(void);
static void (*py_DecRef)(PyObj);
static PyObj (*py_MemoryViewFromMemory)(char *, ssize_t, int);
static PyObj (*py_DictNew)(void);
static int (*py_DictSetItemString)(PyObj, const char *, PyObj);
static PyObj (*py_ObjectType)(PyObj);
static int (*py_GetBuffer)(PyObj, void *, int);
static void (*py_BufferRelease)(void *);
static int (*py_GILStateEnsure)(void);
static void (*py_GILStateRelease)(int);

/* Python's Py_buffer (its layout is part of the stable C API) */
typedef struct {
    void *buf;
    PyObj obj;
    ssize_t len, itemsize;
    int readonly, ndim;
    char *format;
    ssize_t *shape, *strides, *suboffsets;
    void *internal;
} PyBuf;

#define PY_BUF_FORMAT 0x0004
#define PY_BUF_C_CONTIGUOUS 0x0038
#define PY_BUF_READ 0x100

#define PY_FILE_INPUT 257
#define PY_EVAL_INPUT 258

static const char *PY_CANDIDATES_SNIPPET =
    "import sysconfig as s, os\n"
    "c = []\n"
    "l = s.get_config_var('LIBDIR') or ''\n"
    "v = s.get_config_var('VERSION') or ''\n"
    "for suf in ('.dylib', '.so'):\n"
    "    c.append(os.path.join(l, 'libpython' + v + suf))\n"
    "i = s.get_config_var('INSTSONAME')\n"
    "if i: c.append(os.path.join(l, i))\n"
    "p = s.get_config_var('PYTHONFRAMEWORKPREFIX'); d = s.get_config_var('LDLIBRARY')\n"
    "if p and d: c.append(os.path.join(p, d))\n"
    "print('\\n'.join(c))\n";

static void *py_sym(const char *name) {
    void *p = dlsym(g_py, name);
    if (!p) {
        /* on the stack: pat_panic_msg copies it and does not return */
        char buf[256];
        snprintf(buf, sizeof buf, "python: symbol %s not found in libpython (Python >= 3.12 is required)", name);
        pat_panic_msg(buf);
    }
    return p;
}

static void py_ensure(void) {
    if (g_py) return;
    const char *env = getenv("PAT_LIBPYTHON");
    if (env && *env) g_py = dlopen(env, RTLD_NOW | RTLD_GLOBAL);
    if (!g_py) {
        char cmd[2048];
        snprintf(cmd, sizeof cmd, "python3 -c \"%s\" 2>/dev/null", PY_CANDIDATES_SNIPPET);
        STREAMS_LOCK();
        FILE *pp = popen(cmd, "r");
        STREAMS_UNLOCK();
        if (pp) {
            char line[1024];
            while (!g_py && fgets(line, sizeof line, pp)) {
                size_t n = strlen(line);
                while (n > 0 && (line[n - 1] == '\n' || line[n - 1] == '\r')) line[--n] = 0;
                if (n > 0) g_py = dlopen(line, RTLD_NOW | RTLD_GLOBAL);
            }
            STREAMS_LOCK();
            pclose(pp);
            STREAMS_UNLOCK();
        }
    }
    if (!g_py) pat_panic_msg("python: libpython not found (set PAT_LIBPYTHON to its path)");
    py_Initialize = (void (*)(void))py_sym("Py_Initialize");
    py_IsInitialized = (int (*)(void))py_sym("Py_IsInitialized");
    py_ImportAddModule = (PyObj (*)(const char *))py_sym("PyImport_AddModule");
    py_ModuleGetDict = (PyObj (*)(PyObj))py_sym("PyModule_GetDict");
    py_RunString = (PyObj (*)(const char *, int, PyObj, PyObj))py_sym("PyRun_String");
    py_ObjectStr = (PyObj (*)(PyObj))py_sym("PyObject_Str");
    py_UnicodeAsUTF8 = (const char *(*)(PyObj))py_sym("PyUnicode_AsUTF8");
    py_ErrGetRaised = (PyObj (*)(void))py_sym("PyErr_GetRaisedException");
    py_DecRef = (void (*)(PyObj))py_sym("Py_DecRef");
    py_MemoryViewFromMemory = (PyObj (*)(char *, ssize_t, int))py_sym("PyMemoryView_FromMemory");
    py_DictNew = (PyObj (*)(void))py_sym("PyDict_New");
    py_DictSetItemString = (int (*)(PyObj, const char *, PyObj))py_sym("PyDict_SetItemString");
    py_ObjectType = (PyObj (*)(PyObj))py_sym("PyObject_Type");
    py_GetBuffer = (int (*)(PyObj, void *, int))py_sym("PyObject_GetBuffer");
    py_BufferRelease = (void (*)(void *))py_sym("PyBuffer_Release");
    py_GILStateEnsure = (int (*)(void))py_sym("PyGILState_Ensure");
    py_GILStateRelease = (void (*)(int))py_sym("PyGILState_Release");
    if (!py_IsInitialized()) py_Initialize();
}

/* the raised Python exception as a ValueError Err (the error is taken,
 * so nothing is printed) */
static void *py_error(void) {
    PyObj exc = py_ErrGetRaised();
    const char *msg = "python error";
    PyObj s = NULL;
    if (exc) {
        s = py_ObjectStr(exc);
        if (s) {
            const char *m = py_UnicodeAsUTF8(s);
            if (m) msg = m;
        }
    }
    void *e = exception_text("ValueError", msg);
    if (s) py_DecRef(s);
    if (exc) py_DecRef(exc);
    return pat_result_err(e);
}

static PyObj py_main_dict(void) {
    PyObj m = py_ImportAddModule("__main__");
    return py_ModuleGetDict(m);
}

/* py_run(code) -> Result[none, ValueError]: statements in __main__ */
void *pat_py_run(void *code) {
    py_ensure();
    const char *c = str_arg(code, "code");
    PyObj g = py_main_dict();
    PyObj r = py_RunString(c, PY_FILE_INPUT, g, g);
    if (!r) return py_error();
    py_DecRef(r);
    return pat_result_ok(pat_box_none());
}

/* py_eval(expr) -> Result[str, ValueError]: str() of the value */
void *pat_py_eval(void *expr) {
    py_ensure();
    const char *c = str_arg(expr, "expr");
    PyObj g = py_main_dict();
    PyObj r = py_RunString(c, PY_EVAL_INPUT, g, g);
    if (!r) return py_error();
    PyObj s = py_ObjectStr(r);
    if (!s) {
        py_DecRef(r);
        return py_error();
    }
    const char *m = py_UnicodeAsUTF8(s);
    void *out = pat_box_str(m ? m : "");
    py_DecRef(s);
    py_DecRef(r);
    return pat_result_ok(out);
}

/* ----- arrays to and from NumPy (std.python) ----- */

static const char *npy_descr(char k);

/* a storage kind's NumPy dtype and pat element type */
static const char *py_dtype(char k) {
    switch (k) {
        case 'i': return "int64";
        case 'f': return "float64";
        case '1': return "int8";
        case '2': return "int16";
        case '4': return "int32";
        case 'B': return "uint8";
        case 'H': return "uint16";
        case 'I': return "uint32";
        case 'Q': return "uint64";
        case 'e': return "float16";
        case 'F': return "float32";
    }
    return NULL;
}

static const char *py_elem_type(char k) {
    switch (k) {
        case 'i': return "int";
        case 'f': return "float";
        case 'g': return "bfloat16";
    }
    return py_dtype(k);
}

static void *py_value_error(const char *msg) {
    return pat_result_err(exception_text("ValueError", msg));
}

/* does a buffer's element format (the struct module's syntax, in the
 * host's byte order) hold the storage kind's numbers */
static int py_format_ok(const char *f, char kind, ssize_t itemsize) {
    int cat, want;
    ssize_t width;
    if (!f) f = "B";
    if (*f == '@' || *f == '=' || *f == '<') f++;
    if (f[0] == 0 || f[1] != 0) return 0;
    switch (f[0]) {
        case 'b': case 'h': case 'i': case 'l': case 'q': case 'n': cat = 0; break;
        case 'B': case 'H': case 'I': case 'L': case 'Q': case 'N': cat = 1; break;
        case 'e': case 'f': case 'd': cat = 2; break;
        default: return 0;
    }
    switch (kind) {
        case 'i': want = 0; width = 8; break;
        case '1': want = 0; width = 1; break;
        case '2': want = 0; width = 2; break;
        case '4': want = 0; width = 4; break;
        case 'B': want = 1; width = 1; break;
        case 'H': want = 1; width = 2; break;
        case 'I': want = 1; width = 4; break;
        case 'Q': want = 1; width = 8; break;
        case 'f': want = 2; width = 8; break;
        case 'F': want = 2; width = 4; break;
        case 'e': want = 2; width = 2; break;
        default: return 0;
    }
    return cat == want && itemsize == width;
}

/* py_set_array(name, a) -> Result[none, ValueError]: a copied into a new
 * NumPy array bound to `name` in __main__ */
void *pat_py_set_array(void *name, void *a) {
    py_ensure();
    const char *n = str_arg(name, "name");
    ArrayData *ad = array_of(a);
    const char *descr = npy_descr(ad->kind);
    if (!descr) {
        char msg[128];
        snprintf(msg, sizeof msg, "%s has no NumPy dtype", py_elem_type(ad->kind));
        return py_value_error(msg);
    }
    char code[4096], dims[3072];
    if (extents_text(ad, ",", 1, dims, sizeof dims) < 0) return py_value_error("the array has too many dimensions for NumPy");
    int at = snprintf(code, sizeof code, "__import__('numpy').frombuffer(m, dtype='%s').reshape((%s)).copy()", descr, dims);
    if (at < 0 || (size_t)at >= sizeof code) return py_value_error("the array has too many dimensions for NumPy");
    void *c = ad->contiguous ? pat_retain(a) : array_clone(ad);
    ArrayData *cd = array_of(c);
    static char empty;
    size_t bytes = (size_t)cd->size * kind_width(cd->kind);
    char *data = bytes ? (char *)arr_first(cd) : &empty;
    PyObj mv = py_MemoryViewFromMemory(data, (ssize_t)bytes, PY_BUF_READ);
    if (!mv) {
        pat_release(c);
        return py_error();
    }
    PyObj loc = py_DictNew();
    if (!loc || py_DictSetItemString(loc, "m", mv) != 0) {
        py_DecRef(mv);
        if (loc) py_DecRef(loc);
        pat_release(c);
        return py_error();
    }
    py_DecRef(mv);
    PyObj g = py_main_dict();
    PyObj r = py_RunString(code, PY_EVAL_INPUT, g, loc);
    py_DecRef(loc);
    pat_release(c);
    if (!r) return py_error();
    int bad = py_DictSetItemString(g, n, r);
    py_DecRef(r);
    if (bad) return py_error();
    return pat_result_ok(pat_box_none());
}

/* a borrowed buffer given back (the GIL taken: the last reference to the
 * pat array may go on another thread) */
static void py_buffer_release(void *ctx) {
    int s = py_GILStateEnsure();
    py_BufferRelease(ctx);
    py_GILStateRelease(s);
    free(ctx);
}

/* py_eval_array(expr) (__py_eval_array(expr, kind, rank)) ->
 * Result[ndarray[T, N], ValueError]: the value's buffer, borrowed (not
 * copied) and read-only */
void *pat_py_eval_array(void *expr, void *kind_box, void *rank_box) {
    py_ensure();
    const char *c = str_arg(expr, "expr");
    char kind = (char)pat_unbox_int(kind_box);
    int64_t rank = pat_unbox_int(rank_box);
    const char *dtype = py_dtype(kind);
    char tyname[64], msg[512];
    snprintf(tyname, sizeof tyname, "ndarray[%s, %lld]", py_elem_type(kind), (long long)rank);
    if (!dtype) {
        snprintf(msg, sizeof msg, "%s has no NumPy dtype", py_elem_type(kind));
        return py_value_error(msg);
    }
    PyObj g = py_main_dict();
    PyObj r = py_RunString(c, PY_EVAL_INPUT, g, g);
    if (!r) return py_error();
    PyBuf *b = (PyBuf *)malloc(sizeof(PyBuf));
    if (!b) pat_panic_msg("out of memory");
    if (py_GetBuffer(r, b, PY_BUF_C_CONTIGUOUS | PY_BUF_FORMAT) != 0) {
        PyObj exc = py_ErrGetRaised();
        if (exc) py_DecRef(exc);
        free(b);
        PyObj t = py_ObjectType(r);
        PyObj ts = t ? py_ObjectStr(t) : NULL;
        const char *tn = ts ? py_UnicodeAsUTF8(ts) : NULL;
        snprintf(msg, sizeof msg, "expected a C-contiguous array for %s (np.ascontiguousarray(x, dtype=np.%s) makes one), got %s",
                 tyname, dtype, tn ? tn : "?");
        if (ts) py_DecRef(ts);
        if (t) py_DecRef(t);
        py_DecRef(r);
        return py_value_error(msg);
    }
    py_DecRef(r);
    if (!py_format_ok(b->format, kind, b->itemsize)) {
        snprintf(msg, sizeof msg, "expected elements of dtype %s for %s, got format '%s' of %lld bytes", dtype, tyname,
                 b->format ? b->format : "B", (long long)b->itemsize);
        py_BufferRelease(b);
        free(b);
        return py_value_error(msg);
    }
    if (b->ndim != rank) {
        snprintf(msg, sizeof msg, "expected %lld dimensions for %s, got %d", (long long)rank, tyname, b->ndim);
        py_BufferRelease(b);
        free(b);
        return py_value_error(msg);
    }
    int64_t shape[32];
    for (int d = 0; d < b->ndim; d++) shape[d] = (int64_t)b->shape[d];
    return pat_result_ok(pat_array_extern(kind, rank, shape, b->buf, 1, py_buffer_release, b));
}

#endif /* __wasi__ */

/* ----- std.args (argv) ----- */

/* the script arguments (stored by the C main) */
static char **g_argv = NULL;
static int g_argc = 0;

static void pat_argv_set(int argc, char **argv) {
    g_argc = argc;
    g_argv = argv;
}

/* argv() -> list[str] — the script arguments (argv[0], the program
 * path, is excluded, matching the interpreter's `pat run <file>
 * [args...]`) */
void *pat_argv(void) {
    void *out = pat_list_new();
    for (int i = 1; i < g_argc; i++) {
        list_take(out, pat_box_str(g_argv[i]));
    }
    return out;
}

/* exit(code): stdout and stderr flushed (the files' buffers too), then
 * the process ends with that status */
void pat_exit(int64_t code) {
    pat_console_flush();
    fflush(NULL);
    exit((int)code);
}

/* ----- std.time ----- */

/* perf_counter(): seconds of a monotonic clock (only differences mean
 * something) */
double pat_perf_counter(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec + (double)ts.tv_nsec * 1e-9;
}

/* time_ns(): nanoseconds since 1970-01-01T00:00 UTC, the wall clock (the
 * rt-table convention: boxed arguments, a boxed result) */
void *pat_time_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    return pat_box_int((int64_t)ts.tv_sec * 1000000000 + (int64_t)ts.tv_nsec);
}

/* local_utc_offset(t): the local time zone's UTC offset in seconds east
 * at the POSIX time t (WASI has no time zones: 0) */
void *pat_local_utc_offset(void *t) {
#ifdef __wasi__
    (void)t;
    return pat_box_int(0);
#else
    time_t tt = (time_t)pat_unbox_int(t);
    struct tm tm;
    if (localtime_r(&tt, &tm) == NULL) return pat_box_int(0);
    return pat_box_int((int64_t)tm.tm_gmtoff);
#endif
}

/* ----- entry point ----- */

/* The program's entry symbols, emitted by the codegen: `pat_main` (the
 * compiled `main`), `pat_main_throws` (1 if `main` declares `throws`:
 * its return value is then the Result error channel, an escaping Err is
 * reported here) and `pat_init` (registers the program's class methods
 * and trait operators, makes its string literals' boxes;
 * pat_ensure_init runs it once — the C main calls it, so does every
 * exported C-ABI wrapper, for a library whose first entry is an
 * exported function). A library's `pat_main` is its modules' top-level
 * statements without `main` (src/lir/lower.rs): pat_ensure_init runs it
 * after `pat_init`. A program compiled in memory by `pat run`
 * (PAT_JIT) hands them to pat_jit_run instead of linking them. */
#ifdef PAT_JIT
static void (*g_jit_init)(void) = NULL;
#define PAT_CALL_INIT() do { if (g_jit_init) g_jit_init(); } while (0)
#else
extern Word pat_main(void);
extern int64_t pat_main_throws;
void pat_init(void);
#define PAT_CALL_INIT() pat_init()
#endif
/* 1 once the initialization is done: stored with release after it, under
 * g_init_mu, and loaded with acquire, so a thread that sees it sees
 * everything pat_init wrote (the literals' words the compiled code loads
 * plainly). A library's exported functions may be called first from two
 * threads at once: the second waits on the lock until the first is done. */
static int g_inited = 0;
static pthread_mutex_t g_init_mu = PTHREAD_MUTEX_INITIALIZER;

/* ----- std.re's platform layer (runtime/std/re.pat has the rest) -----
 * `regex_t` and `regmatch_t` differ between C libraries: these compile
 * a pattern and run one match, the offsets as words. */

/* regcomp reads the pattern and the text by LC_CTYPE: a UTF-8 locale
 * makes a character, not a byte, the unit (`é+`, `[éè]`, `.`); nothing
 * else in the runtime depends on it. Set once, by the first compile on
 * any thread; a compile on another thread meanwhile waits on the lock
 * until it is set (its pattern read by the same locale) */
static void re_utf8_locale(void) {
    static int done = 0;
    static pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
    if (__atomic_load_n(&done, __ATOMIC_ACQUIRE)) return;
    pthread_mutex_lock(&mu);
    if (!done) {
        const char *names[] = { "C.UTF-8", "C.utf8", "en_US.UTF-8", "UTF-8" };
        for (size_t i = 0; i < sizeof names / sizeof names[0]; i++) {
            if (setlocale(LC_CTYPE, names[i])) break;
        }
        __atomic_store_n(&done, 1, __ATOMIC_RELEASE);
    }
    pthread_mutex_unlock(&mu);
}

/* A compiled pattern: the C library's, first (the caller regfrees and
 * frees the pointer), and whether the pattern holds a `$` anchor (an
 * unescaped `$` outside brackets). */
typedef struct {
    regex_t re;
    int dollar;
} PatRegex;

/* whether an extended pattern holds a `$` anchor */
static int re_has_dollar(const char *p) {
    size_t n = strlen(p), i = 0;
    int inb = 0;
    while (i < n) {
        char c = p[i];
        if (!inb) {
            if (c == '\\') { i += 2; continue; }
            if (c == '$') return 1;
            i++;
            if (c == '[') {
                inb = 1;
                if (i < n && p[i] == '^') i++;
                if (i < n && p[i] == ']') i++;
            }
            continue;
        }
        if (c == '[' && i + 1 < n && (p[i + 1] == ':' || p[i + 1] == '.' || p[i + 1] == '=')) {
            char d = p[i + 1];
            size_t j = i + 2;
            while (j + 1 < n && !(p[j] == d && p[j + 1] == ']')) j++;
            if (j + 1 >= n) return 0;
            i = j + 2;
            continue;
        }
        if (c == ']') inb = 0;
        i++;
    }
    return 0;
}

/* a compiled POSIX extended pattern (the caller regfrees and frees it),
 * *groups the match and its groups; NULL, with the C library's reason
 * in err (256 bytes), when the pattern is invalid */
void *pat_re_compile(const char *pattern, char *err, int64_t *groups) {
    re_utf8_locale();
    PatRegex *re = (PatRegex *)calloc(1, sizeof(PatRegex));
    if (!re) pat_panic_msg("out of memory");
    int rc = regcomp(&re->re, pattern, REG_EXTENDED);
    if (rc != 0) {
        regerror(rc, &re->re, err, 256);
        free(re);
        return NULL;
    }
    re->dollar = re_has_dollar(pattern);
    *groups = (int64_t)re->re.re_nsub + 1;
    return re;
}

/* A text the C library can match: a ValueError panic for one holding a
 * NUL where regexec cannot match past it (std.re checks each text once,
 * before its matches): without REG_STARTEND (musl, wasi-libc), and on
 * macOS for a pattern with `$`, which its regexec matches before any
 * NUL. */
void pat_re_check_text(void *re, const char *text, int64_t len) {
#if !defined(REG_STARTEND)
    (void)re;
    if (memchr(text, 0, (size_t)len))
        pat_panic_msg("ValueError: the text holds a NUL byte, which this C library's regexec cannot match past (it has no REG_STARTEND): remove the NULs first");
#elif defined(__APPLE__)
    if (((PatRegex *)re)->dollar && memchr(text, 0, (size_t)len))
        pat_panic_msg("ValueError: the text holds a NUL byte and the pattern a `$`, which macOS's regexec matches before any NUL: remove the NULs first");
#else
    (void)re; (void)text; (void)len;
#endif
}

/* match from byte `at` of text's len bytes: 1, the first n groups' byte
 * offsets in m (in pairs; -1 for a group outside the match), or 0. The
 * text is matched over all its bytes, a NUL included, with REG_STARTEND
 * where the C library has it (macOS, glibc; pat_re_check_text checked
 * it first). */
int64_t pat_re_exec(void *re, const char *text, int64_t at, int64_t len, int64_t *m, int64_t n) {
    PatRegex *R = (PatRegex *)re;
    regmatch_t local[10];
    regmatch_t *rm = n <= 10 ? local : (regmatch_t *)malloc((size_t)n * sizeof(regmatch_t));
    if (!rm) pat_panic_msg("out of memory");
#ifdef REG_STARTEND
    rm[0].rm_so = (regoff_t)at;
    rm[0].rm_eo = (regoff_t)len;
    int found = regexec(&R->re, text, (size_t)n, rm, REG_STARTEND | (at > 0 ? REG_NOTBOL : 0)) == 0;
    int64_t base = 0;
#else
    (void)len;
    int found = regexec(&R->re, text + at, (size_t)n, rm, at > 0 ? REG_NOTBOL : 0) == 0;
    int64_t base = at;
#endif
    for (int64_t g = 0; found && g < n; g++) {
        m[2 * g] = rm[g].rm_so >= 0 ? rm[g].rm_so + base : -1;
        m[2 * g + 1] = rm[g].rm_so >= 0 ? rm[g].rm_eo + base : -1;
    }
    if (rm != local) free(rm);
    return found;
}


/* ----- matmul: BLAS where the process has one, else the loops ----- */

typedef void (*GemmD)(int, int, int, int, int, int, double, const double *, int, const double *, int, double, double *, int);
typedef void (*GemmS)(int, int, int, int, int, int, float, const float *, int, const float *, int, float, float *, int);

/* cblas_dgemm / cblas_sgemm: in the process, else from the system's
 * BLAS (Accelerate on macOS, OpenBLAS or the reference CBLAS on Linux) */
static void *blas_symbol(const char *name) {
#ifdef __wasi__
    (void)name;
    return NULL;
#else
    void *f = dlsym(RTLD_DEFAULT, name);
    if (f) return f;
    static const char *libs[] = { "/System/Library/Frameworks/Accelerate.framework/Accelerate", "libopenblas.so.0",
                                  "libopenblas.so", "libcblas.so.3", "libblas.so.3" };
    for (size_t i = 0; i < sizeof libs / sizeof libs[0]; i++) {
        void *h = dlopen(libs[i], RTLD_NOW | RTLD_GLOBAL);
        if (h && (f = dlsym(h, name))) return f;
    }
    return NULL;
#endif
}

/* blas_symbol(name), looked up at the first call and kept in *cache
 * (&blas_none: there is none). Any thread may make the first call, two
 * at once: both find the same function and store it; the release and
 * the acquire order a call through it after the loading of its library
 * by the thread that found it. */
static char blas_none;
static void *blas_cached(void **cache, const char *name) {
    void *f = __atomic_load_n(cache, __ATOMIC_ACQUIRE);
    if (!f) {
        f = blas_symbol(name);
        if (!f) f = &blas_none;
        __atomic_store_n(cache, f, __ATOMIC_RELEASE);
    }
    return f == &blas_none ? NULL : f;
}

/* C = op(A) op(B) by the system's BLAS, for runtime/std/array.pat's
 * matmul: operands of kind 'f' or 'F', op a transpose where ta / tb is
 * 1, A m x k (k x m stored, transposed) with row stride lda, B k x n
 * (n x k transposed) with row stride ldb, into the row-major m x n
 * `out`; 1 when done, 0 where there is no BLAS (the library's loops
 * then) */
int64_t pat_gemm(int64_t kind, int64_t ta, int64_t tb, int64_t m, int64_t n, int64_t k, int64_t xa, int64_t lda, int64_t ya,
                 int64_t ldb, int64_t outa) {
    /* (the addresses as the 64-bit ints pat passes, on wasm32 too) */
    void *x = (void *)(intptr_t)xa, *y = (void *)(intptr_t)ya, *out = (void *)(intptr_t)outa;
    if (m <= 0 || n <= 0 || k <= 0 || m >= INT32_MAX || n >= INT32_MAX || k >= INT32_MAX || lda >= INT32_MAX || ldb >= INT32_MAX)
        return 0;
    int opa = ta ? 112 : 111, opb = tb ? 112 : 111;
    if (kind == 'f') {
        static void *cache = NULL;
        GemmD gemm = (GemmD)blas_cached(&cache, "cblas_dgemm");
        if (!gemm) return 0;
        gemm(101, opa, opb, (int)m, (int)n, (int)k, 1.0, (const double *)x, (int)lda, (const double *)y, (int)ldb, 0.0,
             (double *)out, (int)n);
        return 1;
    }
    if (kind == 'F') {
        static void *cache = NULL;
        GemmS gemm = (GemmS)blas_cached(&cache, "cblas_sgemm");
        if (!gemm) return 0;
        gemm(101, opa, opb, (int)m, (int)n, (int)k, 1.0f, (const float *)x, (int)lda, (const float *)y, (int)ldb, 0.0f,
             (float *)out, (int)n);
        return 1;
    }
    return 0;
}

/* ----- eigh: LAPACK's dsyevd where the process has one, else the loops ----- */

#pragma STDC FP_CONTRACT OFF

typedef void (*SyevdD)(const char *, const char *, const int *, double *, const int *, double *, double *, const int *, int *,
                       const int *, int *);

/* Householder reduction to tridiagonal form, then the implicit QL
 * iterations (EISPACK's tred2 and tql2, as JAMA writes them): v holds
 * the symmetric matrix row-major on entry, the eigenvectors as its
 * columns on return; d the eigenvalues, ascending. The interpreter runs
 * the same steps (src/interp/array.rs, eigh_fallback). */
static void eigh_fallback(int64_t n, double *v, double *d) {
    double *e = (double *)calloc((size_t)n, sizeof(double));
    if (!e) pat_panic_msg("out of memory");
#define V(i, j) v[(i) * n + (j)]
    for (int64_t j = 0; j < n; j++) d[j] = V(n - 1, j);
    for (int64_t i = n - 1; i > 0; i--) {
        double scale = 0.0, h = 0.0;
        for (int64_t k = 0; k < i; k++) scale = scale + fabs(d[k]);
        if (scale == 0.0) {
            e[i] = d[i - 1];
            for (int64_t j = 0; j < i; j++) {
                d[j] = V(i - 1, j);
                V(i, j) = 0.0;
                V(j, i) = 0.0;
            }
        } else {
            for (int64_t k = 0; k < i; k++) {
                d[k] = d[k] / scale;
                h = h + d[k] * d[k];
            }
            double f = d[i - 1];
            double g = sqrt(h);
            if (f > 0) g = -g;
            e[i] = scale * g;
            h = h - f * g;
            d[i - 1] = f - g;
            for (int64_t j = 0; j < i; j++) e[j] = 0.0;
            for (int64_t j = 0; j < i; j++) {
                f = d[j];
                V(j, i) = f;
                g = e[j] + V(j, j) * f;
                for (int64_t k = j + 1; k <= i - 1; k++) {
                    g = g + V(k, j) * d[k];
                    e[k] = e[k] + V(k, j) * f;
                }
                e[j] = g;
            }
            f = 0.0;
            for (int64_t j = 0; j < i; j++) {
                e[j] = e[j] / h;
                f = f + e[j] * d[j];
            }
            double hh = f / (h + h);
            for (int64_t j = 0; j < i; j++) e[j] = e[j] - hh * d[j];
            for (int64_t j = 0; j < i; j++) {
                f = d[j];
                g = e[j];
                for (int64_t k = j; k <= i - 1; k++) V(k, j) = V(k, j) - (f * e[k] + g * d[k]);
                d[j] = V(i - 1, j);
                V(i, j) = 0.0;
            }
        }
        d[i] = h;
    }
    for (int64_t i = 0; i < n - 1; i++) {
        V(n - 1, i) = V(i, i);
        V(i, i) = 1.0;
        double h = d[i + 1];
        if (h != 0.0) {
            for (int64_t k = 0; k <= i; k++) d[k] = V(k, i + 1) / h;
            for (int64_t j = 0; j <= i; j++) {
                double g = 0.0;
                for (int64_t k = 0; k <= i; k++) g = g + V(k, i + 1) * V(k, j);
                for (int64_t k = 0; k <= i; k++) V(k, j) = V(k, j) - g * d[k];
            }
        }
        for (int64_t k = 0; k <= i; k++) V(k, i + 1) = 0.0;
    }
    for (int64_t j = 0; j < n; j++) {
        d[j] = V(n - 1, j);
        V(n - 1, j) = 0.0;
    }
    if (n > 0) V(n - 1, n - 1) = 1.0;
    e[0] = 0.0;
    /* tql2 */
    for (int64_t i = 1; i < n; i++) e[i - 1] = e[i];
    if (n > 0) e[n - 1] = 0.0;
    double f = 0.0, tst1 = 0.0;
    const double eps = 2.220446049250313e-16;
    for (int64_t l = 0; l < n; l++) {
        double a = fabs(d[l]) + fabs(e[l]);
        if (a > tst1) tst1 = a;
        int64_t m = l;
        while (m < n) {
            if (fabs(e[m]) <= eps * tst1) break;
            m++;
        }
        if (m > l) {
            do {
                double g = d[l];
                double p = (d[l + 1] - g) / (2.0 * e[l]);
                double r = cr_hypot(p, 1.0);
                if (p < 0) r = -r;
                d[l] = e[l] / (p + r);
                d[l + 1] = e[l] * (p + r);
                double dl1 = d[l + 1];
                double h = g - d[l];
                for (int64_t i = l + 2; i < n; i++) d[i] = d[i] - h;
                f = f + h;
                p = d[m];
                double c = 1.0, c2 = c, c3 = c, el1 = e[l + 1], s = 0.0, s2 = 0.0;
                for (int64_t i = m - 1; i >= l; i--) {
                    c3 = c2;
                    c2 = c;
                    s2 = s;
                    g = c * e[i];
                    h = c * p;
                    r = cr_hypot(p, e[i]);
                    e[i + 1] = s * r;
                    s = e[i] / r;
                    c = p / r;
                    p = c * d[i] - s * g;
                    d[i + 1] = h + s * (c * g + s * d[i]);
                    for (int64_t k = 0; k < n; k++) {
                        h = V(k, i + 1);
                        V(k, i + 1) = s * V(k, i) + c * h;
                        V(k, i) = c * V(k, i) - s * h;
                    }
                }
                p = -s * s2 * c3 * el1 * e[l] / dl1;
                e[l] = s * p;
                d[l] = c * p;
            } while (fabs(e[l]) > eps * tst1);
        }
        d[l] = d[l] + f;
        e[l] = 0.0;
    }
    /* ascending, the vectors with their values */
    for (int64_t i = 0; i < n - 1; i++) {
        int64_t k = i;
        double p = d[i];
        for (int64_t j = i + 1; j < n; j++)
            if (d[j] < p) {
                k = j;
                p = d[j];
            }
        if (k != i) {
            d[k] = d[i];
            d[i] = p;
            for (int64_t j = 0; j < n; j++) {
                p = V(j, i);
                V(j, i) = V(j, k);
                V(j, k) = p;
            }
        }
    }
#undef V
    free(e);
}

/* The eigendecomposition of a symmetric n x n matrix of doubles, for
 * runtime/std/array.pat's eigh: `a` (row-major, the lower and upper
 * triangles equal) is overwritten by the eigenvectors as its columns,
 * `w` gets the eigenvalues, ascending. LAPACK's dsyevd where the
 * process has one, else eigh_fallback. */
void pat_eigh(int64_t n, double *a, double *w) {
    if (n <= 0) return;
    static void *cache = NULL;
    SyevdD syevd = (SyevdD)blas_cached(&cache, "dsyevd_");
    if (syevd && n < INT32_MAX / 2) {
        int nn = (int)n, lwork = -1, liwork = -1, info = 0, iq = 0;
        double wq = 0.0;
        syevd("V", "L", &nn, a, &nn, w, &wq, &lwork, &iq, &liwork, &info);
        double *keep = (double *)malloc((size_t)(n * n) * sizeof(double));
        if (!keep) pat_panic_msg("out of memory");
        memcpy(keep, a, (size_t)(n * n) * sizeof(double));
        if (info == 0) {
            lwork = (int)wq + 1;
            liwork = iq + 1;
            double *work = (double *)malloc((size_t)lwork * sizeof(double));
            int *iwork = (int *)malloc((size_t)liwork * sizeof(int));
            if (!work || !iwork) pat_panic_msg("out of memory");
            syevd("V", "L", &nn, a, &nn, w, work, &lwork, iwork, &liwork, &info);
            free(work);
            free(iwork);
            if (info == 0) {
                /* column-major vectors: transpose to row-major columns */
                for (int64_t i = 0; i < n; i++)
                    for (int64_t j = i + 1; j < n; j++) {
                        double t = a[i * n + j];
                        a[i * n + j] = a[j * n + i];
                        a[j * n + i] = t;
                    }
                free(keep);
                return;
            }
        }
        memcpy(a, keep, (size_t)(n * n) * sizeof(double));
        free(keep);
    }
    eigh_fallback(n, a, w);
}

#pragma STDC FP_CONTRACT ON

/* ----- .npy files (NumPy's format, version 1.0) ----- */

/* the .npy dtype of a kind (bfloat16 has none) */
static const char *npy_descr(char k) {
    switch (k) {
        case 'i': return "<i8";
        case 'f': return "<f8";
        case '1': return "|i1";
        case '2': return "<i2";
        case '4': return "<i4";
        case 'B': return "|u1";
        case 'H': return "<u2";
        case 'I': return "<u4";
        case 'Q': return "<u8";
        case 'e': return "<f2";
        case 'F': return "<f4";
    }
    return NULL;
}

/* a path argument's IoError when the path holds a NUL, or NULL */
static void *npy_name_err(void *path) {
    const char *p = str_arg(path, "path");
    int64_t n = str_meta((Obj *)path)->bytes;
    if (!pat_name_has_nul(p, n)) return NULL;
    char *text = pat_name_nul_text("", p, n);
    void *r = pat_result_err(exception_text("IoError", text));
    free(text);
    return r;
}

static void *npy_err(const char *path, const char *what) {
    char msg[1024];
    snprintf(msg, sizeof msg, "%s: %s", path, what);
    return pat_result_err(exception_text("IoError", msg));
}

/* save_npy(path, a) -> Result[none, IoError] */
void *pat_save_npy(void *path, void *a) {
    files_settle();
    void *bad = npy_name_err(path);
    if (bad) return bad;
    const char *p = str_arg(path, "path");
    ArrayData *ad = array_of(a);
    const char *descr = npy_descr(ad->kind);
    if (!descr) return npy_err(p, "bfloat16 has no .npy dtype");
    /* (2, 3) — a rank-1 shape keeps its comma: (3,). A version 1.0
     * header holds 65,535 bytes: the shape's text is bounded well below */
    char shape[8192], header[8448];
    if (extents_text(ad, ", ", 0, shape, sizeof shape) < 0) return npy_err(p, "too many dimensions for a .npy header");
    int n = snprintf(header, sizeof header, "{'descr': '%s', 'fortran_order': False, 'shape': (%s), }", descr, shape);
    if (n < 0 || (size_t)n >= sizeof header) return npy_err(p, "too many dimensions for a .npy header");
    size_t bytes;
    if (__builtin_mul_overflow((size_t)ad->size, kind_width(ad->kind), &bytes)) return npy_err(p, "the array is too large");
    /* the header pads with spaces to a multiple of 64 bytes, ending in a newline */
    size_t total = 10 + (size_t)n + 1;
    size_t pad = (64 - total % 64) % 64;
    FILE *f = pat_fopen(p, "wb");
    if (!f) return npy_err(p, "cannot open for writing");
    uint16_t hlen = (uint16_t)((size_t)n + pad + 1);
    unsigned char pre[10] = { 0x93, 'N', 'U', 'M', 'P', 'Y', 1, 0, (unsigned char)(hlen & 0xff), (unsigned char)(hlen >> 8) };
    int ok = fwrite(pre, 1, 10, f) == 10 && fwrite(header, 1, (size_t)n, f) == (size_t)n;
    for (size_t i = 0; ok && i < pad; i++) ok = fputc(' ', f) != EOF;
    ok = ok && fputc('\n', f) != EOF;
    void *c = ad->contiguous ? pat_retain(a) : array_clone(ad);
    ok = ok && (bytes == 0 || fwrite(arr_first(array_of(c)), 1, bytes, f) == bytes);
    pat_release(c);
    ok = pat_fclose(f) == 0 && ok;
    if (!ok) return npy_err(p, "write failed");
    return pat_result_ok(pat_box_none());
}

/* the dimensions a .npy file's shape may have */
#define NPY_MAX_DIMS 32

/* the 'shape' of a .npy header: "(d0, d1, )" with decimal extents, a
 * trailing comma allowed. The count of extents into shape (at most
 * NPY_MAX_DIMS), -1 when the shape is malformed (an extent that is not
 * a decimal integer or overflows int64), -2 when it has more extents. */
static int64_t npy_shape(const char *h, int64_t *shape) {
    const char *s = strstr(h, "'shape'");
    s = s ? strchr(s, '(') : NULL;
    if (!s) return -1;
    s++;
    int64_t nd = 0;
    for (;;) {
        while (*s == ' ') s++;
        if (*s == ')') return nd;
        if (*s < '0' || *s > '9') return -1;
        int64_t v = 0;
        for (; *s >= '0' && *s <= '9'; s++)
            if (__builtin_mul_overflow(v, (int64_t)10, &v) || __builtin_add_overflow(v, (int64_t)(*s - '0'), &v)) return -1;
        if (nd == NPY_MAX_DIMS) return -2;
        shape[nd++] = v;
        while (*s == ' ') s++;
        if (*s == ',') s++;
        else if (*s != ')') return -1;
    }
}

/* load_npy(path) (__load_npy(path, kind, rank)) -> Result[ndarray, IoError]:
 * the file's dtype and rank must be the expected type's */
/* open a .npy file and read its header: the file positioned at the
 * elements, their extents in shape (NPY_MAX_DIMS of room) and the bytes
 * they take in *bytes, checked against what the file holds; or NULL
 * with *err the Result to return. A malformed header is an IoError. */
static FILE *npy_open(const char *p, char kind, int64_t rank, int64_t *shape, size_t *bytes, void **err) {
    files_settle();
    *err = NULL;
    FILE *f = pat_fopen(p, "rb");
    if (!f) { *err = npy_err(p, "cannot open"); return NULL; }
    unsigned char pre[12];
    if (fread(pre, 1, 8, f) != 8 || memcmp(pre, "\x93NUMPY", 6) != 0) {
        pat_fclose(f);
        { *err = npy_err(p, "not a .npy file"); return NULL; }
    }
    size_t hlen;
    if (pre[6] == 1) {
        if (fread(pre + 8, 1, 2, f) != 2) { pat_fclose(f); *err = npy_err(p, "truncated header"); return NULL; }
        hlen = (size_t)pre[8] | (size_t)pre[9] << 8;
    } else {
        if (fread(pre + 8, 1, 4, f) != 4) { pat_fclose(f); *err = npy_err(p, "truncated header"); return NULL; }
        hlen = (size_t)pre[8] | (size_t)pre[9] << 8 | (size_t)pre[10] << 16 | (size_t)pre[11] << 24;
    }
    /* the bytes after the header's length: the header, then the data
     * (unknown on a stream that does not seek: its reads tell) */
    size_t left = SIZE_MAX;
    long start = ftell(f), end = -1;
    if (start >= 0 && fseek(f, 0, SEEK_END) == 0) {
        end = ftell(f);
        if (fseek(f, start, SEEK_SET) != 0) { pat_fclose(f); *err = npy_err(p, "cannot read"); return NULL; }
        if (end >= start) left = (size_t)(end - start);
    }
    if (hlen > left) { pat_fclose(f); *err = npy_err(p, "truncated header"); return NULL; }
    char *h = (char *)malloc(hlen + 1);
    if (!h) pat_panic_msg("out of memory");
    if (fread(h, 1, hlen, f) != hlen) { free(h); pat_fclose(f); { *err = npy_err(p, "truncated header"); return NULL; } }
    h[hlen] = 0;
    if (left != SIZE_MAX) left -= hlen;
    /* 'descr': '<f8', 'fortran_order': False, 'shape': (2, 3): a descr
     * of 1 to 15 printable characters, or none */
    char descr[16] = { 0 };
    const char *d = strstr(h, "'descr'");
    const char *q = d ? strchr(d + 7, '\'') : NULL;
    if (q) {
        const char *e = strchr(q + 1, '\'');
        if (e && (size_t)(e - q - 1) < sizeof descr) memcpy(descr, q + 1, (size_t)(e - q - 1));
        for (const char *c = descr; *c; c++)
            if (*c < 0x20 || *c > 0x7e) {
                descr[0] = 0;
                break;
            }
    }
    int fortran = strstr(h, "'fortran_order': True") != NULL;
    int64_t nd = npy_shape(h, shape);
    free(h);
    if (nd < 0) {
        pat_fclose(f);
        *err = npy_err(p, nd == -2 ? "the shape has more than 32 dimensions" : "malformed shape in the header");
        return NULL;
    }
    const char *want = npy_descr(kind);
    /* a one-byte dtype may be written '|' or '<'; '=' is native (little-endian here) */
    int dtype_ok = want && descr[0] && (strcmp(descr + 1, want + 1) == 0) && (descr[0] == '<' || descr[0] == '|' || descr[0] == '=');
    if (!dtype_ok || nd != rank || fortran) {
        pat_fclose(f);
        char msg[256];
        if (fortran) snprintf(msg, sizeof msg, "Fortran-order arrays are not read");
        else snprintf(msg, sizeof msg, "holds a %s array of rank %lld, not the %s of rank %lld expected", descr[0] ? descr : "?", (long long)nd, want ? want : "?", (long long)rank);
        { *err = npy_err(p, msg); return NULL; }
    }
    /* the elements' bytes, checked before any allocation: a hostile
     * shape is an error, not an array larger than its memory */
    int64_t size;
    if (array_extent_bytes(kind, rank, shape, &size, bytes) != 0) {
        pat_fclose(f);
        *err = npy_err(p, "the shape is too large");
        return NULL;
    }
    if (*bytes > left) {
        pat_fclose(f);
        *err = npy_err(p, "truncated data");
        return NULL;
    }
    return f;
}

void *pat_load_npy(void *path, void *kind_box, void *rank_box) {
    void *bad = npy_name_err(path);
    if (bad) return bad;
    const char *p = str_arg(path, "path");
    char kind = (char)pat_unbox_int(kind_box);
    int64_t rank = pat_unbox_int(rank_box);
    int64_t shape[NPY_MAX_DIMS];
    size_t bytes;
    void *err;
    FILE *f = npy_open(p, kind, rank, shape, &bytes, &err);
    if (!f) return err;
    void *out = array_alloc(kind, rank, shape);
    ArrayData *ad = array_of(out);
    int ok = bytes == 0 || fread(ad->data, 1, bytes, f) == bytes;
    pat_fclose(f);
    if (!ok) {
        pat_release(out);
        return npy_err(p, "truncated data");
    }
    return pat_result_ok(out);
}

#ifndef __wasi__
/* a mapped file's elements, given back by unmapping it */
typedef struct {
    ArrayExtern ext;
    void *at;
    size_t len;
} NpyMap;

static void npy_unmap(void *ctx) {
    NpyMap *nm = (NpyMap *)ctx;
    munmap(nm->at, nm->len);
}
#endif

/* map_npy(path) (__map_npy(path, kind, rank)): the file mapped
 * read-only, not read (a read-only copy where there is no mmap) */
void *pat_map_npy(void *path, void *kind_box, void *rank_box) {
#ifdef __wasi__
    void *r = pat_load_npy(path, kind_box, rank_box);
    EnumData *ed = (EnumData *)((Obj *)r)->u.e;
    if (ed->vid == VID_OK) array_of(ed->payload[0].p)->readonly = 1;
    return r;
#else
    void *bad = npy_name_err(path);
    if (bad) return bad;
    const char *p = str_arg(path, "path");
    char kind = (char)pat_unbox_int(kind_box);
    int64_t rank = pat_unbox_int(rank_box);
    int64_t shape[NPY_MAX_DIMS];
    size_t bytes;
    void *err;
    /* npy_open checks the elements' bytes against the file's */
    FILE *f = npy_open(p, kind, rank, shape, &bytes, &err);
    if (!f) return err;
    long start = ftell(f);
    fseek(f, 0, SEEK_END);
    long end = ftell(f);
    if (start < 0 || end < start || (size_t)(end - start) < bytes) {
        pat_fclose(f);
        return npy_err(p, "truncated data");
    }
    void *out = array_alloc(kind, rank, shape);
    ArrayData *ad = array_of(out);
    /* what unmaps it, before the map: nothing can fail after it */
    NpyMap *nm = (NpyMap *)malloc(sizeof(NpyMap));
    if (!nm) {
        pat_fclose(f);
        pat_release(out);
        pat_panic_msg("out of memory");
    }
    void *m = mmap(NULL, (size_t)end, PROT_READ, MAP_PRIVATE, fileno(f), 0);
    pat_fclose(f);
    if (m == MAP_FAILED) {
        free(nm);
        pat_release(out);
        return npy_err(p, "cannot map");
    }
    free(ad->data);
    nm->ext.release = npy_unmap;
    nm->ext.ctx = nm;
    nm->at = m;
    nm->len = (size_t)end;
    ad->map = nm;
    ad->map_len = (int64_t)end;
    ad->data = (Slot *)((char *)m + start);
    ad->readonly = 1;
    return pat_result_ok(out);
#endif
}

int pat_ptr_debug = 0;

/* pat_ptr_debug_flag(): the flag for a program's pat_init (PAT_DEBUG_PTR) */
int pat_ptr_debug_flag(void) { return pat_ptr_debug; }

/* (under g_init_mu: nothing it runs calls pat_ensure_init, but through C a
 * library's top-level statements: t_in_init) */
static void pat_init_once(void) {
    pat_ptr_debug = getenv("PAT_DEBUG_PTR") != NULL;
    g_memstats = getenv("PAT_MEMSTATS") != NULL; /* before the first box */
#if defined(__linux__) && defined(__GLIBC__)
    /* glibc maps each allocation above 128 KB on its own and unmaps it
     * when freed: a program that allocates and frees arrays of that size
     * in a loop then spends its time faulting fresh pages in. Freed
     * blocks up to 64 MB stay in the heap for the next allocation. */
    mallopt(M_MMAP_THRESHOLD, 64 << 20);
    mallopt(M_TRIM_THRESHOLD, 128 << 20);
#endif
    pat_core_init();
    PAT_CALL_INIT();
#if defined(PAT_LIB) && !defined(PAT_JIT)
    pat_release(p_of(pat_main()));
#endif
}

/* the first call's part, apart: every exported call tests g_inited */
__attribute__((noinline)) static void pat_init_first(void) {
#if defined(PAT_LIB) && !defined(PAT_JIT)
    if (t_in_init) return;
    t_in_init = 1;
#endif
    pthread_mutex_lock(&g_init_mu);
    if (!g_inited) {
        pat_init_once();
        __atomic_store_n(&g_inited, 1, __ATOMIC_RELEASE);
    }
    pthread_mutex_unlock(&g_init_mu);
}

void pat_ensure_init(void) {
    if (!__atomic_load_n(&g_inited, __ATOMIC_ACQUIRE)) pat_init_first();
}

/* an exported function's return to its caller (the C-ABI wrapper calls
 * it last). On wasm the host calls exports after `_start` has returned:
 * nothing else flushes stdio then, so what the call printed is flushed
 * here; natively stdio is flushed at exit, and a host calling exports in
 * a loop pays nothing */
void pat_export_leave(void) {
#if defined(__wasi__)
    fflush(stdout);
    fflush(stderr);
#endif
}

/* run a program: its arguments, the registrations, `main`, an escaping
 * error reported, every task drained, the result released */
static int pat_run_program(int argc, char **argv, Word (*mainf)(void), int64_t throws) {
    pat_argv_set(argc, argv);
    pat_ensure_init();
    void *r = p_of(mainf());
    if (throws) {
        Obj *o = (Obj *)r;
        if (o->tag == TAG_ENUM && strcmp(((EnumData *)o->u.e)->variant, "Err") == 0) {
            EnumData *ed = (EnumData *)o->u.e;
            void *e = ed->npayload > 0 ? ed->payload[0].p : pat_box_none();
            pat_raise_obj(e);
        }
    }
#if !defined(__wasi__) || defined(PAT_WASM_CORO)
    pat_tasks_finish();
#endif
    // the exit code is main's: an int result is the code (spec/stdlib.md)
    int code = 0;
    Obj *v = (Obj *)r;
    if (throws && v != NULL && v->tag == TAG_ENUM) {
        // `main() -> int throws E`: the code is the Ok payload
        EnumData *ed = (EnumData *)v->u.e;
        v = ed->npayload > 0 ? (Obj *)ed->payload[0].p : NULL;
    }
    if (v != NULL && v->tag == TAG_INT) {
        code = (int)(int64_t)v->u.x;
    }
    pat_release(r);
    pat_mem_report();
    pat_console_flush();
    return code & 0xff;
}

#ifdef PAT_JIT
/* a program compiled in memory (`pat run`): its entry points by address;
 * argv[0] is the script path (excluded from argv(), like an executable's
 * own path) */
int pat_jit_run(void (*init)(void), Word (*mainf)(void), int64_t throws, int argc, char **argv) {
    g_jit_init = init;
    return pat_run_program(argc, argv, mainf, throws);
}
/* `pat test`: the number of the test a forked child runs, which the
 * test file's generated `main` reads to call it (src/pat.rs, one
 * compile per file) */
static int64_t g_test_case = -1;
int64_t pat_test_case(void) { return g_test_case; }
void pat_set_test_case(int64_t n) { g_test_case = n; }
/* a REPL snippet compiled in memory: its registrations, then its
 * statements; a panic is reported and the session goes on (returns 1) */
#include <signal.h>
/* An interrupt (SIGINT) while a snippet runs: the flag its compiled
 * code checks at each function's entry and each loop's back edge (the
 * REPL's snippets, the notebook kernel's cells); the check calls
 * pat_interrupted, a panic. SIGINT between snippets is ignored. */
volatile int32_t pat_interrupt_flag = 0;
static volatile sig_atomic_t g_snippet_running = 0;
static void pat_on_sigint(int sig) {
    (void)sig;
    if (g_snippet_running) pat_interrupt_flag = 1;
}
void pat_interrupted(void) {
    pat_interrupt_flag = 0;
    pat_panic_msg("interrupted");
}
int pat_jit_repl(void (*init)(void), Word (*mainf)(void)) {
    static int handler_set = 0;
    if (!handler_set) {
        struct sigaction sa;
        memset(&sa, 0, sizeof sa);
        sa.sa_handler = pat_on_sigint;
        sigemptyset(&sa.sa_mask);
        sigaction(SIGINT, &sa, NULL);
        handler_set = 1;
    }
    pat_ensure_init();
    init();
    pat_interrupt_flag = 0;
    g_snippet_running = 1;
    jmp_buf jb;
    jmp_buf *saved = t_panic_jmp;
    Exec *saved_exec = t_exec;
    PatFrame *saved_frames = t_frames, *saved_floor = t_frames_floor;
    t_panic_jmp = &jb;
    t_frames_floor = saved_frames; /* a panic's walk stops here */
    int status = 0;
    if (setjmp(jb) == 0) {
        pat_release(p_of(mainf()));
    } else {
        fflush(stdout);
        fprintf(stderr, "panic: %s\n", t_panic_msg);
        pat_panic_text_free(t_panic_msg);
        t_panic_msg = NULL;
        t_exec = saved_exec; /* the panic may have left an event loop */
        status = 1;
    }
    g_snippet_running = 0;
    pat_interrupt_flag = 0;
    t_panic_jmp = saved;
    t_frames = saved_frames; /* the panic's longjmp skipped the frames' pops */
    t_frames_floor = saved_floor;
    fflush(stdout);
    return status;
}
#elif defined(PAT_WASM_CORO)
int main(int argc, char **argv) {
    return gt_run_main(argc, argv, pat_main, pat_main_throws);
}
#elif !defined(PAT_LIB)
int main(int argc, char **argv) {
    return pat_run_program(argc, argv, pat_main, pat_main_throws);
}
#endif

#ifndef __wasi__
/* ----- std.process: child processes on pipes ----- */
#include <spawn.h>
#include <signal.h>
#include <sys/wait.h>
#include <fcntl.h>
#if defined(__APPLE__)
#include <mach-o/dyld.h>
#elif defined(__FreeBSD__)
#include <sys/sysctl.h>
#endif
extern char **environ;
#if defined(__GLIBC__)
/* in glibc since 2.29; declared only under _GNU_SOURCE before 2.34 */
int posix_spawn_file_actions_addchdir_np(posix_spawn_file_actions_t *__restrict, const char *__restrict);
#endif

/* The `n` strings of `text`, each ended by a NUL: a NULL-terminated array
 * of them, which the caller frees. */
static char **text_items(const char *text, int64_t n) {
    char **items = (char **)calloc((size_t)n + 1, sizeof(char *));
    if (!items) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < n; i++) {
        items[i] = (char *)text;
        text += strlen(text) + 1;
    }
    return items;
}

/* The environment of a child: this process's, the `m` entries `K=V` of
 * `env` (text_items) set over it. NULL-terminated; the caller frees the
 * array, the strings are environ's and env's. */
static char **proc_env(const char *env, int64_t m) {
    size_t n = 0;
    while (environ[n]) n++;
    char **over = text_items(env, m);
    char **envp = (char **)calloc(n + (size_t)m + 1, sizeof(char *));
    if (!envp) pat_panic_msg("out of memory");
    size_t k = 0;
    for (size_t i = 0; i < n; i++) {
        const char *eq = strchr(environ[i], '=');
        size_t klen = eq ? (size_t)(eq - environ[i]) : strlen(environ[i]);
        int replaced = 0;
        for (int64_t j = 0; j < m && !replaced; j++)
            replaced = strncmp(over[j], environ[i], klen) == 0 && over[j][klen] == '=';
        if (!replaced) envp[k++] = environ[i];
    }
    for (int64_t j = 0; j < m; j++) envp[k++] = over[j];
    free(over);
    return envp;
}

/* Held from the creation of a spawn's descriptors until each is marked
 * close-on-exec or closed in the parent (std.process, std.pty): a child
 * another thread starts meanwhile would inherit them. A pty master held
 * open by another program keeps its session from hanging up, and a pipe's
 * write end held by another program keeps its reader from the end. */
static pthread_mutex_t g_spawn_mu = PTHREAD_MUTEX_INITIALIZER;

/* std.process's pipe(): out[0] the read end, out[1] the write end, both
 * close-on-exec (a child gets one only through pass_fds). 0, or the
 * errno. */
int64_t pat_pipe(int64_t *out) {
    int fd[2];
    pthread_mutex_lock(&g_spawn_mu);
    if (pipe(fd)) {
        int e = errno;
        pthread_mutex_unlock(&g_spawn_mu);
        return e;
    }
    fcntl(fd[0], F_SETFD, FD_CLOEXEC);
    fcntl(fd[1], F_SETFD, FD_CLOEXEC);
    pthread_mutex_unlock(&g_spawn_mu);
    out[0] = fd[0];
    out[1] = fd[1];
    return 0;
}

/* std.process's close_fd(): 0, or the errno */
int64_t pat_close_fd(int64_t fd) { return close((int)fd) ? errno : 0; }

/* Is a descriptor open (fdopen's check before the stream is made)? 0, or
 * the errno (EBADF). */
int64_t pat_fd_check(int64_t fd) { return fcntl((int)fd, F_GETFD) < 0 ? errno : 0; }

/* ----- std.process's raw descriptors: poll, reads and writes that do
 * not wait, socket pairs and Unix sockets, files at an offset ----- */

/* A write to a pipe or a socket whose reader is gone is an error (EPIPE),
 * not the end of the program: the first write ignores SIGPIPE, as a
 * child's start does. */
static void fd_no_sigpipe(void) {
    static int done = 0;
    if (!__atomic_load_n(&done, __ATOMIC_RELAXED)) {
        signal(SIGPIPE, SIG_IGN);
        __atomic_store_n(&done, 1, __ATOMIC_RELAXED);
    }
}

/* A socket that says itself it raises no SIGPIPE (macOS, the BSDs). */
static void fd_sock_nosigpipe(int fd) {
#ifdef SO_NOSIGPIPE
    int one = 1;
    setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, sizeof one);
#else
    (void)fd;
#endif
}

/* std.process's poll_fds(): wait until some of the `n` descriptors of
 * `fds` are ready, at most `timeout_ms` (no limit when negative).
 * want[i] is 1 to wait for fds[i] to be readable, 2 writable; it becomes
 * 1 when the descriptor is ready for that (POLLIN or POLLOUT, or an
 * error, a hangup or a descriptor that is not open: the read or write
 * then reports it), 0 when not. A negative descriptor is left out. The
 * count of ready descriptors (0 at the timeout, or when a signal ended
 * the wait), or -errno. */
int64_t pat_fd_poll(const int64_t *fds, int64_t *want, int64_t n, int64_t timeout_ms) {
    struct pollfd one[1];
    struct pollfd *p = n <= 1 ? one : (struct pollfd *)malloc(sizeof(struct pollfd) * (size_t)n);
    if (!p) return -ENOMEM;
    for (int64_t i = 0; i < n; i++) {
        p[i].fd = (int)fds[i];
        p[i].events = want[i] == 2 ? POLLOUT : POLLIN;
        p[i].revents = 0;
    }
    int r = poll(p, (nfds_t)n, timeout_ms < 0 ? -1 : (timeout_ms > INT32_MAX ? INT32_MAX : (int)timeout_ms));
    int e = errno;
    int64_t ready = 0;
    for (int64_t i = 0; i < n; i++) {
        int hit = r > 0 && (p[i].revents & (p[i].events | POLLERR | POLLHUP | POLLNVAL)) != 0;
        want[i] = hit;
        ready += hit;
    }
    if (p != one) free(p);
    if (r < 0) return e == EINTR ? 0 : -e;
    return ready;
}

/* std.process's read_fd(): what a descriptor has, at most n bytes: the
 * count (0 at the end), or -errno (EAGAIN: nothing there yet on a
 * non-blocking descriptor). */
int64_t pat_fd_read(int64_t fd, uint8_t *buf, int64_t n) {
    ssize_t r = read((int)fd, buf, (size_t)n);
    return r < 0 ? -(int64_t)errno : (int64_t)r;
}

/* std.process's write_fd(): as many of the n bytes at p as the
 * descriptor takes now: the count, or -errno (EAGAIN: full). */
int64_t pat_fd_write(int64_t fd, const uint8_t *p, int64_t n) {
    fd_no_sigpipe();
    ssize_t r = write((int)fd, p, (size_t)n);
    return r < 0 ? -(int64_t)errno : (int64_t)r;
}

/* std.process's set_blocking(): 0, or the errno */
int64_t pat_fd_set_blocking(int64_t fd, int64_t blocking) {
    int fl = fcntl((int)fd, F_GETFL, 0);
    if (fl < 0) return errno;
    fl = blocking ? (fl & ~O_NONBLOCK) : (fl | O_NONBLOCK);
    return fcntl((int)fd, F_SETFL, fl) < 0 ? errno : 0;
}

/* std.process's socketpair(): two connected Unix domain stream sockets,
 * close-on-exec, in out[0] and out[1]. 0, or the errno. */
int64_t pat_fd_socketpair(int64_t *out) {
    int fd[2];
    pthread_mutex_lock(&g_spawn_mu);
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, fd)) {
        int e = errno;
        pthread_mutex_unlock(&g_spawn_mu);
        return e;
    }
    fcntl(fd[0], F_SETFD, FD_CLOEXEC);
    fcntl(fd[1], F_SETFD, FD_CLOEXEC);
    pthread_mutex_unlock(&g_spawn_mu);
    fd_sock_nosigpipe(fd[0]);
    fd_sock_nosigpipe(fd[1]);
    out[0] = fd[0];
    out[1] = fd[1];
    return 0;
}

/* std.process's open_fd(): how 0 reads, 1 reads and writes an existing
 * file, 2 creates a new one for writing with the permission bits `perm`
 * (an existing path, a link included, is EEXIST); `follow` 0 refuses a
 * link as the last component (ELOOP). Close-on-exec. The descriptor, or
 * -errno. */
int64_t pat_fd_open(const char *path, int64_t how, int64_t perm, int64_t follow) {
    int flags = how == 0 ? O_RDONLY : how == 1 ? O_RDWR : (O_WRONLY | O_CREAT | O_EXCL);
    if (!follow) flags |= O_NOFOLLOW;
    int fd = open(path, flags | O_CLOEXEC, (mode_t)(perm & 07777));
    return fd < 0 ? -(int64_t)errno : fd;
}

/* std.process's read_at(): at most n bytes at offset `off` of a file:
 * the count (0 at the end), or -errno. */
int64_t pat_fd_pread(int64_t fd, uint8_t *buf, int64_t n, int64_t off) {
    for (;;) {
        ssize_t r = pread((int)fd, buf, (size_t)n, (off_t)off);
        if (r >= 0) return (int64_t)r;
        if (errno != EINTR) return -(int64_t)errno;
    }
}

/* std.process's write_at(): all of the n bytes at p, at offset `off` of
 * a file. 0, or the errno. */
int64_t pat_fd_pwrite(int64_t fd, const uint8_t *p, int64_t n, int64_t off) {
    while (n > 0) {
        ssize_t r = pwrite((int)fd, p, (size_t)n, (off_t)off);
        if (r < 0) {
            if (errno == EINTR) continue;
            return errno;
        }
        p += r;
        off += r;
        n -= r;
    }
    return 0;
}

/* A Unix domain stream socket, close-on-exec: the descriptor, or -errno
 * (ENAMETOOLONG for a path its address cannot hold). */
static int fd_unix_socket(const char *path, struct sockaddr_un *a) {
    memset(a, 0, sizeof *a);
    a->sun_family = AF_UNIX;
    if (strlen(path) >= sizeof a->sun_path) return -ENAMETOOLONG;
    strcpy(a->sun_path, path);
    pthread_mutex_lock(&g_spawn_mu);
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    int e = errno;
    if (fd >= 0) fcntl(fd, F_SETFD, FD_CLOEXEC);
    pthread_mutex_unlock(&g_spawn_mu);
    if (fd < 0) return -e;
    fd_sock_nosigpipe(fd);
    return fd;
}

/* std.process's listen_unix_fd(): a Unix domain stream socket bound at
 * a path and listening, non-blocking (accept_fd answers at once). The
 * descriptor, or -errno (EADDRINUSE: the path exists). */
int64_t pat_fd_listen_unix(const char *path) {
    struct sockaddr_un a;
    int fd = fd_unix_socket(path, &a);
    if (fd < 0) return fd;
    if (bind(fd, (struct sockaddr *)&a, sizeof a) < 0 || listen(fd, 128) < 0) {
        int e = errno;
        close(fd);
        return -e;
    }
    fcntl(fd, F_SETFL, fcntl(fd, F_GETFL, 0) | O_NONBLOCK);
    return fd;
}

/* std.process's connect_unix_fd(): a blocking Unix domain stream socket
 * connected to a path. The descriptor, or -errno (ENOENT, ECONNREFUSED:
 * nothing listens there). */
int64_t pat_fd_connect_unix(const char *path) {
    struct sockaddr_un a;
    int fd = fd_unix_socket(path, &a);
    if (fd < 0) return fd;
    for (;;) {
        if (connect(fd, (struct sockaddr *)&a, sizeof a) == 0) return fd;
        if (errno != EINTR) break;
    }
    int e = errno;
    close(fd);
    return -e;
}

/* std.process's accept_fd(): the next connection of a listening socket,
 * close-on-exec and blocking. The descriptor, or -errno (EAGAIN: none
 * waits on a non-blocking listener). */
int64_t pat_fd_accept(int64_t fd) {
    pthread_mutex_lock(&g_spawn_mu);
    int c = accept((int)fd, NULL, NULL);
    int e = errno;
    if (c >= 0) fcntl(c, F_SETFD, FD_CLOEXEC);
    pthread_mutex_unlock(&g_spawn_mu);
    if (c < 0) return -e;
    /* a listener's O_NONBLOCK passes to the connection on the BSDs and
     * macOS, not on Linux: blocking on every system */
    fcntl(c, F_SETFL, fcntl(c, F_GETFL, 0) & ~O_NONBLOCK);
    fd_sock_nosigpipe(c);
    return c;
}

/* std.process's exe_path(): the running executable's absolute path,
 * links resolved, into buf (n bytes): its length, or -errno. */
int64_t pat_proc_exe_path(uint8_t *buf, int64_t n) {
    char raw[4096];
#if defined(__APPLE__)
    uint32_t size = sizeof raw;
    if (_NSGetExecutablePath(raw, &size) != 0) return -ENAMETOOLONG;
#elif defined(__FreeBSD__)
    int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, -1};
    size_t size = sizeof raw;
    if (sysctl(mib, 4, raw, &size, NULL, 0) != 0) return -(int64_t)errno;
#else
    ssize_t len = readlink("/proc/self/exe", raw, sizeof raw - 1);
    if (len < 0) return -(int64_t)errno;
    raw[len] = 0;
#endif
    char *real = realpath(raw, NULL);
    if (!real) return -(int64_t)errno;
    size_t len_ = strlen(real);
    if ((int64_t)len_ > n) {
        free(real);
        return -ENAMETOOLONG;
    }
    memcpy(buf, real, len_);
    free(real);
    return (int64_t)len_;
}

/* std.process's getpid() */
int64_t pat_proc_getpid(void) { return (int64_t)getpid(); }

/* std.process's setsid(): the new session's id (this process's), or
 * -errno (EPERM: this process already leads a process group). */
int64_t pat_proc_setsid(void) {
    pid_t s = setsid();
    return s < 0 ? -(int64_t)errno : (int64_t)s;
}

/* std.process's signal_process() and process_exists() (signal 0): 0, or
 * the errno (ESRCH: no such process; EPERM: one this user may not
 * signal). */
int64_t pat_proc_signal(int64_t pid, int64_t sig) { return kill((pid_t)pid, (int)sig) < 0 ? errno : 0; }

#if !defined(__APPLE__)
#include <dirent.h>
/* Mark every descriptor from 3 up close-on-exec, but those of `keep`:
 * the child gets its three standard streams and the descriptors passed,
 * nothing else (Python's close_fds). The open ones are listed from
 * /proc/self/fd, or tried one by one up to the limit without it. Called
 * with g_spawn_mu held. */
static void cloexec_all_but(const int64_t *keep, int64_t nkeep) {
#if defined(__FreeBSD__) && defined(CLOSE_RANGE_CLOEXEC)
    /* FreeBSD has no /proc/self/fd: close_range marks each run of
     * descriptors between the kept ones (in increasing order) at once */
    {
        unsigned int lo = 3;
        int ok = 1;
        for (;;) {
            /* the smallest kept descriptor at or above lo */
            int64_t next = -1;
            for (int64_t k = 0; k < nkeep; k++)
                if (keep[k] >= (int64_t)lo && (next < 0 || keep[k] < next)) next = keep[k];
            unsigned int hi = next < 0 ? ~0U : (unsigned int)next - 1;
            if (hi >= lo && close_range(lo, hi, CLOSE_RANGE_CLOEXEC) != 0) {
                ok = 0;
                break;
            }
            if (next < 0) break;
            lo = (unsigned int)next + 1;
        }
        if (ok) return;
    }
#endif
    DIR *d = opendir("/proc/self/fd");
    int dfd = d ? dirfd(d) : -1;
    long top = 0;
    if (!d) {
        top = sysconf(_SC_OPEN_MAX);
        if (top < 0 || top > 65536) top = 65536;
    }
    for (long i = 3;; i++) {
        int fd;
        if (d) {
            struct dirent *e = readdir(d);
            if (!e) break;
            if (e->d_name[0] < '0' || e->d_name[0] > '9') continue;
            fd = atoi(e->d_name);
        } else {
            if (i >= top) break;
            fd = (int)i;
        }
        if (fd < 3 || fd == dfd) continue;
        int kept = 0;
        for (int64_t k = 0; k < nkeep && !kept; k++) kept = keep[k] == fd;
        if (kept) continue;
        int fl = fcntl(fd, F_GETFD);
        if (fl >= 0 && !(fl & FD_CLOEXEC)) fcntl(fd, F_SETFD, fl | FD_CLOEXEC);
    }
    if (d) closedir(d);
}
#endif

/* What a child's stdin, stdout or stderr is, for proc_spawn, where it is
 * not the descriptor of a file. */
enum { STREAM_PIPE = -1, STREAM_OWN = -4096 };

/* A close-on-exec copy of a descriptor, out of the way of the child's
 * standard streams; -1 with errno. */
static int above_standard(int fd) { return fcntl(fd, F_DUPFD_CLOEXEC, 3); }

/* Start `args` (text_items: out[0] of them) in `cwd` ("": the current
 * directory) with the variables of `env` (proc_env: out[1] of them).
 * out[2], out[3] and out[4] say what its stdin, stdout and stderr are:
 * STREAM_PIPE, STREAM_OWN for this process's own, or an open descriptor,
 * which stays this process's too (its position is shared; twice the same
 * for one file). out[0] becomes its pid, out[1] the write end of its
 * stdin, out[2] and out[3] the read ends of its stdout and stderr
 * (close-on-exec in this process), -1 for those without a pipe. The
 * child gets the `nkeep` descriptors of `keep` under the same numbers,
 * and no other besides its standard streams (POSIX_SPAWN_CLOEXEC_DEFAULT
 * on macOS; elsewhere every other descriptor is marked close-on-exec
 * first). With `group`, the child leads a process group of its own
 * (its pid), which pat_proc_communicate kills whole. 0, or the errno.
 * The program then ignores SIGPIPE: a write to a child that ended is an
 * error, not the end of the program. The child has its default. */
static int64_t proc_spawn(const char *args, const char *cwd, const char *env, const int64_t *keep, int64_t nkeep, int64_t *out, int group) {
    signal(SIGPIPE, SIG_IGN);
    char **argv = text_items(args, out[0]);
    int64_t nenv = out[1];
    int from[3], made[3] = {-1, -1, -1}, ours[3] = {-1, -1, -1};
    int rc = 0;
    pthread_mutex_lock(&g_spawn_mu);
    for (int i = 0; i < 3; i++) from[i] = out[2 + i] >= 0 ? (int)out[2 + i] : -1;
    for (int i = 0; i < 3 && !rc; i++) {
        int copied = -1;
        if (out[2 + i] == STREAM_PIPE) {
            int p[2];
            if (pipe(p)) {
                rc = errno;
                break;
            }
            made[i] = p[i > 0];
            ours[i] = p[i == 0];
            fcntl(ours[i], F_SETFD, FD_CLOEXEC);
            if (made[i] >= 3) {
                from[i] = made[i];
                continue;
            }
            copied = made[i];
        } else if (from[i] < 0 || from[i] >= 3) {
            continue;
        }
        /* a descriptor among the standard streams' numbers: the child's
         * dup2 of one stream would take the place of another's source */
        made[i] = above_standard(copied >= 0 ? copied : from[i]);
        if (made[i] < 0) rc = errno;
        from[i] = made[i];
        if (copied >= 0) close(copied);
    }
    if (rc) {
        pthread_mutex_unlock(&g_spawn_mu);
        for (int i = 0; i < 3; i++) {
            if (made[i] >= 0) close(made[i]);
            if (ours[i] >= 0) close(ours[i]);
        }
        free(argv);
        return rc;
    }
    posix_spawn_file_actions_t fa;
    posix_spawn_file_actions_init(&fa);
    for (int i = 0; i < 3; i++)
        if (from[i] >= 0) posix_spawn_file_actions_adddup2(&fa, from[i], i);
    for (int i = 0; i < 3; i++)
        if (made[i] >= 0) posix_spawn_file_actions_addclose(&fa, made[i]);
    posix_spawnattr_t attr;
    posix_spawnattr_init(&attr);
    /* the child ends by a write nobody reads, as from a shell */
    sigset_t sigs;
    sigemptyset(&sigs);
    sigaddset(&sigs, SIGPIPE);
    posix_spawnattr_setsigdefault(&attr, &sigs);
    short flags = POSIX_SPAWN_SETSIGDEF;
    /* process group 0: the child's own pid */
    if (group) {
        flags |= POSIX_SPAWN_SETPGROUP;
        posix_spawnattr_setpgroup(&attr, 0);
    }
#if defined(__APPLE__)
    /* every descriptor closed in the child but the dup2 targets and the
     * inherited ones */
    flags |= POSIX_SPAWN_CLOEXEC_DEFAULT;
    /* (a standard stream this process has closed is closed in the child) */
    for (int fd = 0; fd < 3; fd++)
        if (from[fd] < 0 && fcntl(fd, F_GETFD) >= 0) posix_spawn_file_actions_addinherit_np(&fa, fd);
    for (int64_t k = 0; k < nkeep; k++) posix_spawn_file_actions_addinherit_np(&fa, (int)keep[k]);
#else
    /* a descriptor duplicated onto itself loses its close-on-exec flag
     * in the child (POSIX.1-2024; glibc since 2.29, musl) */
    for (int64_t k = 0; k < nkeep; k++) posix_spawn_file_actions_adddup2(&fa, (int)keep[k], (int)keep[k]);
    cloexec_all_but(keep, nkeep);
#endif
    posix_spawnattr_setflags(&attr, flags);
    /* the _np name: macOS 26 deprecates it for posix_spawn_file_actions_addchdir,
     * which older macOS and glibc lack */
#if defined(__clang__)
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
#endif
    if (cwd && *cwd) posix_spawn_file_actions_addchdir_np(&fa, cwd);
#if defined(__clang__)
#pragma clang diagnostic pop
#endif
    pid_t pid = 0;
    char **envp = proc_env(env, nenv);
    rc = posix_spawnp(&pid, argv[0], &fa, &attr, argv, envp);
    free(envp);
    posix_spawn_file_actions_destroy(&fa);
    posix_spawnattr_destroy(&attr);
    for (int i = 0; i < 3; i++) {
        if (made[i] >= 0) close(made[i]);
        if (rc && ours[i] >= 0) close(ours[i]);
    }
    pthread_mutex_unlock(&g_spawn_mu);
    free(argv);
    if (rc) return rc;
    out[0] = pid;
    for (int i = 0; i < 3; i++) out[1 + i] = ours[i];
    return 0;
}

/* proc_spawn's child, in this process's group. */
int64_t pat_proc_spawn_fds(const char *args, const char *cwd, const char *env, const int64_t *keep, int64_t nkeep, int64_t *out) {
    return proc_spawn(args, cwd, env, keep, nkeep, out, 0);
}

/* The same, the child leading a process group of its own (run_process
 * with a time limit: its kill reaches what the child started). */
int64_t pat_proc_spawn_group(const char *args, const char *cwd, const char *env, const int64_t *keep, int64_t nkeep, int64_t *out) {
    return proc_spawn(args, cwd, env, keep, nkeep, out, 1);
}

/* A child without a pipe, with this directory, this environment and no
 * other descriptor: what a target's section `process` has too
 * (freestanding/process.c). `io` is out[2] to out[4] of proc_spawn, and
 * io[0] becomes the child's pid. */
int64_t pat_proc_start(const char *args, int64_t count, int64_t *io) {
    int64_t w[5] = {count, 0, io[0], io[1], io[2]};
    int64_t rc = proc_spawn(args, "", "", NULL, 0, w, 0);
    io[0] = w[0];
    return rc;
}

/* wait for a child: its exit status, 128 + the signal that ended it, or
 * -1 */
int64_t pat_proc_wait(int64_t pid) {
    int st = 0;
    while (waitpid((pid_t)pid, &st, 0) < 0) {
        if (errno != EINTR) return -1;
    }
    if (WIFEXITED(st)) return WEXITSTATUS(st);
    if (WIFSIGNALED(st)) return 128 + WTERMSIG(st);
    return -1;
}

/* whether a child ended, without waiting: its exit status (128 + the
 * signal that ended it), -2 while it runs, or -1 */
int64_t pat_proc_poll(int64_t pid) {
    int st = 0;
    pid_t r;
    while ((r = waitpid((pid_t)pid, &st, WNOHANG)) < 0) {
        if (errno != EINTR) return -1;
    }
    if (r == 0) return -2;
    if (WIFEXITED(st)) return WEXITSTATUS(st);
    if (WIFSIGNALED(st)) return 128 + WTERMSIG(st);
    return -1;
}

/* end a child (SIGKILL): 0, or -1 */
int64_t pat_proc_kill(int64_t pid) { return kill((pid_t)pid, SIGKILL); }
/* SIGINT: a `pat kernel` child stops the cell it runs (pat_jit_repl) */
int64_t pat_proc_interrupt(int64_t pid) { return kill((pid_t)pid, SIGINT); }

/* Milliseconds of the monotonic clock. */
static int64_t proc_mono_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (int64_t)t.tv_sec * 1000 + t.tv_nsec / 1000000;
}

/* Sleep a few milliseconds (a wait's poll interval). */
static void proc_nap(int64_t ms) {
    struct timespec t = {(time_t)(ms / 1000), (long)(ms % 1000) * 1000000L};
    while (nanosleep(&t, &t) < 0 && errno == EINTR) {
    }
}

/* Wait for a child at most `ms` milliseconds: its exit status (128 + the
 * signal that ended it), -2 when it still runs then, or -1. */
int64_t pat_proc_wait_for(int64_t pid, int64_t ms) {
    int64_t deadline = proc_mono_ms() + (ms > 0 ? ms : 0);
    int64_t nap = 1;
    for (;;) {
        int64_t st = pat_proc_poll(pid);
        if (st != -2) return st;
        int64_t left = deadline - proc_mono_ms();
        if (left <= 0) return -2;
        proc_nap(nap < left ? nap : left);
        if (nap < 20) nap *= 2;
    }
}

/* A growing byte buffer (malloc'd). */
typedef struct {
    char *p;
    size_t n, cap;
} ProcBuf;

static void proc_buf_add(ProcBuf *b, const char *s, size_t k) {
    if (b->n + k > b->cap) {
        size_t cap = b->cap ? b->cap : 4096;
        while (b->n + k > cap) cap *= 2;
        b->p = (char *)realloc(b->p, cap);
        if (!b->p) pat_panic_msg("out of memory");
        b->cap = cap;
    }
    memcpy(b->p + b->n, s, k);
    b->n += k;
}

/* End a child (its process group when it leads one) and reap it. */
static void proc_kill_reap(int64_t pid, int group) {
    if (group) kill(-(pid_t)pid, SIGKILL);
    kill((pid_t)pid, SIGKILL);
    pat_proc_wait(pid);
}

/* run_process's exchange with a child started on pipes: io[0], io[1] and
 * io[2] the descriptors of its stdin, stdout and stderr (all three closed
 * here), io[3] and io[4] the address and length of its input, io[5] the
 * time limit in milliseconds (0: none), io[6] 1 when the child leads its
 * own process group. The input is written and both outputs read as they
 * come (a child writing much to either never waits on the other), then
 * the child is waited for. out[0] its exit status (128 + a signal's
 * number), out[1] and out[2] its stdout (malloc'd) and length, out[3]
 * and out[4] its stderr. A child that stops reading its input has the
 * rest dropped (Python's communicate). 0; -1 when the time limit
 * expired: the child (its group) is killed with SIGKILL and reaped, and
 * nothing is returned; or the errno of a failed poll or read (the child
 * killed too). */
int64_t pat_proc_communicate(int64_t pid, const int64_t *io, int64_t *out) {
    int fds[3] = {(int)io[0], (int)io[1], (int)io[2]};
    const char *in = (const char *)(intptr_t)io[3];
    size_t inlen = (size_t)io[4], inpos = 0;
    int64_t deadline = io[5] > 0 ? proc_mono_ms() + io[5] : 0;
    int group = io[6] != 0;
    ProcBuf bufs[3] = {{0}, {0}, {0}};
    if (inlen == 0) {
        close(fds[0]);
        fds[0] = -1;
    } else {
        fcntl(fds[0], F_SETFL, fcntl(fds[0], F_GETFL) | O_NONBLOCK);
    }
    int timed_out = 0, err = 0;
    char chunk[65536];
    while (fds[0] >= 0 || fds[1] >= 0 || fds[2] >= 0) {
        struct pollfd p[3];
        int which[3];
        nfds_t n = 0;
        for (int i = 0; i < 3; i++) {
            if (fds[i] < 0) continue;
            p[n].fd = fds[i];
            p[n].events = i == 0 ? POLLOUT : POLLIN;
            p[n].revents = 0;
            which[n++] = i;
        }
        int wait = -1;
        if (deadline) {
            int64_t left = deadline - proc_mono_ms();
            if (left <= 0) {
                timed_out = 1;
                break;
            }
            wait = left > 1000000 ? 1000000 : (int)left;
        }
        int r = poll(p, n, wait);
        if (r < 0) {
            if (errno == EINTR) continue;
            err = errno;
            break;
        }
        for (nfds_t k = 0; k < n; k++) {
            int i = which[k];
            if (!p[k].revents) continue;
            if (i == 0) {
                size_t want = inlen - inpos < sizeof chunk ? inlen - inpos : sizeof chunk;
                ssize_t w = (p[k].revents & POLLOUT) ? write(fds[0], in + inpos, want) : -1;
                if (w > 0) inpos += (size_t)w;
                if (inpos == inlen || (w < 0 && errno != EAGAIN && errno != EINTR) || (p[k].revents & (POLLERR | POLLHUP | POLLNVAL))) {
                    close(fds[0]);
                    fds[0] = -1;
                }
            } else {
                ssize_t got = read(fds[i], chunk, sizeof chunk);
                if (got > 0) {
                    proc_buf_add(&bufs[i], chunk, (size_t)got);
                } else if (got == 0) {
                    close(fds[i]);
                    fds[i] = -1;
                } else if (errno != EAGAIN && errno != EINTR) {
                    err = errno;
                }
            }
        }
        if (err) break;
    }
    for (int i = 0; i < 3; i++)
        if (fds[i] >= 0) close(fds[i]);
    int64_t status = -1;
    if (!timed_out && !err) {
        if (deadline) {
            int64_t left = deadline - proc_mono_ms();
            status = left > 0 ? pat_proc_wait_for(pid, left) : pat_proc_poll(pid);
            if (status == -2) timed_out = 1;
        } else {
            status = pat_proc_wait(pid);
        }
    }
    if (timed_out || err) {
        proc_kill_reap(pid, group);
        free(bufs[1].p);
        free(bufs[2].p);
        out[0] = -1;
        out[1] = out[2] = out[3] = out[4] = 0;
        return timed_out ? -1 : err;
    }
    out[0] = status;
    out[1] = (int64_t)(intptr_t)bufs[1].p;
    out[2] = (int64_t)bufs[1].n;
    out[3] = (int64_t)(intptr_t)bufs[2].p;
    out[4] = (int64_t)bufs[2].n;
    return 0;
}

/* ----- std.pty: a program on a pseudo-terminal ----- */
#include <sys/ioctl.h>
#include <termios.h>
#ifdef __linux__
/* glibc declares them only under _XOPEN_SOURCE, which would hide others */
int posix_openpt(int flags);
int grantpt(int fd);
int unlockpt(int fd);
char *ptsname(int fd);
#endif

/* ptsname is not reentrant everywhere: one caller at a time */
static pthread_mutex_t g_pty_mu = PTHREAD_MUTEX_INITIALIZER;

/* The path execve runs for `name`: itself when it holds a slash, else
 * the first executable file of that name on PATH (malloc'd), NULL when
 * there is none. Found before fork: the child only calls what is safe
 * after it. */
static char *pty_find_program(const char *name) {
    if (strchr(name, '/')) return strdup(name);
    const char *path = getenv("PATH");
    if (!path || !*path) path = "/usr/bin:/bin";
    size_t nl = strlen(name);
    for (const char *p = path;;) {
        const char *end = strchr(p, ':');
        size_t dl = end ? (size_t)(end - p) : strlen(p);
        char *cand = (char *)malloc(dl + nl + 3);
        if (!cand) pat_panic_msg("out of memory");
        if (dl == 0) {
            memcpy(cand, ".", 1);
            dl = 1;
        } else {
            memcpy(cand, p, dl);
        }
        cand[dl] = '/';
        memcpy(cand + dl + 1, name, nl + 1);
        if (access(cand, X_OK) == 0) return cand;
        free(cand);
        if (!end) return NULL;
        p = end + 1;
    }
}

/* Start `args` (text_items: out[0] of them) on a new pseudo-terminal of `cols`
 * x `rows`, in `cwd` ("": the current directory), with this process's
 * environment and the out[1] variables of `env` set
 * over it (proc_env). The child leads a new session whose controlling terminal is
 * the pty, its stdin, stdout and stderr on it, the signals at their
 * defaults. out[0] becomes its pid, out[1] the pty's controller side
 * (non-blocking, close-on-exec), out[2] and out[3] the read and write
 * ends of its stop pipe (a byte written there ends the waits of
 * pat_pty_wait). 0, or the errno (a program that does
 * not start: its exec's errno, carried back on a close-on-exec pipe). */
int64_t pat_pty_start(const char *args, int64_t cols, int64_t rows, const char *cwd, const char *env, int64_t *out) {
    char **argv = text_items(args, out[0]);
    int64_t nenv = out[1];
    int err = 0;
    char *prog = pty_find_program(argv[0]);
    if (!prog) err = ENOENT;
    int master = -1, slave = -1, pipefd[2] = {-1, -1}, stop[2] = {-1, -1};
    char **envp = NULL;
    pthread_mutex_lock(&g_spawn_mu);
    int spawn_locked = 1;
    if (!err) {
        master = posix_openpt(O_RDWR | O_NOCTTY);
        if (master < 0 || grantpt(master) != 0 || unlockpt(master) != 0) err = errno ? errno : EIO;
    }
    if (!err) {
        pthread_mutex_lock(&g_pty_mu);
        const char *name = ptsname(master);
        if (name) slave = open(name, O_RDWR | O_NOCTTY);
        if (!name || slave < 0) err = errno ? errno : EIO;
        pthread_mutex_unlock(&g_pty_mu);
    }
    if (!err) {
        struct termios t;
        if (tcgetattr(slave, &t) == 0) {
#ifdef IUTF8
            t.c_iflag |= IUTF8;
#endif
            tcsetattr(slave, TCSANOW, &t);
        }
        struct winsize ws;
        memset(&ws, 0, sizeof ws);
        ws.ws_col = (unsigned short)(cols > 0 ? cols : 80);
        ws.ws_row = (unsigned short)(rows > 0 ? rows : 24);
        ioctl(slave, TIOCSWINSZ, &ws);
        fcntl(master, F_SETFD, FD_CLOEXEC);
        if (pipe(pipefd) != 0 || pipe(stop) != 0) err = errno;
    }
    if (!err) {
        fcntl(pipefd[0], F_SETFD, FD_CLOEXEC);
        fcntl(pipefd[1], F_SETFD, FD_CLOEXEC);
        fcntl(stop[0], F_SETFD, FD_CLOEXEC);
        fcntl(stop[1], F_SETFD, FD_CLOEXEC);
        fcntl(stop[1], F_SETFL, fcntl(stop[1], F_GETFL) | O_NONBLOCK);
        envp = proc_env(env, nenv);
        pid_t pid = fork();
        if (pid == 0) {
            /* the child: only calls that are safe after fork */
            sigset_t all;
            sigemptyset(&all);
            sigprocmask(SIG_SETMASK, &all, NULL);
            for (int s = 1; s < 32; s++)
                if (s != SIGKILL && s != SIGSTOP) signal(s, SIG_DFL);
            setsid();
            ioctl(slave, TIOCSCTTY, 0);
            dup2(slave, 0);
            dup2(slave, 1);
            dup2(slave, 2);
            if (slave > 2) close(slave);
            close(master);
            close(pipefd[0]);
            int e = 0;
            if (cwd && *cwd && chdir(cwd) != 0) e = errno;
            if (!e) {
                execve(prog, argv, envp);
                e = errno;
            }
            ssize_t w = write(pipefd[1], &e, sizeof e);
            (void)w;
            _exit(127);
        }
        /* the slave is the child's alone: closed before another thread
         * may start a child */
        close(slave);
        slave = -1;
        pthread_mutex_unlock(&g_spawn_mu);
        spawn_locked = 0;
        if (pid < 0) {
            err = errno;
        } else {
            close(pipefd[1]);
            pipefd[1] = -1;
            int e = 0;
            ssize_t r;
            while ((r = read(pipefd[0], &e, sizeof e)) < 0 && errno == EINTR) {
            }
            if (r == (ssize_t)sizeof e) {
                /* the program did not start: the child ended at once */
                int st;
                while (waitpid(pid, &st, 0) < 0 && errno == EINTR) {
                }
                err = e;
            } else {
                out[0] = pid;
                out[1] = master;
                out[2] = stop[0];
                out[3] = stop[1];
            }
        }
    }
    if (spawn_locked) pthread_mutex_unlock(&g_spawn_mu);
    if (pipefd[0] >= 0) close(pipefd[0]);
    if (pipefd[1] >= 0) close(pipefd[1]);
    if (slave >= 0) close(slave);
    if (err && master >= 0) close(master);
    if (err && stop[0] >= 0) close(stop[0]);
    if (err && stop[1] >= 0) close(stop[1]);
    if (!err) {
        int fl = fcntl(master, F_GETFL);
        fcntl(master, F_SETFL, fl | O_NONBLOCK);
    }
    free(envp);
    free(prog);
    free(argv);
    return err;
}

/* Set a pty's size (the program gets SIGWINCH): 0, or the errno. */
int64_t pat_pty_resize(int64_t fd, int64_t cols, int64_t rows) {
    struct winsize ws;
    memset(&ws, 0, sizeof ws);
    ws.ws_col = (unsigned short)cols;
    ws.ws_row = (unsigned short)rows;
    return ioctl((int)fd, TIOCSWINSZ, &ws) == 0 ? 0 : errno;
}

/* Up to n bytes of a pty: their count, 0 at the end (the program's side
 * closed: EIO on Linux), or -errno (-EAGAIN: none yet). */
int64_t pat_pty_read(int64_t fd, uint8_t *buf, int64_t n) {
    ssize_t r = read((int)fd, buf, (size_t)n);
    if (r >= 0) return r;
    if (errno == EIO) return 0;
    return -errno;
}

/* Write up to n bytes to a pty: how many, or -errno (-EAGAIN: full). */
int64_t pat_pty_write(int64_t fd, const uint8_t *buf, int64_t n) {
    ssize_t r = write((int)fd, buf, (size_t)n);
    return r >= 0 ? r : -errno;
}

/* Wait until a pty can be read (write 0) or written (write 1), or its
 * stop pipe has a byte, the running coroutine suspended meanwhile:
 * 1 when stopped, 0 otherwise. */
int64_t pat_pty_wait(int64_t fd, int64_t write, int64_t stop) {
    struct pollfd p = { (int)stop, POLLIN, 0 };
    if (poll(&p, 1, 0) > 0) return 1;
    aio_wait_fd2((int)fd, write ? POLLOUT : POLLIN, (int)stop);
    return poll(&p, 1, 0) > 0 ? 1 : 0;
}

/* Wait for a pty's program to end: its exit status, 128 + a signal, or
 * -1. Once the pty is hung up (a byte in its stop pipe), what the
 * program still writes is read and dropped meanwhile, as a closed
 * terminal drops it: on macOS a process ending cannot close its
 * terminal while output it wrote waits there unread. While the program
 * stays silent, SIGHUP goes to it and its process group again, 200 ms
 * after the hangup, then at doubling intervals up to 6.4 s: an
 * interactive shell lets one through unheeded at some moments of its
 * work (macOS's sh under patedit's tests), and the pid stays its own
 * until this reaps it. A program that wrote since the last SIGHUP is
 * running its handler and gets none: dash starts its trap again, nested,
 * at each SIGHUP, and a trap writing to the terminal under SIGHUP every
 * 200 ms overflowed its stack (SIGSEGV) in 15 runs of 15. */
int64_t pat_pty_reap(int64_t pid, int64_t fd, int64_t stop) {
    struct pollfd s = { (int)stop, POLLIN, 0 };
    if (stop < 0 || fd < 0 || poll(&s, 1, 0) <= 0) return pat_proc_wait(pid);
    int64_t next = 20, gap = 20; /* in 10 ms polls */
    int wrote = 0;
    for (int64_t n = 1;; n++) {
        int64_t st = pat_proc_poll(pid);
        if (st != -2) return st;
        uint8_t buf[4096];
        while (read((int)fd, buf, sizeof buf) > 0) {
            wrote = 1;
        }
        struct pollfd p = { (int)fd, POLLIN, 0 };
        poll(&p, 1, 10);
        if (n == next) {
            if (!wrote) {
                kill((pid_t)pid, SIGHUP);
                kill(-(pid_t)pid, SIGHUP);
            }
            wrote = 0;
            if (gap < 640) gap *= 2;
            next = n + gap;
        }
    }
}
#endif /* __wasi__ */

/* ---- std.fs: directories and file metadata ---- */
#include <sys/stat.h>
#include <dirent.h>
#include <errno.h>

/* The text of an IoError of runtime/std/fs.pat, malloc'd: `what path:
 * reason (os error e)`, 5 (EIO) for an errno that is not positive. */
char *pat_fs_error(const char *what, const char *path, int64_t n, int64_t e) {
    if (e == PAT_E_NUL) return pat_name_nul_text(what, path, n);
    int code = e > 0 ? (int)e : EIO;
    const char *why = strerror(code);
    size_t room = strlen(what) + (size_t)n + strlen(why) + 40;
    char *text = malloc(room);
    if (!text) pat_panic_msg("out of memory");
    snprintf(text, room, "%s %.*s: %s (os error %d)", what, (int)n, path, why, code);
    return text;
}

/* The functions below take a path and `n`, its bytes: one that holds a NUL
 * is refused (PAT_E_NUL), as the system would read another name. Those of a
 * system pat knows by its platform module are in freestanding/files.c. */

/* Whether a path exists. */
int64_t pat_fs_exists(const char *path, int64_t n) {
    return !pat_name_has_nul(path, n) && access(path, F_OK) == 0;
}

/* A file's metadata: out[0] its kind (1 a regular file, 2 a directory,
 * 3 anything else), out[1] its size in bytes, out[2] its modification
 * time in nanoseconds since the epoch. Symbolic links are followed. 0,
 * or the errno. */
int64_t pat_fs_stat(const char *path, int64_t n, int64_t *out) {
    if (pat_name_has_nul(path, n)) return PAT_E_NUL;
    struct stat st;
    if (stat(path, &st) != 0) return errno ? errno : -1;
    out[0] = S_ISREG(st.st_mode) ? 1 : S_ISDIR(st.st_mode) ? 2 : 3;
    out[1] = (int64_t)st.st_size;
#ifdef __APPLE__
    out[2] = (int64_t)st.st_mtimespec.tv_sec * 1000000000 + st.st_mtimespec.tv_nsec;
#else
    out[2] = (int64_t)st.st_mtim.tv_sec * 1000000000 + st.st_mtim.tv_nsec;
#endif
    return 0;
}

/* The same of a path itself, a symbolic link not followed: out[0] is 4
 * for a link. 0, or the errno. */
int64_t pat_fs_lstat(const char *path, int64_t n, int64_t *out) {
    if (pat_name_has_nul(path, n)) return PAT_E_NUL;
    struct stat st;
    if (lstat(path, &st) != 0) return errno ? errno : -1;
    out[0] = S_ISLNK(st.st_mode) ? 4 : S_ISREG(st.st_mode) ? 1 : S_ISDIR(st.st_mode) ? 2 : 3;
    out[1] = (int64_t)st.st_size;
#ifdef __APPLE__
    out[2] = (int64_t)st.st_mtimespec.tv_sec * 1000000000 + st.st_mtimespec.tv_nsec;
#else
    out[2] = (int64_t)st.st_mtim.tv_sec * 1000000000 + st.st_mtim.tv_nsec;
#endif
    return 0;
}

/* Whether a path is a symbolic link (not followed): 1, 0. */
int64_t pat_fs_is_link(const char *path, int64_t n) {
    struct stat st;
    return !pat_name_has_nul(path, n) && lstat(path, &st) == 0 && S_ISLNK(st.st_mode);
}

/* A path's permission bits (st_mode & 07777), or -errno. */
int64_t pat_fs_mode(const char *path, int64_t n) {
    if (pat_name_has_nul(path, n)) return -PAT_E_NUL;
    struct stat st;
    if (stat(path, &st) != 0) return -(errno ? errno : 1);
    return (int64_t)(st.st_mode & 07777);
}

/* Set a path's permission bits. 0, or the errno. */
int64_t pat_fs_chmod(const char *path, int64_t n, int64_t mode) {
    if (pat_name_has_nul(path, n)) return PAT_E_NUL;
    return chmod(path, (mode_t)mode) == 0 ? 0 : (errno ? errno : -1);
}

/* The current directory (malloc'd), or NULL with errno set. */
char *pat_fs_getcwd(void) {
    return getcwd(NULL, 0);
}

/* mkdir with mode 0777 (the umask applies). With parents, the missing
 * directories above it too, and an existing directory is success (as
 * `mkdir -p`). 0, or the errno. */
int64_t pat_fs_mkdir(const char *path, int64_t n, int64_t parents) {
    if (pat_name_has_nul(path, n)) return PAT_E_NUL;
    if (!parents) return mkdir(path, 0777) == 0 ? 0 : (errno ? errno : -1);
    char *p = strdup(path);
    size_t len = strlen(p);
    for (size_t i = 1; i <= len; i++) {
        if (i < len && p[i] != '/') continue;
        char c = p[i];
        p[i] = 0;
        if (mkdir(p, 0777) != 0 && errno != EEXIST) {
            int e = errno;
            free(p);
            return e;
        }
        p[i] = c;
    }
    free(p);
    struct stat st;
    if (stat(path, &st) != 0 || !S_ISDIR(st.st_mode)) return EEXIST;
    return 0;
}

/* A directory's entries but `.` and `..`, each name followed by a NUL,
 * in a malloc'd buffer whose address goes to out[0]. The bytes, or
 * minus the errno. */
int64_t pat_fs_list(const char *path, int64_t bytes, int64_t *out) {
    if (pat_name_has_nul(path, bytes)) return -PAT_E_NUL;
    DIR *d = opendir(path);
    if (!d) return -(errno ? errno : 1);
    size_t cap = 4096, n = 0;
    char *buf = (char *)malloc(cap);
    for (;;) {
        errno = 0;
        struct dirent *e = readdir(d);
        if (!e) break;
        const char *s = e->d_name;
        if (s[0] == '.' && (s[1] == 0 || (s[1] == '.' && s[2] == 0))) continue;
        size_t k = strlen(s) + 1;
        if (n + k > cap) {
            while (n + k > cap) cap *= 2;
            buf = (char *)realloc(buf, cap);
        }
        memcpy(buf + n, s, k);
        n += k;
    }
    int failed = errno;
    closedir(d);
    if (failed) {
        free(buf);
        return -(int64_t)failed;
    }
    out[0] = (int64_t)(intptr_t)buf;
    return (int64_t)n;
}

/* fopen: the stream's address, or minus the errno (std.fs words its
 * IoError with the system's reason); a directory is EISDIR. */
int64_t pat_fs_fopen(const char *path, int64_t n, const char *mode) {
    if (pat_name_has_nul(path, n)) return -PAT_E_NUL;
    FILE *f = pat_fopen(path, mode);
    if (!f) return -(errno ? errno : EIO);
    /* a directory opens for reading, but is not a file (Python's open) */
    struct stat st;
    if (fstat(fileno(f), &st) == 0 && S_ISDIR(st.st_mode)) {
        pat_fclose(f);
        return -EISDIR;
    }
    return (int64_t)(intptr_t)f;
}

/* remove (a file, or an empty directory): 0, or the errno. */
int64_t pat_fs_remove(const char *path, int64_t n) {
    if (pat_name_has_nul(path, n)) return PAT_E_NUL;
    return remove(path) == 0 ? 0 : (errno ? errno : EIO);
}

/* rename: 0, or the errno. */
int64_t pat_fs_rename(const char *src, int64_t n, const char *dst, int64_t m) {
    if (pat_name_has_nul(src, n) || pat_name_has_nul(dst, m)) return PAT_E_NUL;
    return rename(src, dst) == 0 ? 0 : (errno ? errno : EIO);
}

/* A path made absolute, its links and `.`/`..` resolved: its address
 * (malloc'd), or minus the errno (it does not exist). */
int64_t pat_fs_resolve(const char *path, int64_t n) {
    if (pat_name_has_nul(path, n)) return -PAT_E_NUL;
    char *p = realpath(path, NULL);
    if (!p) return -(errno ? errno : EIO);
    return (int64_t)(intptr_t)p;
}

/* The errno a failed stdio call left (fwrite, fclose). */
int64_t pat_errno(void) { return errno ? errno : EIO; }

/* A symbolic link's target as stored (readlink), its bytes in a malloc'd
 * buffer whose address goes to out[0]. Their count, or minus the errno. */
int64_t pat_fs_readlink(const char *path, int64_t *out) {
    size_t cap = 256;
    for (;;) {
        char *buf = (char *)malloc(cap);
        if (!buf) pat_panic_msg("out of memory");
        ssize_t n = readlink(path, buf, cap);
        if (n < 0) {
            int e = errno ? errno : EIO;
            free(buf);
            return -e;
        }
        if ((size_t)n < cap) {
            out[0] = (int64_t)(intptr_t)buf;
            return (int64_t)n;
        }
        free(buf);
        cap *= 2;
    }
}

/* ---------- std.table: a file's bytes at an offset ---------- */

/* Read n bytes of descriptor fd at byte `at` into buf with pread, again
   until n bytes are read or the file ends (a pread may return fewer).
   Returns the bytes read (fewer than n at the end of the file), -1 on an
   error. */
/* Open path for reading, a descriptor with no stdio stream (std.table's
   readers: tasks open and close them at once, which stdio streams make
   wait on each other). Returns the descriptor, -1 on an error. */
int64_t pat_open_read(const char *path) {
    int fd;
    do fd = open(path, O_RDONLY | O_CLOEXEC);
    while (fd < 0 && errno == EINTR);
    return fd;
}

int64_t pat_pread_full(int64_t fd, uint8_t *buf, int64_t n, int64_t at) {
    int64_t got = 0;
    while (got < n) {
        ssize_t r = pread((int)fd, buf + got, (size_t)(n - got), (off_t)(at + got));
        if (r < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (r == 0) break;
        got += r;
    }
    return got;
}

/* ---------- std.bgzf: one BGZF block ---------- */

#include <zlib.h>

/* The BGZF block at byte `at` of descriptor fd (a gzip member whose BC
   extra subfield holds its size less one; the SAM/BAM specification,
   §4.1), read with pread into scratch (65536 bytes) and inflated into
   out (65536 bytes), its CRC32 and length checked. Returns the inflated
   length (0 for an empty block: the end marker), -1 at the end of the
   file, -2 when the bytes there are not a valid BGZF block; *csize gets
   the block's size in the file. */
int64_t pat_bgzf_block(int64_t fd, int64_t at, uint8_t *out, uint8_t *scratch, int64_t *csize) {
    ssize_t got = pread((int)fd, scratch, 12, (off_t)at);
    if (got == 0) return -1;
    if (got != 12 || scratch[0] != 31 || scratch[1] != 139 || scratch[2] != 8 || !(scratch[3] & 4)) return -2;
    size_t xlen = scratch[10] | (size_t)scratch[11] << 8;
    if (12 + xlen > 65536 || pread((int)fd, scratch + 12, xlen, (off_t)(at + 12)) != (ssize_t)xlen) return -2;
    size_t bsize = 0;
    for (size_t p = 12; p + 4 <= 12 + xlen;) {
        size_t slen = scratch[p + 2] | (size_t)scratch[p + 3] << 8;
        if (scratch[p] == 'B' && scratch[p + 1] == 'C' && slen == 2 && p + 6 <= 12 + xlen)
            bsize = (scratch[p + 4] | (size_t)scratch[p + 5] << 8) + 1;
        p += 4 + slen;
    }
    if (bsize < 12 + xlen + 8 || bsize > 65536) return -2;
    if (pread((int)fd, scratch, bsize, (off_t)at) != (ssize_t)bsize) return -2;
    uint32_t crc = scratch[bsize - 8] | (uint32_t)scratch[bsize - 7] << 8 | (uint32_t)scratch[bsize - 6] << 16 | (uint32_t)scratch[bsize - 5] << 24;
    uint32_t isize = scratch[bsize - 4] | (uint32_t)scratch[bsize - 3] << 8 | (uint32_t)scratch[bsize - 2] << 16 | (uint32_t)scratch[bsize - 1] << 24;
    if (isize > 65536) return -2;
    z_stream z;
    memset(&z, 0, sizeof z);
    if (inflateInit2(&z, -15) != Z_OK) return -2;
    z.next_in = scratch + 12 + xlen;
    z.avail_in = (uInt)(bsize - 12 - xlen - 8);
    z.next_out = out;
    z.avail_out = 65536;
    int r = inflate(&z, Z_FINISH);
    uLong n = z.total_out;
    inflateEnd(&z);
    if (r != Z_STREAM_END || n != isize || crc32(0L, out, (uInt)n) != crc) return -2;
    *csize = (int64_t)bsize;
    return (int64_t)n;
}

/* ---------- std.gzip: gzip in memory ---------- */

/* Inflate the gzip members of n bytes one after the other (zero bytes
   between and after them skipped, as Python's gzip.decompress), each
   one's CRC32 and length checked, into a malloc'd buffer whose address
   goes to out[0] (none for an empty result). Returns its length; -1 when
   the bytes do not start a gzip member, -2 when they end inside one, -3
   when a member is corrupt. */
int64_t pat_gz_inflate(const uint8_t *src, int64_t n, int64_t *out) {
    out[0] = 0;
    size_t cap = n > 0 ? (size_t)n * 3 + 64 : 64, len = 0, at = 0;
    uint8_t *buf = NULL;
    z_stream z;
    memset(&z, 0, sizeof z);
    if (inflateInit2(&z, 16 + 15) != Z_OK) pat_panic_msg("out of memory");
    int64_t rc = 0;
    while (at < (size_t)n) {
        if (src[at] == 0) {
            at++;
            continue;
        }
        if ((size_t)n - at < 2 || src[at] != 0x1f || src[at + 1] != 0x8b) {
            rc = -1;
            break;
        }
        inflateReset(&z);
        z.next_in = (Bytef *)(src + at);
        z.avail_in = 0;
        size_t left = (size_t)n - at;
        int r = Z_OK;
        while (r != Z_STREAM_END) {
            if (z.avail_in == 0) {
                if (left == 0) break;
                uInt k = left > 0x40000000u ? 0x40000000u : (uInt)left;
                z.avail_in = k;
                left -= k;
            }
            if (len == cap || !buf) {
                if (buf) cap *= 2;
                buf = (uint8_t *)realloc(buf, cap);
                if (!buf) pat_panic_msg("out of memory");
            }
            z.next_out = buf + len;
            z.avail_out = (uInt)(cap - len > 0x40000000u ? 0x40000000u : cap - len);
            uInt before = z.avail_out;
            r = inflate(&z, Z_NO_FLUSH);
            len += before - z.avail_out;
            if (r != Z_OK && r != Z_STREAM_END && r != Z_BUF_ERROR) break;
        }
        if (r != Z_STREAM_END) {
            rc = (r == Z_OK || r == Z_BUF_ERROR) ? -2 : -3;
            break;
        }
        at = (size_t)((const uint8_t *)z.next_in - src);
    }
    inflateEnd(&z);
    if (rc < 0) {
        free(buf);
        return rc;
    }
    out[0] = (int64_t)(intptr_t)buf;
    return (int64_t)len;
}

/* Compress n bytes into one gzip member (no file name, modification
   time 0, OS byte 255: Python's gzip.compress) at a zlib level (0 to 9), into a malloc'd buffer whose address
   goes to out[0]. Returns its length. */
int64_t pat_gz_deflate(const uint8_t *src, int64_t n, int64_t level, int64_t *out) {
    z_stream z;
    memset(&z, 0, sizeof z);
    if (deflateInit2(&z, (int)level, Z_DEFLATED, 16 + 15, 8, Z_DEFAULT_STRATEGY) != Z_OK) pat_panic_msg("out of memory");
    size_t cap = (size_t)deflateBound(&z, (uLong)n) + 64;
    uint8_t *buf = (uint8_t *)malloc(cap);
    if (!buf) pat_panic_msg("out of memory");
    /* zlib counts in uInt: the input and the room are given 1 GiB at a
       time (pat_gz_inflate's chunks), so an input over 4 GiB is whole */
    z.next_in = (Bytef *)src;
    z.next_out = buf;
    size_t in_left = n > 0 ? (size_t)n : 0, out_left = cap;
    int r;
    for (;;) {
        if (z.avail_in == 0 && in_left > 0) {
            uInt k = in_left > 0x40000000u ? 0x40000000u : (uInt)in_left;
            z.avail_in = k;
            in_left -= k;
        }
        if (z.avail_out == 0 && out_left > 0) {
            uInt k = out_left > 0x40000000u ? 0x40000000u : (uInt)out_left;
            z.avail_out = k;
            out_left -= k;
        }
        r = deflate(&z, in_left == 0 ? Z_FINISH : Z_NO_FLUSH);
        if (r == Z_STREAM_END) break;
        if (r != Z_OK && r != Z_BUF_ERROR) break;
        /* no room left at all (deflateBound's promise broken), or no
           progress possible: a failure, not a loop */
        if (z.avail_out == 0 && out_left == 0) break;
        if (r == Z_BUF_ERROR && z.avail_in == 0 && in_left == 0) break;
    }
    size_t len = z.total_out;
    deflateEnd(&z);
    if (r != Z_STREAM_END) pat_panic_msg("gzip: deflate failed");
    /* the OS byte: 255 (unknown), as Python's gzip.compress writes it,
       not zlib's own system's: the same bytes on every system */
    buf[9] = 255;
    out[0] = (int64_t)(intptr_t)buf;
    return (int64_t)len;
}

/* ---------- std.zip: an archive read in place ---------- */

/* Open a zip archive for reading: the descriptor, its size in out[0];
   or minus the errno (a directory: EISDIR). */
int64_t pat_zip_open(const char *path, int64_t *out) {
    int fd;
    do fd = open(path, O_RDONLY | O_CLOEXEC);
    while (fd < 0 && errno == EINTR);
    if (fd < 0) return -(errno ? errno : EIO);
    struct stat st;
    if (fstat(fd, &st) != 0) {
        int e = errno ? errno : EIO;
        close(fd);
        return -e;
    }
    if (S_ISDIR(st.st_mode)) {
        close(fd);
        return -EISDIR;
    }
    out[0] = (int64_t)st.st_size;
    return fd;
}

void pat_zip_close(int64_t fd) {
    if (fd >= 0) close((int)fd);
}

/* n bytes at byte `at` of the descriptor (fewer at its end): their count,
   or minus the errno. */
int64_t pat_zip_pread(int64_t fd, uint8_t *buf, int64_t n, int64_t at) {
    int64_t r = pat_pread_full(fd, buf, n, at);
    return r < 0 ? -(errno ? errno : EIO) : r;
}

/* A raw deflate stream's inflater (zlib, no header): its address. */
int64_t pat_zip_inflate_new(void) {
    z_stream *z = (z_stream *)calloc(1, sizeof(z_stream));
    if (!z || inflateInit2(z, -15) != Z_OK) pat_panic_msg("out of memory");
    return (int64_t)(intptr_t)z;
}

/* Inflate from the n bytes at src into the cap bytes at dst: io[0] gets
   the bytes taken, io[1] the bytes made. 1 at the stream's end, 0 when
   it goes on (more input or more room), -1 when the data is corrupt. */
int64_t pat_zip_inflate(int64_t h, const uint8_t *src, int64_t n, uint8_t *dst, int64_t cap, int64_t *io) {
    z_stream *z = (z_stream *)(intptr_t)h;
    uInt in = (uInt)(n > 0x40000000 ? 0x40000000 : n), room = (uInt)(cap > 0x40000000 ? 0x40000000 : cap);
    z->next_in = (Bytef *)src;
    z->avail_in = in;
    z->next_out = dst;
    z->avail_out = room;
    int r = inflate(z, Z_NO_FLUSH);
    io[0] = (int64_t)(in - z->avail_in);
    io[1] = (int64_t)(room - z->avail_out);
    if (r == Z_STREAM_END) return 1;
    return r == Z_OK || r == Z_BUF_ERROR ? 0 : -1;
}

void pat_zip_inflate_free(int64_t h) {
    z_stream *z = (z_stream *)(intptr_t)h;
    if (!z) return;
    inflateEnd(z);
    free(z);
}

/* The CRC-32 of n bytes, continued from crc (0 to start). */
int64_t pat_zip_crc32(int64_t crc, const uint8_t *p, int64_t n) {
    uLong c = (uLong)crc;
    while (n > 0) {
        uInt k = (uInt)(n > 0x40000000 ? 0x40000000 : n);
        c = crc32(c, p, k);
        p += k;
        n -= k;
    }
    return (int64_t)c;
}
