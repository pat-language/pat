/* pat runtime: contexts, stacks of their own for a coroutine, a generator
 * or a green thread (context.c), the boundary a panic stops at, and
 * generators (generator.c). It needs no header of an operating system
 * beyond setjmp's: a target without a C library has these too, where its
 * system gives stacks. */
#ifndef PAT_RUNTIME_CONTEXT_H
#define PAT_RUNTIME_CONTEXT_H

#include "internal.h"

/* What a build says of its system:
 *   PAT_ONE_THREAD  one thread runs everything: the pool's threads are
 *                   green threads on it, each a context (green.c);
 *   PAT_ASYNCIFY    Binaryen's asyncify switches the contexts and there is
 *                   no setjmp (wasm, PAT_ONE_THREAD too); else the switch
 *                   is the processor's.
 * A wasm build without them has no context: no task, future, generator or
 * channel. A target without an operating system has one thread. */
#if defined(PAT_FREESTANDING) && !defined(PAT_ONE_THREAD)
#define PAT_ONE_THREAD 1
#endif
#if !defined(__wasi__) || defined(PAT_ASYNCIFY)
#define PAT_CONTEXTS 1
#endif

#ifdef PAT_CONTEXTS

/* a function's name in assembly */
#if defined(__APPLE__)
#define ASM_NAME(n) "_" #n
#else
#define ASM_NAME(n) #n
#endif

/* ----- contexts ----- */

/* the stack of a coroutine or a generator */
#define CORO_STACK_SIZE (2 * 1024 * 1024)

/* The system's part: the lowest address of a stack of `bytes` bytes, an
 * overflow of which faults, or NULL; and its end. platform.c has them, or
 * freestanding/stacks.c. */
void *pat_stack_map(size_t bytes);
void pat_stack_unmap(void *stack, size_t bytes);

#ifdef _WIN32
/* The lowest address the stack that holds `in` has memory at (win.c):
 * the stack grows below it, a guard page at a time, as the thread's own
 * does, where the thread says it runs on that stack (its TEB). */
void *pat_stack_limit(void *in);
#endif

/* A stack of CORO_STACK_SIZE bytes, one that was given back or a new one;
 * what an earlier context wrote is still there. */
void *pat_stack_take(void);
void pat_stack_give(void *stack);

/* A context on the stack: what a first switch goes to, where `entry(arg)`
 * runs. It ends by switching away for good. */
void *pat_context_on(void *stack, size_t bytes, void (*entry)(void *), void *arg);

/* The switch: the running context goes to *save, and `to`, a context made
 * or saved, runs. It returns when something switches back. */
void pat_coro_switch(void **save, void *to);

#ifdef PAT_ONE_THREAD
/* The memory of a green thread's context, which has a stack of `stack`
 * bytes: pat_context_bytes(stack) bytes for pat_context_on, or NULL; and its
 * end. */
size_t pat_context_bytes(size_t stack);
void *pat_context_alloc(size_t stack);
void pat_context_free(void *block, size_t stack);
#endif
#ifdef PAT_ASYNCIFY
/* a context on new memory (free() ends it) */
void *pat_context_new(size_t stack, void (*entry)(void *), void *arg);
/* the contexts' base: runs `first`, and those it switches to, until its
 * entry returns */
void co_base(void *first);
#endif

#if defined(__SANITIZE_ADDRESS__)
void __sanitizer_start_switch_fiber(void **fake_stack_save, const void *bottom, size_t size);
void __sanitizer_finish_switch_fiber(void *fake_stack_save, const void **bottom_old, size_t *size_old);
#endif

/* ----- the boundary of a panic -----
 * A panic under a boundary ends the call the boundary is around, not the
 * program: the boundary gets its text. NULL: there is none. */
#ifdef PAT_ASYNCIFY
/* a call run in a context of its own (pat_catch_call), or a generator's
 * body, whose resumer catches */
typedef struct PatCatch {
    void *waiter;              /* the context the panic switches to */
    char *msg;
    void (*fn)(void *);
    void *arg;
    struct PatCatch *outer;
    /* a generator's: ends `of` with the text and switches away */
    void (*ended)(void *of, char *msg);
    void *of;
} PatCatch;
extern PatCatch *t_catch;
int pat_catch_call(void (*fn)(void *), void *arg, char **msg);
/* the end of a panic under a boundary (t_catch is set) */
_Noreturn void pat_catch_panic(const char *msg);
#else
#ifdef _WIN32
#include "win_jump.h"
#else
#include <setjmp.h>
#endif
/* what the end of a panic jumps to (platform.c's pat_panic_end; without an
 * operating system pat_panic_caught, the text then core.c's own), its text
 * in t_panic_msg */
extern PAT_TLS jmp_buf *t_panic_jmp;
#endif
extern PAT_TLS char *t_panic_msg;

/* ----- generators (generator.c), as the hooks of their boxes ask ----- */

void pat_gen_free(void *gen_data);
void *pat_gen_method(void *gen, const char *name, Slot *args);
void *pat_gen_next(void *gen);
#ifdef PAT_ONE_THREAD
/* a green thread's running generator goes, another's comes */
void *pat_gen_swap(void *running);
#endif

#endif /* PAT_CONTEXTS */

#endif /* PAT_RUNTIME_CONTEXT_H */
