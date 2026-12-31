/* pat runtime: contexts (context.h): the switch between two stacks, a
 * stack's first context, the stacks kept for the next one, and the
 * boundary of a panic. The coroutines of executor.c, the green threads of
 * green.c and the generators of generator.c stand on it. */
#include "context.h"

#ifdef PAT_CONTEXTS

PAT_TLS char *t_panic_msg = NULL;

#ifdef PAT_ASYNCIFY
/* ----- wasm: contexts switched by asyncify -----
 * Binaryen's asyncify pass (src/codegen/wasm.rs runs it on the linked
 * module) lets a call unwind the wasm call stack into a buffer and later
 * rewind it. A context is a buffer for that, a C shadow stack of its own
 * (the frames' memory in linear memory) and an entry function. Every
 * context runs from the base loop (co_base, left uninstrumented): a
 * switch unwinds the running context back to it, saving its shadow
 * stack pointer, and the base rewinds the next one into the point where
 * it unwound. */

#include <stdio.h>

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

/* the block holds the context, its unwind buffer, then its shadow stack up
 * to its end */
void *pat_context_on(void *block, size_t size, void (*entry)(void *), void *arg) {
    Ctx *c = (Ctx *)block;
    memset(c, 0, sizeof(Ctx));
    c->ad.cur = c->unwound;
    c->ad.end = c->unwound + CO_UNWIND_SIZE;
    c->entry = entry;
    c->arg = arg;
    c->sp = (void *)(((uintptr_t)block + size) & ~(uintptr_t)15);
    return c;
}

size_t pat_context_bytes(size_t stack) { return sizeof(Ctx) + CO_UNWIND_SIZE + stack; }
void *pat_context_alloc(size_t stack) { return malloc(pat_context_bytes(stack)); }
void pat_context_free(void *block, size_t stack) {
    (void)stack;
    free(block);
}

void *pat_context_new(size_t stack, void (*entry)(void *), void *arg) {
    void *block = pat_context_alloc(stack);
    if (!block) pat_panic_msg("out of memory (a context)");
    return pat_context_on(block, pat_context_bytes(stack), entry, arg);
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
__attribute__((noinline)) void co_base(void *first) {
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

/* a coroutine's saved "stack pointer" is its context */
void pat_coro_switch(void **save, void *to) { ctx_switch((Ctx **)save, (Ctx *)to); }

/* ----- the boundary of a panic, without setjmp ----- */

PatCatch *t_catch = NULL;

static void catch_entry(void *a) {
    PatCatch *k = (PatCatch *)a;
    k->fn(k->arg);
    ctx_switch(NULL, (Ctx *)k->waiter);
}

/* fn(arg) under a panic boundary: 0, or 1 with *msg the panic's message
 * (malloc'd); a panic abandons the child context, as longjmp abandons
 * the frames it skips */
int pat_catch_call(void (*fn)(void *), void *arg, char **msg) {
    PatCatch k;
    memset(&k, 0, sizeof k);
    k.fn = fn;
    k.arg = arg;
    k.outer = t_catch;
    PatFrame *saved_frames = t_frames, *saved_floor = t_frames_floor;
    int saved_unwinding = t_unwinding;
    void *child = pat_context_new(4u << 20, catch_entry, &k);
    t_catch = &k;
    t_frames_floor = saved_frames; /* a panic's walk stops here */
    t_unwinding = 0;
    pat_coro_switch(&k.waiter, child);
    t_catch = k.outer;
    t_frames = saved_frames; /* a panic abandoned the child's frames */
    t_frames_floor = saved_floor;
    t_unwinding = saved_unwinding;
    free(child);
    *msg = k.msg;
    return k.msg != NULL;
}

/* a generator's boundary ends the generator (its resumer panics again); a
 * call's hands its waiter the message. The panicking context is never
 * resumed. */
_Noreturn void pat_catch_panic(const char *msg) {
    PatCatch *k = t_catch;
    char *text = strdup(msg);
    if (k->ended) k->ended(k->of, text);
    k->msg = text;
    ctx_switch(NULL, (Ctx *)k->waiter);
    abort();
}

#else
/* ----- contexts switched by the processor ----- */

PAT_TLS jmp_buf *t_panic_jmp = NULL;

/* the switch saves the callee-saved registers on the running stack, stores
 * its pointer in *save, takes `to` for the stack pointer and restores from
 * it; a context's first switch returns to pat_context_boot, which calls the
 * entry with its argument (a global name: ThinLTO may put pat_context_on
 * in another module) */
#if defined(__aarch64__)
__asm__(
    ".text\n.p2align 2\n.globl " ASM_NAME(pat_coro_switch) "\n" ASM_NAME(pat_coro_switch) ":\n"
    "  sub sp, sp, #176\n"
    "  stp x19, x20, [sp, #0]\n  stp x21, x22, [sp, #16]\n  stp x23, x24, [sp, #32]\n"
    "  stp x25, x26, [sp, #48]\n  stp x27, x28, [sp, #64]\n  stp x29, x30, [sp, #80]\n"
    "  stp d8, d9, [sp, #96]\n  stp d10, d11, [sp, #112]\n  stp d12, d13, [sp, #128]\n  stp d14, d15, [sp, #144]\n"
    "  mov x2, sp\n  str x2, [x0]\n  mov sp, x1\n"
    "  ldp x19, x20, [sp, #0]\n  ldp x21, x22, [sp, #16]\n  ldp x23, x24, [sp, #32]\n"
    "  ldp x25, x26, [sp, #48]\n  ldp x27, x28, [sp, #64]\n  ldp x29, x30, [sp, #80]\n"
    "  ldp d8, d9, [sp, #96]\n  ldp d10, d11, [sp, #112]\n  ldp d12, d13, [sp, #128]\n  ldp d14, d15, [sp, #144]\n"
    "  add sp, sp, #176\n  ret\n"
    ".p2align 2\n.globl " ASM_NAME(pat_context_boot) "\n" ASM_NAME(pat_context_boot) ":\n"
    "  mov x0, x19\n  blr x20\n  brk #0\n");
#elif defined(_WIN32) && defined(__x86_64__)
/* Windows's convention keeps rdi, rsi and xmm6 to xmm15 too. The thread's
 * TEB (gs) says which stack it runs on: its base, its limit and where its
 * reservation starts go with it, as a fiber's do, so the system grows it
 * and __chkstk and exceptions find it. */
__asm__(
    ".text\n.p2align 4\n.globl pat_coro_switch\npat_coro_switch:\n"
    "  pushq %rbp\n  pushq %rbx\n  pushq %rdi\n  pushq %rsi\n  pushq %r12\n  pushq %r13\n  pushq %r14\n  pushq %r15\n"
    "  pushq %gs:0x1478\n  pushq %gs:0x10\n  pushq %gs:0x08\n"
    "  subq $160, %rsp\n"
    "  movaps %xmm6, (%rsp)\n  movaps %xmm7, 16(%rsp)\n  movaps %xmm8, 32(%rsp)\n  movaps %xmm9, 48(%rsp)\n  movaps %xmm10, 64(%rsp)\n"
    "  movaps %xmm11, 80(%rsp)\n  movaps %xmm12, 96(%rsp)\n  movaps %xmm13, 112(%rsp)\n  movaps %xmm14, 128(%rsp)\n  movaps %xmm15, 144(%rsp)\n"
    "  movq %rsp, (%rcx)\n  movq %rdx, %rsp\n"
    "  movaps (%rsp), %xmm6\n  movaps 16(%rsp), %xmm7\n  movaps 32(%rsp), %xmm8\n  movaps 48(%rsp), %xmm9\n  movaps 64(%rsp), %xmm10\n"
    "  movaps 80(%rsp), %xmm11\n  movaps 96(%rsp), %xmm12\n  movaps 112(%rsp), %xmm13\n  movaps 128(%rsp), %xmm14\n  movaps 144(%rsp), %xmm15\n"
    "  addq $160, %rsp\n"
    "  popq %gs:0x08\n  popq %gs:0x10\n  popq %gs:0x1478\n"
    "  popq %r15\n  popq %r14\n  popq %r13\n  popq %r12\n  popq %rsi\n  popq %rdi\n  popq %rbx\n  popq %rbp\n  ret\n"
    ".p2align 4\n.globl pat_context_boot\npat_context_boot:\n"
    "  movq %r12, %rcx\n  subq $32, %rsp\n  call *%r13\n  ud2\n"); /* 32 bytes: the callee's own */
#elif defined(__x86_64__)
__asm__(
    ".text\n.p2align 4\n.globl " ASM_NAME(pat_coro_switch) "\n" ASM_NAME(pat_coro_switch) ":\n"
    "  pushq %rbp\n  pushq %rbx\n  pushq %r12\n  pushq %r13\n  pushq %r14\n  pushq %r15\n"
    "  movq %rsp, (%rdi)\n  movq %rsi, %rsp\n"
    "  popq %r15\n  popq %r14\n  popq %r13\n  popq %r12\n  popq %rbx\n  popq %rbp\n  ret\n"
    ".p2align 4\n.globl " ASM_NAME(pat_context_boot) "\n" ASM_NAME(pat_context_boot) ":\n"
    "  movq %r12, %rdi\n  call *%r13\n  ud2\n");
#else
#error "contexts: unsupported architecture (aarch64 and x86_64 only)"
#endif
extern char pat_context_boot[] __asm__(ASM_NAME(pat_context_boot));

/* the frame the first switch restores: the argument and the entry in
 * registers it saves, then the boot to return to */
void *pat_context_on(void *stack, size_t bytes, void (*entry)(void *), void *arg) {
    uintptr_t top = ((uintptr_t)stack + bytes) & ~(uintptr_t)15;
#if defined(__aarch64__)
    void **frame = (void **)(top - 176);
    memset(frame, 0, 176);
    frame[0] = arg;                        /* x19 */
    frame[1] = (void *)entry;              /* x20 */
    frame[11] = pat_context_boot;          /* x30: where the first switch returns */
#elif defined(_WIN32)
    void **frame = (void **)(top - 256);
    memset(frame, 0, 256);
    frame[20] = (void *)top;               /* the TEB's: the stack's base, */
    frame[21] = pat_stack_limit(frame);    /* its limit */
    frame[22] = stack;                     /* and its reservation's start */
    frame[25] = (void *)entry;             /* r13 */
    frame[26] = arg;                       /* r12 */
    frame[31] = pat_context_boot;          /* the return address */
#else
    void **frame = (void **)(top - 56);
    memset(frame, 0, 56);
    frame[2] = (void *)entry;              /* r13 */
    frame[3] = arg;                        /* r12 */
    frame[6] = pat_context_boot;           /* the return address */
#endif
    return frame;
}

#ifdef PAT_FREESTANDING
void pat_panic_caught(char *text) {
    if (!t_panic_jmp) return;
    t_panic_msg = text;
    longjmp(*t_panic_jmp, 1);
}
#endif

#ifdef PAT_ONE_THREAD
size_t pat_context_bytes(size_t stack) { return stack; }
void *pat_context_alloc(size_t stack) { return pat_stack_map(stack); }
void pat_context_free(void *block, size_t stack) { pat_stack_unmap(block, stack); }
#endif

#endif

/* ----- stacks -----
 * Those of finished contexts, kept for the thread's next ones (a mapping,
 * its guard page and its first faults cost more than a short coroutine's
 * run). */
#define CORO_STACK_CACHE 16
static PAT_TLS void *t_stacks[CORO_STACK_CACHE];
static PAT_TLS int t_nstacks = 0;

void *pat_stack_take(void) {
    if (t_nstacks > 0) return t_stacks[--t_nstacks];
    void *stack = pat_stack_map(CORO_STACK_SIZE);
    if (!stack) pat_panic_msg("out of memory (coroutine stack)");
    return stack;
}

void pat_stack_give(void *stack) {
    if (t_nstacks < CORO_STACK_CACHE) t_stacks[t_nstacks++] = stack;
    else pat_stack_unmap(stack, CORO_STACK_SIZE);
}

#endif /* PAT_CONTEXTS */
