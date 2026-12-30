/* pat runtime: generators (spec/types.md, Generators).
 * A generator runs its body (`__genbody_f`'s trampoline, src/mir_gen.rs)
 * on a stack of its own (context.h), taken at its first resume and given
 * back when the body ends. `next()` switches to it; a `yield` stores
 * the item and switches back. The item is the payload bits of the
 * item type's storage kind (a raw scalar), or an owned box ('b').
 * `throw(e)` and `close()` resume it with an error the `yield` raises
 * (close's is a GeneratorExit); a generator dropped while it waits at a
 * `yield` is closed, so its `finally` blocks run and its frames release
 * what they hold. A panic inside, under a panic boundary of the
 * resumer's, ends the generator and panics again in the resumer. */
#include "context.h"

#ifdef PAT_CONTEXTS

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
#ifdef PAT_ASYNCIFY
    PatCatch catchrec;     /* its panic boundary (gen_panicked ends it) */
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

#ifdef PAT_FREESTANDING
/* the hooks of the only boxes there are outside core.c (support.c) */
static void gen_drop(void *box) { pat_gen_free(((Obj *)box)->u.gen); }
static void gen_display(void *box, Out *to) { (void)box, out_str(to, "<generator>"); }
static int gen_is_iterator(void *box) { (void)box; return 1; }
static const PatExt g_gen_ext = { gen_drop, gen_display, pat_gen_method, gen_is_iterator, pat_gen_next };
#endif

void *pat_gen_new(void *tramp, Slot *args, int64_t nargs, int64_t kind) {
#ifdef PAT_FREESTANDING
    pat_ext = &g_gen_ext;
#endif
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
static void gen_main(void *gen) {
    GenData *g = (GenData *)gen;
#if defined(__SANITIZE_ADDRESS__)
    __sanitizer_finish_switch_fiber(NULL, &g->caller_bottom, &g->caller_size);
#endif
#ifdef PAT_ASYNCIFY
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
#ifdef PAT_ASYNCIFY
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

#ifdef PAT_ASYNCIFY
/* a panic in the body, under a boundary (pat_catch_panic): the generator
 * ends with its text and is left for good */
static void gen_panicked(void *gen, char *msg) {
    GenData *g = (GenData *)gen;
    g->panic = msg;
    g->state = GEN_DONE;
    pat_coro_switch(&g->sp, g->caller_sp);
}
#endif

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
        g->stack = pat_stack_take();
        g->sp = pat_context_on(g->stack, CORO_STACK_SIZE, gen_main, g);
    }
    g->state = GEN_RUNNING;
    g->prev = t_gen;
    t_gen = g;
    /* its panic frames in, the resumer's out (pat_gen_yield and the
     * body's end swap them back; a panic ends here with the resumer's) */
    g->frames = t_frames;
    t_frames = g->sframes;
#ifdef PAT_ASYNCIFY
    PatCatch *saved_catch = t_catch;
    g->catchrec.ended = gen_panicked;
    g->catchrec.of = g;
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
#ifdef PAT_ASYNCIFY
    t_catch = saved_catch;
#else
    t_panic_jmp = saved_jmp;
#endif
    t_frames = g->frames;
    t_gen = g->prev;
    if (g->state != GEN_DONE) return 1;
    pat_stack_give(g->stack);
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

/* next(): its outcome */
void *pat_gen_next(void *gen) {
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
void *pat_gen_method(void *recv, const char *name, Slot *args) {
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
void pat_gen_free(void *gd) {
    GenData *g = (GenData *)gd;
    if (g->state == GEN_SUSPENDED) {
        void *e = gen_close(g);
        if (e) {
            pat_console_write(CONSOLE_ERR, NULL, 0);
            pat_error_report("generator closed with an error: ", e);
            pat_release(e);
        }
    }
    /* (dropped by its own body while it runs: it stays) */
    if (g->state == GEN_RUNNING) return;
    if (g->has_item && g->kind == 'b') pat_release((void *)(intptr_t)g->item);
    if (g->thrown) pat_release(g->thrown);
    if (g->error) pat_release(g->error);
    if (g->stack) pat_stack_give(g->stack);
    for (int64_t i = 0; i < g->nargs; i++) pat_release(g->args[i].p);
    free(g->args);
    free(g);
}

#ifdef PAT_ONE_THREAD
void *pat_gen_swap(void *running) {
    GenData *was = t_gen;
    t_gen = (GenData *)running;
    return was;
}
#endif

#endif /* PAT_CONTEXTS */
