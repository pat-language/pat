/* pat runtime for compiled programs (the Cranelift and LLVM backends):
 * the dynamic value model. The platform layer (threads, executor, locks,
 * sockets, files, zlib, regex, the entry point) is platform.c,
 * std.dataframe's kernels are dataframe.c; the three share internal.h, and
 * those two platform.h, the system's headers with it.
 *
 * Every pat value is a pointer to a tagged, reference-counted heap
 * object:
 *   [tag: uint64_t][rc: int64_t][payload: 8 bytes]
 * tags: 0 = int (int64_t), 1 = float (double), 2 = bool (uint8_t),
 *       3 = str (char*, NUL-terminated copy), 4 = none, ...
 *
 * The backends compile the interpreter's dynamic semantics to native
 * code: every operation is a runtime helper call that switches on tags.
 *
 * Memory (spec/ownership.md): the count is the number of holders of a
 * value — the owning bindings (stack slots), the container slots (list
 * items, fields, payloads, dict entries, captures, globals) and the
 * temporaries a statement is evaluating. Borrows hold nothing: a `ref`
 * parameter or a `-> ref` result is covered by its owner, which the
 * checker proves outlives it. At zero the value is destroyed: a class
 * runs its `drop`, a File closes, a guard unlocks, an `own ptr` is
 * freed, the contents are released, the box is freed. The convention
 * every helper follows (the backends rely on it):
 *   - a CONSTRUCTOR takes ownership of what it is given: pat_enum_new
 *     (the payload), pat_tuple_new (the items), pat_result_ok/err —
 *     the caller passes counted references and keeps none;
 *   - a MUTATOR that stores a value retains it (and releases what it
 *     replaces): pat_list_append, pat_dict_set, pat_set_add,
 *     pat_field_set, pat_index_set, pat_closure_new (the captures),
 *     pat_global_set, pat_arc_new / pat_mutex_new / pat_rwlock_new,
 *     pat_spawn_async / pat_future_new (the arguments);
 *   - every other pointer result is a counted reference the caller
 *     owns (+1): a fresh value, or a stored one retained for the
 *     caller (pat_list_get, pat_field_get, pat_index_get,
 *     pat_enum_payload, pat_iter_get, pat_unwrap, pat_global_get, ...);
 *     the arguments of such a helper are borrowed for the call.
 * Counts are atomic while tasks may share values (Arc) across threads,
 * plain while the program's thread is the only one running (internal.h,
 * g_atomic_rc).
 */

#include "internal.h"
#include <stdio.h> /* snprintf: the digits of a float at a given precision */

/* ----- shared machinery (declared in internal.h, defined here) ----- */

#define TAG_COUNT (TAG_ATOMIC + 1)
int64_t g_live[TAG_COUNT];
int64_t g_alloc[TAG_COUNT];
int g_memstats = 0; /* set by the start code (platform.c, pat_init_once) */

#if defined(PAT_LIB) && !defined(PAT_JIT)
int g_atomic_rc = 1;
#else
int g_atomic_rc = 0;
#endif

PAT_TLS FreeLists t_fls;
FreeLists g_fls;

/* the free lists of the calling thread: the globals while the flag is 0
 * (the program's thread is the only one), the thread's own while 1. One
 * struct: one address. On macOS a thread-local's address is a call
 * (_tlv_get_addr), which LLVM makes on both paths before it selects:
 * the empty asm keeps the call behind the flag's test, out of every
 * allocation and free of a program that links the pool and runs on one
 * thread. Elsewhere the address is an offset from the thread pointer,
 * and the asm would only weigh on the inliner, a call's cost at every
 * allocation site (a genomics aligner on x86-64 Linux retires 1% more instructions
 * with it).
 * The flag's tests carry no __builtin_expect, here and in retain and
 * release, although the flag is 0 in most programs: the hint lays the
 * path of a set flag out of line, and a program whose pool is busy
 * takes that path at every count and every allocation (the aligner at 8
 * threads with the hint: 1.4% more cycles on an i7-3930K, 3% more time
 * on a 48-thread Xeon; without it pystone with the pool linked runs
 * the same on arm64). */
static inline FreeLists *box_lists(void) {
    FreeLists *l = &g_fls;
    if (g_atomic_rc) {
        l = &t_fls;
#ifdef __APPLE__
        __asm__("" : "+r"(l));
#endif
    }
    return l;
}

void *box_alloc(size_t size) {
#if BOX_FREELIST
    size_t c = fl_class(size);
    FreeLists *l = box_lists();
    if (c <= FL_CLASSES && l->fl[c]) {
        void *p = l->fl[c];
        l->fl[c] = *(void **)p;
        l->n[c]--;
        return p;
    }
    if (c <= FL_CLASSES) return malloc(c * 16);
#endif
    return malloc(size);
}

void box_free(void *p, size_t size) {
#if BOX_FREELIST
    size_t c = fl_class(size);
    FreeLists *l = box_lists();
    if (c <= FL_CLASSES && l->n[c] < FL_MAX) {
        *(void **)p = l->fl[c];
        l->fl[c] = p;
        l->n[c]++;
        return;
    }
#else
    (void)size;
#endif
    free(p);
}

/* standard error, a piece at a time (Out's sink) */
static void err_sink(const char *s, size_t n) { console_put(CONSOLE_ERR_MORE, s, (int64_t)n); }

#ifdef PAT_FREESTANDING
/* what the end of the program runs first, whichever end it is, once: the
 * files' part of the runtime sends what they hold (freestanding/files.c).
 * It takes no memory. */
void (*pat_at_end)(void);
/* what the runtime asks of the program's tasks, once it has one
 * (freestanding/tasks.c). At the end they run while a file has no room: one
 * may be reading what it is to take. A panic's text is kept meanwhile, as
 * during its drops. */
const PatTasks *pat_tasks;
void pat_ending(void) {
    void (*f)(void) = pat_at_end;
    pat_at_end = NULL;
    if (f) {
        int walk = t_in_panic_walk;
        t_in_panic_walk = 1;
        f();
        t_in_panic_walk = walk;
    }
    pat_tasks = NULL;
}
#endif

/* no memory for a value: a panic without the walk, whose drops may
 * allocate. Always inlined: a call in its place makes box_sized look
 * smaller than it is, the link-time inliner copies it into more callers
 * and a program's own loops lose the room (pystone, 18% slower). */
__attribute__((always_inline)) static inline _Noreturn void out_of_memory(void) {
    static const char text[] = "panic: out of memory\n";
#ifdef PAT_FREESTANDING
    pat_ending();
#endif
    console_put(CONSOLE_ERR_MORE, text, sizeof text - 1);
    pat_exit_now(1);
}

void *box_sized(uint64_t tag, size_t size) {
    Obj *o = (Obj *)box_alloc(size);
    if (!o) out_of_memory();
    o->tag = tag;
    o->rc = 1;
    if (g_memstats) {
        __atomic_add_fetch(&g_live[tag], 1, __ATOMIC_RELAXED);
        __atomic_add_fetch(&g_alloc[tag], 1, __ATOMIC_RELAXED);
    }
    return o;
}

void *box(uint64_t tag) { return box_sized(tag, sizeof(Obj)); }

void *pat_box_new(int64_t tag, int64_t extra) {
    Obj *o = (Obj *)box_sized((uint64_t)tag, sizeof(Obj) + (size_t)extra);
    o->u.i = 0;
    memset(o + 1, 0, (size_t)extra);
    return o;
}

void retag(Obj *o, uint64_t tag) {
    if (g_memstats) {
        __atomic_sub_fetch(&g_live[o->tag], 1, __ATOMIC_RELAXED);
        __atomic_sub_fetch(&g_alloc[o->tag], 1, __ATOMIC_RELAXED);
        __atomic_add_fetch(&g_live[tag], 1, __ATOMIC_RELAXED);
        __atomic_add_fetch(&g_alloc[tag], 1, __ATOMIC_RELAXED);
    }
    o->tag = tag;
}

/* frame slots left unregistered for want of memory (pat_frame_add) */
static int64_t g_frame_slots_skipped;

void pat_mem_report(void) {
    if (!g_memstats) return;
    Out err = { NULL, 0, 0, 0, err_sink };
    console_put(CONSOLE_ERR, NULL, 0);
    out_str(&err, "live boxes at exit:");
    for (uint64_t t = 0; t < TAG_COUNT; t++) {
        int64_t n = __atomic_load_n(&g_live[t], __ATOMIC_RELAXED);
        if (n) out_fmt(&err, " %s=%lld", tag_name(t), (long long)n);
    }
    out_str(&err, "\nboxes allocated:");
    for (uint64_t t = 0; t < TAG_COUNT; t++) {
        int64_t n = __atomic_load_n(&g_alloc[t], __ATOMIC_RELAXED);
        if (n) out_fmt(&err, " %s=%lld", tag_name(t), (long long)n);
    }
    out_str(&err, "\n");
    int64_t skipped = __atomic_load_n(&g_frame_slots_skipped, __ATOMIC_RELAXED);
    if (skipped) out_fmt(&err, "frame slots not registered (out of memory): %lld\n", (long long)skipped);
}

/* ----- reference counts (see the header comment) ----- */

/* one more holder; NULL (an empty slot) passes through (its body:
 * internal.h) */
void *pat_retain(void *v);

/* one holder fewer; the last one destroys the value (defined with the
 * drops, after every type's data is declared) */
void pat_release(void *v);

static int values_equal(void *a, void *b);
double pat_unbox_float(void *v);
uint8_t pat_truthy(void *a);
int64_t pat_unbox_int(void *v);

/* append without retaining: the list takes the caller's reference
 * (for freshly built values — a runtime-internal shortcut) */
void list_take(void *list, void *elem);

/* ----- raw storage kinds (class fields, list elements) ----- */

void *pat_box_int(int64_t v);
void *pat_box_float(double v);
void *pat_box_bool(uint8_t v);
void pat_panic_msg(const char *msg);

/* The storage kinds of the fixed-width types (src/num.rs, storage): a
 * list, set or dict of one holds its payloads at the type's width —
 * 1, 2 or 4 bytes an element ('Q', uint64, in a 64-bit slot). In the
 * runtime's hands a payload is the same carried bits as a box's: an
 * integer kind's value, a float kind's double. */
static const char NUM_KINDS[] = "124BHIQegF";

/* the box tag of a storage kind, or -1 for a boxed slot */
/* (a table by kind character: every packed slot access and every dict
 * probe asks) */
static const uint8_t KIND_TAG1[256] = { /* the tag + 1; 0: a boxed slot */
    ['i'] = TAG_INT + 1, ['f'] = TAG_FLOAT + 1, ['o'] = TAG_BOOL + 1, ['c'] = TAG_CHAR + 1, ['p'] = TAG_PTR + 1,
    ['1'] = TAG_I8 + 1, ['2'] = TAG_I16 + 1, ['4'] = TAG_I32 + 1, ['B'] = TAG_U8 + 1, ['H'] = TAG_U16 + 1,
    ['I'] = TAG_U32 + 1, ['Q'] = TAG_U64 + 1, ['e'] = TAG_F16 + 1, ['g'] = TAG_BF16 + 1, ['F'] = TAG_F32 + 1,
};
static inline int64_t kind_tag(char k) { return (int64_t)KIND_TAG1[(unsigned char)k] - 1; }

/* the kind of a box tag */
static char tag_kind(int64_t tag) {
    switch (tag) {
        case TAG_INT: return 'i';
        case TAG_FLOAT: return 'f';
        case TAG_BOOL: return 'o';
        case TAG_CHAR: return 'c';
        case TAG_PTR: return 'p';
    }
    if (IS_NUM_TAG(tag)) return NUM_KINDS[tag - TAG_I8];
    return 'b';
}

/* the int or float class of a storage kind's payloads ('i' / 'f'), for
 * hashing and equality; the kind itself otherwise */
static const char KIND_CLASS_FIXED[256] = {
    ['1'] = 'i', ['2'] = 'i', ['4'] = 'i', ['B'] = 'i', ['H'] = 'i', ['I'] = 'i', ['Q'] = 'i',
    ['e'] = 'f', ['g'] = 'f', ['F'] = 'f',
};
static inline char kind_class(char k) {
    char c = KIND_CLASS_FIXED[(unsigned char)k];
    return c ? c : k;
}

/* the bytes of an element of a storage kind */
static const uint8_t KIND_WIDTH[256] = { /* 0: 8 bytes */
    ['1'] = 1, ['B'] = 1, ['2'] = 2, ['H'] = 2, ['e'] = 2, ['g'] = 2, ['4'] = 4, ['I'] = 4, ['F'] = 4,
};
size_t kind_width(char k) {
    size_t w = KIND_WIDTH[(unsigned char)k];
    return w ? w : 8;
}

void *pat_box_num(int64_t tag, int64_t bits);

static int64_t double_bits(double d) { int64_t b; memcpy(&b, &d, sizeof b); return b; }
static double bits_double(int64_t b) { double d; memcpy(&d, &b, sizeof d); return d; }

/* a fresh box of the payload bits of a kind */
void *box_of_bits(char kind, int64_t bits) {
    int64_t nt = kind_tag(kind);
    if (IS_NUM_TAG(nt)) return pat_box_num(nt, bits);
    switch (kind) {
        case 'i': return pat_box_int(bits);
        case 'f': return pat_box_float(bits_double(bits));
        case 'o': return pat_box_bool(bits != 0);
        case 'p': return pat_box_ptr((void *)(intptr_t)bits, 0);
        default: return pat_box_char(bits);
    }
}

/* the payload bits of a box for a storage kind (an int box into a
 * float slot is promoted) */
int64_t bits_of_box(void *v, char kind) {
    Obj *o = (Obj *)v;
    int64_t nt = kind_tag(kind);
    if (IS_NUM_TAG(nt)) {
        if ((int64_t)o->tag != nt) pat_panic_msg("TypeError: a value of another numeric type");
        return IS_NUM_FLOAT_TAG(nt) ? double_bits(o->u.f) : o->u.i;
    }
    switch (kind) {
        case 'i': return pat_unbox_int(v);
        case 'f': return double_bits(pat_unbox_float(v));
        case 'o': return pat_truthy(v);
        case 'p': return (int64_t)(intptr_t)pat_unbox_ptr(v);
        default:
            if (o->tag == TAG_CHAR) return o->u.i;
            pat_panic_msg("TypeError: expected a char");
    }
    return 0;
}

/* ----- hashing (dict keys) ----- */

static uint64_t mix64(uint64_t x) {
    x ^= x >> 30;
    x *= 0xbf58476d1ce4e5b9ULL;
    x ^= x >> 27;
    x *= 0x94d049bb133111ebULL;
    x ^= x >> 31;
    return x;
}

static uint64_t hash_bytes(const char *p) {
    uint64_t h = 1469598103934665603ULL;
    for (; *p; p++) {
        h ^= (unsigned char)*p;
        h *= 1099511628211ULL;
    }
    return mix64(h);
}

static int64_t dict_find(DictData *dd, void *key);
static int64_t set_find(ListData *ld, void *x);
static void *dict_key_box_any(void *dict, int64_t i, int *fresh);
static void *dict_val_box_any(void *dict, int64_t i, int *fresh);
static void *dict_key_box(DictData *dd, int64_t i, int *fresh);
static void *dict_val_box(DictData *dd, int64_t i, int *fresh);
static Slot slot_of(char kind, int64_t tag, int64_t x);
static int dict_raw_keys(DictData *dd);
static void set_index_grow(ListData *ld);
static void *list_item_box_any(void *list, int64_t i, int *fresh);
static void *field_box_any(void *obj, int64_t i, int *fresh);
static int64_t class_nfields(void *obj);
static int64_t list_len_of(void *list);

/* the hash of a value, consistent with values_equal: an int and the
 * float of the same value hash alike; the sync boxes hash their value */
/* the hash of a raw payload of a storage kind — what value_hash gives
 * the box of the same value */
static uint64_t raw_hash(char kind, int64_t bits) {
    switch (kind_class(kind)) {
        case 'i': return mix64((uint64_t)bits);
        case 'f': {
            double d;
            memcpy(&d, &bits, sizeof d);
            if (isfinite(d) && d == floor(d) && d >= -9.2e18 && d <= 9.2e18) return mix64((uint64_t)(int64_t)d);
            if (d == 0.0) return mix64(0);
            uint64_t b;
            memcpy(&b, &d, sizeof b);
            return mix64(b ^ 0x5bd1e995ULL);
        }
        case 'o': return mix64(0x10000ULL + (uint64_t)(bits != 0));
        case 'p': return mix64((uint64_t)bits);
        default: return mix64(0x30000ULL + (uint64_t)bits);
    }
}

/* two raw payloads of a kind equal as values (floats as doubles) */
static int raw_equal(char kind, int64_t a, int64_t b) {
    if (kind_class(kind) == 'f') {
        double x, y;
        memcpy(&x, &a, sizeof x);
        memcpy(&y, &b, sizeof y);
        return x == y;
    }
    return a == b;
}

static uint64_t value_hash(void *v) {
    Obj *o = (Obj *)v;
    /* a fixed-width value hashes like the int or float of its payload
     * (equality never crosses kinds) */
    if (IS_NUM_INT_TAG(o->tag)) return raw_hash('i', o->u.i);
    if (IS_NUM_FLOAT_TAG(o->tag)) {
        int64_t bits;
        memcpy(&bits, &o->u.f, sizeof bits);
        return raw_hash('f', bits);
    }
    switch (o->tag) {
        case TAG_INT: return raw_hash('i', o->u.i);
        case TAG_FLOAT: {
            int64_t bits;
            memcpy(&bits, &o->u.f, sizeof bits);
            return raw_hash('f', bits);
        }
        case TAG_BOOL: return raw_hash('o', o->u.b);
        case TAG_NONE: return mix64(0x20000ULL);
        case TAG_CHAR: return raw_hash('c', o->u.i);
        case TAG_STR: return hash_bytes(o->u.s);
        case TAG_TYPE: return hash_bytes(o->u.s) ^ 0x40000ULL;
        case TAG_RANGE: {
            RangeData *r = (RangeData *)o->u.rg;
            uint64_t n = range_count(r);
            return mix64(mix64(0x70000ULL ^ (uint64_t)n) ^ (uint64_t)(n > 0 ? r->start : 0) ^ ((uint64_t)(n > 1 ? r->step : 0) << 1));
        }
        case TAG_LIST:
        case TAG_TUPLE:
        case TAG_SET: {
            /* order-sensitive for lists and tuples, a sum for sets */
            uint64_t h = o->tag == TAG_SET ? 0 : 0x50000ULL;
            int64_t n = list_len_of(v);
            for (int64_t i = 0; i < n; i++) {
                int fresh;
                void *item = list_item_box_any(v, i, &fresh);
                uint64_t ih = value_hash(item);
                if (fresh) pat_release(item);
                h = o->tag == TAG_SET ? h + ih : mix64(h ^ ih);
            }
            return h;
        }
        case TAG_DICT: {
            uint64_t h = 0x60000ULL;
            int64_t n = ((DictData *)o->u.d)->len;
            for (int64_t i = 0; i < n; i++) {
                int fk, fv;
                void *k = dict_key_box_any(v, i, &fk);
                void *x = dict_val_box_any(v, i, &fv);
                h += mix64(value_hash(k) ^ value_hash(x));
                if (fk) pat_release(k);
                if (fv) pat_release(x);
            }
            return h;
        }
        case TAG_ENUM: {
            EnumData *ed = (EnumData *)o->u.e;
            uint64_t h = mix64(hash_bytes(ed->enum_name) ^ hash_bytes(ed->variant));
            for (int64_t i = 0; i < ed->npayload; i++) h = mix64(h ^ value_hash(ed->payload[i].p));
            return h;
        }
        case TAG_CLASS: {
            ClassData *cd = (ClassData *)o->u.c;
            uint64_t h = hash_bytes(cd->class_name);
            int64_t n = class_nfields(v);
            for (int64_t i = 0; i < n; i++) {
                int fresh;
                void *fv = field_box_any(v, i, &fresh);
                h = mix64(h ^ value_hash(fv));
                if (fresh) pat_release(fv);
            }
            return h;
        }
        case TAG_PTR: return mix64((uint64_t)(uintptr_t)((PtrData *)o->u.pt)->p);
        default: return mix64((uint64_t)(uintptr_t)v);
    }
}

/* a box as the raw payload of a storage kind, when its value can be one
 * (an int for a float, an integral float for an int: the values
 * values_equal calls equal); 0 when it cannot (a lookup misses) */
static int box_to_kind(void *v, char kind, int64_t *out) {
    Obj *o = (Obj *)v;
    int64_t nt = kind_tag(kind);
    if (IS_NUM_TAG(nt)) {
        if ((int64_t)o->tag != nt) return 0;
        *out = IS_NUM_FLOAT_TAG(nt) ? double_bits(o->u.f) : o->u.i;
        return 1;
    }
    switch (kind) {
        case 'i':
            if (o->tag == TAG_INT) { *out = o->u.i; return 1; }
            if (o->tag == TAG_FLOAT && isfinite(o->u.f) && o->u.f == floor(o->u.f) && o->u.f >= -9.2e18 && o->u.f <= 9.2e18) {
                *out = (int64_t)o->u.f;
                return 1;
            }
            return 0;
        case 'f':
            if (o->tag == TAG_FLOAT) { memcpy(out, &o->u.f, sizeof *out); return 1; }
            if (o->tag == TAG_INT) { double d = (double)o->u.i; memcpy(out, &d, sizeof *out); return 1; }
            return 0;
        case 'o':
            if (o->tag == TAG_BOOL) { *out = o->u.b; return 1; }
            return 0;
        case 'c':
            if (o->tag == TAG_CHAR) { *out = o->u.i; return 1; }
            return 0;
        case 'p':
            if (o->tag == TAG_PTR) { *out = (int64_t)(intptr_t)pat_unbox_ptr(v); return 1; }
            return 0;
    }
    return 0;
}

/* payload bits of one kind as another's (int to float promotion) */
static int64_t bits_convert(int64_t bits, char from, char to) {
    if (from == to) return bits;
    if (from == 'i' && to == 'f') return double_bits((double)bits);
    pat_panic_msg("TypeError: slot holds a value of another type");
    return 0;
}

/* the shadow stack of frames with drops (internal.h) */
PAT_TLS PatFrame *t_frames = NULL;
PAT_TLS PatFrame *t_frames_floor = NULL;

void pat_frame_push(PatFrame *f) {
    f->prev = t_frames;
    /* the inline array is zeroed: a binding site in a branch that did
     * not run never stored, and the walk skips its NULL entry */
    for (int i = 0; i < PAT_FRAME_INLINE; i++) f->inl[i] = NULL;
    f->slots = f->inl;
    f->nslots = 0;
    f->cap = PAT_FRAME_INLINE;
    t_frames = f;
}

/* register a slot address at its binding site's index: past the inline
 * array, the slots array grows (zero-filled) to hold the index; the
 * count is the max of the indices seen, never lowered (a loop body
 * re-executes its sites after a deeper site of an earlier iteration) */
void pat_frame_add(void *slot_addr, int64_t idx) {
    PatFrame *f = t_frames;
    if (!f) return;
    if (idx >= f->cap) {
        int64_t nc = f->cap;
        while (nc <= idx) nc *= 2;
        void **ns = malloc((size_t)nc * sizeof(void *));
        if (!ns) {
            /* no memory to grow the frame: the slot goes unregistered
             * (a later panic leaks its value), counted for PAT_MEMSTATS */
            __atomic_add_fetch(&g_frame_slots_skipped, 1, __ATOMIC_RELAXED);
            return;
        }
        memset(ns, 0, (size_t)nc * sizeof(void *));
        memcpy(ns, f->slots, (size_t)f->cap * sizeof(void *));
        if (f->slots != f->inl) free(f->slots);
        f->slots = ns;
        f->cap = nc;
    }
    f->slots[idx] = slot_addr;
    if (f->nslots <= idx) f->nslots = idx + 1;
}

void pat_frame_pop(void) {
    if (t_frames) {
        if (t_frames->slots != t_frames->inl) free(t_frames->slots);
        t_frames = t_frames->prev;
    }
}

/* release every slot of the frame that still holds a value (a moved-out
 * or already-dropped slot is NULL), the last bound first, as a scope's
 * end drops: the slot is NULLed as it goes, so a second walk is a no-op */
static void run_frame_drops(PatFrame *f) {
    for (int64_t i = f->nslots - 1; i >= 0; i--) {
        void *p = f->slots[i];
        if (!p) continue;
        if ((uintptr_t)p & 1) {
            /* a text being written (text_open) */
            char **t = (char **)((char *)p - 1);
            free(*t);
            *t = NULL;
            continue;
        }
        void *v = *(void **)p;
        if (v) {
            *(void **)p = NULL;
            pat_release(v);
        }
    }
}

/* a text a value is displayed into. The value's own methods may panic: a
 * frame of its own on the shadow stack holds the text meanwhile (the slot's
 * address plus one: bytes to free, no box), and the walk frees it. */
typedef struct {
    Out out;
    PatFrame frame;
} Text;

static Out *text_open(Text *t) {
    if (!out_open(&t->out)) pat_panic_msg("out of memory");
    pat_frame_push(&t->frame);
    t->frame.inl[0] = (char *)&t->out.p + 1;
    t->frame.nslots = 1;
    return &t->out;
}

/* the text is the caller's to free */
static void text_close(void) { pat_frame_pop(); }

PAT_TLS int t_in_panic_walk = 0;
PAT_TLS int t_unwinding = 0;

/* the releases of an error leaving a function (a raise, an error
 * propagated): a task handle not ended is detached there, not a panic */
void pat_unwind_drop(void *v) {
    t_unwinding++;
    pat_release(v);
    t_unwinding--;
}
void pat_unwind_enter(void) { t_unwinding++; }
void pat_unwind_leave(void) { t_unwinding--; }

/* a panic's text when no memory is left to copy it: kept here, never
 * freed (pat_panic_text_free). Without an operating system it is always
 * here (one core runs pat code, and a panic ends it, or a generator's goes
 * on at once in its resumer): the program's own malloc may be what
 * panics. A task's panic is copied where it is caught (pool.c), and
 * kept apart while a drop of the walk lets another task run (green.c). */
#ifdef PAT_FREESTANDING
char pat_panic_text[PAT_PANIC_TEXT];
#define g_panic_oom_text pat_panic_text
#else
static char g_panic_oom_text[256];
#endif

void pat_panic_text_free(char *m) {
    if (m != g_panic_oom_text) free(m);
}

void pat_panic_msg(const char *msg) {
    /* the walk may release the box holding msg: copy it first (with no
     * memory left, into a static buffer, cut to its size) */
#ifdef PAT_FREESTANDING
    size_t n = 0;
    for (; msg[n] && n < sizeof g_panic_oom_text - 1; n++) g_panic_oom_text[n] = msg[n];
    g_panic_oom_text[n] = 0;
    char *copy = g_panic_oom_text;
#else
    char *copy = strdup(msg);
    if (!copy) {
        out_into(g_panic_oom_text, sizeof g_panic_oom_text, "%s", msg);
        copy = g_panic_oom_text;
    }
#endif
    pat_panic_take(copy);
}

void pat_panic_take(char *copy) {
    /* panics unwind: run the drops of every frame on the shadow stack
     * (a drop that panics itself does not recurse into the walk) */
    if (!t_in_panic_walk) {
        t_in_panic_walk = 1;
        for (PatFrame *f = t_frames; f && f != t_frames_floor; f = f->prev) run_frame_drops(f);
        t_in_panic_walk = 0;
    }
#ifdef PAT_FREESTANDING
    pat_panic_caught(copy);
    pat_ending();
#endif
    pat_panic_end(copy);
}

/* The small ints and the Latin-1 chars are immortal shared boxes (like
 * CPython's small ints): boxing one allocates nothing. Sound because a
 * box's payload is written only when the box is made. */
#define SMALL_INT_MIN (-256)
#define SMALL_INT_MAX 1023
static Obj g_small_ints[SMALL_INT_MAX - SMALL_INT_MIN + 1];
static Obj g_small_chars[256];

static void small_boxes_init(void) {
    for (int64_t v = SMALL_INT_MIN; v <= SMALL_INT_MAX; v++) {
        Obj *o = &g_small_ints[v - SMALL_INT_MIN];
        o->tag = TAG_INT;
        o->rc = INT64_MAX / 4;
        o->u.i = v;
    }
    for (int64_t c = 0; c < 256; c++) {
        g_small_chars[c].tag = TAG_CHAR;
        g_small_chars[c].rc = INT64_MAX / 4;
        g_small_chars[c].u.i = c;
    }
}

void *pat_box_int(int64_t v) {
    if (v >= SMALL_INT_MIN && v <= SMALL_INT_MAX) return &g_small_ints[v - SMALL_INT_MIN];
    Obj *o = box(TAG_INT);
    o->u.i = v;
    return o;
}
void *pat_box_float(double v) { Obj *o = box(TAG_FLOAT); o->u.f = v; return o; }

/* `none`, `true` and `false` are immortal singletons: their count is
 * pinned far from zero (a retain or release only wobbles it), so they
 * are never allocated nor destroyed. Nothing mutates a bool or none
 * box in place. */
static Obj g_none = { TAG_NONE, INT64_MAX / 4, { .i = 0 } };
static Obj g_true = { TAG_BOOL, INT64_MAX / 4, { .b = 1 } };
static Obj g_false = { TAG_BOOL, INT64_MAX / 4, { .b = 0 } };
void *pat_box_bool(uint8_t v) { return v ? &g_true : &g_false; }
void *pat_box_none(void) { return &g_none; }

/* Is the text in the box's own allocation, just past its StrMeta (the
 * runtime library's strings: one allocation each, runtime/core/str.pat
 * `__str_box`)? Else it is a buffer of its own. */
static int str_inline(Obj *o) { return o->u.s == (char *)(str_meta(o) + 1); }

/* a str box over a malloc'd buffer the box takes (no copy) */
static void *box_str_take(char *s) { return box_str_n(s, (int64_t)strlen(s), -1); }

void *pat_box_str(const char *s) {
    size_t n = strlen(s);
    char *c = (char *)malloc(n + 1);
    if (!c) out_of_memory();
    memcpy(c, s, n + 1);
    return box_str_n(c, (int64_t)n, -1);
}

/* Does a file's name of n bytes hold a NUL? The system would read it up to
 * there: another file's name. */
int pat_name_has_nul(const char *name, int64_t n) { return memchr(name, 0, (size_t)n) != NULL; }

/* The text of the IoError for such a name, malloc'd: `what name: file name
 * contained an unexpected NUL byte` (without `what ` when it is empty). An
 * exception's text ends at a NUL: the name's is written \0. */
char *pat_name_nul_text(const char *what, const char *name, int64_t n) {
    static const char why[] = ": file name contained an unexpected NUL byte";
    size_t k = strlen(what);
    char *text = malloc(k + 1 + 2 * (size_t)n + sizeof why);
    if (!text) out_of_memory();
    memcpy(text, what, k);
    if (k) text[k++] = ' ';
    for (int64_t i = 0; i < n; i++) {
        if (!name[i]) text[k++] = '\\';
        text[k++] = name[i] ? name[i] : '0';
    }
    memcpy(text + k, why, sizeof why);
    return text;
}

/* a string literal's box, immortal (the program's pat_init makes each
 * of its literals' boxes and keeps it in a word the compiled code
 * loads): its n bytes, NULs included */
void *pat_str_lit(const char *s, int64_t n) {
    char *c = (char *)malloc((size_t)n + 1);
    if (!c) out_of_memory();
    memcpy(c, s, (size_t)n);
    c[n] = 0;
    Obj *o = (Obj *)box_str_n(c, n, -1);
    o->rc = INT64_MAX / 4;
    return o;
}

/* the character at index i of a str box (negative: from the end) */
static void *str_box_char(Obj *o, int64_t i) {
    StrMeta *m = str_meta(o);
    if (i < 0) i += m->cps;
    if (i < 0 || i >= m->cps) pat_panic_msg("IndexError: string index out of bounds");
    if (m->bytes == m->cps) return pat_box_char((unsigned char)o->u.s[i]);
    return pat_box_char((int64_t)str_codepoint_at(o->u.s, m->bytes, i));
}

/* ----- lists ----- */

/* a list of a storage kind ('b' boxed, 'i'/'f'/'o'/'c'/'p' raw) */
static void *pat_list_new_k(int64_t kind) {
    Obj *o = box(TAG_LIST);
    ListData *ld = (ListData *)malloc(sizeof(ListData));
    if (!ld) pat_panic_msg("out of memory");
    ld->items = NULL;
    ld->len = 0;
    ld->cap = 0;
    ld->kind = kind_tag((char)kind) >= 0 ? (char)kind : 'b';
    ld->index = NULL;
    ld->index_cap = 0;
    o->u.l = ld;
    return o;
}

void *pat_list_new(void) { return pat_list_new_k('b'); }

/* is the list's storage raw? */
static int list_raw(ListData *ld) { return kind_tag(ld->kind) >= 0; }

/* a float16 to and from its 16 bits (the value already a float16: the
 * encoding is exact) */
/* the fraction and exponent widths of a float kind's encoding */
static void float_fields(int64_t tag, int *m, int *e) {
    if (tag == TAG_F16) { *m = 10; *e = 5; }
    else if (tag == TAG_BF16) { *m = 7; *e = 8; }
    else { *m = 23; *e = 8; }
}

/* the IEEE 754 encoding of a float kind's carried value (a double the kind
 * represents exactly; src/num.rs, Num::float_to_bits): a NaN keeps its
 * sign and the high bits of its payload, the quiet bit when none is set */
static uint64_t float_kind_to_bits(int64_t tag, double x) {
    int m, e;
    float_fields(tag, &m, &e);
    uint64_t b;
    memcpy(&b, &x, sizeof b);
    uint64_t sign = (b >> 63) << (m + e), top = (((uint64_t)1 << e) - 1) << m;
    uint64_t frac = b & (((uint64_t)1 << 52) - 1);
    if (isnan(x)) {
        uint64_t p = frac >> (52 - m);
        return sign | top | (p ? p : (uint64_t)1 << (m - 1));
    }
    if (isinf(x)) return sign | top;
    if (x == 0) return sign;
    int64_t bias = ((int64_t)1 << (e - 1)) - 1, ex = (int64_t)((b >> 52) & 0x7ff) - 1023;
    if (ex >= 1 - bias) return sign | (uint64_t)(ex + bias) << m | frac >> (52 - m);
    /* a subnormal of the kind: the significand below its smallest exponent */
    return sign | (((uint64_t)1 << 52) | frac) >> (52 - m + (1 - bias - ex));
}

/* the carried value (a double) of a float kind's encoding, exact; a NaN's
 * payload in the double's high fraction bits (Num::float_from_bits) */
static double float_kind_from_bits(int64_t tag, uint64_t u) {
    int m, e;
    float_fields(tag, &m, &e);
    int neg = (int)((u >> (m + e)) & 1);
    uint64_t ef = (u >> m) & (((uint64_t)1 << e) - 1), frac = u & (((uint64_t)1 << m) - 1);
    int64_t bias = ((int64_t)1 << (e - 1)) - 1;
    uint64_t b;
    double d;
    if (ef == ((uint64_t)1 << e) - 1) {
        b = (uint64_t)neg << 63 | (uint64_t)0x7ff << 52 | frac << (52 - m);
    } else if (ef == 0) {
        d = ldexp((double)frac, (int)(1 - bias - m)); /* zero or a subnormal: exact */
        return neg ? -d : d;
    } else {
        b = (uint64_t)neg << 63 | (uint64_t)(ef - bias + 1023) << 52 | frac << (52 - m);
    }
    memcpy(&d, &b, sizeof d);
    return d;
}

/* a float16's encoding of its carried value, and back (a NaN's sign and
 * payload kept) */
static uint16_t f16_encode(double x) { return (uint16_t)float_kind_to_bits(TAG_F16, x); }

static double f16_decode(uint16_t h) { return float_kind_from_bits(TAG_F16, h); }

/* element i of an array of a storage kind as a slot (a packed element
 * widened to its carried bits) */
Slot slot_at(const Slot *items, char kind, int64_t i) {
    size_t w = kind_width(kind);
    if (w == 8) return items[i];
    const unsigned char *p = (const unsigned char *)items + (size_t)i * w;
    Slot s;
    s.i = 0;
    switch (kind) {
        case '1': { int8_t v; memcpy(&v, p, 1); s.i = v; break; }
        case 'B': { uint8_t v; memcpy(&v, p, 1); s.i = v; break; }
        case '2': { int16_t v; memcpy(&v, p, 2); s.i = v; break; }
        case 'H': { uint16_t v; memcpy(&v, p, 2); s.i = v; break; }
        case '4': { int32_t v; memcpy(&v, p, 4); s.i = v; break; }
        case 'I': { uint32_t v; memcpy(&v, p, 4); s.i = v; break; }
        case 'F': { float v; memcpy(&v, p, 4); s.i = double_bits((double)v); break; }
        case 'e': { uint16_t v; memcpy(&v, p, 2); s.i = double_bits(f16_decode(v)); break; }
        case 'g': {
            uint16_t v;
            memcpy(&v, p, 2);
            uint32_t b = (uint32_t)v << 16;
            float f;
            memcpy(&f, &b, 4);
            s.i = double_bits((double)f);
            break;
        }
    }
    return s;
}

/* store a slot as element i of an array of a storage kind (a packed
 * element narrowed to its width) */
void slot_put(Slot *items, char kind, int64_t i, Slot s) {
    size_t w = kind_width(kind);
    if (w == 8) {
        items[i] = s;
        return;
    }
    unsigned char *p = (unsigned char *)items + (size_t)i * w;
    switch (kind) {
        case '1': case 'B': { uint8_t v = (uint8_t)s.i; memcpy(p, &v, 1); break; }
        case '2': case 'H': { uint16_t v = (uint16_t)s.i; memcpy(p, &v, 2); break; }
        case '4': case 'I': { uint32_t v = (uint32_t)s.i; memcpy(p, &v, 4); break; }
        case 'F': { float v = (float)bits_double(s.i); memcpy(p, &v, 4); break; }
        case 'e': { uint16_t v = f16_encode(bits_double(s.i)); memcpy(p, &v, 2); break; }
        case 'g': {
            float f = (float)bits_double(s.i);
            uint32_t b;
            memcpy(&b, &f, 4);
            uint16_t v = (uint16_t)(b >> 16);
            memcpy(p, &v, 2);
            break;
        }
    }
}

static Slot list_slot(ListData *ld, int64_t i) { return slot_at(ld->items, ld->kind, i); }
static void list_slot_set(ListData *ld, int64_t i, Slot s) { slot_put(ld->items, ld->kind, i, s); }

/* the storage of n elements of a kind */
static Slot *list_alloc(char kind, int64_t n) {
    Slot *items = (Slot *)malloc((size_t)(n > 0 ? n : 1) * kind_width(kind));
    if (!items) pat_panic_msg("out of memory");
    return items;
}

void *list_item_box(ListData *ld, int64_t i, int *fresh);
static void *list_item_box_any(void *list, int64_t i, int *fresh) { return list_item_box((ListData *)((Obj *)list)->u.l, i, fresh); }
static int64_t list_len_of(void *list) { return ((ListData *)((Obj *)list)->u.l)->len; }

/* element i as a box: the stored box (not fresh — the caller retains
 * if it keeps it), or a fresh box of a raw element's payload (*fresh
 * = 1: the caller releases it when done) */
void *list_item_box(ListData *ld, int64_t i, int *fresh) {
    if (list_raw(ld)) {
        *fresh = 1;
        return box_of_bits(ld->kind, list_slot(ld, i).i);
    }
    *fresh = 0;
    return ld->items[i].p;
}

/* append a box the list takes: a raw list keeps the payload and lets
 * the box go */
static void set_index_grow(ListData *ld);
static void set_index_insert(ListData *ld, int64_t at);

void list_take(void *list, void *elem) {
    Obj *o = (Obj *)list;
    ListData *ld = (ListData *)o->u.l;
    if (o->tag == TAG_SET) {
        list_grow(ld);
        set_index_grow(ld);
        if (list_raw(ld)) {
            list_slot_set(ld, ld->len, slot_bits(bits_of_box(elem, ld->kind)));
            pat_release(elem);
        } else {
            ld->items[ld->len] = slot_ptr(elem);
        }
        set_index_insert(ld, ld->len);
        ld->len++;
        return;
    }
    list_grow(ld);
    if (list_raw(ld)) {
        list_slot_set(ld, ld->len++, slot_bits(bits_of_box(elem, ld->kind)));
        pat_release(elem);
        return;
    }
    ld->items[ld->len++] = slot_ptr(elem);
}

/* the list retains the element (a mutator); a raw list keeps its
 * payload */
void pat_list_append(void *list, void *elem) {
    Obj *o = (Obj *)list;
    ListData *ld = (ListData *)o->u.l;
    if (o->tag == TAG_SET) {
        list_take(list, pat_retain(elem));
        return;
    }
    list_grow(ld);
    if (list_raw(ld)) {
        list_slot_set(ld, ld->len++, slot_bits(bits_of_box(elem, ld->kind)));
        return;
    }
    ld->items[ld->len++] = slot_ptr(pat_retain(elem));
}

static int64_t list_index(ListData *ld, int64_t i) {
    if (i < 0) i = ld->len + i;
    if (i < 0 || i >= ld->len) pat_panic_msg("IndexError: list index out of bounds");
    return i;
}

static void *pat_list_get(void *list, int64_t i) {
    Obj *o = (Obj *)list;
    ListData *ld = (ListData *)o->u.l;
    i = list_index(ld, i);
    int fresh;
    void *v = list_item_box(ld, i, &fresh);
    return fresh ? v : pat_retain(v);
}

/* element i as payload bits of `tag` (a raw list of another kind or a
 * boxed list converts) */
static int64_t pat_list_get_raw(void *list, int64_t i, int64_t tag) {
    void *d = list;
    Obj *o = (Obj *)d;
    if (o->tag != TAG_LIST && o->tag != TAG_TUPLE && o->tag != TAG_SET) pat_panic_msg("TypeError: value is not indexable");
    ListData *ld = (ListData *)o->u.l;
    i = list_index(ld, i);
    if (list_raw(ld)) return bits_convert(list_slot(ld, i).i, ld->kind, tag_kind(tag));
    return bits_of_box(ld->items[i].p, tag_kind(tag));
}

/* list.get(i) -> Option (Some/None; negative index, like the interpreter) */
static void *pat_list_get_opt(void *list, int64_t i) {
    Obj *o = (Obj *)list;
    ListData *ld = (ListData *)o->u.l;
    if (i < 0) i = ld->len + i;
    if (i < 0 || i >= ld->len) return pat_enum_new("Option", "None", NULL, 0);
    int fresh;
    void *v = list_item_box(ld, i, &fresh);
    /* the result owns a copy: the element stays the list's */
    Slot one[1] = { slot_ptr(fresh ? v : pat_clone(v)) };
    return pat_enum_new("Option", "Some", one, 1);
}

/* list.pop() -> Option (removes and returns the last element: the
 * list's reference moves into the Some; a raw element is boxed) */
static void *pat_list_pop(void *list) {
    Obj *o = (Obj *)list;
    ListData *ld = (ListData *)o->u.l;
    if (ld->len == 0) return pat_enum_new("Option", "None", NULL, 0);
    int fresh;
    void *v = list_item_box(ld, ld->len - 1, &fresh);
    ld->len--;
    Slot one[1] = { slot_ptr(v) };
    return pat_enum_new("Option", "Some", one, 1);
}

/* a lazy range(start, stop, step) (Python semantics: step > 0 counts
 * up while < stop, step < 0 counts down while > stop; step == 0 is a
 * TypeError). It is immutable: iteration, len, indexing and `in` are
 * arithmetic on the three bounds (in unsigned 64 bits: huge bounds
 * cannot overflow). */
void *pat_range(int64_t lo, int64_t hi, int64_t step) {
    if (step == 0) pat_panic_msg("TypeError: range() arg 3 must not be zero");
    Obj *o = box(TAG_RANGE);
    RangeData *r = (RangeData *)malloc(sizeof(RangeData));
    r->start = lo;
    r->stop = hi;
    r->step = step;
    o->u.rg = r;
    return o;
}

/* unbox a boxed int to a raw int64_t (for raw-integer runtime args) */
int64_t pat_unbox_int(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag != TAG_INT && !IS_NUM_INT_TAG(o->tag)) pat_panic_msg("TypeError: expected int");
    return o->u.i;
}

/* ----- string methods ----- */

/* split(s, sep) -> list of strings */
static void *pat_str_split(void *s, void *sep) {
    Obj *so = (Obj *)s, *epo = (Obj *)sep;
    const char *str = so->u.s;
    const char *delim = epo->u.s;
    size_t dlen = strlen(delim);
    Obj *list = (Obj *)pat_list_new();
    if (dlen == 0) {
        /* an empty part, each character, an empty part (the
         * interpreter's, Rust's str::split) */
        list_take(list, pat_box_str(""));
        for (const char *p = str; *p; ) {
            int clen = 1;
            /* advance one UTF-8 code point */
            unsigned char c = (unsigned char)*p;
            if ((c & 0x80) == 0) clen = 1;
            else if ((c & 0xE0) == 0xC0) clen = 2;
            else if ((c & 0xF0) == 0xE0) clen = 3;
            else if ((c & 0xF8) == 0xF0) clen = 4;
            char buf[5] = {0};
            memcpy(buf, p, (size_t)clen);
            list_take(list, pat_box_str(buf));
            p += clen;
        }
        list_take(list, pat_box_str(""));
        return list;
    }
    const char *p = str;
    for (;;) {
        const char *hit = strstr(p, delim);
        if (!hit) {
            list_take(list, pat_box_str(p));
            break;
        }
        char *part = (char *)malloc((size_t)(hit - p) + 1);
        if (!part) pat_panic_msg("out of memory");
        memcpy(part, p, (size_t)(hit - p));
        part[hit - p] = 0;
        list_take(list, pat_box_str(part));
        free(part);
        p = hit + dlen;
    }
    return list;
}

static void *pat_str_contains(void *s, void *sub) {
    Obj *so = (Obj *)s, *epo = (Obj *)sub;
    return pat_box_bool(strstr(so->u.s, epo->u.s) != NULL);
}

static void *pat_str_starts_with(void *s, void *prefix) {
    Obj *so = (Obj *)s, *epo = (Obj *)prefix;
    size_t n = strlen(epo->u.s);
    return pat_box_bool(strncmp(so->u.s, epo->u.s, n) == 0);
}

static void *pat_str_ends_with(void *s, void *suffix) {
    Obj *so = (Obj *)s, *epo = (Obj *)suffix;
    size_t n = strlen(epo->u.s), m = strlen(so->u.s);
    return pat_box_bool(m >= n && strcmp(so->u.s + m - n, epo->u.s) == 0);
}

static void *pat_str_trim(void *s) {
    Obj *so = (Obj *)s;
    const char *p = so->u.s;
    while (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\r') p++;
    const char *e = so->u.s + strlen(so->u.s);
    while (e > p && (e[-1] == ' ' || e[-1] == '\t' || e[-1] == '\n' || e[-1] == '\r')) e--;
    char *out = (char *)malloc((size_t)(e - p) + 1);
    if (!out) pat_panic_msg("out of memory");
    memcpy(out, p, (size_t)(e - p));
    out[e - p] = 0;
    return box_str_take(out);
}

/* s.reversed(): the code points in reverse order (each UTF-8 sequence
 * copied whole to its mirrored place) */
static void *pat_str_reversed(void *s) {
    const char *t = ((Obj *)s)->u.s;
    size_t n = strlen(t);
    char *out = (char *)malloc(n + 1);
    if (!out) pat_panic_msg("out of memory");
    for (size_t p = 0; p < n;) {
        unsigned char b = (unsigned char)t[p];
        size_t w = b >= 240 ? 4 : b >= 224 ? 3 : b >= 192 ? 2 : 1;
        memcpy(out + n - p - w, t + p, w);
        p += w;
    }
    out[n] = 0;
    return box_str_take(out);
}

/* a slice's bounds within n, as Python's: each counted from the end
 * when negative, clamped to [0, n]; hi below lo is lo (none) */
static void slice_bounds(int64_t n, int64_t *lo, int64_t *hi) {
    if (*lo < 0) *lo = *lo < -n ? 0 : *lo + n;
    if (*lo > n) *lo = n;
    if (*hi < 0) *hi = *hi < -n ? 0 : *hi + n;
    if (*hi > n) *hi = n;
    if (*hi < *lo) *hi = *lo;
}

/* slice(s, lo, hi) — raw int64_t bounds (code point indices) */
static void *pat_str_slice(void *s, int64_t lo, int64_t hi) {
    Obj *so = (Obj *)s;
    /* collect code points */
    const char *p = so->u.s;
    int64_t n = 0;
    for (const char *q = p; *q; ) {
        unsigned char c = (unsigned char)*q;
        int clen = (c & 0x80) == 0 ? 1 : (c & 0xE0) == 0xC0 ? 2 : (c & 0xF0) == 0xE0 ? 3 : 4;
        q += clen;
        n++;
    }
    slice_bounds(n, &lo, &hi);
    /* find byte offsets of code points lo..hi */
    const char *start = p;
    for (int64_t i = 0; i < lo; i++) {
        unsigned char c = (unsigned char)*start;
        start += (c & 0x80) == 0 ? 1 : (c & 0xE0) == 0xC0 ? 2 : (c & 0xF0) == 0xE0 ? 3 : 4;
    }
    const char *end = start;
    for (int64_t i = lo; i < hi; i++) {
        unsigned char c = (unsigned char)*end;
        end += (c & 0x80) == 0 ? 1 : (c & 0xE0) == 0xC0 ? 2 : (c & 0xF0) == 0xE0 ? 3 : 4;
    }
    char *out = (char *)malloc((size_t)(end - start) + 1);
    if (!out) pat_panic_msg("out of memory");
    memcpy(out, start, (size_t)(end - start));
    out[end - start] = 0;
    return box_str_take(out);
}

/* slice(v, lo, hi) — the `v[lo:hi]` syntax on lists and strings. lo/hi
 * are raw int64_t bounds (code point indices for strings), as
 * slice_bounds takes them. */
void *pat_slice(void *v, int64_t lo, int64_t hi) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_LIST) {
        ListData *ld = (ListData *)o->u.l;
        int64_t n = ld->len;
        slice_bounds(n, &lo, &hi);
        void *out = pat_list_new_k(ld->kind);
        ListData *od = (ListData *)((Obj *)out)->u.l;
        for (int64_t i = lo; i < hi; i++) {
            list_grow(od);
            list_slot_set(od, od->len++, list_raw(ld) ? list_slot(ld, i) : slot_ptr(pat_clone(ld->items[i].p)));
        }
        return out;
    }
    if (o->tag == TAG_STR) {
        const char *p = o->u.s;
        int64_t n = str_meta(o)->cps;
        slice_bounds(n, &lo, &hi);
        if (str_meta(o)->bytes == n) {
            /* ASCII: code point i is byte i */
            char *out = (char *)malloc((size_t)(hi - lo) + 1);
            if (!out) pat_panic_msg("out of memory");
            memcpy(out, p + lo, (size_t)(hi - lo));
            out[hi - lo] = 0;
            return box_str_take(out);
        }
        const char *start = p;
        for (int64_t i = 0; i < lo; i++) {
            unsigned char c = (unsigned char)*start;
            start += (c & 0x80) == 0 ? 1 : (c & 0xE0) == 0xC0 ? 2 : (c & 0xF0) == 0xE0 ? 3 : 4;
        }
        const char *end = start;
        for (int64_t i = lo; i < hi; i++) {
            unsigned char c = (unsigned char)*end;
            end += (c & 0x80) == 0 ? 1 : (c & 0xE0) == 0xC0 ? 2 : (c & 0xF0) == 0xE0 ? 3 : 4;
        }
        char *out = (char *)malloc((size_t)(end - start) + 1);
        if (!out) pat_panic_msg("out of memory");
        memcpy(out, start, (size_t)(end - start));
        out[end - start] = 0;
        return box_str_take(out);
    }
    pat_panic_msg("TypeError: object is not sliceable");
    return NULL;
}

/* len(v): lists, dicts, sets and strings — returns a BOXED int (a pat value). */
void *pat_len(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_LIST || o->tag == TAG_TUPLE) return pat_box_int(((ListData *)o->u.l)->len);
    if (o->tag == TAG_RANGE) return pat_box_int(range_len_exact((RangeData *)o->u.rg));
    if (o->tag == TAG_DICT) return pat_box_int(((DictData *)o->u.d)->len);
    if (o->tag == TAG_SET) return pat_box_int(((ListData *)o->u.l)->len);
    if (o->tag == TAG_STR) return pat_box_int(str_meta(o)->cps);
    if (o->tag == TAG_SIMD) return pat_box_int(((SimdData *)o->u.l)->n);
    if (o->tag == TAG_ARRAY) return pat_box_int(((ArrayData *)o->u.ar)->shape[0]);
    pat_panic_msg("TypeError: object has no len()");
    return NULL;
}

/* shallow clone of a list (same element pointers) */
/* v.clone(): a deep copy (spec/types.md, Clone). Lists, tuples, dicts,
 * class instances and enum payloads are copied element by element; a
 * set's elements and a dict's keys are hashable, hence immutable, and
 * shared; every other value (scalars, str, range, types, functions,
 * Arc handles) is immutable or a handle: itself, retained. */
void *pat_clone(void *v) {
    Obj *o = (Obj *)v;
    switch (o->tag) {
    case TAG_ARRAY:
        return array_clone((ArrayData *)o->u.ar);
    case TAG_LIST:
    case TAG_TUPLE: {
        ListData *ld = (ListData *)o->u.l;
        Obj *n = (Obj *)pat_list_new_k(ld->kind);
        retag(n, o->tag);
        ListData *nld = (ListData *)n->u.l;
        nld->cap = ld->len > 0 ? ld->len : 1;
        nld->items = list_alloc(ld->kind, nld->cap);
        if (list_raw(ld)) memcpy(nld->items, ld->items, (size_t)ld->len * kind_width(ld->kind));
        else for (int64_t i = 0; i < ld->len; i++) nld->items[i] = slot_ptr(pat_clone(ld->items[i].p));
        nld->len = ld->len;
        return n;
    }
    case TAG_SET: {
        ListData *ld = (ListData *)o->u.l;
        void *n = pat_set_new_k(ld->kind);
        for (int64_t i = 0; i < ld->len; i++) {
            if (list_raw(ld)) pat_set_add_raw(n, kind_tag(ld->kind), list_slot(ld, i).i);
            else pat_set_add(n, ld->items[i].p);
        }
        return n;
    }
    case TAG_DICT: {
        DictData *dd = (DictData *)o->u.d;
        void *n = pat_dict_new_k(dd->kkind, dd->vkind);
        for (int64_t i = 0; i < dd->len; i++) {
            int fk, fv;
            void *k = dict_key_box_any(v, i, &fk);
            void *x = dict_val_box_any(v, i, &fv);
            void *xc = pat_clone(x);
            pat_dict_put(n, -1, (int64_t)k, -1, (int64_t)xc);
            pat_release(xc);
            if (fk) pat_release(k);
            if (fv) pat_release(x);
        }
        return n;
    }
    case TAG_CLASS: {
        ClassData *cd = (ClassData *)o->u.c;
        Obj *n = (Obj *)pat_class_new(cd->class_name, cd->field_names, cd->nfields, cd->kinds);
        ClassData *ncd = (ClassData *)n->u.c;
        for (int64_t i = 0; i < cd->nfields; i++) {
            ncd->values[i] = kind_tag(cd->kinds[i]) >= 0 ? cd->values[i] : slot_ptr(pat_clone(cd->values[i].p));
        }
        return n;
    }
    case TAG_ENUM: {
        EnumData *ed = (EnumData *)o->u.e;
        Slot *payload = ed->npayload > 0 ? (Slot *)malloc((size_t)ed->npayload * sizeof(Slot)) : NULL;
        for (int64_t i = 0; i < ed->npayload; i++) payload[i] = slot_ptr(pat_clone(ed->payload[i].p));
        void *n = pat_enum_new(ed->enum_name, ed->variant, payload, ed->npayload);
        free(payload);
        return n;
    }
    default:
        return pat_retain(v);
    }
}

/* ----- the value codec: the notebook engine's saved state -----
 * A value as bytes and back: each value its tag (8 bytes), then its
 * payload — a number's bits, a string's length and bytes, a list's
 * kind, length and items (raw bits or values), a dict's kinds and
 * pairs, an instance's class, field names, kinds and fields, an enum's
 * names and payload, an array's kind, shape and elements. A function,
 * a task, a lock, a channel, a generator, a pointer cannot be written
 * (the encoder fails: the engine runs the cell again). */

typedef struct {
    unsigned char *p;
    size_t len, cap;
} VBuf;

/* the decoder interns the names it reads (the caches below key on the
 * names' addresses, which a decoded name's are not) */
static ClassDesc *class_desc_slow(const char *name, const char *field_names, int64_t nfields, const char *kinds);
static int64_t variant_intern_slow(const char *enum_name, const char *variant);
static void *enum_new_v(int64_t vid, Slot *payload, int64_t npayload);

static void vb_put(VBuf *b, const void *d, size_t n) {
    if (b->len + n > b->cap) {
        size_t cap = b->cap ? b->cap * 2 : 256;
        while (cap < b->len + n) cap *= 2;
        b->p = (unsigned char *)realloc(b->p, cap);
        if (!b->p) pat_panic_msg("out of memory");
        b->cap = cap;
    }
    memcpy(b->p + b->len, d, n);
    b->len += n;
}

static void vb_i64(VBuf *b, int64_t x) { vb_put(b, &x, 8); }

static void vb_str(VBuf *b, const char *s) {
    int64_t n = (int64_t)strlen(s);
    vb_i64(b, n);
    vb_put(b, s, (size_t)n);
}

static int value_enc(VBuf *b, void *v) {
    Obj *o = (Obj *)v;
    vb_i64(b, (int64_t)o->tag);
    switch (o->tag) {
    case TAG_INT: case TAG_CHAR: case TAG_FLOAT:
        vb_i64(b, o->u.i);
        return 0;
    case TAG_BOOL:
        vb_i64(b, o->u.b);
        return 0;
    case TAG_NONE:
        return 0;
    case TAG_STR: case TAG_TYPE:
        vb_str(b, o->u.s);
        return 0;
    case TAG_LIST: case TAG_TUPLE: case TAG_SET: {
        ListData *ld = (ListData *)o->u.l;
        vb_i64(b, ld->kind);
        vb_i64(b, ld->len);
        for (int64_t i = 0; i < ld->len; i++) {
            if (list_raw(ld)) vb_i64(b, list_slot(ld, i).i);
            else if (value_enc(b, ld->items[i].p)) return -1;
        }
        return 0;
    }
    case TAG_DICT: {
        DictData *dd = (DictData *)o->u.d;
        vb_i64(b, dd->kkind);
        vb_i64(b, dd->vkind);
        vb_i64(b, dd->len);
        for (int64_t i = 0; i < dd->len; i++) {
            int fk, fv;
            void *k = dict_key_box_any(v, i, &fk);
            void *x = dict_val_box_any(v, i, &fv);
            int r = value_enc(b, k) || value_enc(b, x);
            if (fk) pat_release(k);
            if (fv) pat_release(x);
            if (r) return -1;
        }
        return 0;
    }
    case TAG_CLASS: {
        ClassData *cd = (ClassData *)o->u.c;
        vb_str(b, cd->class_name);
        vb_str(b, cd->field_names);
        vb_str(b, cd->kinds);
        vb_i64(b, cd->nfields);
        for (int64_t i = 0; i < cd->nfields; i++) {
            if (kind_tag(cd->kinds[i]) >= 0) vb_i64(b, cd->values[i].i);
            else if (value_enc(b, cd->values[i].p)) return -1;
        }
        return 0;
    }
    case TAG_ENUM: {
        EnumData *ed = (EnumData *)o->u.e;
        vb_str(b, ed->enum_name);
        vb_str(b, ed->variant);
        vb_i64(b, ed->npayload);
        for (int64_t i = 0; i < ed->npayload; i++)
            if (value_enc(b, ed->payload[i].p)) return -1;
        return 0;
    }
    case TAG_ARRAY: {
        ArrayData *ad = (ArrayData *)o->u.ar;
        vb_i64(b, ad->kind);
        vb_i64(b, ad->rank);
        for (int64_t d = 0; d < ad->rank; d++) vb_i64(b, ad->shape[d]);
        void *c = array_clone(ad);
        ArrayData *cad = (ArrayData *)((Obj *)c)->u.ar;
        vb_put(b, cad->data, (size_t)cad->size * kind_width((char)cad->kind));
        pat_release(c);
        return 0;
    }
    default:
        if (IS_NUM_TAG(o->tag)) {
            vb_i64(b, o->u.i);
            return 0;
        }
        return -1;
    }
}

/* a value's bytes (malloc'd, the caller frees them): 0, or -1 when it
 * holds something the codec cannot write */
int64_t pat_value_encode(void *v, unsigned char **out, int64_t *len) {
    VBuf b = {NULL, 0, 0};
    if (value_enc(&b, v)) {
        free(b.p);
        return -1;
    }
    *out = b.p;
    *len = (int64_t)b.len;
    return 0;
}

typedef struct {
    const unsigned char *p;
    size_t at, len;
    int bad;
    int depth; /* the containers open around the value read */
} VRead;

/* the containers a decoded value nests at most (each a call deep) */
#define VREAD_MAX_DEPTH 10000

static int64_t vr_i64(VRead *r) {
    int64_t x = 0;
    if (r->at + 8 > r->len) {
        r->bad = 1;
        return 0;
    }
    memcpy(&x, r->p + r->at, 8);
    r->at += 8;
    return x;
}

/* a string (malloc'd), NULL when the bytes end */
static char *vr_str(VRead *r) {
    int64_t n = vr_i64(r);
    if (r->bad || n < 0 || (uint64_t)n > r->len - r->at) {
        r->bad = 1;
        return NULL;
    }
    char *s = (char *)malloc((size_t)n + 1);
    if (!s) pat_panic_msg("out of memory");
    memcpy(s, r->p + r->at, (size_t)n);
    s[n] = 0;
    r->at += (size_t)n;
    return s;
}

static void *value_dec1(VRead *r);

/* a value of the bytes (a new reference), NULL when they are not one */
static void *value_dec(VRead *r) {
    if (r->depth >= VREAD_MAX_DEPTH) {
        r->bad = 1;
        return NULL;
    }
    r->depth++;
    void *v = value_dec1(r);
    r->depth--;
    return v;
}

/* the count of the comma-separated names of a class's field list */
static int64_t field_count(const char *names) {
    if (!*names) return 0;
    int64_t n = 1;
    for (; *names; names++) n += *names == ',';
    return n;
}

static void *value_dec1(VRead *r) {
    int64_t tag = vr_i64(r);
    if (r->bad) return NULL;
    switch (tag) {
    case TAG_INT: return pat_box_int(vr_i64(r));
    case TAG_CHAR: return pat_box_char(vr_i64(r));
    case TAG_FLOAT: {
        int64_t bits = vr_i64(r);
        double f;
        memcpy(&f, &bits, 8);
        return pat_box_float(f);
    }
    case TAG_BOOL: return pat_box_bool((uint8_t)vr_i64(r));
    case TAG_NONE: return pat_box_none();
    case TAG_STR: case TAG_TYPE: {
        char *s = vr_str(r);
        if (!s) return NULL;
        Obj *o = (Obj *)pat_box_str(s);
        free(s);
        if (tag == TAG_TYPE) retag(o, TAG_TYPE);
        return o;
    }
    case TAG_LIST: case TAG_TUPLE: case TAG_SET: {
        char kind = (char)vr_i64(r);
        int64_t n = vr_i64(r);
        if (r->bad || n < 0) return NULL;
        void *l = tag == TAG_SET ? pat_set_new_k(kind) : pat_list_new_k(kind);
        if (tag == TAG_TUPLE) retag((Obj *)l, TAG_TUPLE);
        for (int64_t i = 0; i < n; i++) {
            void *x = kind_tag(kind) >= 0 ? box_of_bits(kind, vr_i64(r)) : value_dec(r);
            if (!x || r->bad) {
                if (x) pat_release(x);
                pat_release(l);
                return NULL;
            }
            if (tag == TAG_SET) pat_set_add(l, x);
            else pat_list_append(l, x);
            pat_release(x);
        }
        return l;
    }
    case TAG_DICT: {
        char kk = (char)vr_i64(r), vk = (char)vr_i64(r);
        int64_t n = vr_i64(r);
        if (r->bad || n < 0) return NULL;
        void *d = pat_dict_new_k(kk, vk);
        for (int64_t i = 0; i < n; i++) {
            void *k = value_dec(r);
            void *x = k ? value_dec(r) : NULL;
            if (!k || !x) {
                if (k) pat_release(k);
                pat_release(d);
                return NULL;
            }
            pat_dict_put(d, -1, (int64_t)k, -1, (int64_t)x);
            pat_release(k);
            pat_release(x);
        }
        return d;
    }
    case TAG_CLASS: {
        char *name = vr_str(r), *fields = vr_str(r), *kinds = vr_str(r);
        int64_t n = vr_i64(r);
        if (!name || !fields || !kinds || r->bad || n < 0 || (int64_t)strlen(kinds) != n || field_count(fields) != n) {
            free(name);
            free(fields);
            free(kinds);
            return NULL;
        }
        ClassDesc *desc = class_desc_slow(name, fields, n, kinds);
        Obj *c = (Obj *)pat_class_new(desc->name, desc->field_names, n, desc->kinds);
        free(name);
        free(fields);
        free(kinds);
        ClassData *cd = (ClassData *)c->u.c;
        for (int64_t i = 0; i < n; i++) {
            if (kind_tag(cd->kinds[i]) >= 0) {
                cd->values[i] = slot_bits(vr_i64(r));
            } else {
                void *x = value_dec(r);
                if (!x) {
                    pat_release(c);
                    return NULL;
                }
                cd->values[i] = slot_ptr(x);
            }
        }
        return c;
    }
    case TAG_ENUM: {
        char *en = vr_str(r), *var = vr_str(r);
        int64_t n = vr_i64(r);
        /* each value of the payload takes 8 bytes at least (its tag) */
        if (!en || !var || r->bad || n < 0 || (uint64_t)n > (r->len - r->at) / 8) {
            free(en);
            free(var);
            r->bad = 1;
            return NULL;
        }
        Slot *payload = n > 0 ? (Slot *)malloc((size_t)n * sizeof(Slot)) : NULL;
        if (n > 0 && !payload) pat_panic_msg("out of memory");
        for (int64_t i = 0; i < n; i++) {
            void *x = value_dec(r);
            if (!x) {
                for (int64_t j = 0; j < i; j++) pat_release(payload[j].p);
                free(payload);
                free(en);
                free(var);
                return NULL;
            }
            payload[i] = slot_ptr(x);
        }
        void *e = enum_new_v(variant_intern_slow(en, var), payload, n);
        free(payload);
        free(en);
        free(var);
        return e;
    }
    case TAG_ARRAY: {
        char kind = (char)vr_i64(r);
        int64_t rank = vr_i64(r);
        if (r->bad || rank < 0 || rank > 64) return NULL;
        if (kind_tag(kind) < 0) {
            r->bad = 1;
            return NULL;
        }
        int64_t shape[64];
        for (int64_t d = 0; d < rank; d++) shape[d] = vr_i64(r);
        int64_t size;
        size_t bytes;
        /* the extents and the bytes they take are checked before any
         * allocation: a malformed encoding is not a value */
        if (r->bad || array_extent_bytes(kind, rank, shape, &size, &bytes) != 0 || bytes > r->len - r->at) {
            r->bad = 1;
            return NULL;
        }
        void *a = array_alloc(kind, rank, shape);
        memcpy(((ArrayData *)((Obj *)a)->u.ar)->data, r->p + r->at, bytes);
        r->at += bytes;
        return a;
    }
    default:
        if (IS_NUM_TAG(tag)) return pat_box_num(tag, vr_i64(r));
        r->bad = 1;
        return NULL;
    }
}

/* the value of bytes `pat_value_encode` wrote (a new reference), NULL
 * when they are not one */
void *pat_value_decode(const unsigned char *p, int64_t len) {
    if (len < 0) return NULL;
    VRead r = {p, 0, (size_t)len, 0, 0};
    void *v = value_dec(&r);
    if (v && (r.bad || r.at != r.len)) {
        pat_release(v);
        return NULL;
    }
    return v;
}

static void *pat_list_clone(void *list) {
    return pat_clone(list);
}

/* ----- classes ----- */

/* `kinds`: one char per field ('i' int, 'f' float, 'o' bool, 'c' char,
 * 'b' a box); NULL for all boxed. A scalar field starts at zero. */
/* The class descriptors: one per (name, fields, kinds), written once
 * under the lock before the count that publishes it; the table does not
 * move (a fixed capacity). A descriptor's `drop` is the one field
 * written again: by pat_register_method, under the lock, when a class's
 * `drop` is registered after the descriptor was made (a REPL snippet
 * redefining the class); destroy reads it without the lock. */
#define MAX_CLASSES 8192
static ClassDesc g_classes[MAX_CLASSES];
static int64_t g_nclasses = 0;
static void *drop_method_of(const char *class_name);

static ClassDesc *class_desc_slow(const char *name, const char *field_names, int64_t nfields, const char *kinds) {
    /* the kinds as stored: one char a field, 'b' where none is given */
    char *k = (char *)malloc((size_t)nfields + 1);
    if (!k) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < nfields; i++) k[i] = kinds && kinds[i] ? kinds[i] : 'b';
    k[nfields] = 0;
    pat_core_lock();
    int64_t n = __atomic_load_n(&g_nclasses, __ATOMIC_ACQUIRE);
    for (int64_t i = 0; i < n; i++) {
        ClassDesc *d = &g_classes[i];
        if (d->nfields == nfields && strcmp(d->name, name) == 0 && strcmp(d->field_names, field_names) == 0 && strcmp(d->kinds, k) == 0) {
            pat_core_unlock();
            free(k);
            return d;
        }
    }
    if (n == MAX_CLASSES) {
        pat_core_unlock();
        pat_panic_msg("too many classes");
    }
    ClassDesc *d = &g_classes[n];
    d->name = strdup(name);
    d->field_names = strdup(field_names);
    d->kinds = k;
    d->nfields = nfields;
    __atomic_store_n(&d->drop, drop_method_of(name), __ATOMIC_RELAXED);
    if (!d->name || !d->field_names) {
        pat_core_unlock();
        pat_panic_msg("out of memory");
    }
    __atomic_store_n(&g_nclasses, n + 1, __ATOMIC_RELEASE);
    pat_core_unlock();
    return d;
}

/* a per-thread cache from the compiled code's constant strings to the
 * descriptor */
#define CCACHE 128
static PAT_TLS struct { const char *name, *fields, *kinds; ClassDesc *d; } t_ccache[CCACHE];

static ClassDesc *class_desc(const char *name, const char *field_names, int64_t nfields, const char *kinds) {
    size_t h = mix64((uintptr_t)name ^ mix64((uintptr_t)field_names ^ ((uintptr_t)kinds << 1))) & (CCACHE - 1);
    if (t_ccache[h].name == name && t_ccache[h].fields == field_names && t_ccache[h].kinds == kinds) return t_ccache[h].d;
    ClassDesc *d = class_desc_slow(name, field_names, nfields, kinds);
    t_ccache[h].name = name;
    t_ccache[h].fields = field_names;
    t_ccache[h].kinds = kinds;
    t_ccache[h].d = d;
    return d;
}

/* an instance: one allocation for the box, its data and its fields, the
 * slots at box + CLASS_SLOTS (internal.h: the compiled code relies on it) */
void *pat_class_new(const char *class_name, const char *field_names, int64_t nfields, const char *kinds) {
    ClassDesc *d = class_desc(class_name, field_names, nfields, kinds);
    size_t n = (size_t)(nfields > 0 ? nfields : 1);
    Obj *o = box_sized(TAG_CLASS, sizeof(Obj) + sizeof(ClassData) + n * sizeof(Slot));
    ClassData *cd = (ClassData *)(o + 1);
    cd->class_name = d->name;
    cd->field_names = d->field_names;
    cd->nfields = nfields;
    cd->values = (Slot *)(cd + 1);
    memset(cd->values, 0, n * sizeof(Slot));
    cd->kinds = d->kinds;
    cd->desc = d;
    o->u.c = cd;
    return o;
}

static void *field_box(ClassData *cd, int64_t i, int *fresh);
static void *field_box_any(void *obj, int64_t i, int *fresh) { return field_box((ClassData *)((Obj *)obj)->u.c, i, fresh); }
static int64_t class_nfields(void *obj) { return ((ClassData *)((Obj *)obj)->u.c)->nfields; }

/* a field as a box: the stored box of a boxed field (not fresh — the
 * caller retains if it keeps it), a fresh box of a scalar field's
 * payload (*fresh = 1: the caller releases it when done) */
static void *field_box(ClassData *cd, int64_t i, int *fresh) {
    if (kind_tag(cd->kinds[i]) >= 0) {
        *fresh = 1;
        return box_of_bits(cd->kinds[i], cd->values[i].i);
    }
    *fresh = 0;
    return cd->values[i].p;
}

static int64_t field_bits_of(void *v, char kind) { return bits_of_box(v, kind); }

/* store a boxed value into a field: a scalar field takes the payload,
 * a boxed field retains the box and releases what it held */
static void field_store(ClassData *cd, int64_t i, void *value) {
    if (kind_tag(cd->kinds[i]) >= 0) {
        cd->values[i] = slot_bits(field_bits_of(value, cd->kinds[i]));
        return;
    }
    void *old = cd->values[i].p;
    cd->values[i] = slot_ptr(pat_retain(value));
    pat_release(old);
}

/* the index of `name` in the comma-separated field list, or -1 */
static int64_t field_index(ClassData *cd, const char *name) {
    const char *p = cd->field_names;
    int64_t idx = 0;
    while (*p) {
        const char *comma = strchr(p, ',');
        size_t len = comma ? (size_t)(comma - p) : strlen(p);
        if (strlen(name) == len && strncmp(p, name, len) == 0) return idx;
        if (!comma) break;
        p = comma + 1;
        idx++;
    }
    return -1;
}

void *pat_field_get(void *obj, const char *name) {
    Obj *o = (Obj *)obj;
    ClassData *cd = (ClassData *)o->u.c;
    int64_t idx = field_index(cd, name);
    if (idx < 0) pat_panic_msg("AttributeError: no such field");
    int fresh;
    void *v = field_box(cd, idx, &fresh);
    return fresh ? v : pat_retain(v);
}

/* field access by index (the backends know the index when the class
 * is static: no name lookup) */
void *pat_field_get_i(void *obj, int64_t idx) {
    ClassData *cd = (ClassData *)((Obj *)obj)->u.c;
    if (idx < 0 || idx >= cd->nfields) pat_panic_msg("AttributeError: no such field");
    int fresh;
    void *v = field_box(cd, idx, &fresh);
    return fresh ? v : pat_retain(v);
}

void pat_field_set_i(void *obj, int64_t idx, void *value) {
    ClassData *cd = (ClassData *)((Obj *)obj)->u.c;
    if (idx < 0 || idx >= cd->nfields) pat_panic_msg("AttributeError: no such field");
    field_store(cd, idx, value);
}

/* a scalar field read, raw: the payload bits (an int, a double's
 * bits, a bool as 0/1, a char's code point) in the representation
 * `tag` asks for (an int field read as float is promoted). A boxed
 * field (a generic one, say) is unboxed. */
int64_t pat_field_get_raw(void *obj, int64_t idx, int64_t tag) {
    ClassData *cd = (ClassData *)((Obj *)obj)->u.c;
    if (idx < 0 || idx >= cd->nfields) pat_panic_msg("AttributeError: no such field");
    int64_t kt = kind_tag(cd->kinds[idx]);
    int64_t bits = cd->values[idx].i;
    if (kt == tag) return bits;
    if (kt == TAG_INT && tag == TAG_FLOAT) return double_bits((double)bits);
    if (kt >= 0) pat_panic_msg("TypeError: field holds a value of another type");
    void *v = cd->values[idx].p;
    if (tag == TAG_INT) return pat_unbox_int(v);
    if (tag == TAG_FLOAT) return double_bits(pat_unbox_float(v));
    if (tag == TAG_BOOL) return pat_truthy(v);
    return field_bits_of(v, 'c');
}

/* a scalar field store, raw: the payload bits of a value of `tag` (an
 * int into a float field is promoted; a boxed field takes a fresh box) */
void pat_field_set_raw(void *obj, int64_t idx, int64_t tag, int64_t bits) {
    ClassData *cd = (ClassData *)((Obj *)obj)->u.c;
    if (idx < 0 || idx >= cd->nfields) pat_panic_msg("AttributeError: no such field");
    int64_t kt = kind_tag(cd->kinds[idx]);
    if (kt == tag) {
        cd->values[idx] = slot_bits(bits);
        return;
    }
    if (kt == TAG_FLOAT && tag == TAG_INT) {
        cd->values[idx] = slot_bits(double_bits((double)bits));
        return;
    }
    if (kt >= 0) pat_panic_msg("TypeError: field holds a value of another type");
    void *v;
    if (tag == TAG_FLOAT) v = pat_box_float(bits_double(bits));
    else if (tag == TAG_BOOL) v = pat_box_bool(bits != 0);
    else if (tag == TAG_CHAR) v = pat_box_char(bits);
    else v = pat_box_int(bits);
    void *old = cd->values[idx].p;
    cd->values[idx] = slot_ptr(v);
    pat_release(old);
}

void pat_field_set(void *obj, const char *name, void *value) {
    Obj *o = (Obj *)obj;
    ClassData *cd = (ClassData *)o->u.c;
    int64_t idx = field_index(cd, name);
    if (idx < 0) pat_panic_msg("AttributeError: no such field");
    field_store(cd, idx, value);
}

/* ----- method dispatch ----- */

/* a compiled method trampoline: unpacks the argument array and calls the
 * method function (self is passed separately) */
typedef Word (*PatMethodFn)(Word self, Slot *args, int64_t nargs);

typedef struct {
    char *class_name;
    char *method_name;
    PatMethodFn fn;
} MethodEntry;

static MethodEntry *g_methods = NULL;
static int64_t g_methods_len = 0;
static int64_t g_methods_cap = 0;

/* called from pat_main before any user code runs */
/* bumped by every registration: what a cached lookup was made against */
static int64_t g_methods_gen = 0;

/* A per-thread cache of the dynamic lookups: (type
 * name, method name) → the registered method, or none, valid for one
 * registration generation. Keyed by address: a type name is the
 * descriptor's interned name or a constant, a method name the compiled
 * code's constant (a JIT REPL snippet's module stays alive). */
#define MCACHE 256
static PAT_TLS struct { const char *tn, *name; int64_t gen; PatMethodFn fn; } t_mcache[MCACHE];

static PatMethodFn method_lookup(const char *tn, const char *name) {
    size_t h = mix64((uintptr_t)tn ^ ((uintptr_t)name << 1)) & (MCACHE - 1);
    int64_t gen = __atomic_load_n(&g_methods_gen, __ATOMIC_ACQUIRE);
    if (t_mcache[h].tn == tn && t_mcache[h].name == name && t_mcache[h].gen == gen) return t_mcache[h].fn;
    PatMethodFn fn = NULL;
    for (int64_t i = 0; i < g_methods_len; i++) {
        if (strcmp(g_methods[i].class_name, tn) == 0 && strcmp(g_methods[i].method_name, name) == 0) {
            fn = g_methods[i].fn;
            break;
        }
    }
    t_mcache[h].tn = tn;
    t_mcache[h].name = name;
    t_mcache[h].gen = gen;
    t_mcache[h].fn = fn;
    return fn;
}

/* a class's registered destructor (`drop(own self)`, registered as
 * `__drop` too: a `drop` with another signature is a plain method), NULL
 * when none */
static void *drop_method_of(const char *class_name) {
    for (int64_t i = 0; i < g_methods_len; i++) {
        if (strcmp(g_methods[i].class_name, class_name) == 0 && strcmp(g_methods[i].method_name, "__drop") == 0) {
            return (void *)g_methods[i].fn;
        }
    }
    return NULL;
}

/* a `drop` registered for a class whose descriptors exist (a REPL
 * snippet redefining it): theirs replaced */
static void class_drop_set(const char *class_name, PatMethodFn fn) {
    pat_core_lock();
    int64_t n = __atomic_load_n(&g_nclasses, __ATOMIC_ACQUIRE);
    for (int64_t i = 0; i < n; i++) {
        if (strcmp(g_classes[i].name, class_name) == 0) __atomic_store_n(&g_classes[i].drop, (void *)fn, __ATOMIC_RELAXED);
    }
    pat_core_unlock();
}

void pat_register_method(const char *class_name, const char *method_name, PatMethodFn fn) {
    __atomic_add_fetch(&g_methods_gen, 1, __ATOMIC_RELEASE);
    /* a registration replaces an earlier one of the same method (the
     * REPL registers a redefined class again) */
    int64_t i = 0;
    while (i < g_methods_len && !(strcmp(g_methods[i].class_name, class_name) == 0 && strcmp(g_methods[i].method_name, method_name) == 0))
        i++;
    if (i < g_methods_len) {
        g_methods[i].fn = fn;
    } else {
        if (g_methods_len == g_methods_cap) {
            g_methods_cap = g_methods_cap == 0 ? 8 : g_methods_cap * 2;
            g_methods = (MethodEntry *)realloc(g_methods, (size_t)g_methods_cap * sizeof(MethodEntry));
            if (!g_methods) pat_panic_msg("out of memory");
        }
        g_methods[g_methods_len].class_name = strdup(class_name);
        g_methods[g_methods_len].method_name = strdup(method_name);
        g_methods[g_methods_len].fn = fn;
        g_methods_len++;
    }
    /* after the table: a descriptor made from now on finds it there */
    if (strcmp(method_name, "__drop") == 0) class_drop_set(class_name, fn);
}

/* Display impls (`@trait(Display) def fmt(self) -> str`): class/enum
 * name → the method trampoline; display_to_stream prints through it */
typedef struct {
    char *class_name;
    PatMethodFn fn;
} DisplayEntry;

static DisplayEntry *g_display = NULL;
static int64_t g_display_len = 0;
static int64_t g_display_cap = 0;

void pat_register_display(const char *class_name, PatMethodFn fn) {
    for (int64_t i = 0; i < g_display_len; i++) {
        if (strcmp(g_display[i].class_name, class_name) == 0) {
            g_display[i].fn = fn;
            return;
        }
    }
    if (g_display_len == g_display_cap) {
        g_display_cap = g_display_cap == 0 ? 8 : g_display_cap * 2;
        g_display = (DisplayEntry *)realloc(g_display, (size_t)g_display_cap * sizeof(DisplayEntry));
        if (!g_display) pat_panic_msg("out of memory");
    }
    g_display[g_display_len].class_name = strdup(class_name);
    g_display[g_display_len].fn = fn;
    g_display_len++;
}

/* the type name a method/operator dispatch keys on (classes and enums) */
static const char *dispatch_type_name(Obj *o) {
    if (o->tag == TAG_CLASS) return ((ClassData *)o->u.c)->class_name;
    if (o->tag == TAG_ENUM) return ((EnumData *)o->u.e)->enum_name;
    if (o->tag == TAG_LIST) return "list";
    return NULL;
}

/* v.name(args...): dispatch on the receiver's type. User methods and
 * the registered builtins (File, higher-order) are keyed by type name
 * in g_methods and are searched FIRST — a user method whose name
 * collides with a builtin method name (add, set, len, ...) always
 * wins. The builtin collection/str/Option/Result methods are then
 * dispatched on the receiver's tag (builtin_method_dispatch). Every
 * method uniformly returns a Result (the call site unwrap-or-
 * propagates). */
void *pat_call_method(void *recv, const char *name, Slot *args, int64_t nargs) {
    Obj *o = (Obj *)recv;
    // exceptions: the builtin `message` method
    if (o->tag == TAG_EXCEPTION && strcmp(name, "message") == 0) {
        return pat_result_ok(pat_box_str(((ExceptionData *)o->u.x)->message));
    }
    const char *tn = dispatch_type_name(o);
    if (tn) {
        PatMethodFn fn = method_lookup(tn, name);
        if (fn) return p_of(fn(w_of(recv), args, nargs));
    }
    /* bits 40/41: the compiled call site takes a `var` parameter's new
     * value (bit 40) or a changed `var self` (bit 41, in an extra slot)
     * back from a program's method trampoline */
    nargs &= ~(((int64_t)1 << 40) | ((int64_t)1 << 41));
    void *r = builtin_method_dispatch(recv, name, args, nargs);
    if (r) return r;
    Text text;
    Out *f = text_open(&text);
    out_fmt(f, "AttributeError: `%s` has no attribute or method `%s`", pat_type_name(recv), name);
    pat_panic_msg(f->p);
    return NULL;
}

/* ----- trait operator dispatch ----- */

/* a compiled operator impl: `operator +(self, other)` — two operands */
typedef Word (*PatOperatorFn)(Word a, Word b);

typedef struct {
    char *class_name;
    char *trait_name;
    char *symbol;
    PatOperatorFn fn;
} OperatorEntry;

static OperatorEntry *g_operators = NULL;
static int64_t g_operators_len = 0;
static int64_t g_operators_cap = 0;

/* called from pat_main before any user code runs */
/* bumped by every operator registration (see the method cache) */
static int64_t g_operators_gen = 0;
#define OCACHE 128
static PAT_TLS struct { const char *tn, *trait, *symbol; int64_t gen; PatOperatorFn fn; } t_ocache[OCACHE];

static PatOperatorFn operator_lookup(const char *tn, const char *trait_name, const char *symbol) {
    size_t h = mix64((uintptr_t)tn ^ mix64((uintptr_t)trait_name ^ ((uintptr_t)symbol << 1))) & (OCACHE - 1);
    int64_t gen = __atomic_load_n(&g_operators_gen, __ATOMIC_ACQUIRE);
    if (t_ocache[h].tn == tn && t_ocache[h].trait == trait_name && t_ocache[h].symbol == symbol && t_ocache[h].gen == gen) {
        return t_ocache[h].fn;
    }
    PatOperatorFn fn = NULL;
    for (int64_t i = 0; i < g_operators_len; i++) {
        if (strcmp(g_operators[i].class_name, tn) == 0 && strcmp(g_operators[i].trait_name, trait_name) == 0 &&
            strcmp(g_operators[i].symbol, symbol) == 0) {
            fn = g_operators[i].fn;
            break;
        }
    }
    t_ocache[h].tn = tn;
    t_ocache[h].trait = trait_name;
    t_ocache[h].symbol = symbol;
    t_ocache[h].gen = gen;
    t_ocache[h].fn = fn;
    return fn;
}

void pat_register_operator(const char *class_name, const char *trait_name, const char *symbol, PatOperatorFn fn) {
    __atomic_add_fetch(&g_operators_gen, 1, __ATOMIC_RELEASE);
    for (int64_t i = 0; i < g_operators_len; i++) {
        if (strcmp(g_operators[i].class_name, class_name) == 0 && strcmp(g_operators[i].trait_name, trait_name) == 0 &&
            strcmp(g_operators[i].symbol, symbol) == 0) {
            g_operators[i].fn = fn;
            return;
        }
    }
    if (g_operators_len == g_operators_cap) {
        g_operators_cap = g_operators_cap == 0 ? 8 : g_operators_cap * 2;
        g_operators = (OperatorEntry *)realloc(g_operators, (size_t)g_operators_cap * sizeof(OperatorEntry));
        if (!g_operators) pat_panic_msg("out of memory");
    }
    g_operators[g_operators_len].class_name = strdup(class_name);
    g_operators[g_operators_len].trait_name = strdup(trait_name);
    g_operators[g_operators_len].symbol = strdup(symbol);
    g_operators[g_operators_len].fn = fn;
    g_operators_len++;
}

/* the pat type name of a value (for error messages) */
const char *pat_type_name(void *v) {
    Obj *o = (Obj *)v;
    switch (o->tag) {
        case TAG_INT: return "int";
        case TAG_FLOAT: return "float";
        case TAG_I8: case TAG_I16: case TAG_I32: case TAG_U8: case TAG_U16: case TAG_U32: case TAG_U64:
        case TAG_F16: case TAG_BF16: case TAG_F32: return num_name((int64_t)o->tag);
        case TAG_BOOL: return "bool";
        case TAG_STR: return "str";
        case TAG_NONE: return "none";
        case TAG_LIST: return "list";
        case TAG_DICT: return "dict";
        case TAG_SET: return "set";
        case TAG_CHAR: return "char";
        case TAG_CLASS: return ((ClassData *)o->u.c)->class_name;
        case TAG_ENUM: return ((EnumData *)o->u.e)->enum_name;
        case TAG_EXCEPTION: return ((ExceptionData *)o->u.x)->type_name;
        case TAG_TASK: return "task";
        case TAG_FUTURE: return "future";
        case TAG_GEN: return "Iterator";
        case TAG_TUPLE: return "tuple";
        case TAG_RANGE: return "range";
        case TAG_TYPE: return "type";
        case TAG_FUNCTION: return "fn";
        case TAG_ARRAY: return "ndarray";
        case TAG_ARC: return "Arc";
        case TAG_MUTEX: return "Mutex";
        case TAG_RWLOCK: return "RwLock";
        case TAG_CHAN: return "Channel";
        case TAG_ATOMIC: return "Atomic";
        case TAG_GUARD: return "guard";
        case TAG_PTR: return "ptr";
    }
    return "?";
}

/* ----- ptr[T] and the FFI helpers ----- */

void *pat_box_ptr(void *p, int64_t owned) {
    Obj *o = box(TAG_PTR);
    PtrData *pd = (PtrData *)malloc(sizeof(PtrData));
    if (!pd) pat_panic_msg("out of memory");
    pd->p = p;
    pd->owned = owned ? 1 : 0;
    o->u.pt = pd;
    return o;
}

void *pat_ptr_null(void) { return pat_box_ptr(NULL, 0); }

void *pat_unbox_ptr(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag != TAG_PTR) pat_panic_msg("TypeError: expected a ptr");
    return ((PtrData *)o->u.pt)->p;
}

/* the pointer was passed to an `own ptr` parameter: the callee owns it
 * now (the scope-end drop must not free it) */
void pat_ptr_release(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_PTR) ((PtrData *)o->u.pt)->owned = 0;
}

/* p.free() of a pointer held in a box (an `own ptr`'s): the memory given
 * back once, the box null and owning nothing — every holder of the box
 * sees null, and its drop frees nothing more */
void pat_ptr_free(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag != TAG_PTR) pat_panic_msg("TypeError: expected a ptr");
    PtrData *pd = (PtrData *)o->u.pt;
    void *p = pd->p;
    pd->p = NULL;
    pd->owned = 0;
    free(p);
}

/* p.resize(n) of w-byte elements: the values moved to room for n (at
 * least one), with C's realloc; the room's bytes overflowing, or no
 * memory, panics */
void *pat_ptr_realloc(void *p, int64_t n, int64_t w) {
    int64_t bytes;
    if (n < 1) n = 1;
    if (__builtin_mul_overflow(n, w, &bytes) || (uint64_t)bytes > (uint64_t)(SIZE_MAX >> 1)) pat_panic_msg("RuntimeError: out of memory");
    void *q = realloc(p, (size_t)bytes);
    if (!q) pat_panic_msg("RuntimeError: out of memory");
    return q;
}

/* p.resize(n) of a pointer held in a box: the box follows the values to
 * their new room and keeps its ownership (an `own ptr` frees the new
 * room on drop, once) */
void *pat_ptr_resize(void *v, int64_t n, int64_t w) {
    Obj *o = (Obj *)v;
    if (o->tag != TAG_PTR) pat_panic_msg("TypeError: expected a ptr");
    PtrData *pd = (PtrData *)o->u.pt;
    pd->p = pat_ptr_realloc(pd->p, n, w);
    return pd->p;
}

/* a pat str as a C string (NUL-terminated; valid while the str lives) */
const char *pat_str_cstr(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag != TAG_STR) pat_panic_msg("TypeError: expected a str");
    return o->u.s;
}

/* a C string as a pat str (copied; NULL is the empty string) */
void *pat_str_from_cstr(const char *s) { return pat_box_str(s ? s : ""); }

double pat_unbox_float(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_FLOAT || IS_NUM_FLOAT_TAG(o->tag)) return o->u.f;
    if (o->tag == TAG_INT) return (double)o->u.i;
    pat_panic_msg("TypeError: expected a float");
    return 0.0;
}

/* ----- raw scalar helpers (the backends' unboxed `int`, `float`,
 * `bool`, `char`: a value whose static type is scalar lives in a
 * register; these are the operations whose semantics need a check or
 * a conversion, and the boxed-to-raw bridges) ----- */

int64_t pat_unbox_char(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_CHAR) return o->u.i;
    pat_panic_msg("TypeError: expected a char");
    return 0;
}

/* len(v) as a raw int64_t */
int64_t pat_len_raw(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_RANGE) return range_len_exact((RangeData *)o->u.rg);
    void *b = pat_len(v);
    int64_t n = ((Obj *)b)->u.i;
    pat_release(b);
    return n;
}

/* v[i] with a raw int index (lists, tuples, strings; anything else
 * goes through the boxed path) */
void *pat_index_get_i(void *v, int64_t i) {
    void *d = v;
    Obj *o = (Obj *)d;
    if (o->tag == TAG_LIST || o->tag == TAG_TUPLE) return pat_list_get(d, i);
    if (o->tag == TAG_STR) return str_box_char(o, i);
    if (o->tag == TAG_SIMD) {
        SimdData *sd = (SimdData *)o->u.l;
        if (i < 0) i += sd->n;
        if (i < 0 || i >= sd->n) pat_panic_msg("IndexError: simd lane out of bounds");
        return lane_box(sd->lane_tag, sd->bits[i]);
    }
    if (o->tag == TAG_RANGE) return pat_box_int(range_at((RangeData *)o->u.rg, i));
    void *k = pat_box_int(i);
    void *r = pat_index_get(v, k);
    pat_release(k);
    return r;
}

void pat_index_set_i(void *v, int64_t i, void *value) {
    void *k = pat_box_int(i);
    pat_index_set(v, k, value);
    pat_release(k);
}

int64_t pat_div_int(int64_t a, int64_t b) {
    if (b == 0) pat_panic_msg("RuntimeError: division by zero");
    if (b == -1 && a == INT64_MIN) pat_int_overflow();
    return a / b;
}

/* a // b on int64: the quotient rounded toward negative infinity */
static int64_t floordiv_i64(int64_t a, int64_t b) {
    if (b == 0) pat_panic_msg("RuntimeError: division by zero");
    if (b == -1) {
        if (a == INT64_MIN) pat_int_overflow();
        return -a;
    }
    int64_t q = a / b, r = a % b;
    return (r != 0 && ((r ^ b) < 0)) ? q - 1 : q;
}

/* the remainder of // (its body: internal.h) */
int64_t pat_mod_int(int64_t a, int64_t b);

/* a % b on floats: the remainder with the divisor's sign (Python's) */
double pat_mod_float(double a, double b) {
    double m = fmod(a, b);
    if (m != 0.0) {
        if ((b < 0.0) != (m < 0.0)) m += b;
    } else {
        m = copysign(0.0, b);
    }
    return m;
}

/* a // b on floats: Python's floor division, consistent with
 * pat_mod_float; a zero divisor gives a / b */
double pat_floordiv_float(double a, double b) {
    if (b == 0.0) return a / b;
    double m = fmod(a, b);
    double div = (a - m) / b;
    if (m != 0.0 && ((b < 0.0) != (m < 0.0))) div -= 1.0;
    if (div != 0.0) {
        double f = floor(div);
        return (div - f > 0.5) ? f + 1.0 : f;
    }
    return copysign(0.0, a / b);
}

/* a ** b of ints: checked (the interpreter's checked_pow) */
int64_t pat_pow_int(int64_t a, int64_t b) {
    if (b < 0) pat_panic_msg("TypeError: negative exponent");
    /* the exponent whole (2 ** 2**32 is no 2 ** 0); |a| <= 1: no
       overflow possible; any other base overflows within 63 steps */
    if (a == 0) return b == 0 ? 1 : 0;
    if (a == 1) return 1;
    if (a == -1) return b % 2 == 0 ? 1 : -1;
    int64_t r = 1;
    for (int64_t i = 0; i < b; i++) {
        if (__builtin_mul_overflow(r, a, &r)) pat_panic_msg("RuntimeError: integer overflow");
    }
    return r;
}

/* float `**`: correctly rounded (runtime/c/math.c, pat_powd) */
double pat_pow_float(double a, double b) { return pat_powd(a, b); }

int64_t pat_shl_int(int64_t a, int64_t b) {
    if (b < 0 || b >= 64) pat_panic_msg("RuntimeError: shift overflow");
    return (int64_t)((uint64_t)a << b);
}

int64_t pat_shr_int(int64_t a, int64_t b) {
    if (b < 0 || b >= 64) pat_panic_msg("RuntimeError: shift overflow");
    return a >> b;
}

/* int(f): the C cast */
/* int(f): truncated toward zero; a value outside int's range, or a NaN,
 * panics (2^63 itself is outside, the largest double below it inside) */
int64_t pat_float_to_int(double f) {
    double t = trunc(f);
    if (!(t >= -9223372036854775808.0 && t < 9223372036854775808.0)) pat_int_overflow();
    return (int64_t)t;
}

/* int(v) / float(v) / char(v) of a boxed value, raw */
int64_t pat_int_raw(void *v) {
    void *b = pat_int(v);
    int64_t n = ((Obj *)b)->u.i;
    pat_release(b);
    return n;
}

double pat_float_raw(void *v) {
    void *b = pat_float(v);
    double f = ((Obj *)b)->u.f;
    pat_release(b);
    return f;
}

int64_t pat_char_raw(void *v) {
    void *b = pat_char(v);
    int64_t c = ((Obj *)b)->u.i;
    pat_release(b);
    return c;
}

/* char(i) of a raw int: the code point, validated */
int64_t pat_char_of_int(int64_t i) {
    void *b = pat_box_int(i);
    int64_t c = pat_char_raw(b);
    pat_release(b);
    return c;
}

/* `for i in range(lo, hi, step)` lowered to a counted loop: the step
 * check range() would make */
void pat_range_check_step(int64_t step) {
    if (step == 0) pat_panic_msg("TypeError: range() arg 3 must not be zero");
}

/* ----- type values ----- */

/* `int`, `str`, a class/enum name as a value: a type descriptor */
void *pat_type_named(const char *name) {
    Obj *o = box(TAG_TYPE);
    o->u.s = strdup(name);
    if (!o->u.s) pat_panic_msg("out of memory");
    return o;
}

/* type(x): the runtime type descriptor (comparable with `==` against
 * type names, like the interpreter: `type(42) == int`) */
void *pat_type_of(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_NONE) return pat_type_named("None");
    return pat_type_named(pat_type_name(v));
}

/* ----- tuples ----- */

void *pat_tuple_new(Slot *items, int64_t n) {
    Obj *o = (Obj *)pat_list_new();
    for (int64_t i = 0; i < n; i++) list_take(o, items[i].p);
    retag(o, TAG_TUPLE);
    return o;
}

/* dispatch a binary operator on the LEFT operand's class (like the
 * interpreter: `a + b` looks up Add for type(a)). Panics with
 * "TypeError: no operator `sym` for <ta> and <tb>" if there is no impl. */
static void *pat_trait_binop(void *a, void *b, const char *trait_name, const char *symbol) {
    Obj *x = (Obj *)a;
    const char *tn = dispatch_type_name(x);
    if (tn) {
        PatOperatorFn fn = operator_lookup(tn, trait_name, symbol);
        if (fn) return p_of(fn(w_of(a), w_of(b)));
    }
    Text text;
    Out *f = text_open(&text);
    out_fmt(f, "TypeError: no operator `%s` for %s and %s", symbol, pat_type_name(a), pat_type_name(b));
    pat_panic_msg(f->p);
    return NULL;
}

/* `panic(msg)`: like the runtime's own panics (in a task, the task's
 * panic: the locks it holds are poisoned) */
void pat_panic_obj(void *msg) {
    Obj *m = (Obj *)msg;
    pat_panic_msg(m->tag == TAG_STR ? m->u.s : "<value>");
}

#ifdef __wasi__
/* The 128-bit multiply LLVM calls for a checked 64-bit multiply on
 * wasm32 (compiler-rt's __multi3, which the WASI sysroot does not
 * ship): the low 128 bits of a * b, from 32-bit partial products. */
typedef union {
    __int128 all;
    struct { uint64_t low; int64_t high; } s;
} TwoWords;

static __int128 mul_64x64(uint64_t a, uint64_t b) {
    const uint64_t lo = 0xffffffffu;
    uint64_t t = (a & lo) * (b & lo);
    TwoWords r;
    r.s.low = t & lo;
    t >>= 32;
    t += (a >> 32) * (b & lo);
    r.s.low += (t & lo) << 32;
    r.s.high = (int64_t)(t >> 32);
    t = r.s.low >> 32;
    r.s.low &= lo;
    t += (b >> 32) * (a & lo);
    r.s.low += (t & lo) << 32;
    r.s.high += (int64_t)(t >> 32);
    r.s.high += (int64_t)((a >> 32) * (b >> 32));
    return r.all;
}

__int128 __multi3(__int128 a, __int128 b) {
    TwoWords x, y, r;
    x.all = a;
    y.all = b;
    r.all = mul_64x64(x.s.low, y.s.low);
    r.s.high += (int64_t)((uint64_t)x.s.high * y.s.low + (uint64_t)x.s.low * (uint64_t)y.s.high);
    return r.all;
}

/* compiler-rt's __muloti4 (a checked 64-bit multiply lowers to it on
 * wasm32): a * b, *overflow set when it does not fit in 128 bits */
__int128 __muloti4(__int128 a, __int128 b, int *overflow) {
    typedef unsigned __int128 u128;
    int neg = (a < 0) != (b < 0);
    u128 ua = a < 0 ? (u128)0 - (u128)a : (u128)a;
    u128 ub = b < 0 ? (u128)0 - (u128)b : (u128)b;
    uint64_t ah = (uint64_t)(ua >> 64), al = (uint64_t)ua, bh = (uint64_t)(ub >> 64), bl = (uint64_t)ub;
    int of = 0;
    u128 m = 0;
    if (ah && bh) {
        of = 1;
    } else {
        /* one factor fits in 64 bits: (h * 2^64 + l) * s */
        uint64_t h, l, s;
        if (ah) h = ah, l = al, s = bl;
        else if (bh) h = bh, l = bl, s = al;
        else h = 0, l = al, s = bl;
        u128 cross = (u128)mul_64x64(h, s);
        if ((uint64_t)(cross >> 64)) of = 1;
        u128 low = (u128)mul_64x64(l, s);
        m = low + (cross << 64);
        if (m < low) of = 1;
    }
    u128 limit = neg ? (u128)1 << 127 : ((u128)1 << 127) - 1;
    if (m > limit) of = 1;
    *overflow = of;
    return neg ? (__int128)((u128)0 - m) : (__int128)m;
}

/* compiler-rt's 128-bit shifts by a count known at run time, which
 * CORE-MATH's log (runtime/vendor/core-math, dint.h) lowers to on
 * wasm32, on 64-bit halves */
__int128 __ashlti3(__int128 a, int n) {
    TwoWords x, r;
    x.all = a;
    if (n == 0) return a;
    if (n & 64) {
        r.s.low = 0;
        r.s.high = (int64_t)(x.s.low << (n & 63));
    } else {
        r.s.low = x.s.low << n;
        r.s.high = (int64_t)(((uint64_t)x.s.high << n) | (x.s.low >> (64 - n)));
    }
    return r.all;
}

unsigned __int128 __lshrti3(unsigned __int128 a, int n) {
    TwoWords x, r;
    x.all = (__int128)a;
    if (n == 0) return a;
    if (n & 64) {
        r.s.high = 0;
        r.s.low = (uint64_t)x.s.high >> (n & 63);
    } else {
        r.s.high = (int64_t)((uint64_t)x.s.high >> n);
        r.s.low = (x.s.low >> n) | ((uint64_t)x.s.high << (64 - n));
    }
    return (unsigned __int128)r.all;
}
#endif

/* ----- fixed-width numerics (src/num.rs holds the same rules) -----
 * Integer kinds check like `int`: + - * ** panic on overflow, / and %
 * truncate, the shifts drop the bits shifted out and panic on a count
 * outside the width. Float kinds compute in double and round once to
 * the kind (to nearest, ties to even): correctly rounded for + - * /. */

const char *num_name(int64_t tag) {
    static const char *names[] = { "int8", "int16", "int32", "uint8", "uint16", "uint32", "uint64", "float16", "bfloat16", "float32" };
    return names[tag - TAG_I8];
}

static int num_bits(int64_t tag) {
    switch (tag) {
        case TAG_I8: case TAG_U8: return 8;
        case TAG_I16: case TAG_U16: case TAG_F16: case TAG_BF16: return 16;
        case TAG_I32: case TAG_U32: case TAG_F32: return 32;
        default: return 64;
    }
}

static int num_signed(int64_t tag) { return tag <= TAG_I32 || IS_NUM_FLOAT_TAG(tag); }

/* the bounds of an integer kind other than uint64 */
static void num_bounds(int64_t tag, int64_t *lo, int64_t *hi) {
    int b = num_bits(tag);
    if (num_signed(tag)) {
        *lo = -((int64_t)1 << (b - 1));
        *hi = ((int64_t)1 << (b - 1)) - 1;
    } else {
        *lo = 0;
        *hi = ((int64_t)1 << b) - 1;
    }
}

/* the carried bits of the low bits of v (wrapping) */
static int64_t num_wrap(int64_t tag, uint64_t v) {
    int b = num_bits(tag);
    if (b == 64) return (int64_t)v;
    uint64_t m = v & (((uint64_t)1 << b) - 1);
    if (num_signed(tag) && (m >> (b - 1)) & 1) return (int64_t)(m | ~(((uint64_t)1 << b) - 1));
    return (int64_t)m;
}

/* a value of an integer kind other than uint64 from an int64: checked */
static int64_t num_fit(int64_t tag, int64_t v) {
    int64_t lo, hi;
    num_bounds(tag, &lo, &hi);
    if (v < lo || v > hi) pat_int_overflow();
    return v;
}

/* round to a binary format with m fraction bits, minimum normal
 * exponent emin and largest finite value max */
static double round_to(double x, int m, int emin, double max) {
    if (!isfinite(x) || x == 0) return x;
    double a = fabs(x);
    int e;
    frexp(a, &e);
    e -= 1; /* a = f * 2^e, f in [1, 2) */
    if (e < emin) e = emin;
    double ulp = ldexp(1.0, e - m);
    double r = nearbyint(a / ulp) * ulp; /* the default mode: ties to even */
    if (r > max) r = INFINITY;
    return x < 0 ? -r : r;
}

static double num_round(int64_t tag, double x) {
    switch (tag) {
        case TAG_F32: return (double)(float)x;
        case TAG_F16: return round_to(x, 10, -14, 65504.0);
        case TAG_BF16: return round_to(x, 7, -126, ldexp(2.0 - ldexp(1.0, -7), 127));
        default: return x;
    }
}

/* a double rounded to a float kind (the compiled code's float16 and
 * bfloat16 arithmetic and conversions) */
double pat_num_round(int64_t tag, double x) { return num_round(tag, x); }

/* an integer (an int, or a uint64 as its bits) rounded once to a float
 * kind, from its exact value: through a double a value beyond 2^53 rounds
 * twice (src/num.rs, Num::round_int) */
static double num_round_int(int64_t tag, int64_t v, int is_u64) {
    uint64_t a = is_u64 || v >= 0 ? (uint64_t)v : 0 - (uint64_t)v;
    int neg = !is_u64 && v < 0;
    double d;
    if (tag == TAG_F32) {
        d = (double)(float)a;
    } else if (tag == TAG_BF16 && a >= ((uint64_t)1 << 53)) {
        int shift = 64 - __builtin_clzll(a) - 8; /* bfloat16 keeps 8 significant bits */
        uint64_t q = a >> shift, rem = a & (((uint64_t)1 << shift) - 1), half = (uint64_t)1 << (shift - 1);
        if (rem > half || (rem == half && (q & 1))) q++;
        d = ldexp((double)q, shift);
    } else {
        d = (double)a;
    }
    if (tag != TAG_F32) d = num_round(tag, d);
    return neg ? -d : d;
}

double pat_num_round_int(int64_t tag, int64_t v, int64_t is_u64) { return num_round_int(tag, v, (int)is_u64); }

/* a box of a kind from its carried bits (a float kind's: the double's) */
void *pat_box_num(int64_t tag, int64_t bits) {
    Obj *o = box((uint64_t)tag);
    if (IS_NUM_FLOAT_TAG(tag)) memcpy(&o->u.f, &bits, sizeof bits);
    else o->u.i = bits;
    return o;
}

static void *box_num_float(int64_t tag, double f) {
    Obj *o = box((uint64_t)tag);
    o->u.f = f;
    return o;
}

static void *box_num_int(int64_t tag, int64_t v) {
    Obj *o = box((uint64_t)tag);
    o->u.i = v;
    return o;
}

/* `x.to_bits()` of a boxed float (float16 and bfloat16 stay boxed in the
 * compiled code): its encoding, zero-extended */
int64_t pat_float_to_bits(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_FLOAT) { int64_t b; memcpy(&b, &o->u.f, sizeof b); return b; }
    return (int64_t)float_kind_to_bits((int64_t)o->tag, o->u.f);
}

/* `float16_from_bits(u)`, `bfloat16_from_bits(u)`: a box of the kind */
void *pat_float_from_bits(int64_t tag, int64_t u) {
    return box_num_float(tag, float_kind_from_bits(tag, (uint64_t)u));
}

/* the shift count of a box (int or an integer kind) */
static int64_t shift_count(Obj *y) {
    if (y->tag == TAG_U64 && y->u.i < 0) return INT64_MAX;
    return y->u.i;
}

/* `a op b` for two boxes of one kind (a shift's count: any integer) */
static void *num_binop(Obj *x, Obj *y, char op) {
    int64_t tag = (int64_t)x->tag;
    if (op == '<' || op == '>') {
        if (!(y->tag == TAG_INT || IS_NUM_INT_TAG(y->tag)) || !IS_NUM_INT_TAG(tag)) pat_panic_msg("TypeError: bad shift operands");
        int64_t n = shift_count(y);
        if (n < 0 || n >= num_bits(tag)) pat_panic_msg("RuntimeError: shift overflow");
        if (op == '<') return box_num_int(tag, num_wrap(tag, (uint64_t)x->u.i << n));
        if (tag == TAG_U64 || !num_signed(tag)) return box_num_int(tag, (int64_t)((uint64_t)x->u.i >> n));
        return box_num_int(tag, x->u.i >> n);
    }
    if (y->tag != (uint64_t)tag) pat_panic_msg("TypeError: mixed numeric types");
    if (IS_NUM_FLOAT_TAG(tag)) {
        double a = x->u.f, b = y->u.f, r;
        switch (op) {
            case '+': r = a + b; break;
            case '-': r = a - b; break;
            case '*': r = a * b; break;
            case '/': r = a / b; break;
            case '%': r = pat_mod_float(a, b); break;
            case 'd': r = pat_floordiv_float(a, b); break;
            case 'p': r = tag == TAG_F32 ? (double)pat_powf32((float)a, (float)b) : pat_powd(a, b); break;
            default: pat_panic_msg("TypeError: bad operand for a float type"); r = 0;
        }
        return box_num_float(tag, num_round(tag, r));
    }
    int64_t a = x->u.i, b = y->u.i;
    if (op == '&') return box_num_int(tag, a & b);
    if (op == '|') return box_num_int(tag, a | b);
    if (op == '^') return box_num_int(tag, a ^ b);
    if ((op == '/' || op == '%' || op == 'd') && b == 0) pat_panic_msg("RuntimeError: division by zero");
    if (tag == TAG_U64) {
        uint64_t ua = (uint64_t)a, ub = (uint64_t)b, r = 0;
        switch (op) {
            case '+': if (__builtin_add_overflow(ua, ub, &r)) pat_int_overflow(); break;
            case '-': if (__builtin_sub_overflow(ua, ub, &r)) pat_int_overflow(); break;
            case '*': if (__builtin_mul_overflow(ua, ub, &r)) pat_int_overflow(); break;
            case '/': case 'd': r = ua / ub; break;
            case '%': r = ua % ub; break;
            case 'p':
                /* 0 and 1 stay put; any other base overflows within 64 steps */
                r = ua == 0 ? ub == 0 : 1;
                if (ua > 1)
                    for (uint64_t i = 0; i < ub; i++)
                        if (__builtin_mul_overflow(r, ua, &r)) pat_int_overflow();
                break;
        }
        return box_num_int(tag, (int64_t)r);
    }
    /* the narrower kinds: exact in int64, then checked against the kind */
    int64_t r = 0;
    switch (op) {
        case '+': r = a + b; break;
        case '-': r = a - b; break;
        case '*': r = a * b; break;
        case '/': r = a / b; break;
        /* floored (exact in int64: the narrower kinds have no INT64_MIN);
         * the same as truncated on an unsigned kind */
        case 'd': r = a / b; if (a % b != 0 && ((a % b) ^ b) < 0) r -= 1; break;
        case '%': r = a % b; if (r != 0 && (r ^ b) < 0) r += b; break;
        case 'p':
            if (b < 0) pat_panic_msg("TypeError: negative exponent");
            r = 1;
            for (int64_t i = 0; i < b; i++) {
                if (__builtin_mul_overflow(r, a, &r)) pat_int_overflow();
                num_fit(tag, r);
                if (r == 0 || r == 1) break;
            }
            if (a == -1) r = (b % 2) ? -1 : 1;
            if (b == 0) r = 1;
            break;
    }
    return box_num_int(tag, num_fit(tag, r));
}

/* `x.wrapping_add(y)` and the like, on `int` and the integer kinds */
static void *wrapping_op(Obj *x, Obj *y, char op) {
    uint64_t a = (uint64_t)x->u.i, b = y ? (uint64_t)y->u.i : 0, r;
    switch (op) {
        case '+': r = a + b; break;
        case '-': r = a - b; break;
        case '*': r = a * b; break;
        default: r = 0 - a; break; /* wrapping_neg */
    }
    if (x->tag == TAG_INT) return pat_box_int((int64_t)r);
    return box_num_int((int64_t)x->tag, num_wrap((int64_t)x->tag, r));
}

/* the value of a numeric box as an int64 (an integer kind's: checked)
 * or a double; *is_float tells which */
static int64_t num_value(Obj *o, double *f, int *is_float) {
    *is_float = 0;
    switch (o->tag) {
        case TAG_INT: return o->u.i;
        case TAG_BOOL: return o->u.b ? 1 : 0;
        case TAG_FLOAT: *is_float = 1; *f = o->u.f; return 0;
        default:
            if (IS_NUM_FLOAT_TAG(o->tag)) { *is_float = 1; *f = o->u.f; return 0; }
            if (IS_NUM_INT_TAG(o->tag)) return o->u.i;
            pat_panic_msg("TypeError: not a number");
    }
    return 0;
}

/* `uint8(x)`, `float32(x)`, ...: checked (a value outside an integer
 * kind, or a NaN, panics); a float truncates toward zero */
void *pat_num_convert(int64_t tag, void *v) {
    Obj *o = (Obj *)v;
    double f = 0;
    int is_float;
    int64_t i = num_value(o, &f, &is_float);
    int from_u64 = o->tag == TAG_U64;
    if (IS_NUM_FLOAT_TAG(tag)) {
        if (!is_float) return box_num_float(tag, num_round_int(tag, i, from_u64));
        return box_num_float(tag, num_round(tag, f));
    }
    if (is_float) {
        double t = trunc(f);
        if (!(t >= -9.3e18 && t <= 1.85e19)) pat_int_overflow();
        if (tag == TAG_U64) {
            if (t < 0 || t >= 18446744073709551616.0) pat_int_overflow();
            return box_num_int(tag, (int64_t)(uint64_t)t);
        }
        if (t < -9223372036854775808.0 || t >= 9223372036854775808.0) pat_int_overflow();
        return box_num_int(tag, num_fit(tag, (int64_t)t));
    }
    if (tag == TAG_U64) {
        if (!from_u64 && i < 0) pat_int_overflow();
        return box_num_int(tag, i);
    }
    if (from_u64 && i < 0) pat_int_overflow(); /* above INT64_MAX */
    return box_num_int(tag, num_fit(tag, i));
}

/* `int(x)` / `float(x)` of a fixed-width box */
static void *num_to_int(Obj *o) {
    if (IS_NUM_FLOAT_TAG(o->tag)) {
        double t = trunc(o->u.f);
        if (!(t >= -9223372036854775808.0 && t < 9223372036854775808.0)) pat_int_overflow();
        return pat_box_int((int64_t)t);
    }
    if (o->tag == TAG_U64 && o->u.i < 0) pat_int_overflow();
    return pat_box_int(o->u.i);
}

static double num_to_double(Obj *o) {
    if (IS_NUM_FLOAT_TAG(o->tag)) return o->u.f;
    if (o->tag == TAG_U64) return (double)(uint64_t)o->u.i;
    return (double)o->u.i;
}

/* print a fixed-width value: an integer in decimal, a float as
 * pat_fmt_float writes it */
static void num_display(Obj *x, Out *f) {
    int64_t tag = (int64_t)x->tag;
    if (tag == TAG_U64) { out_uint(f, (uint64_t)x->u.i); return; }
    if (IS_NUM_INT_TAG(tag)) { out_int(f, x->u.i); return; }
    char buf[400];
    out_put(f, buf, (size_t)pat_fmt_float(x->u.f, tag, buf));
}

/* ----- simd[T, N] -----
 * N lanes of one number type, in the box's allocation: the lanes' box
 * tag and their carried bits (an int's value, a float's double bits).
 * Integer + - * wrap, as vector hardware does; the other operators are
 * the scalars', lane by lane. The LLVM backend keeps a simd of known
 * type in a vector register: this is the boxed form (dynamic contexts,
 * the other backends). */

void *pat_add(void *a, void *b);
void *pat_sub(void *a, void *b);
void *pat_mul(void *a, void *b);
void *pat_div(void *a, void *b);
void *pat_mod(void *a, void *b);
void *pat_floordiv(void *a, void *b);
void *pat_bitand(void *a, void *b);
void *pat_bitor(void *a, void *b);
void *pat_bitxor(void *a, void *b);
void *pat_shl(void *a, void *b);
void *pat_shr(void *a, void *b);
void *pat_lt(void *a, void *b);

static void *simd_alloc(int64_t lane_tag, int64_t n) {
    Obj *o = (Obj *)box_sized(TAG_SIMD, sizeof(Obj) + sizeof(SimdData) + (size_t)n * sizeof(int64_t));
    SimdData *sd = (SimdData *)(o + 1);
    sd->lane_tag = lane_tag;
    sd->n = n;
    o->u.l = sd;
    return o;
}

/* a lane's bits from a scalar box, and back */
static int64_t lane_bits(Obj *o) {
    if (o->tag == TAG_FLOAT || IS_NUM_FLOAT_TAG(o->tag)) {
        int64_t b;
        memcpy(&b, &o->u.f, sizeof b);
        return b;
    }
    return o->u.i;
}

void *lane_box(int64_t tag, int64_t bits) {
    if (tag == TAG_INT) return pat_box_int(bits);
    if (tag == TAG_FLOAT) {
        double d;
        memcpy(&d, &bits, sizeof d);
        return pat_box_float(d);
    }
    return pat_box_num(tag, bits);
}

/* simd(x) / simd(xs) with its lane count: x in every lane, or the lanes
 * of a list of n numbers */
void *pat_simd_new(void *x, int64_t n) {
    Obj *o = (Obj *)x;
    if (o->tag == TAG_LIST || o->tag == TAG_TUPLE) {
        ListData *ld = (ListData *)o->u.l;
        if (ld->len != n) {
            char msg[128];
            out_into(msg, sizeof msg, "RuntimeError: a simd of %lld lanes from a list of %lld", (long long)n, (long long)ld->len);
            pat_panic_msg(msg);
        }
        int fresh;
        Obj *first = (Obj *)list_item_box(ld, 0, &fresh);
        int64_t tag = (int64_t)first->tag;
        if (fresh) pat_release(first);
        Obj *v = (Obj *)simd_alloc(tag, n);
        SimdData *sd = (SimdData *)v->u.l;
        for (int64_t i = 0; i < n; i++) {
            Obj *e = (Obj *)list_item_box(ld, i, &fresh);
            sd->bits[i] = lane_bits(e);
            if (fresh) pat_release(e);
        }
        return v;
    }
    Obj *v = (Obj *)simd_alloc((int64_t)o->tag, n);
    SimdData *sd = (SimdData *)v->u.l;
    int64_t b = lane_bits(o);
    for (int64_t i = 0; i < n; i++) sd->bits[i] = b;
    return v;
}

/* the LLVM backend's vector registers: a simd box's lane bits (borrowed),
 * and a box of n lanes' bits */
void *pat_simd_alloc(int64_t lane_tag, int64_t n) { return simd_alloc(lane_tag, n); }

int64_t *pat_simd_bits(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag != TAG_SIMD) pat_panic_msg("TypeError: expected a simd");
    return ((SimdData *)o->u.l)->bits;
}

void *pat_simd_from_bits(int64_t lane_tag, int64_t n, const int64_t *bits) {
    Obj *v = (Obj *)simd_alloc(lane_tag, n);
    memcpy(((SimdData *)v->u.l)->bits, bits, (size_t)n * sizeof(int64_t));
    return v;
}

static int lane_is_int(int64_t tag) { return tag == TAG_INT || IS_NUM_INT_TAG(tag); }

/* the low bits of a wrapped integer lane */
static int64_t lane_wrap(int64_t tag, uint64_t v) { return tag == TAG_INT ? (int64_t)v : num_wrap(tag, v); }

/* `a op b` lane by lane; one side may be a scalar (in every lane) */
void *simd_binop(Obj *x, Obj *y, char op) {
    SimdData *s = (SimdData *)(x->tag == TAG_SIMD ? x : y)->u.l;
    int64_t tag = s->lane_tag, n = s->n;
    Obj *v = (Obj *)simd_alloc(tag, n);
    SimdData *out = (SimdData *)v->u.l;
    for (int64_t i = 0; i < n; i++) {
        int64_t a = x->tag == TAG_SIMD ? ((SimdData *)x->u.l)->bits[i] : lane_bits(x);
        int64_t b = y->tag == TAG_SIMD ? ((SimdData *)y->u.l)->bits[i] : lane_bits(y);
        if (lane_is_int(tag) && (op == '+' || op == '-' || op == '*')) {
            uint64_t ua = (uint64_t)a, ub = (uint64_t)b;
            out->bits[i] = lane_wrap(tag, op == '+' ? ua + ub : op == '-' ? ua - ub : ua * ub);
            continue;
        }
        void *la = lane_box(tag, a), *lb = lane_box(tag, b), *r;
        switch (op) {
            case '+': r = pat_add(la, lb); break;
            case '-': r = pat_sub(la, lb); break;
            case '*': r = pat_mul(la, lb); break;
            case '/': r = pat_div(la, lb); break;
            case '%': r = pat_mod(la, lb); break;
            case 'd': r = pat_floordiv(la, lb); break;
            case '&': r = pat_bitand(la, lb); break;
            case '|': r = pat_bitor(la, lb); break;
            case '^': r = pat_bitxor(la, lb); break;
            case '<': r = pat_shl(la, lb); break;
            default: r = pat_shr(la, lb); break;
        }
        out->bits[i] = lane_bits((Obj *)r);
        pat_release(la);
        pat_release(lb);
        pat_release(r);
    }
    return v;
}

void *simd_neg(Obj *x) {
    SimdData *s = (SimdData *)x->u.l;
    Obj *v = (Obj *)simd_alloc(s->lane_tag, s->n);
    SimdData *out = (SimdData *)v->u.l;
    for (int64_t i = 0; i < s->n; i++) {
        if (lane_is_int(s->lane_tag)) {
            out->bits[i] = lane_wrap(s->lane_tag, 0 - (uint64_t)s->bits[i]);
        } else {
            double d;
            memcpy(&d, &s->bits[i], sizeof d);
            d = -d;
            memcpy(&out->bits[i], &d, sizeof d);
        }
    }
    return v;
}

/* v.sum() / v.min() / v.max() (an integer sum wraps) */
void *simd_reduce(Obj *x, char op) {
    SimdData *s = (SimdData *)x->u.l;
    void *acc = lane_box(s->lane_tag, s->bits[0]);
    for (int64_t i = 1; i < s->n; i++) {
        void *e = lane_box(s->lane_tag, s->bits[i]);
        void *next;
        if (op == '+') {
            if (lane_is_int(s->lane_tag)) {
                next = lane_box(s->lane_tag, lane_wrap(s->lane_tag, (uint64_t)lane_bits((Obj *)acc) + (uint64_t)s->bits[i]));
            } else {
                next = pat_add(acc, e);
            }
        } else {
            void *lt = pat_lt(e, acc);
            int take = ((Obj *)lt)->u.b == (op == 'm');
            pat_release(lt);
            next = pat_retain(take ? e : acc);
        }
        pat_release(acc);
        pat_release(e);
        acc = next;
    }
    return acc;
}

/* a lane's carried bits as a double (a float lane's bits hold one) */
static double lane_double(int64_t bits) {
    double d;
    memcpy(&d, &bits, sizeof d);
    return d;
}

/* a.maximum(b) / a.minimum(b): lane by lane, `x if x > y else y` (an
 * unordered float pair gives y's lane) */
void *simd_extreme(Obj *x, Obj *y, int max) {
    SimdData *a = (SimdData *)x->u.l, *b = (SimdData *)y->u.l;
    int64_t tag = a->lane_tag;
    Obj *v = (Obj *)simd_alloc(tag, a->n);
    SimdData *out = (SimdData *)v->u.l;
    for (int64_t i = 0; i < a->n; i++) {
        int64_t p = a->bits[i], q = b->bits[i];
        int gt;
        if (tag == TAG_U64) gt = max ? (uint64_t)p > (uint64_t)q : (uint64_t)p < (uint64_t)q;
        else if (lane_is_int(tag)) gt = max ? p > q : p < q;
        else gt = max ? lane_double(p) > lane_double(q) : lane_double(p) < lane_double(q);
        out->bits[i] = gt ? p : q;
    }
    return v;
}

/* a.saturating_add(b) / a.saturating_sub(b): the exact result clamped
 * to the lane type's range */
static void *simd_saturating(Obj *x, Obj *y, char op) {
    SimdData *a = (SimdData *)x->u.l, *b = (SimdData *)y->u.l;
    int64_t tag = a->lane_tag;
    Obj *v = (Obj *)simd_alloc(tag, a->n);
    SimdData *out = (SimdData *)v->u.l;
    for (int64_t i = 0; i < a->n; i++) {
        int64_t p = a->bits[i], q = b->bits[i], r;
        if (tag == TAG_U64) {
            uint64_t ur;
            if (op == '+') ur = __builtin_add_overflow((uint64_t)p, (uint64_t)q, &ur) ? UINT64_MAX : ur;
            else ur = (uint64_t)p < (uint64_t)q ? 0 : (uint64_t)p - (uint64_t)q;
            r = (int64_t)ur;
        } else if (tag == TAG_INT) {
            int ovf = op == '+' ? __builtin_add_overflow(p, q, &r) : __builtin_sub_overflow(p, q, &r);
            if (ovf) r = (op == '+') == (q > 0) ? INT64_MAX : INT64_MIN;
        } else {
            int64_t lo, hi;
            num_bounds(tag, &lo, &hi);
            r = op == '+' ? p + q : p - q;
            if (r < lo) r = lo;
            if (r > hi) r = hi;
        }
        out->bits[i] = r;
    }
    return v;
}

/* `x.rotate_left(n)` / `x.rotate_right(n)` of an int or an integer kind's
 * carried bits: n modulo the width (a negative n turns the other way) */
static int64_t rotate_bits(int64_t tag, int64_t x, int64_t n, int left) {
    int w = tag == TAG_INT ? 64 : num_bits(tag);
    uint64_t m = w == 64 ? ~(uint64_t)0 : (((uint64_t)1 << w) - 1), u = (uint64_t)x & m;
    unsigned k = (unsigned)((uint64_t)n & (uint64_t)(w - 1));
    if (!left) k = (unsigned)((w - (int)k) & (w - 1));
    uint64_t r = k ? ((u << k) | (u >> (w - (int)k))) & m : u;
    return tag == TAG_INT || tag == TAG_U64 ? (int64_t)r : num_wrap(tag, r);
}

/* `x.swap_bytes()` of an int or an integer kind's carried bits */
static int64_t swap_bits(int64_t tag, int64_t x) {
    if (tag == TAG_INT) return (int64_t)__builtin_bswap64((uint64_t)x);
    uint64_t r = __builtin_bswap64((uint64_t)x) >> (64 - num_bits(tag));
    return tag == TAG_U64 ? (int64_t)r : num_wrap(tag, (int64_t)r);
}

static void *simd_swap_bytes(Obj *x) {
    SimdData *a = (SimdData *)x->u.l;
    Obj *v = (Obj *)simd_alloc(a->lane_tag, a->n);
    SimdData *out = (SimdData *)v->u.l;
    for (int64_t i = 0; i < a->n; i++) out->bits[i] = swap_bits(a->lane_tag, a->bits[i]);
    return v;
}

/* every lane of a simd of integers rotated */
static void *simd_rotate(Obj *x, int64_t n, int left) {
    SimdData *a = (SimdData *)x->u.l;
    Obj *v = (Obj *)simd_alloc(a->lane_tag, a->n);
    SimdData *out = (SimdData *)v->u.l;
    for (int64_t i = 0; i < a->n; i++) out->bits[i] = rotate_bits(a->lane_tag, a->bits[i], n, left);
    return v;
}

/* v.shift_lanes(k): lane i takes lane i - k; zeros enter */
static void *simd_shift_lanes(Obj *x, int64_t k) {
    SimdData *a = (SimdData *)x->u.l;
    Obj *v = (Obj *)simd_alloc(a->lane_tag, a->n);
    SimdData *out = (SimdData *)v->u.l;
    for (int64_t i = 0; i < a->n; i++) {
        int64_t j = i - k;
        out->bits[i] = j >= 0 && j < a->n ? a->bits[j] : 0;
    }
    return v;
}

/* the bytes of one lane in memory (a ptr[simd[T, N]]'s packed lanes) */
static int lane_bytes(int64_t tag) {
    if (tag == TAG_INT || tag == TAG_FLOAT) return 8;
    return num_bits(tag) / 8;
}

/* p[i] of a ptr[simd[T, N]]: the n lanes packed at addr */
void *pat_simd_load(int64_t lane_tag, int64_t n, const void *addr) {
    Obj *v = (Obj *)simd_alloc(lane_tag, n);
    SimdData *sd = (SimdData *)v->u.l;
    const unsigned char *p = (const unsigned char *)addr;
    int w = lane_bytes(lane_tag);
    for (int64_t i = 0; i < n; i++) {
        uint64_t u = 0;
        memcpy(&u, p + i * w, (size_t)w);
        if (lane_tag == TAG_F32) {
            float f;
            memcpy(&f, p + i * w, sizeof f);
            double d = f;
            memcpy(&sd->bits[i], &d, sizeof d);
        } else if (lane_is_int(lane_tag)) {
            sd->bits[i] = lane_tag == TAG_INT ? (int64_t)u : num_wrap(lane_tag, u);
        } else {
            sd->bits[i] = (int64_t)u;
        }
    }
    return v;
}

/* p[i] = v of a ptr[simd[T, N]]: v's lanes packed at addr */
void pat_simd_store(void *x, void *addr) {
    SimdData *sd = (SimdData *)((Obj *)x)->u.l;
    unsigned char *p = (unsigned char *)addr;
    int w = lane_bytes(sd->lane_tag);
    for (int64_t i = 0; i < sd->n; i++) {
        if (sd->lane_tag == TAG_F32) {
            float f = (float)lane_double(sd->bits[i]);
            memcpy(p + i * w, &f, sizeof f);
        } else {
            uint64_t u = (uint64_t)sd->bits[i];
            memcpy(p + i * w, &u, (size_t)w);
        }
    }
}

void simd_display(Obj *x, Out *f) {
    SimdData *s = (SimdData *)x->u.l;
    out_str(f, "simd[");
    for (int64_t i = 0; i < s->n; i++) {
        if (i) out_str(f, ", ");
        void *e = lane_box(s->lane_tag, s->bits[i]);
        display_to_stream(e, f);
        pat_release(e);
    }
    out_str(f, "]");
}

/* ----- arithmetic ----- */

/* a checked int operation overflowed (spec/types.md: arithmetic
 * panics on overflow, in every build); the compiled code calls this
 * from its inline checks */
void pat_int_overflow(void) { pat_panic_msg("RuntimeError: integer overflow"); }

/* after a call of a `-> Never` function: only an extern "C" one that
 * breaks its declaration comes back (src/mir.rs RETURNED) */
void pat_never_returned(void) { pat_panic_msg("RuntimeError: a function declared `-> Never` returned"); }

static void *add_int_int(int64_t a, int64_t b) {
    int64_t r;
    if (__builtin_add_overflow(a, b, &r)) pat_int_overflow();
    return pat_box_int(r);
}
static void *add_float_float(double a, double b) { return pat_box_float(a + b); }

static void *str_concat(const char *a, const char *b) {
    size_t na = strlen(a), nb = strlen(b);
    char *s = (char *)malloc(na + nb + 1);
    if (!s) pat_panic_msg("out of memory");
    memcpy(s, a, na);
    memcpy(s + na, b, nb + 1);
    return box_str_take(s);
}

/* `s = s + t` and `s += t` of strings, s a local variable (the lowering
 * calls this for them, src/mir_lib.rs): when s's box has one holder,
 * that variable, and its text is a buffer of its own, t goes on the end
 * of the text in place, the buffer grown by half again when full, so a
 * string built by appends costs linear time (CPython's in-place
 * concatenation); the result is s, retained (the assignment releases
 * the old value). Otherwise (s shared, or its text inline: an inline
 * box's size is its text's) a new string, whose own buffer has room for
 * the next appends. */
void *pat_str_append(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    StrMeta *ma = str_meta(x), *mb = str_meta(y);
    int64_t n = ma->bytes + mb->bytes, cps = ma->cps + mb->cps;
    if (x != y && __atomic_load_n(&x->rc, __ATOMIC_RELAXED) == 1 && !str_inline(x)) {
        char *buf = x->u.s;
        size_t need = (size_t)n + 1;
        if (pat_usable_size(buf) < need) {
            buf = (char *)realloc(buf, need + need / 2);
            if (!buf) pat_panic_msg("out of memory");
            x->u.s = buf;
        }
        memcpy(buf + ma->bytes, y->u.s, (size_t)mb->bytes + 1);
        ma->bytes = n;
        ma->cps = cps;
        return pat_retain(x);
    }
    size_t cap = (size_t)n + 1;
    char *s = (char *)malloc(cap + cap / 2);
    if (!s) pat_panic_msg("out of memory");
    memcpy(s, x->u.s, (size_t)ma->bytes);
    memcpy(s + ma->bytes, y->u.s, (size_t)mb->bytes + 1);
    return box_str_n(s, n, cps);
}

void *pat_add(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_SIMD || y->tag == TAG_SIMD) return simd_binop(x, y, '+');
    if (IS_NUM_TAG(x->tag)) return num_binop(x, y, '+');
    if (x->tag == TAG_INT && y->tag == TAG_INT) return add_int_int(x->u.i, y->u.i);
    if (x->tag == TAG_FLOAT && y->tag == TAG_FLOAT) return add_float_float(x->u.f, y->u.f);
    if (x->tag == TAG_INT && y->tag == TAG_FLOAT) return add_float_float((double)x->u.i, y->u.f);
    if (x->tag == TAG_FLOAT && y->tag == TAG_INT) return add_float_float(x->u.f, (double)y->u.i);
    if (x->tag == TAG_STR && y->tag == TAG_STR) {
        /* both lengths are known: no scan of either */
        StrMeta *a = str_meta(x), *b = str_meta(y);
        char *s = (char *)malloc((size_t)(a->bytes + b->bytes) + 1);
        if (!s) pat_panic_msg("out of memory");
        memcpy(s, x->u.s, (size_t)a->bytes);
        memcpy(s + a->bytes, y->u.s, (size_t)b->bytes + 1);
        return box_str_n(s, a->bytes + b->bytes, a->cps + b->cps);
    }
    /* char + char -> str; char + str / str + char -> str */
    if (x->tag == TAG_CHAR && y->tag == TAG_CHAR) {
        char a[5], b[5];
        cp_to_utf8((uint32_t)x->u.i, a);
        cp_to_utf8((uint32_t)y->u.i, b);
        return str_concat(a, b);
    }
    if (x->tag == TAG_CHAR && y->tag == TAG_STR) {
        char a[5];
        cp_to_utf8((uint32_t)x->u.i, a);
        return str_concat(a, y->u.s);
    }
    if (x->tag == TAG_STR && y->tag == TAG_CHAR) {
        char b[5];
        cp_to_utf8((uint32_t)y->u.i, b);
        return str_concat(x->u.s, b);
    }
    /* class instances: trait dispatch (Add) */
    return pat_trait_binop(a, b, "Add", "+");
}

void *pat_sub(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_SIMD || y->tag == TAG_SIMD) return simd_binop(x, y, '-');
    if (IS_NUM_TAG(x->tag)) return num_binop(x, y, '-');
    if (x->tag == TAG_INT && y->tag == TAG_INT) {
        int64_t r;
        if (__builtin_sub_overflow(x->u.i, y->u.i, &r)) pat_int_overflow();
        return pat_box_int(r);
    }
    if (x->tag == TAG_FLOAT && y->tag == TAG_FLOAT) return pat_box_float(x->u.f - y->u.f);
    if (x->tag == TAG_INT && y->tag == TAG_FLOAT) return pat_box_float((double)x->u.i - y->u.f);
    if (x->tag == TAG_FLOAT && y->tag == TAG_INT) return pat_box_float(x->u.f - (double)y->u.i);
    /* class instances: trait dispatch (Sub) */
    return pat_trait_binop(a, b, "Sub", "-");
}

void *pat_mul(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_SIMD || y->tag == TAG_SIMD) return simd_binop(x, y, '*');
    if (IS_NUM_TAG(x->tag)) return num_binop(x, y, '*');
    if (x->tag == TAG_INT && y->tag == TAG_INT) {
        int64_t r;
        if (__builtin_mul_overflow(x->u.i, y->u.i, &r)) pat_int_overflow();
        return pat_box_int(r);
    }
    if (x->tag == TAG_FLOAT && y->tag == TAG_FLOAT) return pat_box_float(x->u.f * y->u.f);
    if (x->tag == TAG_INT && y->tag == TAG_FLOAT) return pat_box_float((double)x->u.i * y->u.f);
    if (x->tag == TAG_FLOAT && y->tag == TAG_INT) return pat_box_float(x->u.f * (double)y->u.i);
    /* class instances: trait dispatch (Mul) */
    return pat_trait_binop(a, b, "Mul", "*");
}

void *pat_div(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_SIMD || y->tag == TAG_SIMD) return simd_binop(x, y, '/');
    if (IS_NUM_TAG(x->tag)) return num_binop(x, y, '/');
    if (x->tag == TAG_INT && y->tag == TAG_INT) {
        if (y->u.i == 0) pat_panic_msg("RuntimeError: division by zero");
        return pat_box_int(pat_div_int(x->u.i, y->u.i));
    }
    if (x->tag == TAG_FLOAT && y->tag == TAG_FLOAT) return pat_box_float(x->u.f / y->u.f);
    if (x->tag == TAG_INT && y->tag == TAG_FLOAT) return pat_box_float((double)x->u.i / y->u.f);
    if (x->tag == TAG_FLOAT && y->tag == TAG_INT) return pat_box_float(x->u.f / (double)y->u.i);
    /* class instances: trait dispatch (Div) */
    return pat_trait_binop(a, b, "Div", "/");
}

void *pat_mod(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_SIMD || y->tag == TAG_SIMD) return simd_binop(x, y, '%');
    if (IS_NUM_TAG(x->tag)) return num_binop(x, y, '%');
    if (x->tag == TAG_INT && y->tag == TAG_INT) return pat_box_int(pat_mod_int(x->u.i, y->u.i));
    if (x->tag == TAG_FLOAT && y->tag == TAG_FLOAT) return pat_box_float(pat_mod_float(x->u.f, y->u.f));
    if (x->tag == TAG_INT && y->tag == TAG_FLOAT) return pat_box_float(pat_mod_float((double)x->u.i, y->u.f));
    if (x->tag == TAG_FLOAT && y->tag == TAG_INT) return pat_box_float(pat_mod_float(x->u.f, (double)y->u.i));
    /* class instances: trait dispatch (Mod) */
    return pat_trait_binop(a, b, "Mod", "%");
}

void *pat_floordiv(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_SIMD || y->tag == TAG_SIMD) return simd_binop(x, y, 'd');
    if (IS_NUM_TAG(x->tag)) return num_binop(x, y, 'd');
    if (x->tag == TAG_INT && y->tag == TAG_INT) return pat_box_int(floordiv_i64(x->u.i, y->u.i));
    if (x->tag == TAG_FLOAT && y->tag == TAG_FLOAT) return pat_box_float(pat_floordiv_float(x->u.f, y->u.f));
    if (x->tag == TAG_INT && y->tag == TAG_FLOAT) return pat_box_float(pat_floordiv_float((double)x->u.i, y->u.f));
    if (x->tag == TAG_FLOAT && y->tag == TAG_INT) return pat_box_float(pat_floordiv_float(x->u.f, (double)y->u.i));
    /* class instances: trait dispatch (FloorDiv) */
    return pat_trait_binop(a, b, "FloorDiv", "//");
}

void *pat_pow(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (IS_NUM_TAG(x->tag)) return num_binop(x, y, 'p');
    if (x->tag == TAG_INT && y->tag == TAG_INT) return pat_box_int(pat_pow_int(x->u.i, y->u.i));
    if (x->tag == TAG_FLOAT && y->tag == TAG_FLOAT) return pat_box_float(pat_powd(x->u.f, y->u.f));
    if (x->tag == TAG_INT && y->tag == TAG_FLOAT) return pat_box_float(pat_powd((double)x->u.i, y->u.f));
    if (x->tag == TAG_FLOAT && y->tag == TAG_INT) return pat_box_float(pat_powd(x->u.f, (double)y->u.i));
    /* class instances: trait dispatch (Pow) */
    return pat_trait_binop(a, b, "Pow", "**");
}

void *pat_bitxor(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_SIMD || y->tag == TAG_SIMD) return simd_binop(x, y, '^');
    if (IS_NUM_TAG(x->tag)) return num_binop(x, y, '^');
    if (x->tag == TAG_INT && y->tag == TAG_INT) return pat_box_int(x->u.i ^ y->u.i);
    return pat_trait_binop(a, b, "BitXor", "^");
}

void *pat_bitand(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_SIMD || y->tag == TAG_SIMD) return simd_binop(x, y, '&');
    if (IS_NUM_TAG(x->tag)) return num_binop(x, y, '&');
    if (x->tag == TAG_INT && y->tag == TAG_INT) return pat_box_int(x->u.i & y->u.i);
    return pat_trait_binop(a, b, "BitAnd", "&");
}

void *pat_bitor(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_SIMD || y->tag == TAG_SIMD) return simd_binop(x, y, '|');
    if (IS_NUM_TAG(x->tag)) return num_binop(x, y, '|');
    if (x->tag == TAG_INT && y->tag == TAG_INT) return pat_box_int(x->u.i | y->u.i);
    return pat_trait_binop(a, b, "BitOr", "|");
}

void *pat_shl(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_SIMD || y->tag == TAG_SIMD) return simd_binop(x, y, '<');
    if (IS_NUM_TAG(x->tag)) return num_binop(x, y, '<');
    if (x->tag == TAG_INT && y->tag == TAG_INT) {
        if (y->u.i < 0 || y->u.i >= 64) pat_panic_msg("RuntimeError: shift overflow");
        return pat_box_int((int64_t)((uint64_t)x->u.i << y->u.i));
    }
    return pat_trait_binop(a, b, "Shl", "<<");
}

void *pat_shr(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_SIMD || y->tag == TAG_SIMD) return simd_binop(x, y, '>');
    if (IS_NUM_TAG(x->tag)) return num_binop(x, y, '>');
    if (x->tag == TAG_INT && y->tag == TAG_INT) {
        if (y->u.i < 0 || y->u.i >= 64) pat_panic_msg("RuntimeError: shift overflow");
        return pat_box_int(x->u.i >> y->u.i);
    }
    return pat_trait_binop(a, b, "Shr", ">>");
}

/* `-v` / `~v` on a user type: its Neg / BitNot impl (compiled with an
 * unused second operand so the two-operand call is exact; it cannot
 * fail: its Ok is unwrapped) */
static void *pat_trait_unop(void *a, const char *trait_name, const char *symbol) {
    void *r = pat_trait_binop(a, a, trait_name, symbol);
    void *out = pat_unwrap_or_pass(r);
    pat_release(r);
    return out;
}

void *pat_neg(void *a) {
    Obj *x = (Obj *)a;
    if (x->tag == TAG_INT) {
        if (x->u.i == INT64_MIN) pat_int_overflow();
        return pat_box_int(-x->u.i);
    }
    if (x->tag == TAG_FLOAT) return pat_box_float(-x->u.f);
    if (x->tag == TAG_SIMD) return simd_neg(x);
    if (IS_NUM_FLOAT_TAG(x->tag)) return box_num_float((int64_t)x->tag, -x->u.f);
    if (IS_NUM_INT_TAG(x->tag)) {
        int64_t lo, hi;
        num_bounds((int64_t)x->tag, &lo, &hi);
        if (x->u.i == lo) pat_int_overflow();
        return box_num_int((int64_t)x->tag, -x->u.i);
    }
    if (x->tag == TAG_CLASS || x->tag == TAG_ENUM) return pat_trait_unop(a, "Neg", "-");
    pat_panic_msg("bad operand for unary `-`");
    return NULL;
}

void *pat_bitnot(void *a) {
    Obj *x = (Obj *)a;
    if (x->tag == TAG_INT) return pat_box_int(~x->u.i);
    if (IS_NUM_INT_TAG(x->tag)) return box_num_int((int64_t)x->tag, num_wrap((int64_t)x->tag, ~(uint64_t)x->u.i));
    if (x->tag == TAG_CLASS || x->tag == TAG_ENUM) return pat_trait_unop(a, "BitNot", "~");
    pat_panic_msg("bad operand for unary `~`");
    return NULL;
}

/* ----- comparisons (return boxed bools) ----- */

static void *bool_of(uint8_t b) { return pat_box_bool(b); }

static int values_equal(void *a, void *b) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_INT && y->tag == TAG_INT) return (x->u.i == y->u.i);
    if (x->tag == TAG_FLOAT && y->tag == TAG_FLOAT) return (x->u.f == y->u.f);
    if (x->tag == TAG_INT && y->tag == TAG_FLOAT) return ((double)x->u.i == y->u.f);
    if (x->tag == TAG_FLOAT && y->tag == TAG_INT) return (x->u.f == (double)y->u.i);
    if (x->tag == TAG_BOOL && y->tag == TAG_BOOL) return (x->u.b == y->u.b);
    if (x->tag == TAG_STR && y->tag == TAG_STR) return (strcmp(x->u.s, y->u.s) == 0);
    if (x->tag == TAG_NONE && y->tag == TAG_NONE) return (1);
    if (x->tag == TAG_CHAR && y->tag == TAG_CHAR) return (x->u.i == y->u.i);
    if (IS_NUM_TAG(x->tag) && x->tag == y->tag) return IS_NUM_FLOAT_TAG(x->tag) ? x->u.f == y->u.f : x->u.i == y->u.i;
    if (x->tag == TAG_SIMD && y->tag == TAG_SIMD) {
        SimdData *a = (SimdData *)x->u.l, *b = (SimdData *)y->u.l;
        if (a->n != b->n || a->lane_tag != b->lane_tag) return 0;
        for (int64_t i = 0; i < a->n; i++) {
            if (lane_is_int(a->lane_tag) ? a->bits[i] != b->bits[i] : bits_double(a->bits[i]) != bits_double(b->bits[i])) return 0;
        }
        return 1;
    }
    if (x->tag == TAG_ENUM && y->tag == TAG_ENUM) {
        EnumData *ex = (EnumData *)x->u.e, *ey = (EnumData *)y->u.e;
        if (ex->vid != ey->vid) return (0);
        if (ex->npayload != ey->npayload) return (0);
        for (int64_t i = 0; i < ex->npayload; i++) {
            if (!values_equal(ex->payload[i].p, ey->payload[i].p)) return (0);
        }
        return (1);
    }
    if (x->tag == TAG_DICT && y->tag == TAG_DICT) {
        DictData *dx = (DictData *)x->u.d, *dy = (DictData *)y->u.d;
        if (dx->len != dy->len) return (0);
        for (int64_t i = 0; i < dx->len; i++) {
            int fk, fx, fy;
            void *k = dict_key_box(dx, i, &fk);
            int64_t j = dict_find(dy, k);
            if (fk) pat_release(k);
            if (j < 0) return (0);
            void *vx = dict_val_box(dx, i, &fx);
            void *vy = dict_val_box(dy, j, &fy);
            int eq = values_equal(vx, vy);
            if (fx) pat_release(vx);
            if (fy) pat_release(vy);
            if (!eq) return (0);
        }
        return (1);
    }
    if (x->tag == TAG_SET && y->tag == TAG_SET) {
        /* length-sensitive, order-insensitive (like the interpreter) */
        ListData *sx = (ListData *)x->u.l, *sy = (ListData *)y->u.l;
        if (sx->len != sy->len) return (0);
        for (int64_t i = 0; i < sx->len; i++) {
            int fresh;
            void *item = list_item_box(sx, i, &fresh);
            int64_t at = set_find(sy, item);
            if (fresh) pat_release(item);
            if (at < 0) return (0);
        }
        return (1);
    }
    if (x->tag == TAG_TYPE && y->tag == TAG_TYPE) return (strcmp(x->u.s, y->u.s) == 0);
    if (x->tag == TAG_RANGE && y->tag == TAG_RANGE) {
        /* equal as the sequences they denote */
        RangeData *rx = (RangeData *)x->u.rg, *ry = (RangeData *)y->u.rg;
        uint64_t n = range_count(rx);
        return n == range_count(ry) && (n == 0 || rx->start == ry->start) && (n <= 1 || rx->step == ry->step);
    }
    if (x->tag == TAG_PTR && y->tag == TAG_PTR) return (((PtrData *)x->u.pt)->p == ((PtrData *)y->u.pt)->p);
    if ((x->tag == TAG_LIST && y->tag == TAG_LIST) || (x->tag == TAG_TUPLE && y->tag == TAG_TUPLE)) {
        ListData *lx = (ListData *)x->u.l, *ly = (ListData *)y->u.l;
        if (lx->len != ly->len) return (0);
        if (list_raw(lx) && lx->kind == ly->kind) {
            /* two raw lists of one kind: the payloads compare directly */
            for (int64_t i = 0; i < lx->len; i++) {
                int64_t a = list_slot(lx, i).i, b = list_slot(ly, i).i;
                if (lx->kind == 'f' ? bits_double(a) != bits_double(b) : a != b) return (0);
            }
            return (1);
        }
        for (int64_t i = 0; i < lx->len; i++) {
            int fx, fy;
            void *vx = list_item_box(lx, i, &fx);
            void *vy = list_item_box(ly, i, &fy);
            int eq = values_equal(vx, vy);
            if (fx) pat_release(vx);
            if (fy) pat_release(vy);
            if (!eq) return (0);
        }
        return (1);
    }
    if (x->tag == TAG_CLASS && y->tag == TAG_CLASS) {
        ClassData *cx = (ClassData *)x->u.c, *cy = (ClassData *)y->u.c;
        if (strcmp(cx->class_name, cy->class_name) != 0 || cx->nfields != cy->nfields) return (0);
        for (int64_t i = 0; i < cx->nfields; i++) {
            int fx, fy;
            void *vx = field_box(cx, i, &fx);
            void *vy = field_box(cy, i, &fy);
            int eq = values_equal(vx, vy);
            if (fx) pat_release(vx);
            if (fy) pat_release(vy);
            if (!eq) return (0);
        }
        return (1);
    }
    return (0);
}

void *pat_eq(void *a, void *b) { return bool_of(values_equal(a, b)); }

/* the hash of a box key (the runtime library's dicts and sets: the same
 * as the C code's, which probes the same index) */
int64_t pat_value_hash(void *v) { return (int64_t)value_hash(v); }

void *pat_ne(void *a, void *b) { return bool_of(!values_equal(a, b)); }

/* returns 1 if the builtin ordering handled the operands, 0 otherwise */
static int ord_cmp(void *a, void *b, int *cmp) {
    Obj *x = (Obj *)a, *y = (Obj *)b;
    if (x->tag == TAG_INT && y->tag == TAG_INT) { *cmp = (x->u.i > y->u.i) - (x->u.i < y->u.i); return 1; }
    if (x->tag == TAG_FLOAT && y->tag == TAG_FLOAT) { *cmp = (x->u.f > y->u.f) - (x->u.f < y->u.f); return 1; }
    if (x->tag == TAG_INT && y->tag == TAG_FLOAT) { *cmp = ((double)x->u.i > y->u.f) - ((double)x->u.i < y->u.f); return 1; }
    if (x->tag == TAG_FLOAT && y->tag == TAG_INT) { *cmp = (x->u.f > (double)y->u.i) - (x->u.f < (double)y->u.i); return 1; }
    if (x->tag == TAG_STR && y->tag == TAG_STR) { *cmp = strcmp(x->u.s, y->u.s); return 1; }
    if (x->tag == TAG_CHAR && y->tag == TAG_CHAR) { *cmp = (x->u.i > y->u.i) - (x->u.i < y->u.i); return 1; }
    if (IS_NUM_TAG(x->tag) && x->tag == y->tag) {
        if (IS_NUM_FLOAT_TAG(x->tag)) *cmp = (x->u.f > y->u.f) - (x->u.f < y->u.f);
        else if (x->tag == TAG_U64) *cmp = ((uint64_t)x->u.i > (uint64_t)y->u.i) - ((uint64_t)x->u.i < (uint64_t)y->u.i);
        else *cmp = (x->u.i > y->u.i) - (x->u.i < y->u.i);
        return 1;
    }
    if (x->tag == TAG_TUPLE && y->tag == TAG_TUPLE) {
        /* lexicographic: the first unequal items decide, then the lengths;
         * a pair of items without a builtin ordering leaves the tuples
         * unordered */
        ListData *lx = (ListData *)x->u.l, *ly = (ListData *)y->u.l;
        int64_t n = lx->len < ly->len ? lx->len : ly->len;
        for (int64_t i = 0; i < n; i++) {
            int fx, fy, c;
            void *vx = list_item_box(lx, i, &fx);
            void *vy = list_item_box(ly, i, &fy);
            int ok = ord_cmp(vx, vy, &c);
            if (fx) pat_release(vx);
            if (fy) pat_release(vy);
            if (!ok) return 0;
            if (c) { *cmp = c; return 1; }
        }
        *cmp = (lx->len > ly->len) - (lx->len < ly->len);
        return 1;
    }
    return 0;
}

/* class instances: trait dispatch (Ord) — the impl returns a boxed bool */
void *pat_lt(void *a, void *b) { int c; if (ord_cmp(a, b, &c)) return bool_of(c < 0); return pat_trait_binop(a, b, "Ord", "<"); }
void *pat_le(void *a, void *b) { int c; if (ord_cmp(a, b, &c)) return bool_of(c <= 0); return pat_trait_binop(a, b, "Ord", "<="); }
void *pat_gt(void *a, void *b) { int c; if (ord_cmp(a, b, &c)) return bool_of(c > 0); return pat_trait_binop(a, b, "Ord", ">"); }
void *pat_ge(void *a, void *b) { int c; if (ord_cmp(a, b, &c)) return bool_of(c >= 0); return pat_trait_binop(a, b, "Ord", ">="); }

/* ----- truthiness ----- */

uint8_t pat_truthy(void *a) {
    Obj *x = (Obj *)a;
    if (IS_NUM_TAG(x->tag)) return IS_NUM_FLOAT_TAG(x->tag) ? x->u.f != 0.0 : x->u.i != 0;
    switch (x->tag) {
        case TAG_BOOL: return x->u.b;
        case TAG_INT: return x->u.i != 0;
        case TAG_FLOAT: return x->u.f != 0.0;
        case TAG_STR: return strlen(x->u.s) > 0;
        case TAG_NONE: return 0;
        case TAG_LIST: return ((ListData *)x->u.l)->len > 0;
        case TAG_DICT: return ((DictData *)x->u.d)->len > 0;
        case TAG_SET: return ((ListData *)x->u.l)->len > 0;
        case TAG_RANGE: return range_len((RangeData *)x->u.rg) > 0;
        case TAG_CLASS: return 1;
        case TAG_CHAR: return 1;
        case TAG_ENUM: return 1;
    }
    return 1;
}

/* ----- printing ----- */

/* Ryu (runtime/vendor/ryu, VENDORED.md): d2d and f2d, the shortest
 * decimal m * 10^e that reads back as a double or a float32, the
 * nearest to it among those of its length. Its own text forms (to_chars,
 * d2s, f2s) are renamed out of the way and unused. */
#define to_chars pat_ryu_d2s_to_chars
#define d2s_buffered_n pat_ryu_d2s_buffered_n
#define d2s_buffered pat_ryu_d2s_buffered
#define d2s pat_ryu_d2s
#define f2s_buffered_n pat_ryu_f2s_buffered_n
#define f2s_buffered pat_ryu_f2s_buffered
#define f2s pat_ryu_f2s
/* without its assertions (assert.h included again after, as it was) */
#ifndef NDEBUG
#define NDEBUG
#define PAT_RYU_NDEBUG
#endif
#include <assert.h>
#include "../vendor/ryu/d2s.c"
#undef to_chars
#define to_chars pat_ryu_f2s_to_chars
#include "../vendor/ryu/f2s.c"
#ifdef PAT_RYU_NDEBUG
#undef NDEBUG
#undef PAT_RYU_NDEBUG
#include <assert.h>
#endif
#undef to_chars
#undef d2s_buffered_n
#undef d2s_buffered
#undef d2s
#undef f2s_buffered_n
#undef f2s_buffered
#undef f2s

/* An integral float below 1e16 as C's "%.1f" writes it ("-0.0" too). */
static int64_t fmt_float_integral(double v, char *out) {
    char t[20];
    int k = 0;
    uint64_t i = (uint64_t)fabs(v);
    do { t[k++] = (char)('0' + i % 10); i /= 10; } while (i);
    char *p = out;
    if (signbit(v)) *p++ = '-';
    while (k) *p++ = t[--k];
    memcpy(p, ".0", 3);
    return p + 2 - out;
}

/* A finite nonzero float from its shortest decimal digits m * 10^e, as C
 * writes it at the precision of the digits' count n: "%.<n-1>e" where
 * `expo` (1e16 and above), else "%.<n>g" (the exponent form when the
 * decimal exponent is below -4 or at least n). The exponent has two
 * digits at least. */
static int64_t fmt_float_digits(int neg, uint64_t m, int32_t e, int expo, char *out) {
    while (m % 10 == 0) { m /= 10; e++; }
    char d[24];
    int n = 0;
    char t[24];
    do { t[n++] = (char)('0' + m % 10); m /= 10; } while (m);
    for (int i = 0; i < n; i++) d[i] = t[n - 1 - i];
    int x = e + n - 1;
    char *p = out;
    if (neg) *p++ = '-';
    if (expo || x < -4 || x >= n) {
        *p++ = d[0];
        if (n > 1) { *p++ = '.'; memcpy(p, d + 1, (size_t)(n - 1)); p += n - 1; }
        *p++ = 'e';
        *p++ = x < 0 ? '-' : '+';
        int a = x < 0 ? -x : x;
        if (a >= 100) { *p++ = (char)('0' + a / 100); a %= 100; }
        *p++ = (char)('0' + a / 10);
        *p++ = (char)('0' + a % 10);
    } else if (x >= 0) {
        memcpy(p, d, (size_t)(x + 1));
        p += x + 1;
        if (n > x + 1) { *p++ = '.'; memcpy(p, d + x + 1, (size_t)(n - x - 1)); p += n - x - 1; }
    } else {
        *p++ = '0';
        *p++ = '.';
        for (int i = 0; i < -x - 1; i++) *p++ = '0';
        memcpy(p, d, (size_t)n);
        p += n;
    }
    *p = 0;
    return p - out;
}

/* the exponent of a number written by "%e": what follows its `e`, 0
 * without one */
static int32_t exponent_of(const char *s) {
    while (*s && *s != 'e') s++;
    if (!*s) return 0;
    int neg = *++s == '-';
    if (*s == '-' || *s == '+') s++;
    int32_t n = 0;
    for (; *s >= '0' && *s <= '9'; s++) n = n * 10 + (*s - '0');
    return neg ? -n : n;
}

/* The shortest digits m * 10^e that read back as v at its type's width
 * (`tag`: a float16's or a bfloat16's; the value read as a double, then
 * rounded to the type, which for these two is the value rounded once:
 * tools/fmt_float_check.sh compares every one with that), the nearest
 * among those of their length, the precisions tried in turn (an snprintf
 * and a strtod each). The correctly rounded digits of a precision are the
 * nearest; at a power of two above the type's smallest normal value the
 * lower neighbour is nearer than the upper, and when those digits fall
 * below the value outside its interval, the next ones up may lie inside
 * (the float16 2^-6, 0.015625: 0.01562 does not read back, 0.01563 does). */
static int64_t fmt_float_search(double v, int64_t tag, char *out) {
    double a = fabs(v);
    int pow2 = 0;
    {
        int e;
        double f = frexp(a, &e);
        double small = tag == TAG_F16 ? ldexp(1.0, -14) : ldexp(1.0, -126);
        pow2 = f == 0.5 && a > small;
    }
    char t[40];
    for (int prec = 1; prec <= 17; prec++) {
        snprintf(t, sizeof t, "%.*e", prec - 1, a);
        /* the digits and the exponent of "d.ddde+xx" */
        uint64_t m = 0;
        char *p = t;
        for (; *p && *p != 'e'; p++)
            if (*p >= '0' && *p <= '9') m = m * 10 + (uint64_t)(*p - '0');
        int32_t e = exponent_of(p) - (prec - 1);
        double back = strtod(t, NULL);
        if (num_round(tag, back) == a) return fmt_float_digits(signbit(v) != 0, m, e, a >= 1e16, out);
        if (pow2 && back < a) {
            /* the next digits up */
            m += 1;
            out_into(t, sizeof t, "%llue%d", (unsigned long long)m, (int)e);
            if (num_round(tag, strtod(t, NULL)) == a) return fmt_float_digits(signbit(v) != 0, m, e, a >= 1e16, out);
        }
    }
    return snprintf(out, 400, "%.17g", v); /* not reached: 17 digits read back */
}

/* A float as the program prints it (runtime/std/fmt.pat writes it), as
 * Python's repr: an integral one below 1e16 with ".0", any other as the
 * shortest decimal that reads back as it at its type's width (`tag`:
 * TAG_FLOAT, or a float kind's), rounded once (the nearest of that length;
 * halfway, the even one), in the exponent form from 1e16 and below 1e-4;
 * inf and nan as C writes them. The digits of a float from Ryu's d2d, of a
 * float32 from its f2d, of a float16 and a bfloat16 from the search (the
 * interpreter's: src/num.rs, display_float).
 * out: room for 400 bytes; returns the length. */
int64_t pat_fmt_float(double v, int64_t tag, char *out) {
    if (isfinite(v) && v == floor(v) && fabs(v) < 1e16) return fmt_float_integral(v, out);
    if (isnan(v)) { memcpy(out, "nan", 4); return 3; } /* a NaN of either sign */
    if (!isfinite(v)) { memcpy(out, v < 0 ? "-inf" : "inf", v < 0 ? 5 : 4); return v < 0 ? 4 : 3; }
    int expo = fabs(v) >= 1e16;
    if (tag == TAG_FLOAT) {
        uint64_t b;
        memcpy(&b, &v, 8);
        floating_decimal_64 d = d2d(b & ((1ull << 52) - 1), (uint32_t)(b >> 52) & 0x7ff);
        return fmt_float_digits((int)(b >> 63), d.mantissa, d.exponent, expo, out);
    }
    if (tag == TAG_F32) {
        float f = (float)v;
        uint32_t b;
        memcpy(&b, &f, 4);
        floating_decimal_32 d = f2d(b & ((1u << 23) - 1), (b >> 23) & 0xff);
        return fmt_float_digits((int)(b >> 31), d.mantissa, d.exponent, expo, out);
    }
    return fmt_float_search(v, tag, out);
}

/* ----- format specifications (format(x, spec), an f-string's {x:spec}) -----
 * Python's mini-language, as src/fmtspec.rs (the interpreter's): the same
 * steps, the digits from snprintf (a correctly rounded conversion, as
 * Rust's). A spec that does not apply to the value panics (ValueError). */

typedef struct {
    char fill[8]; /* UTF-8 */
    char align;   /* 0: the type's default */
    char sign;
    int sign_given; /* the sign written (`-` too): a string and `c` refuse it */
    int zero_align; /* `=` from the `0` flag: a string keeps its default */
    int alt;
    int64_t width;
    char grouping; /* 0, ',' or '_' */
    int64_t precision; /* -1: none */
    char ty;           /* 0: none */
} FmtSpec;

static void fmt_fail(const char *msg) {
    char buf[200];
    out_into(buf, sizeof buf, "ValueError: %s", msg);
    pat_panic_msg(buf);
}

static void fmt_fail_code(char code, const char *what) {
    char buf[120];
    out_into(buf, sizeof buf, "Unknown format code '%c' for %s", code, what);
    fmt_fail(buf);
}

static int utf8_len1(unsigned char c) { return c < 0x80 ? 1 : c < 0xE0 ? 2 : c < 0xF0 ? 3 : 4; }

static FmtSpec fmt_parse(const char *s) {
    FmtSpec sp;
    memset(&sp, 0, sizeof sp);
    sp.fill[0] = ' ';
    sp.sign = '-';
    sp.precision = -1;
    int64_t i = 0, n = (int64_t)strlen(s);
    int fill_given = 0;
#define IS_ALIGN(c) ((c) == '<' || (c) == '>' || (c) == '^' || (c) == '=')
    if (n > 0) {
        int l = utf8_len1((unsigned char)s[0]);
        if (l < n && IS_ALIGN(s[l])) {
            fill_given = 1;
            memcpy(sp.fill, s, (size_t)l);
            sp.fill[l] = 0;
            sp.align = s[l];
            i = l + 1;
        } else if (IS_ALIGN(s[0])) {
            sp.align = s[0];
            i = 1;
        }
    }
#undef IS_ALIGN
    if (i < n && (s[i] == '+' || s[i] == '-' || s[i] == ' ')) { sp.sign = s[i++]; sp.sign_given = 1; }
    if (i < n && s[i] == '#') { sp.alt = 1; i++; }
    if (i < n && s[i] == '0') {
        /* Python's: zeros fill unless a fill is given; with no alignment,
         * they go after the sign (a string's stay on its right) */
        if (!fill_given) sp.fill[0] = '0';
        if (!sp.align) { sp.align = '='; sp.zero_align = 1; }
        i++;
    }
    /* a width or a precision over int64: Python's error */
    while (i < n && s[i] >= '0' && s[i] <= '9')
        if (__builtin_mul_overflow(sp.width, (int64_t)10, &sp.width) || __builtin_add_overflow(sp.width, (int64_t)(s[i++] - '0'), &sp.width))
            fmt_fail("Too many decimal digits in format string");
    if (i < n && (s[i] == ',' || s[i] == '_')) sp.grouping = s[i++];
    if (i < n && s[i] == '.') {
        i++;
        if (!(i < n && s[i] >= '0' && s[i] <= '9')) fmt_fail("Format specifier missing precision");
        sp.precision = 0;
        while (i < n && s[i] >= '0' && s[i] <= '9')
            if (__builtin_mul_overflow(sp.precision, (int64_t)10, &sp.precision) || __builtin_add_overflow(sp.precision, (int64_t)(s[i++] - '0'), &sp.precision))
                fmt_fail("Too many decimal digits in format string");
    }
    /* Python's bound on a precision; a width has the same, which keeps
     * a formatted text within 2 GiB */
    if (sp.width > INT32_MAX) fmt_fail("width too big");
    if (sp.precision > INT32_MAX) fmt_fail("precision too big");
    if (i < n) {
        if (!strchr("sdboxXceEfFgG%", s[i])) {
            /* the code's character whole: its UTF-8 bytes */
            char buf[80];
            int k = (int)utf8_len1((unsigned char)s[i]);
            if (k > n - i) k = (int)(n - i);
            out_into(buf, sizeof buf, "Unknown format code '%.*s'", k, s + i);
            fmt_fail(buf);
        }
        sp.ty = s[i++];
    }
    if (i < n) fmt_fail("Invalid format specifier");
    return sp;
}

/* a growable byte string */
typedef struct { char *p; int64_t n, cap; } FBuf;
static void fb_add(FBuf *b, const char *s, int64_t n) {
    if (b->n + n + 1 > b->cap) {
        b->cap = (b->n + n + 1) * 2;
        b->p = (char *)realloc(b->p, (size_t)b->cap);
        if (!b->p) pat_panic_msg("out of memory");
    }
    memcpy(b->p + b->n, s, (size_t)n);
    b->n += n;
    b->p[b->n] = 0;
}
static void fb_str(FBuf *b, const char *s) { fb_add(b, s, (int64_t)strlen(s)); }

/* snprintf into a fresh FBuf */
static FBuf fb_printf(const char *f, int prec, double x) {
    FBuf b = {0};
    int n = snprintf(NULL, 0, f, prec, x);
    b.cap = n + 1;
    b.p = (char *)malloc((size_t)b.cap);
    if (!b.p) pat_panic_msg("out of memory");
    snprintf(b.p, (size_t)b.cap, f, prec, x);
    b.n = n;
    return b;
}

/* `g`: fixed or exponent form by the exponent; trailing zeros removed
 * unless `alt` */
static FBuf fmt_general(double a, int64_t p, int alt, int upper) {
    if (p < 1) p = 1;
    FBuf e = fb_printf("%.*e", (int)(p - 1), a);
    int ex = exponent_of(e.p);
    free(e.p);
    FBuf s;
    if (-4 <= ex && ex < p) s = fb_printf("%.*f", (int)(p - 1 - ex < 0 ? 0 : p - 1 - ex), a);
    else s = fb_printf(upper ? "%.*E" : "%.*e", (int)(p - 1), a);
    if (alt) return s;
    char *x = strpbrk(s.p, "eE");
    int64_t m = x ? (int64_t)(x - s.p) : s.n;
    if (memchr(s.p, '.', (size_t)m)) {
        int64_t k = m;
        while (k > 0 && s.p[k - 1] == '0') k--;
        if (k > 0 && s.p[k - 1] == '.') k--;
        memmove(s.p + k, s.p + m, (size_t)(s.n - m + 1));
        s.n -= m - k;
    }
    return s;
}

/* an integer part's digits grouped by `every`; with zero padding to a
 * width, zeros first so the grouped number reaches it */
static FBuf fmt_group(const char *d, int64_t nd, const FmtSpec *sp, int every, int neg, int64_t prefix, int64_t rest) {
    FBuf z = {0};
    if (strcmp(sp->fill, "0") == 0 && sp->align == '=') {
        int64_t sign = (neg || sp->sign != '-') ? 1 : 0;
        int64_t target = sp->width - sign - prefix - rest;
        int64_t n = nd;
        while (n + (n - 1) / every < target) n++;
        for (int64_t i = nd; i < n; i++) fb_str(&z, "0");
    }
    fb_add(&z, d, nd);
    FBuf out = {0};
    for (int64_t k = 0; k < z.n; k++) {
        if (k > 0 && (z.n - k) % every == 0) fb_add(&out, &sp->grouping, 1);
        fb_add(&out, z.p + k, 1);
    }
    if (!out.p) fb_str(&out, "");
    free(z.p);
    return out;
}

static void *fmt_text(const char *text, const FmtSpec *sp) {
    if (sp->ty && sp->ty != 's') fmt_fail_code(sp->ty, "a string");
    if (sp->sign_given || (sp->align == '=' && !sp->zero_align) || sp->grouping || sp->alt)
        fmt_fail("Sign, '=', '#' and grouping are not allowed with a string");
    int64_t n = (int64_t)strlen(text);
    if (sp->precision >= 0) {
        int64_t i = 0, k = 0;
        while (i < n && k < sp->precision) { i += utf8_len1((unsigned char)text[i]); k++; }
        n = i < n ? i : n;
    }
    FBuf body = {0};
    fb_add(&body, text, n);
    int64_t len = utf8_count(body.p, body.n);
    FBuf out = {0};
    int64_t pad = sp->width > len ? sp->width - len : 0;
    char al = sp->align && !sp->zero_align ? sp->align : '<';
    int64_t left = al == '>' ? pad : al == '^' ? pad / 2 : 0;
    for (int64_t i = 0; i < left; i++) fb_str(&out, sp->fill);
    fb_add(&out, body.p, body.n);
    for (int64_t i = left; i < pad; i++) fb_str(&out, sp->fill);
    free(body.p);
    void *r = pat_box_str(out.p ? out.p : "");
    free(out.p);
    return r;
}

/* format(x, spec) */
void *pat_format(void *v, void *specv) {
    FmtSpec sp = fmt_parse(pat_str_cstr(specv));
    Obj *o = (Obj *)v;
    int64_t tag = (int64_t)o->tag;
    if (tag == TAG_STR) return fmt_text(pat_str_cstr(v), &sp);
    if (tag == TAG_BOOL && (!sp.ty || sp.ty == 's')) {
        FmtSpec s2 = sp;
        s2.ty = 0;
        return fmt_text(o->u.i ? "true" : "false", &s2);
    }
    int is_int = tag == TAG_INT || tag == TAG_BOOL || IS_NUM_INT_TAG(tag);
    int is_float = tag == TAG_FLOAT || IS_NUM_FLOAT_TAG(tag);
    if (!is_int && !is_float) {
        void *d = pat_display(v);
        void *r = fmt_text(pat_str_cstr(d), &sp);
        pat_release(d);
        return r;
    }
    double fx = 0;
    if (is_int && sp.ty && strchr("eEfFgG%", sp.ty)) {
        is_float = 1;
        fx = tag == TAG_U64 ? (double)(uint64_t)o->u.i : (double)o->u.i;
        is_int = 0;
    } else if (is_float) {
        fx = o->u.f;
    }
    int neg = 0;
    FBuf body = {0};
    if (is_int) {
        if (sp.precision >= 0) fmt_fail("Precision not allowed in integer format specifier");
        uint64_t a;
        if (tag == TAG_U64) a = (uint64_t)o->u.i;
        else { int64_t x = o->u.i; neg = x < 0; a = neg ? (uint64_t)0 - (uint64_t)x : (uint64_t)x; }
        char d[80];
        const char *prefix = "";
        int every = 3;
        switch (sp.ty) {
            case 0: case 'd': out_into(d, sizeof d, "%llu", (unsigned long long)a); break;
            case 'x': out_into(d, sizeof d, "%llx", (unsigned long long)a); prefix = "0x"; every = 4; break;
            case 'X': out_into(d, sizeof d, "%llX", (unsigned long long)a); prefix = "0X"; every = 4; break;
            case 'o': out_into(d, sizeof d, "%llo", (unsigned long long)a); prefix = "0o"; every = 4; break;
            case 'b': {
                int k = 0;
                char t[70];
                do { t[k++] = (char)('0' + (a & 1)); a >>= 1; } while (a);
                for (int i = 0; i < k; i++) d[i] = t[k - 1 - i];
                d[k] = 0;
                prefix = "0b";
                every = 4;
                break;
            }
            case 'c': {
                /* Python's: the character aligned as a number (right,
                 * `0` pads it), with no sign, `#` or grouping */
                if (sp.sign_given) fmt_fail("Sign not allowed with integer format specifier 'c'");
                if (sp.alt) fmt_fail("Alternate form (#) not allowed with integer format specifier 'c'");
                if (sp.grouping) {
                    char m[40];
                    out_into(m, sizeof m, "Cannot specify '%c' with 'c'.", sp.grouping);
                    fmt_fail(m);
                }
                if (neg || a > 0x10FFFF || (a >= 0xD800 && a <= 0xDFFF)) fmt_fail("%c arg not in range(0x110000)");
                void *c = pat_box_char((int64_t)a);
                void *ds = pat_display(c);
                out_into(d, sizeof d, "%s", pat_str_cstr(ds));
                pat_release(ds);
                pat_release(c);
                break;
            }
            default: fmt_fail_code(sp.ty, "an int");
        }
        if (sp.grouping == ',' && sp.ty && sp.ty != 'd') fmt_fail("Cannot specify ',' with this format code");
        if (sp.alt) fb_str(&body, prefix);
        if (sp.grouping) {
            FBuf g = fmt_group(d, (int64_t)strlen(d), &sp, every, neg, sp.alt ? (int64_t)strlen(prefix) : 0, 0);
            fb_add(&body, g.p, g.n);
            free(g.p);
        } else {
            fb_str(&body, d);
        }
    } else {
        if (sp.ty && strchr("dboxXcs", sp.ty)) fmt_fail_code(sp.ty, "a float");
        neg = signbit(fx) && !isnan(fx);
        double a = fabs(fx);
        int upper = sp.ty == 'E' || sp.ty == 'F' || sp.ty == 'G';
        if (isnan(a) || isinf(a)) {
            fb_str(&body, isnan(a) ? (upper ? "NAN" : "nan") : (upper ? "INF" : "inf"));
            if (sp.ty == '%') fb_str(&body, "%");
        } else {
            FBuf s = {0};
            int64_t p = sp.precision;
            switch (sp.ty) {
                case 'f': case 'F': s = fb_printf("%.*f", (int)(p < 0 ? 6 : p), a); break;
                case 'e': s = fb_printf("%.*e", (int)(p < 0 ? 6 : p), a); break;
                case 'E': s = fb_printf("%.*E", (int)(p < 0 ? 6 : p), a); break;
                case 'g': case 'G': s = fmt_general(a, p < 0 ? 6 : p, sp.alt, upper); break;
                case '%': s = fb_printf("%.*f", (int)(p < 0 ? 6 : p), a * 100.0); fb_str(&s, "%"); break;
                default:
                    if (p >= 0) {
                        s = fmt_general(a, p, sp.alt, 0);
                        if (!strpbrk(s.p, ".e")) fb_str(&s, ".0");
                    } else {
                        char t[400];
                        int64_t n = pat_fmt_float(a, tag, t);
                        fb_add(&s, t, n);
                    }
            }
            if (sp.alt && !strchr(s.p, '.') && sp.ty && strchr("fFeE%", sp.ty)) {
                char *x = strpbrk(s.p, "eE%");
                FBuf t = {0};
                if (x) { fb_add(&t, s.p, x - s.p); fb_str(&t, "."); fb_str(&t, x); }
                else { fb_add(&t, s.p, s.n); fb_str(&t, "."); }
                free(s.p);
                s = t;
            }
            if (sp.grouping) {
                int64_t k = 0;
                while (k < s.n && s.p[k] >= '0' && s.p[k] <= '9') k++;
                FBuf g = fmt_group(s.p, k, &sp, 3, neg, 0, utf8_count(s.p + k, s.n - k));
                fb_add(&body, g.p, g.n);
                fb_add(&body, s.p + k, s.n - k);
                free(g.p);
            } else {
                fb_add(&body, s.p, s.n);
            }
            free(s.p);
        }
    }
    if (!body.p) fb_str(&body, "");
    const char *sign = neg ? "-" : sp.sign == '+' ? "+" : sp.sign == ' ' ? " " : "";
    int64_t len = (int64_t)strlen(sign) + utf8_count(body.p, body.n);
    FBuf out = {0};
    if (len >= sp.width) {
        fb_str(&out, sign);
        fb_add(&out, body.p, body.n);
    } else {
        int64_t pad = sp.width - len;
        char al = sp.align ? sp.align : '>';
        if (al == '<') { fb_str(&out, sign); fb_add(&out, body.p, body.n); for (int64_t i = 0; i < pad; i++) fb_str(&out, sp.fill); }
        else if (al == '^') {
            for (int64_t i = 0; i < pad / 2; i++) fb_str(&out, sp.fill);
            fb_str(&out, sign);
            fb_add(&out, body.p, body.n);
            for (int64_t i = pad / 2; i < pad; i++) fb_str(&out, sp.fill);
        } else if (al == '=') {
            fb_str(&out, sign);
            if (strcmp(sp.fill, "0") == 0 && sp.grouping) {
                fb_add(&out, body.p, body.n);
            } else {
                int64_t pre = 0;
                if (body.n >= 2 && body.p[0] == '0' && strchr("xXob", body.p[1])) pre = 2;
                fb_add(&out, body.p, pre);
                for (int64_t i = 0; i < pad; i++) fb_str(&out, sp.fill);
                fb_add(&out, body.p + pre, body.n - pre);
            }
        } else { for (int64_t i = 0; i < pad; i++) fb_str(&out, sp.fill); fb_str(&out, sign); fb_add(&out, body.p, body.n); }
    }
    free(body.p);
    void *r = pat_box_str(out.p ? out.p : "");
    free(out.p);
    return r;
}

/* display a value into a text (shared by print and pat_display) */
/* The name a value shows: a name qualified by its module (`geo.Vec2`,
   linked so when two modules define a `Vec2`) without the module, an
   instance of a generic class (`Pair[int, str]`) without its arguments
   (printed with SHOWN: its length stops at the `[`). */
static const char *shown_name(const char *name) {
    const char *s = name;
    for (const char *p = name; *p && *p != '['; p++)
        if (*p == '.') s = p + 1;
    return s;
}
#define SHOWN(name) (int)strcspn(shown_name(name), "["), shown_name(name)

void display_to_stream(void *a, Out *f) {
    Obj *x = (Obj *)a;
    /* a class/enum with a Display impl prints through its fmt (the
     * trampoline returns Result Ok(str)) */
    if (x->tag == TAG_CLASS || x->tag == TAG_ENUM) {
        const char *tn = dispatch_type_name(x);
        for (int64_t i = 0; tn && i < g_display_len; i++) {
            if (strcmp(g_display[i].class_name, tn) == 0) {
                Obj *res = (Obj *)p_of(g_display[i].fn(w_of(a), NULL, 0));
                Obj *r = res;
                if (r->tag == TAG_ENUM) {
                    EnumData *ed = (EnumData *)r->u.e;
                    if (ed->vid == VID_OK && ed->npayload > 0) r = (Obj *)ed->payload[0].p;
                }
                if (r->tag == TAG_STR) {
                    out_str(f, r->u.s);
                    pat_release(res);
                    return;
                }
                pat_panic_msg("TypeError: Display::fmt must return a str");
            }
        }
    }
    if (IS_NUM_TAG(x->tag)) {
        num_display(x, f);
        return;
    }
    if (x->tag == TAG_SIMD) {
        simd_display(x, f);
        return;
    }
    switch (x->tag) {
        case TAG_INT: out_int(f, x->u.i); break;
        case TAG_FLOAT: {
            char buf[400];
            out_put(f, buf, (size_t)pat_fmt_float(x->u.f, TAG_FLOAT, buf));
            break;
        }
        case TAG_BOOL: out_str(f, x->u.b ? "true" : "false"); break;
        case TAG_STR: out_str(f, x->u.s); break;
        case TAG_NONE: out_str(f, "none"); break;
        case TAG_CHAR: {
            char buf[5];
            cp_to_utf8((uint32_t)x->u.i, buf);
            out_str(f, buf);
            break;
        }
        case TAG_DICT: {
            DictData *dd = (DictData *)x->u.d;
            out_str(f, "{");
            for (int64_t i = 0; i < dd->len; i++) {
                if (i > 0) out_str(f, ", ");
                int fk;
                void *dk = dict_key_box(dd, i, &fk);
                display_to_stream(dk, f);
                if (fk) pat_release(dk);
                out_str(f, ": ");
                int fv;
                void *dv = dict_val_box(dd, i, &fv);
                display_to_stream(dv, f);
                if (fv) pat_release(dv);
            }
            out_str(f, "}");
            break;
        }
        case TAG_SET: {
            ListData *ld = (ListData *)x->u.l;
            out_str(f, "{");
            for (int64_t i = 0; i < ld->len; i++) {
                if (i > 0) out_str(f, ", ");
                int fresh;
                void *iv = list_item_box(ld, i, &fresh);
                display_to_stream(iv, f);
                if (fresh) pat_release(iv);
            }
            out_str(f, "}");
            break;
        }
        case TAG_ENUM: {
            EnumData *ed = (EnumData *)x->u.e;
            if (ed->npayload == 0) {
                out_fmt(f, "%.*s", SHOWN(ed->variant));
            } else {
                out_fmt(f, "%.*s(", SHOWN(ed->variant));
                for (int64_t i = 0; i < ed->npayload; i++) {
                    if (i > 0) out_str(f, ", ");
                    display_to_stream(ed->payload[i].p, f);
                }
                out_str(f, ")");
            }
            break;
        }
        case TAG_EXCEPTION: {
            ExceptionData *xd = (ExceptionData *)x->u.x;
            out_fmt(f, "%s(\"%s\")", xd->type_name, xd->message);
            break;
        }
        case TAG_LIST: {
            ListData *ld = (ListData *)x->u.l;
            out_str(f, "[");
            for (int64_t i = 0; i < ld->len; i++) {
                if (i > 0) out_str(f, ", ");
                int fresh;
                void *iv = list_item_box(ld, i, &fresh);
                display_to_stream(iv, f);
                if (fresh) pat_release(iv);
            }
            out_str(f, "]");
            break;
        }
        case TAG_RANGE: {
            /* the call that builds it: range(0, 3), range(0, 10, 2) */
            RangeData *r = (RangeData *)x->u.rg;
            if (r->step == 1) out_fmt(f, "range(%lld, %lld)", (long long)r->start, (long long)r->stop);
            else out_fmt(f, "range(%lld, %lld, %lld)", (long long)r->start, (long long)r->stop, (long long)r->step);
            break;
        }
        case TAG_CLASS: {
            ClassData *cd = (ClassData *)x->u.c;
            out_fmt(f, "%.*s(", SHOWN(cd->class_name));
            const char *p = cd->field_names;
            int64_t idx = 0;
            while (*p) {
                const char *comma = strchr(p, ',');
                size_t len = comma ? (size_t)(comma - p) : strlen(p);
                if (idx > 0) out_str(f, ", ");
                out_fmt(f, "%.*s = ", (int)len, p);
                int fresh;
                void *fv = field_box(cd, idx, &fresh);
                display_to_stream(fv, f);
                if (fresh) pat_release(fv);
                if (!comma) break;
                p = comma + 1;
                idx++;
            }
            out_str(f, ")");
            break;
        }
        case TAG_FUNCTION: {
            ClosureData *cd = (ClosureData *)x->u.fn;
            if (cd->name) out_fmt(f, "<fn %s>", cd->name);
            else out_str(f, "<lambda>");
            break;
        }
        case TAG_ARRAY: array_display((ArrayData *)x->u.ar, f); break;
        case TAG_TUPLE: {
            ListData *ld = (ListData *)x->u.l;
            out_str(f, "(");
            for (int64_t i = 0; i < ld->len; i++) {
                if (i > 0) out_str(f, ", ");
                int fresh;
                void *iv = list_item_box(ld, i, &fresh);
                display_to_stream(iv, f);
                if (fresh) pat_release(iv);
            }
            out_str(f, ")");
            break;
        }
        case TAG_TYPE: out_str(f, x->u.s); break;
        case TAG_PTR: out_str(f, ((PtrData *)x->u.pt)->p ? "<ptr>" : "<null>"); break;
        default:
            if (tag_is_ext(x->tag)) pat_ext_display(x, f);
            break;
    }
}

/* to_display: a value as a boxed string */
void *pat_display(void *v) {
    Text text;
    Out *f = text_open(&text);
    display_to_stream(v, f);
    text_close();
    void *r = pat_box_str(f->p);
    free(f->p);
    return r;
}

/* int(v) / float(v) conversions */
void *pat_int(void *v) {
    Obj *o = (Obj *)v;
    if (IS_NUM_TAG(o->tag)) return num_to_int(o);
    switch (o->tag) {
        case TAG_INT: return pat_retain(v);
        case TAG_FLOAT: return pat_box_int(pat_float_to_int(o->u.f));
        case TAG_BOOL: return pat_box_int(o->u.b ? 1 : 0);
        case TAG_CHAR: return pat_box_int(o->u.i); /* its code point */
        case TAG_STR: {
            char *end = NULL;
            long long n = strtoll(o->u.s, &end, 10);
            if (end == o->u.s || *end != 0) pat_panic_msg("TypeError: cannot convert to int");
            return pat_box_int((int64_t)n);
        }
        default: pat_panic_msg("TypeError: cannot convert to int");
    }
    return NULL;
}

void *pat_float(void *v) {
    Obj *o = (Obj *)v;
    if (IS_NUM_TAG(o->tag)) return pat_box_float(num_to_double(o));
    switch (o->tag) {
        case TAG_FLOAT: return pat_retain(v);
        case TAG_INT: return pat_box_float((double)o->u.i);
        case TAG_BOOL: return pat_box_float(o->u.b ? 1.0 : 0.0);
        case TAG_STR: {
            char *end = NULL;
            double d = strtod(o->u.s, &end);
            if (end == o->u.s || *end != 0) pat_panic_msg("TypeError: cannot convert to float");
            /* a NaN keeps its text's sign, whichever libc read it (wasi-libc's
             * strtod reads "-nan" as a positive NaN) */
            if (isnan(d)) {
                const char *p = o->u.s;
                while (*p == ' ' || (*p >= '\t' && *p <= '\r')) p++;
                uint64_t b = *p == '-' ? 0xfff8000000000000ULL : 0x7ff8000000000000ULL;
                memcpy(&d, &b, 8);
            }
            return pat_box_float(d);
        }
        default: pat_panic_msg("TypeError: cannot convert to float");
    }
    return NULL;
}

/* ----- dicts ----- */

/* a dict of storage kinds (keys, values): 'b' boxes, 'i'/'f'/'o'/'c'
 * raw payloads */
void *pat_dict_new_k(int64_t kkind, int64_t vkind) {
    Obj *o = box(TAG_DICT);
    DictData *dd = (DictData *)malloc(sizeof(DictData));
    if (!dd) pat_panic_msg("out of memory");
    dd->keys = NULL;
    dd->values = NULL;
    dd->len = 0;
    dd->cap = 0;
    dd->index = NULL;
    dd->index_cap = 0;
    dd->reserved[0] = 0;
    dd->reserved[1] = 0;
    dd->kkind = kind_tag((char)kkind) >= 0 ? (char)kkind : 'b';
    dd->vkind = kind_tag((char)vkind) >= 0 ? (char)vkind : 'b';
    o->u.d = dd;
    return o;
}

static int dict_raw_keys(DictData *dd) { return kind_tag(dd->kkind) >= 0; }
static int dict_raw_vals(DictData *dd) { return kind_tag(dd->vkind) >= 0; }

/* key / value i as a box: the stored box (not fresh), or a fresh box of
 * a raw payload (*fresh = 1: the caller releases it) */
static void *dict_key_box(DictData *dd, int64_t i, int *fresh) {
    if (dict_raw_keys(dd)) { *fresh = 1; return box_of_bits(dd->kkind, slot_at(dd->keys, dd->kkind, i).i); }
    *fresh = 0;
    return dd->keys[i].p;
}

static void *dict_val_box(DictData *dd, int64_t i, int *fresh) {
    if (dict_raw_vals(dd)) { *fresh = 1; return box_of_bits(dd->vkind, slot_at(dd->values, dd->vkind, i).i); }
    *fresh = 0;
    return dd->values[i].p;
}

static void *dict_key_box_any(void *dict, int64_t i, int *fresh) { return dict_key_box((DictData *)((Obj *)dict)->u.d, i, fresh); }
static void *dict_val_box_any(void *dict, int64_t i, int *fresh) { return dict_val_box((DictData *)((Obj *)dict)->u.d, i, fresh); }

/* the position of a raw key (keys stored raw), or -1 */
static int64_t dict_find_bits(DictData *dd, int64_t bits) {
    if (dd->index_cap == 0) return -1;
    uint64_t mask = (uint64_t)dd->index_cap - 1;
    uint64_t hv = raw_hash(dd->kkind, bits);
    /* equal hashes are equal keys but for floats (an int-valued float
     * hashes as the int) */
    int exact = kind_class(dd->kkind) != 'f';
    for (uint64_t h = hv & mask;; h = (h + 1) & mask) {
        DictSlot *e = &dd->index[h];
        if (e->at < 0) return -1;
        if (e->h == hv && (exact || raw_equal(dd->kkind, slot_at(dd->keys, dd->kkind, e->at).i, bits))) return e->at;
    }
}

/* the position of `key` (a box) among the pairs, or -1 */
static int64_t dict_find(DictData *dd, void *key) {
    if (dict_raw_keys(dd)) {
        int64_t bits;
        if (!box_to_kind(key, dd->kkind, &bits)) return -1;
        return dict_find_bits(dd, bits);
    }
    if (dd->index_cap == 0) return -1;
    uint64_t mask = (uint64_t)dd->index_cap - 1;
    uint64_t hv = value_hash(key);
    for (uint64_t h = hv & mask;; h = (h + 1) & mask) {
        DictSlot *e = &dd->index[h];
        if (e->at < 0) return -1;
        if (e->h == hv && values_equal(dd->keys[e->at].p, key)) return e->at;
    }
}

/* insert position `at` of the pairs into the index (a free slot exists) */
static void dict_index_put(DictData *dd, uint64_t hv, int64_t at) {
    uint64_t mask = (uint64_t)dd->index_cap - 1;
    uint64_t h = hv & mask;
    while (dd->index[h].at >= 0) h = (h + 1) & mask;
    dd->index[h].h = hv;
    dd->index[h].at = at;
}

static void dict_index_insert(DictData *dd, int64_t at) {
    uint64_t hv = dict_raw_keys(dd) ? raw_hash(dd->kkind, slot_at(dd->keys, dd->kkind, at).i) : value_hash(dd->keys[at].p);
    dict_index_put(dd, hv, at);
}

/* keep the index above twice the pair count (rebuilt when it grows) */
static void dict_index_grow(DictData *dd) {
    if ((dd->len + 1) * 2 <= dd->index_cap) return;
    int64_t cap = dd->index_cap == 0 ? 16 : dd->index_cap * 2;
    while ((dd->len + 1) * 2 > cap) cap *= 2;
    /* rebuilt from the stored hashes: no key is read */
    DictSlot *old = dd->index;
    int64_t old_cap = dd->index_cap;
    dd->index = (DictSlot *)malloc((size_t)cap * sizeof(DictSlot));
    if (!dd->index) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < cap; i++) dd->index[i].at = -1;
    dd->index_cap = cap;
    for (int64_t i = 0; i < old_cap; i++) {
        if (old[i].at >= 0) dict_index_put(dd, old[i].h, old[i].at);
    }
    free(old);
}

/* A key or value handed over by the compiled code: `tag` >= 0 says `x`
 * holds the payload bits of a value of that tag (a raw scalar), -1 that
 * `x` is a box pointer. */

/* the position of a handed-over key, or -1 */
static int64_t dict_lookup(DictData *dd, int64_t tag, int64_t x) {
    if (tag < 0) return dict_find(dd, (void *)x);
    if (dict_raw_keys(dd)) {
        char from = tag_kind(tag);
        if (from == dd->kkind) return dict_find_bits(dd, x);
        void *b = box_of_bits(from, x);
        int64_t at = dict_find(dd, b);
        pat_release(b);
        return at;
    }
    void *b = box_of_bits(tag_kind(tag), x);
    int64_t at = dict_find(dd, b);
    pat_release(b);
    return at;
}

/* a handed-over value in a storage kind: raw bits, or a box the slot
 * takes (retained or fresh) */
static Slot slot_of(char kind, int64_t tag, int64_t x) {
    if (kind_tag(kind) >= 0) {
        if (tag < 0) return slot_bits(bits_of_box((void *)(intptr_t)x, kind));
        return slot_bits(bits_convert(x, tag_kind(tag), kind));
    }
    if (tag < 0) return slot_ptr(pat_retain((void *)(intptr_t)x));
    return slot_ptr(box_of_bits(tag_kind(tag), x));
}

/* d[k] = v for handed-over k and v (update in place or append) */
void pat_dict_put(void *dict, int64_t ktag, int64_t k, int64_t vtag, int64_t v) {
    DictData *dd = (DictData *)((Obj *)dict)->u.d;
    int64_t at = dict_lookup(dd, ktag, k);
    if (at >= 0) {
        void *old = dict_raw_vals(dd) ? NULL : dd->values[at].p;
        slot_put(dd->values, dd->vkind, at, slot_of(dd->vkind, vtag, v));
        if (!dict_raw_vals(dd)) pat_release(old);
        return;
    }
    if (dd->len == dd->cap) {
        dd->cap = dd->cap == 0 ? 4 : dd->cap * 2;
        dd->keys = (Slot *)realloc(dd->keys, (size_t)dd->cap * kind_width(dd->kkind));
        dd->values = (Slot *)realloc(dd->values, (size_t)dd->cap * kind_width(dd->vkind));
        if (!dd->keys || !dd->values) pat_panic_msg("out of memory");
    }
    dict_index_grow(dd);
    slot_put(dd->keys, dd->kkind, dd->len, slot_of(dd->kkind, ktag, k));
    slot_put(dd->values, dd->vkind, dd->len, slot_of(dd->vkind, vtag, v));
    dict_index_insert(dd, dd->len);
    dd->len++;
}

/* update-or-append of boxes (the dynamic path) */
static void pat_dict_set(void *dict, void *key, void *value) {
    pat_dict_put(dict, -1, (int64_t)key, -1, (int64_t)value);
}

static void dict_key_error(int64_t tag, int64_t k) {
    void *key = tag < 0 ? pat_retain((void *)k) : box_of_bits(tag_kind(tag), k);
    Text text;
    Out *f = text_open(&text);
    out_str(f, "KeyError: key not found: ");
    display_to_stream(key, f);
    pat_release(key);
    pat_panic_msg(f->p);
}

/* d[k] for a handed-over k: the value as payload bits of `vtag`, or (vtag
 * -1) a box the caller owns; a missing key panics with KeyError */
static int64_t pat_dict_fetch(void *dict, int64_t ktag, int64_t k, int64_t vtag) {
    DictData *dd = (DictData *)((Obj *)dict)->u.d;
    int64_t at = dict_lookup(dd, ktag, k);
    if (at < 0) dict_key_error(ktag, k);
    if (vtag >= 0) {
        if (dict_raw_vals(dd)) return bits_convert(slot_at(dd->values, dd->vkind, at).i, dd->vkind, tag_kind(vtag));
        return bits_of_box(dd->values[at].p, tag_kind(vtag));
    }
    int fresh;
    void *v = dict_val_box(dd, at, &fresh);
    return (int64_t)(fresh ? v : pat_retain(v));
}


static void *pat_dict_get(void *dict, void *key) {
    return (void *)pat_dict_fetch(dict, -1, (int64_t)key, -1);
}

/* dict.get(k) -> Option (Some/None, like the interpreter) */
static void *pat_dict_get_opt(void *dict, void *key) {
    Obj *o = (Obj *)dict;
    DictData *dd = (DictData *)o->u.d;
    int64_t at = dict_find(dd, key);
    if (at >= 0) {
        int fresh;
        void *v = dict_val_box(dd, at, &fresh);
        Slot one[1] = { slot_ptr(fresh ? v : pat_clone(v)) };
        return pat_enum_new("Option", "Some", one, 1);
    }
    return pat_enum_new("Option", "None", NULL, 0);
}

/* contains: a BOXED bool */
static void *pat_dict_contains(void *dict, void *key) {
    Obj *o = (Obj *)dict;
    DictData *dd = (DictData *)o->u.d;
    return pat_box_bool(dict_find(dd, key) >= 0);
}

/* keys() / values() — new lists (insertion order; raw storage stays raw) */
static void *pat_dict_keys(void *dict) {
    DictData *dd = (DictData *)((Obj *)dict)->u.d;
    Obj *list = (Obj *)pat_list_new_k(dd->kkind);
    ListData *ld = (ListData *)list->u.l;
    for (int64_t i = 0; i < dd->len; i++) {
        list_grow(ld);
        list_slot_set(ld, ld->len++, dict_raw_keys(dd) ? slot_at(dd->keys, dd->kkind, i) : slot_ptr(pat_retain(dd->keys[i].p)));
    }
    return list;
}

/* items(): a list of (key, value) tuples in insertion order */
static void *pat_dict_items(void *dict) {
    Obj *o = (Obj *)dict;
    DictData *dd = (DictData *)o->u.d;
    Obj *list = (Obj *)pat_list_new();
    if (dict_raw_keys(dd) && dd->kkind == dd->vkind) {
        /* keys and values of one raw kind: each pair a packed tuple (no
         * box for either) */
        ListData *ld = (ListData *)list->u.l;
        ld->cap = dd->len;
        ld->items = dd->len ? list_alloc('b', dd->len) : NULL;
        for (int64_t i = 0; i < dd->len; i++) {
            Obj *t = (Obj *)pat_list_new_k(dd->kkind);
            retag(t, TAG_TUPLE);
            ListData *td = (ListData *)t->u.l;
            td->cap = 2;
            td->items = list_alloc(td->kind, 2);
            list_slot_set(td, 0, slot_at(dd->keys, dd->kkind, i));
            list_slot_set(td, 1, slot_at(dd->values, dd->vkind, i));
            td->len = 2;
            ld->items[ld->len++] = slot_ptr(t);
        }
        return list;
    }
    for (int64_t i = 0; i < dd->len; i++) {
        int fk, fv;
        void *k = dict_key_box(dd, i, &fk);
        void *v = dict_val_box(dd, i, &fv);
        Slot pair[2] = { slot_ptr(fk ? k : pat_retain(k)), slot_ptr(fv ? v : pat_clone(v)) };
        list_take(list, pat_tuple_new(pair, 2));
    }
    return list;
}

static void *pat_dict_values(void *dict) {
    DictData *dd = (DictData *)((Obj *)dict)->u.d;
    Obj *list = (Obj *)pat_list_new_k(dd->vkind);
    ListData *ld = (ListData *)list->u.l;
    for (int64_t i = 0; i < dd->len; i++) {
        list_grow(ld);
        list_slot_set(ld, ld->len++, dict_raw_vals(dd) ? slot_at(dd->values, dd->vkind, i) : slot_ptr(pat_clone(dd->values[i].p)));
    }
    return list;
}

/* the index slot holding pair position `at`, of a key hashing to hv */
static uint64_t dict_slot(DictData *dd, uint64_t hv, int64_t at) {
    uint64_t mask = (uint64_t)dd->index_cap - 1;
    uint64_t h = hv & mask;
    while (dd->index[h].at != at) h = (h + 1) & mask;
    return h;
}

static uint64_t dict_key_hash(DictData *dd, int64_t at) {
    return dict_raw_keys(dd) ? raw_hash(dd->kkind, slot_at(dd->keys, dd->kkind, at).i) : value_hash(dd->keys[at].p);
}

/* empty slot i of the index, the entries after it in its probe run
 * moved back (backward shift: every key stays reachable from its
 * hash's slot, no tombstone) */
static void dict_index_delete(DictData *dd, uint64_t i) {
    uint64_t mask = (uint64_t)dd->index_cap - 1;
    for (uint64_t j = i;;) {
        j = (j + 1) & mask;
        if (dd->index[j].at < 0) break;
        uint64_t home = dd->index[j].h & mask;
        if (((j - home) & mask) >= ((j - i) & mask)) {
            dd->index[i] = dd->index[j];
            i = j;
        }
    }
    dd->index[i].at = -1;
}

/* d.remove(k) -> Option: the pair taken out (its key released, its
 * value the Some's), the later pairs moved down one place */
static void *pat_dict_remove(void *dict, void *key) {
    DictData *dd = (DictData *)((Obj *)dict)->u.d;
    int64_t at = dict_find(dd, key);
    if (at < 0) return pat_enum_new("Option", "None", NULL, 0);
    int64_t n = dd->len;
    dict_index_delete(dd, dict_slot(dd, dict_key_hash(dd, at), at));
    if ((n - 1 - at) * 4 >= dd->index_cap) {
        /* many pairs move: one pass over the index (no key read) */
        for (int64_t i = 0; i < dd->index_cap; i++) {
            if (dd->index[i].at > at) dd->index[i].at--;
        }
    } else {
        for (int64_t j = at + 1; j < n; j++) dd->index[dict_slot(dd, dict_key_hash(dd, j), j)].at = j - 1;
    }
    if (!dict_raw_keys(dd)) pat_release(dd->keys[at].p);
    /* a stored box passes to the Some; a raw value is boxed */
    int fresh;
    void *v = dict_val_box(dd, at, &fresh);
    size_t kw = kind_width(dd->kkind), vw = kind_width(dd->vkind);
    memmove((char *)dd->keys + (size_t)at * kw, (char *)dd->keys + (size_t)(at + 1) * kw, (size_t)(n - 1 - at) * kw);
    memmove((char *)dd->values + (size_t)at * vw, (char *)dd->values + (size_t)(at + 1) * vw, (size_t)(n - 1 - at) * vw);
    dd->len = n - 1;
    Slot one[1] = { slot_ptr(v) };
    return pat_enum_new("Option", "Some", one, 1);
}

/* d.clear(): every pair released in order (its key, then its value) */
static void pat_dict_clear(void *dict) {
    DictData *dd = (DictData *)((Obj *)dict)->u.d;
    int64_t n = dd->len;
    dd->len = 0;
    for (int64_t i = 0; i < dd->index_cap; i++) dd->index[i].at = -1;
    for (int64_t i = 0; i < n; i++) {
        if (!dict_raw_keys(dd)) pat_release(dd->keys[i].p);
        if (!dict_raw_vals(dd)) pat_release(dd->values[i].p);
    }
}

/* ----- sets ----- */

/* a set of a storage kind ('b' boxes, 'i'/'f'/'o'/'c' raw payloads) */
void *pat_set_new_k(int64_t kind) {
    Obj *o = box(TAG_SET);
    ListData *ld = (ListData *)malloc(sizeof(ListData));
    if (!ld) pat_panic_msg("out of memory");
    ld->items = NULL;
    ld->len = 0;
    ld->cap = 0;
    ld->kind = kind_tag((char)kind) >= 0 ? (char)kind : 'b';
    ld->index = NULL;
    ld->index_cap = 0;
    o->u.l = ld;
    return o;
}

/* ----- a set's hash index ----- */

static void set_index_insert(ListData *ld, int64_t at) {
    uint64_t mask = (uint64_t)ld->index_cap - 1;
    uint64_t hv = list_raw(ld) ? raw_hash(ld->kind, list_slot(ld, at).i) : value_hash(ld->items[at].p);
    uint64_t h = hv & mask;
    while (ld->index[h] >= 0) h = (h + 1) & mask;
    ld->index[h] = at;
}

/* make room for one more element (the index rebuilt when it grows) */
static void set_index_grow(ListData *ld) {
    if ((ld->len + 1) * 2 <= ld->index_cap) return;
    int64_t cap = ld->index_cap == 0 ? 16 : ld->index_cap * 2;
    while ((ld->len + 1) * 2 > cap) cap *= 2;
    free(ld->index);
    ld->index = (int64_t *)malloc((size_t)cap * sizeof(int64_t));
    if (!ld->index) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < cap; i++) ld->index[i] = -1;
    ld->index_cap = cap;
    for (int64_t i = 0; i < ld->len; i++) set_index_insert(ld, i);
}

/* the position of an element equal to `x`, or -1 */
/* the position of a raw element (elements stored raw), or -1 */
static int64_t set_find_bits(ListData *ld, int64_t bits) {
    if (ld->index_cap == 0) return -1;
    uint64_t mask = (uint64_t)ld->index_cap - 1;
    uint64_t h = raw_hash(ld->kind, bits) & mask;
    for (;;) {
        int64_t at = ld->index[h];
        if (at < 0) return -1;
        if (raw_equal(ld->kind, list_slot(ld, at).i, bits)) return at;
        h = (h + 1) & mask;
    }
}

static int64_t set_find(ListData *ld, void *x) {
    if (list_raw(ld)) {
        int64_t bits;
        if (!box_to_kind(x, ld->kind, &bits)) return -1;
        return set_find_bits(ld, bits);
    }
    if (ld->index_cap == 0) return -1;
    uint64_t mask = (uint64_t)ld->index_cap - 1;
    uint64_t h = value_hash(x) & mask;
    for (;;) {
        int64_t at = ld->index[h];
        if (at < 0) return -1;
        if (values_equal(ld->items[at].p, x)) return at;
        h = (h + 1) & mask;
    }
}

/* the position of a handed-over element (see pat_dict_put), or -1 */
static int64_t set_lookup(ListData *ld, int64_t tag, int64_t x) {
    if (tag < 0) return set_find(ld, (void *)x);
    if (list_raw(ld) && tag_kind(tag) == ld->kind) return set_find_bits(ld, x);
    void *b = box_of_bits(tag_kind(tag), x);
    int64_t at = set_find(ld, b);
    pat_release(b);
    return at;
}

/* s.add(x) for a raw x (absent elements only) */
void pat_set_add_raw(void *set, int64_t tag, int64_t bits) {
    ListData *ld = (ListData *)((Obj *)set)->u.l;
    if (set_lookup(ld, tag, bits) >= 0) return;
    list_grow(ld);
    set_index_grow(ld);
    list_slot_set(ld, ld->len, slot_of(ld->kind, tag, bits));
    set_index_insert(ld, ld->len);
    ld->len++;
}

static uint64_t set_elem_hash(ListData *ld, int64_t at) {
    return list_raw(ld) ? raw_hash(ld->kind, list_slot(ld, at).i) : value_hash(ld->items[at].p);
}

/* the index slot holding element position `at` */
static uint64_t set_slot(ListData *ld, int64_t at) {
    uint64_t mask = (uint64_t)ld->index_cap - 1;
    uint64_t h = set_elem_hash(ld, at) & mask;
    while (ld->index[h] != at) h = (h + 1) & mask;
    return h;
}

/* release the element at `at`: its slot emptied by backward shift, the
 * index's positions above it lowered, the later elements moved down */
static void set_take(ListData *ld, int64_t at) {
    uint64_t mask = (uint64_t)ld->index_cap - 1;
    int64_t n = ld->len;
    uint64_t i = set_slot(ld, at);
    for (uint64_t j = i;;) {
        j = (j + 1) & mask;
        if (ld->index[j] < 0) break;
        uint64_t home = set_elem_hash(ld, ld->index[j]) & mask;
        if (((j - home) & mask) >= ((j - i) & mask)) {
            ld->index[i] = ld->index[j];
            i = j;
        }
    }
    ld->index[i] = -1;
    if ((n - 1 - at) * 4 >= ld->index_cap) {
        for (int64_t h = 0; h < ld->index_cap; h++) {
            if (ld->index[h] > at) ld->index[h]--;
        }
    } else {
        for (int64_t k = at + 1; k < n; k++) ld->index[set_slot(ld, k)] = k - 1;
    }
    if (!list_raw(ld)) pat_release(ld->items[at].p);
    size_t w = kind_width(ld->kind);
    memmove((char *)ld->items + (size_t)at * w, (char *)ld->items + (size_t)(at + 1) * w, (size_t)(n - 1 - at) * w);
    ld->len = n - 1;
}

/* s.remove(x): every element equal to x released (a set literal keeps
 * duplicates); a BOXED bool, whether one was there */
static void *pat_set_remove(void *set, void *x) {
    ListData *ld = (ListData *)((Obj *)set)->u.l;
    int64_t at = set_find(ld, x);
    if (at >= 0) set_take(ld, at);
    return pat_box_bool(at >= 0);
}

/* s.clear(): every element released in order */
static void pat_set_clear(void *set) {
    ListData *ld = (ListData *)((Obj *)set)->u.l;
    int64_t n = ld->len;
    ld->len = 0;
    for (int64_t h = 0; h < ld->index_cap; h++) ld->index[h] = -1;
    if (!list_raw(ld)) {
        for (int64_t i = 0; i < n; i++) pat_release(ld->items[i].p);
    }
}

/* add: appends only if the element is not already present (dedup) */
void pat_set_add(void *set, void *elem) {
    Obj *o = (Obj *)set;
    ListData *ld = (ListData *)o->u.l;
    if (set_find(ld, elem) >= 0) return;
    pat_list_append(set, elem);
}

/* ----- enums ----- */

/* construct a variant; the payload array is copied (the caller's array is
 * a stack allocation) */
/* The variant table: each (enum, variant) once, with its interned names
 * and, for a variant without payload, its one value. Entries are
 * written once under the lock, before the count that publishes them;
 * the table does not move (a fixed capacity). */
typedef struct {
    const char *enum_name;
    const char *variant;
    Obj *unit;
} VariantEntry;

#define MAX_VARIANTS 16384
static VariantEntry g_variants[MAX_VARIANTS];
static int64_t g_nvariants = 0;

/* the interned copy of a name (variant names compare by pointer), NULL
 * without memory for it */
static const char *name_intern_locked(const char *s) {
    for (int64_t i = 0; i < g_nvariants; i++) {
        if (strcmp(g_variants[i].variant, s) == 0) return g_variants[i].variant;
        if (strcmp(g_variants[i].enum_name, s) == 0) return g_variants[i].enum_name;
    }
    return strdup(s);
}

static int64_t variant_intern_slow(const char *enum_name, const char *variant) {
    pat_core_lock();
    int64_t n = __atomic_load_n(&g_nvariants, __ATOMIC_ACQUIRE);
    for (int64_t i = 0; i < n; i++) {
        if (strcmp(g_variants[i].variant, variant) == 0 && strcmp(g_variants[i].enum_name, enum_name) == 0) {
            pat_core_unlock();
            return i;
        }
    }
    if (n == MAX_VARIANTS) {
        pat_core_unlock();
        pat_panic_msg("too many enum variants");
    }
    g_variants[n].enum_name = name_intern_locked(enum_name);
    g_variants[n].variant = name_intern_locked(variant);
    g_variants[n].unit = NULL;
    if (!g_variants[n].enum_name || !g_variants[n].variant) {
        pat_core_unlock();
        pat_panic_msg("out of memory");
    }
    __atomic_store_n(&g_nvariants, n + 1, __ATOMIC_RELEASE);
    pat_core_unlock();
    return n;
}

/* a per-thread cache from the (enum, variant) string addresses the
 * compiled code passes (constants: the same on every call) to the
 * variant's index — no string compare after the first time */
#define VCACHE 256
static PAT_TLS struct { const char *e, *v; int64_t vid; } t_vcache[VCACHE];

static int64_t variant_id(const char *enum_name, const char *variant) {
    size_t h = mix64((uintptr_t)enum_name ^ ((uintptr_t)variant << 1)) & (VCACHE - 1);
    if (t_vcache[h].e == enum_name && t_vcache[h].v == variant) return t_vcache[h].vid;
    int64_t vid = variant_intern_slow(enum_name, variant);
    t_vcache[h].e = enum_name;
    t_vcache[h].v = variant;
    t_vcache[h].vid = vid;
    return vid;
}

/* the prelude's variants at their constant indices */
static void variants_init(void) {
    variant_intern_slow("Option", "None");
    variant_intern_slow("Option", "Some");
    variant_intern_slow("Result", "Ok");
    variant_intern_slow("Result", "Err");
}

/* an enum value of a variant (index): one allocation for the box, the
 * data and the payload; a variant without payload is its one value */
static void *enum_new_v(int64_t vid, Slot *payload, int64_t npayload) {
    if (npayload == 0) {
        Obj *u = __atomic_load_n(&g_variants[vid].unit, __ATOMIC_ACQUIRE);
        if (u) return u;
        pat_core_lock();
        u = g_variants[vid].unit;
        if (!u) {
            u = (Obj *)malloc(sizeof(Obj) + sizeof(EnumData));
            if (!u) {
                pat_core_unlock();
                pat_panic_msg("out of memory");
            }
            u->tag = TAG_ENUM;
            u->rc = INT64_MAX / 4; /* immortal, like none */
            EnumData *ed = (EnumData *)(u + 1);
            ed->enum_name = g_variants[vid].enum_name;
            ed->variant = g_variants[vid].variant;
            ed->payload = NULL;
            ed->npayload = 0;
            ed->vid = vid;
            u->u.e = ed;
            __atomic_store_n(&g_variants[vid].unit, u, __ATOMIC_RELEASE);
        }
        pat_core_unlock();
        return u;
    }
    Obj *o = box_sized(TAG_ENUM, sizeof(Obj) + sizeof(EnumData) + (size_t)npayload * sizeof(Slot));
    EnumData *ed = (EnumData *)(o + 1);
    ed->enum_name = g_variants[vid].enum_name;
    ed->variant = g_variants[vid].variant;
    ed->npayload = npayload;
    ed->vid = vid;
    ed->payload = (Slot *)(ed + 1);
    memcpy(ed->payload, payload, (size_t)npayload * sizeof(Slot));
    o->u.e = ed;
    return o;
}

void *pat_enum_new(const char *enum_name, const char *variant, Slot *payload, int64_t npayload) {
    return enum_new_v(variant_id(enum_name, variant), payload, npayload);
}

/* the variant index of an enum value, or -1 */
static int64_t enum_vid(void *v) {
    Obj *o = (Obj *)v;
    return o->tag == TAG_ENUM ? ((EnumData *)o->u.e)->vid : -1;
}

/* is v an enum value of this variant (any enum)? — raw (match
 * patterns check the variant only, like the interpreter) */
uint8_t pat_enum_is_variant(void *v, const char *variant) {
    Obj *o = (Obj *)v;
    if (o->tag != TAG_ENUM) return 0;
    const char *have = ((EnumData *)o->u.e)->variant;
    return have == variant || strcmp(have, variant) == 0;
}

/* is v a Result Err? — raw (the backends' propagation test) */
uint8_t pat_result_is_err(void *v) { return enum_vid(v) == VID_ERR; }

/* the i-th payload value (for unwrapping / match) */
void *pat_enum_payload(void *v, int64_t i) {
    if (((Obj *)v)->tag != TAG_ENUM) {
        Text text;
        Out *f = text_open(&text);
        out_fmt(f, "TypeError: `?` on non-Result value of type %s", pat_type_name(v));
        pat_panic_msg(f->p);
    }
    Obj *o = (Obj *)v;
    EnumData *ed = (EnumData *)o->u.e;
    if (i < 0 || i >= ed->npayload) pat_panic_msg("IndexError: enum payload index out of bounds");
    return pat_retain(ed->payload[i].p);
}

/* Result constructors (the error channel is a Result value at the low
 * level: a `throws E` function returns Result[T, E]) */
void *pat_result_ok(void *v) {
    Slot arr[1] = { slot_ptr(v) };
    return enum_new_v(VID_OK, arr, 1);
}

void *pat_result_err(void *e) {
    Slot arr[1] = { slot_ptr(e) };
    return enum_new_v(VID_ERR, arr, 1);
}

/* ----- exceptions (builtin error types) ----- */

/* ValueError("msg") etc.: the message is the display of the argument
 * (like the interpreter's `to_display(&args[0].p)`) */
/* an error value: the message is displayed into it (borrowed: the
 * caller keeps its reference) */
void *pat_exception_new(const char *type_name, void *msg) {
    Obj *o = box(TAG_EXCEPTION);
    ExceptionData *xd = (ExceptionData *)calloc(1, sizeof(ExceptionData));
    if (!xd) pat_panic_msg("out of memory");
    xd->type_name = strdup(type_name);
    Text text;
    Out *f = text_open(&text);
    if (msg) display_to_stream(msg, f);
    text_close();
    xd->message = out_take(f);
    o->u.i = 0;
    o->u.x = xd;
    return o;
}

/* an error value from a message text (the message box is copied in and
 * released here: pat_exception_new borrows its message) */
void *exception_text(const char *type_name, const char *text) {
    void *msg = pat_box_str((char *)text);
    void *e = pat_exception_new(type_name, msg);
    pat_release(msg);
    return e;
}

/* ----- global variables (top-level bindings) -----
 * A name → value table. The entry point initializes the globals (by
 * running the top-level statements) before any function runs; functions
 * read/write them by name. */

typedef struct {
    char *name;
    void *value;
    /* a REPL session's cell for a scalar global ({bits, set}, owned by
     * the session; NULL: the value is the box above) and its kind */
    int64_t *cell;
    char kind;
} GlobalEntry;

static GlobalEntry *globals = NULL;
static int64_t globals_len = 0, globals_cap = 0;

/* the entry of a name, made (unbound) when absent */
static GlobalEntry *global_entry(const char *name) {
    for (int64_t i = 0; i < globals_len; i++) {
        if (strcmp(globals[i].name, name) == 0) return &globals[i];
    }
    if (globals_len == globals_cap) {
        globals_cap = globals_cap ? globals_cap * 2 : 8;
        globals = (GlobalEntry *)realloc(globals, (size_t)globals_cap * sizeof(GlobalEntry));
        if (!globals) pat_panic_msg("out of memory");
    }
    GlobalEntry *e = &globals[globals_len++];
    e->name = strdup(name);
    if (!e->name) pat_panic_msg("out of memory");
    e->value = NULL;
    e->cell = NULL;
    e->kind = 'b';
    return e;
}

/* an entry's value (retained), NULL when unbound */
static void *global_value(GlobalEntry *e) {
    if (e->cell) return e->cell[1] ? box_of_bits(e->kind, e->cell[0]) : NULL;
    return e->value ? pat_retain(e->value) : NULL;
}

void pat_global_set(const char *name, void *value) {
    GlobalEntry *e = global_entry(name);
    if (e->cell) {
        e->cell[0] = bits_of_box(value, e->kind);
        e->cell[1] = 1;
        return;
    }
    void *old = e->value;
    e->value = pat_retain(value);
    if (old) pat_release(old);
}

/* A REPL session's scalar global keeps its value in a cell of the
 * session's ({bits, set}), which its snippets load and store directly
 * (a compiled program's module data); the by-name functions read and
 * write the cell. The value bound so far moves into the cell when its
 * kind is the cell's (a cell of another kind starts unbound); a NULL
 * cell puts the value back in the table, boxed. */
void pat_global_cell(const char *name, int64_t *cell, int64_t kind) {
    GlobalEntry *e = global_entry(name);
    void *old = e->cell ? global_value(e) : e->value;
    e->value = NULL;
    e->cell = cell;
    e->kind = (char)kind;
    if (!cell) {
        e->value = old;
        return;
    }
    cell[1] = 0;
    if (old) {
        if (tag_kind((int64_t)((Obj *)old)->tag) == e->kind) {
            cell[0] = bits_of_box(old, e->kind);
            cell[1] = 1;
        }
        pat_release(old);
    }
}

/* The compiled program's globals by index (fixed at compile time: the
 * program's globals are known when it is compiled); the by-name table
 * above serves the REPL, whose snippets redefine globals. An unset
 * slot is NULL. */
static void **g_slots = NULL;
static int64_t g_slots_cap = 0;

void pat_global_set_i(int64_t i, void *value) {
    if (i >= g_slots_cap) {
        int64_t cap = g_slots_cap ? g_slots_cap : 16;
        while (cap <= i) cap *= 2;
        g_slots = (void **)realloc(g_slots, (size_t)cap * sizeof(void *));
        if (!g_slots) pat_panic_msg("out of memory");
        memset(g_slots + g_slots_cap, 0, (size_t)(cap - g_slots_cap) * sizeof(void *));
        g_slots_cap = cap;
    }
    void *old = g_slots[i];
    g_slots[i] = pat_retain(value);
    pat_release(old);
}

/* the global (retained); `name` names it in the error */
void *pat_global_get_i(int64_t i, const char *name) {
    if (i >= g_slots_cap || !g_slots[i]) {
        char msg[256];
        out_into(msg, sizeof msg, "NameError: undefined global `%s`", name);
        pat_panic_msg(msg);
    }
    return pat_retain(g_slots[i]);
}

/* the global (retained), NULL when none is bound (the notebook engine
 * reads the values its cells bound) */
void *pat_global_find(const char *name) {
    for (int64_t i = 0; i < globals_len; i++) {
        if (strcmp(globals[i].name, name) == 0) return global_value(&globals[i]);
    }
    return NULL;
}

void *pat_global_get(const char *name) {
    for (int64_t i = 0; i < globals_len; i++) {
        if (strcmp(globals[i].name, name) == 0) {
            void *v = global_value(&globals[i]);
            if (v) return v;
            break;
        }
    }
    char msg[256];
    out_into(msg, sizeof msg, "NameError: undefined global `%s`", name);
    pat_panic_msg(msg);
    return NULL;
}

/* ----- closures ----- */

/* closure_new(tramp, caps, ncaps, nargs, kinds) — create a closure over a
 * trampoline (the captures are copied: a shared-borrow snapshot); nargs and
 * kinds describe the trampoline's arguments after the captures (kinds is a
 * static codegen string) for pat_call_closure's checks */
void *pat_closure_new(void *tramp, void *direct, int64_t sig, Slot *caps, int64_t ncaps, int64_t nargs, const char *kinds) {
    Obj *o = box(TAG_FUNCTION);
    ClosureData *cd = (ClosureData *)calloc(1, sizeof(ClosureData));
    if (!cd) pat_panic_msg("out of memory");
    cd->tramp = tramp;
    cd->direct = direct;
    cd->sig = sig;
    cd->ncaps = ncaps;
    cd->caps = NULL;
    cd->name = NULL;
    cd->nargs = nargs;
    cd->kinds = (char *)kinds;
    if (ncaps > 0) {
        cd->caps = (Slot *)malloc((size_t)ncaps * sizeof(Slot));
        if (!cd->caps) pat_panic_msg("out of memory");
        memcpy(cd->caps, caps, (size_t)ncaps * sizeof(Slot));
        for (int64_t i = 0; i < ncaps; i++) pat_retain(cd->caps[i].p);
    }
    o->u.fn = cd;
    return o;
}

/* fn_new(tramp, direct, sig, name) — a function value: a closure over
 * a top-level function's trampoline, displayed `<fn name>` */
void *pat_fn_new(void *tramp, void *direct, int64_t sig, const char *name, int64_t nargs, const char *kinds) {
    Obj *o = box(TAG_FUNCTION);
    ClosureData *cd = (ClosureData *)calloc(1, sizeof(ClosureData));
    if (!cd) pat_panic_msg("out of memory");
    cd->tramp = tramp;
    cd->direct = direct;
    cd->sig = sig;
    cd->nargs = nargs;
    cd->kinds = (char *)kinds;
    cd->ncaps = 0;
    cd->caps = NULL;
    cd->name = strdup(name);
    if (!cd->name) pat_panic_msg("out of memory");
    o->u.fn = cd;
    return o;
}

/* call_closure(closure, args, nargs) — dispatch through the trampoline;
 * returns the lifted lambda function's return value (a Result — the
 * caller unwraps-or-propagates) */
/* the tag a kind byte expects, or -1 for "any" ('b') — a fixed-width
 * numeric's kind byte IS its tag (25..34) */
static int kind_expected_tag(unsigned char k) {
    switch (k) {
        case 'i': return TAG_INT;
        case 'f': return TAG_FLOAT;
        case 'o': return TAG_BOOL;
        case 'c': return TAG_CHAR;
        case 'p': return TAG_PTR;
        default:
            if (k >= 25 && k <= 34) return (int)k;
            return -1;
    }
}

static const char *kind_name(unsigned char k) {
    switch (k) {
        case 'i': return "int";
        case 'f': return "float";
        case 'o': return "bool";
        case 'c': return "char";
        case 'p': return "ptr";
        default:
            if (k >= 25 && k <= 34) return num_name((int)k);
            return "a boxed value";
    }
}

void *pat_call_closure(void *closure, Slot *args, int64_t nargs) {
    Obj *o = (Obj *)closure;
    if (o->tag != TAG_FUNCTION) pat_panic_msg("TypeError: value is not callable");
    ClosureData *cd = (ClosureData *)o->u.fn;
    /* a dynamic call checks the arguments against the callee's declared
     * kinds, so a mismatch panics with a message instead of the callee
     * reading a box as another layout (a segfault) */
    if (cd->kinds != NULL) {
        char msg[256];
        /* bits 40/41 of nargs are the var-writeback flags, not a count */
        int64_t n = nargs & ~(((int64_t)1 << 40) | ((int64_t)1 << 41));
        if (n != cd->nargs) {
            out_into(msg, sizeof msg, "TypeError: dynamic call to `%s`: expected %lld argument(s), got %lld",
                     cd->name ? cd->name : "?", (long long)cd->nargs, (long long)n);
            pat_panic_msg(msg);
        }
        for (int64_t i = 0; i < n; i++) {
            unsigned char k = (unsigned char)cd->kinds[i];
            int want = kind_expected_tag(k);
            if (want < 0) continue;
            void *a = args[i].p;
            int got = (a != NULL) ? ((Obj *)a)->tag : -1;
            if (got != want) {
                out_into(msg, sizeof msg, "TypeError: dynamic call to `%s`: argument %lld is %s, expected %s",
                         cd->name ? cd->name : "?", (long long)(i + 1), tag_name((uint64_t)got), kind_name(k));
                pat_panic_msg(msg);
            }
        }
    }
    PatTrampFn tramp = (PatTrampFn)cd->tramp;
    return p_of(tramp(cd->caps, args, nargs));
}

/* the error type name of a raised value (exception type or class name) */
static const char *pat_error_type_name(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_EXCEPTION) return ((ExceptionData *)o->u.x)->type_name;
    if (o->tag == TAG_CLASS) return ((ClassData *)o->u.c)->class_name;
    return pat_type_name(v);
}

/* is the raised value of this error type? — raw (handler match) */
uint8_t pat_error_is(void *v, const char *type_name) {
    return strcmp(pat_error_type_name(v), type_name) == 0;
}

/* ----- generic indexing / iteration / membership ----- */

/* v[key]: lists and strings take an int index (negative counts from the
 * end); dicts take any key (KeyError if missing) */
void *pat_unwrap_or_pass(void *v);

void *pat_index_get(void *v, void *key) {
    Obj *o = (Obj *)v;
    /* a user `operator []` (the Index trait impl of a class) */
    if (o->tag == TAG_CLASS) {
        void *r = pat_trait_binop(v, key, "Index", "[]");
        void *out = pat_unwrap_or_pass(r);
        pat_release(r);
        return out;
    }
    if (o->tag == TAG_RANGE) return pat_box_int(range_at((RangeData *)o->u.rg, pat_unbox_int(key)));
    if (o->tag == TAG_LIST || o->tag == TAG_TUPLE) {
        int64_t i = pat_unbox_int(key);
        return pat_list_get(v, i);
    }
    if (o->tag == TAG_DICT) return pat_dict_get(v, key);
    if (o->tag == TAG_STR) return str_box_char(o, pat_unbox_int(key));
    if (o->tag == TAG_SIMD) return pat_index_get_i(v, pat_unbox_int(key));
    pat_panic_msg("TypeError: value is not indexable");
    return NULL;
}

/* v[key] = value: lists take an int index; dicts update-or-append */
void pat_index_set(void *v, void *key, void *value) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_LIST) {
        int64_t i = pat_unbox_int(key);
        ListData *ld = (ListData *)o->u.l;
        if (i < 0) i = ld->len + i;
        if (i < 0 || i >= ld->len) pat_panic_msg("IndexError: list index out of bounds");
        if (list_raw(ld)) {
            list_slot_set(ld, i, slot_bits(bits_of_box(value, ld->kind)));
            return;
        }
        void *old = ld->items[i].p;
        ld->items[i] = slot_ptr(pat_retain(value));
        pat_release(old);
        return;
    }
    if (o->tag == TAG_DICT) {
        pat_dict_set(v, key, value);
        return;
    }
    pat_panic_msg("TypeError: cannot index-assign this value");
}

/* a class or enum value with a `next` method: an iterator */
static int is_iterator(Obj *o) {
    if (tag_is_ext(o->tag)) return pat_ext_is_iterator(o);
    const char *tn = (o->tag == TAG_CLASS || o->tag == TAG_ENUM) ? dispatch_type_name(o) : NULL;
    return tn && method_lookup(tn, "next") != NULL;
}

int64_t pat_iter_len(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_LIST || o->tag == TAG_TUPLE) return ((ListData *)o->u.l)->len;
    if (o->tag == TAG_DICT) return ((DictData *)o->u.d)->len;
    if (o->tag == TAG_SET) return ((ListData *)o->u.l)->len;
    if (o->tag == TAG_STR) return str_meta(o)->cps;
    if (o->tag == TAG_RANGE) return range_len((RangeData *)o->u.rg);
    if (o->tag == TAG_SIMD) return ((SimdData *)o->u.l)->n;
    if (is_iterator(o)) return -1;
    pat_panic_msg("TypeError: value is not iterable");
    return 0;
}

void *pat_iter_get(void *v, int64_t i);

/* an `Iterable[T]`'s next item, as an Option box: an iterator's
 * `next()`, else the i-th item while i is below its length */
void *pat_iter_next(void *v, int64_t i) {
    /* a generator: the error it fails with leaves the program here, as
     * an error the compiled code cannot propagate does (pat_raise_obj:
     * the runtime's dynamic iteration has no error channel) */
    if (tag_is_ext(((Obj *)v)->tag) && pat_ext_is_iterator(v)) {
        void *r = pat_ext_next(v);
        if (pat_result_is_err(r)) pat_raise_obj(pat_enum_payload(r, 0));
        void *opt = pat_unwrap(r);
        pat_release(r);
        return opt;
    }
    if (is_iterator((Obj *)v)) {
        void *r = pat_call_method(v, "next", NULL, 0);
        void *opt = pat_unwrap(r);
        pat_release(r);
        return opt;
    }
    if (i >= pat_iter_len(v)) return pat_enum_new("Option", "None", NULL, 0);
    Slot one[1] = { slot_ptr(pat_iter_get(v, i)) };
    return pat_enum_new("Option", "Some", one, 1);
}

/* the i-th iterated item: list/set element, dict key, string character
 * (a `char`, like indexing — the checker types it so), or file line */
void *pat_iter_get(void *v, int64_t i) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_SIMD) return pat_index_get_i(v, i);
    if (o->tag == TAG_LIST || o->tag == TAG_TUPLE) return pat_list_get(v, i);
    if (o->tag == TAG_DICT) {
        int fresh;
        void *k = dict_key_box((DictData *)o->u.d, i, &fresh);
        return fresh ? k : pat_retain(k);
    }
    if (o->tag == TAG_SET) return pat_list_get(v, i);
    if (o->tag == TAG_STR) {
        StrMeta *m = str_meta(o);
        if (m->bytes == m->cps) return pat_box_char((unsigned char)o->u.s[i]);
        return pat_box_char((int64_t)str_codepoint_at(o->u.s, m->bytes, i));
    }
    if (o->tag == TAG_RANGE) return pat_box_int(range_at((RangeData *)o->u.rg, i));
    pat_panic_msg("TypeError: value is not iterable");
    return NULL;
}

/* the i-th iterated item as payload bits of `tag` (a list or tuple:
 * raw storage or a box converted; a string: the code point) */
int64_t pat_iter_get_raw(void *v, int64_t i, int64_t tag) {
    void *d = v;
    Obj *o = (Obj *)d;
    if (o->tag == TAG_LIST || o->tag == TAG_TUPLE || o->tag == TAG_SET) return pat_list_get_raw(d, i, tag);
    if (o->tag == TAG_RANGE) return bits_convert(range_at((RangeData *)o->u.rg, i), 'i', tag_kind(tag));
    if (o->tag == TAG_DICT) {
        DictData *dd = (DictData *)o->u.d;
        if (dict_raw_keys(dd)) return bits_convert(slot_at(dd->keys, dd->kkind, i).i, dd->kkind, tag_kind(tag));
    }
    void *b = pat_iter_get(v, i);
    int64_t bits = bits_of_box(b, tag_kind(tag));
    pat_release(b);
    return bits;
}


static void *enum_payload0(void *v);

/* x in v / v.contains(x): strings (substring), lists/sets (element),
 * dicts (key), iterators (an item) */
void *pat_contains(void *v, void *x) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_STR) {
        Obj *xo = (Obj *)x;
        /* a char: its UTF-8 sequence as a substring */
        if (xo->tag == TAG_CHAR) {
            char buf[5];
            cp_to_utf8((uint32_t)xo->u.i, buf);
            return pat_box_bool(strstr(o->u.s, buf) != NULL);
        }
        if (xo->tag != TAG_STR) pat_panic_msg("TypeError: 'in <string>' requires a string or a char as the left operand");
        return pat_str_contains(v, x);
    }
    if (o->tag == TAG_SET) return pat_box_bool(set_find((ListData *)o->u.l, x) >= 0);
    /* a tuple (one a generic searches): its fields, as a list's items */
    if (o->tag == TAG_LIST || o->tag == TAG_TUPLE) {
        ListData *ld = (ListData *)o->u.l;
        for (int64_t i = 0; i < ld->len; i++) {
            int fresh;
            void *iv = list_item_box(ld, i, &fresh);
            int eq = values_equal(iv, x);
            if (fresh) pat_release(iv);
            if (eq) return pat_box_bool(1);
        }
        return pat_box_bool(0);
    }
    if (o->tag == TAG_DICT) return pat_dict_contains(v, x);
    if (o->tag == TAG_RANGE) {
        Obj *xo = (Obj *)x;
        return pat_box_bool(xo->tag == TAG_INT && range_contains((RangeData *)o->u.rg, xo->u.i));
    }
    if (is_iterator(o)) {
        /* an iterator: its items taken up to the first equal one */
        for (;;) {
            void *opt = pat_iter_next(v, 0);
            int64_t vid = enum_vid(opt);
            int eq = vid == VID_SOME && values_equal(enum_payload0(opt), x);
            pat_release(opt);
            if (vid != VID_SOME || eq) return pat_box_bool(eq);
        }
    }
    pat_panic_msg("TypeError: argument of `in` is not a container");
    return NULL;
}

/* ----- chars ----- */

void *pat_box_char(int64_t cp) {
    if (cp >= 0 && cp < 256) return &g_small_chars[cp];
    Obj *o = box(TAG_CHAR);
    o->u.i = cp;
    return o;
}

/* char(v): char -> char, a single-character string -> char, an int ->
 * the char with that code point */
void *pat_char(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_CHAR) return pat_retain(v);
    if (o->tag == TAG_STR) {
        StrMeta *m = str_meta(o);
        if (m->cps == 1) return pat_box_char((int64_t)str_codepoint_at(o->u.s, m->bytes, 0));
        pat_panic_msg("TypeError: cannot convert to char: not a single character");
    }
    if (o->tag == TAG_INT) {
        uint32_t cp = (uint32_t)o->u.i;
        if (o->u.i >= 0 && cp <= 0x10FFFF && !(cp >= 0xD800 && cp <= 0xDFFF)) {
            return pat_box_char(o->u.i);
        }
        pat_panic_msg("TypeError: not a valid char code point");
    }
    pat_panic_msg("TypeError: cannot convert to char");
    return NULL;
}

/* ----- Option / Result methods + `?` / `with` unwrapping ----- */

static int enum_is(void *v, const char *enum_name, const char *variant) {
    Obj *o = (Obj *)v;
    if (o->tag != TAG_ENUM) return 0;
    EnumData *ed = (EnumData *)o->u.e;
    return strcmp(ed->enum_name, enum_name) == 0 && strcmp(ed->variant, variant) == 0;
}

static void *enum_payload0(void *v) {
    EnumData *ed = (EnumData *)((Obj *)v)->u.e;
    return ed->npayload > 0 ? ed->payload[0].p : pat_box_none();
}

void *pat_is_some(void *v) { return pat_box_bool(enum_is(v, "Option", "Some")); }
void *pat_is_none(void *v) { return pat_box_bool(enum_is(v, "Option", "None")); }
void *pat_is_ok(void *v) { return pat_box_bool(enum_is(v, "Result", "Ok")); }
void *pat_is_err(void *v) { return pat_box_bool(enum_is(v, "Result", "Err")); }

/* ----- higher-order collection/Option/Result methods -----
 * These take a closure argument and call it via pat_call_closure (the
 * lifted lambda is Result-returning); pat_unwrap yields the payload —
 * a raise in the closure is reported at the boundary (uncatchable,
 * like throwing methods). Registered at startup; dispatched through
 * pat_call_method. */

/* call a closure and unwrap its Result (Ok -> payload; Err -> raise) */
static void *call_closure_unwrap(void *f, Slot *args, int64_t nargs) {
    void *r = pat_call_closure(f, args, nargs);
    void *v = pat_unwrap(r);
    pat_release(r);
    return v;
}

/* list.map(f) -> list */
static void *pat_list_map(void *self, Slot *args, int64_t nargs) {
    if (nargs != 1) pat_panic_msg("TypeError: map() takes 1 argument");
    void *f = args[0].p;
    ListData *ld = (ListData *)((Obj *)self)->u.l;
    void *out = pat_list_new();
    for (int64_t i = 0; i < ld->len; i++) {
        int fresh;
        Slot one[1] = { slot_ptr(list_item_box(ld, i, &fresh)) };
        list_take(out, call_closure_unwrap(f, one, 1));
        if (fresh) pat_release(one[0].p);
    }
    return pat_result_ok(out);
}

/* list.filter(f) -> list (keeps items where f(item) is truthy) */
static void *pat_list_filter(void *self, Slot *args, int64_t nargs) {
    if (nargs != 1) pat_panic_msg("TypeError: filter() takes 1 argument");
    void *f = args[0].p;
    ListData *ld = (ListData *)((Obj *)self)->u.l;
    void *out = pat_list_new_k(ld->kind);
    for (int64_t i = 0; i < ld->len; i++) {
        int fresh;
        Slot one[1] = { slot_ptr(list_item_box(ld, i, &fresh)) };
        void *r = call_closure_unwrap(f, one, 1);
        if (pat_truthy(r)) pat_list_append(out, one[0].p);
        pat_release(r);
        if (fresh) pat_release(one[0].p);
    }
    return pat_result_ok(out);
}

/* list.fold(init, f) -> acc */
static void *pat_list_fold(void *self, Slot *args, int64_t nargs) {
    if (nargs != 2) pat_panic_msg("TypeError: fold() takes 2 arguments (init, f)");
    void *acc = pat_retain(args[0].p);
    void *f = args[1].p;
    ListData *ld = (ListData *)((Obj *)self)->u.l;
    for (int64_t i = 0; i < ld->len; i++) {
        int fresh;
        Slot two[2] = { slot_ptr(acc), slot_ptr(list_item_box(ld, i, &fresh)) };
        void *next = call_closure_unwrap(f, two, 2);
        if (fresh) pat_release(two[1].p);
        pat_release(acc);
        acc = next;
    }
    return pat_result_ok(acc);
}

/* Option.map(f) -> Option */
static void *pat_option_map(void *self, Slot *args, int64_t nargs) {
    if (nargs != 1) pat_panic_msg("TypeError: map() takes 1 argument");
    void *f = args[0].p;
    if (enum_is(self, "Option", "None")) return pat_result_ok(pat_retain(self));
    Slot one[1] = { slot_ptr(enum_payload0(self)) };
    void *r = call_closure_unwrap(f, one, 1);
    Slot arr[1] = { slot_ptr(r) };
    return pat_result_ok(pat_enum_new("Option", "Some", arr, 1));
}

/* Option.and_then(f) -> Option (f returns an Option) */
static void *pat_option_and_then(void *self, Slot *args, int64_t nargs) {
    if (nargs != 1) pat_panic_msg("TypeError: and_then() takes 1 argument");
    void *f = args[0].p;
    if (enum_is(self, "Option", "None")) return pat_result_ok(pat_retain(self));
    Slot one[1] = { slot_ptr(enum_payload0(self)) };
    return pat_result_ok(call_closure_unwrap(f, one, 1));
}

/* Option.or_else(f) -> T (Some -> the payload; None -> f()) */
static void *pat_option_or_else(void *self, Slot *args, int64_t nargs) {
    if (nargs != 1) pat_panic_msg("TypeError: or_else() takes 1 argument");
    void *f = args[0].p;
    if (enum_is(self, "Option", "Some")) return pat_result_ok(pat_retain(enum_payload0(self)));
    return pat_result_ok(call_closure_unwrap(f, NULL, 0));
}

/* Result.map(f) -> Result */
static void *pat_result_map(void *self, Slot *args, int64_t nargs) {
    if (nargs != 1) pat_panic_msg("TypeError: map() takes 1 argument");
    void *f = args[0].p;
    if (enum_is(self, "Result", "Err")) return pat_result_ok(pat_retain(self));
    Slot one[1] = { slot_ptr(enum_payload0(self)) };
    void *r = call_closure_unwrap(f, one, 1);
    return pat_result_ok(pat_result_ok(r));
}

/* Result.map_err(f) -> Result */
static void *pat_result_map_err(void *self, Slot *args, int64_t nargs) {
    if (nargs != 1) pat_panic_msg("TypeError: map_err() takes 1 argument");
    void *f = args[0].p;
    if (enum_is(self, "Result", "Ok")) return pat_result_ok(pat_retain(self));
    Slot one[1] = { slot_ptr(enum_payload0(self)) };
    void *r = call_closure_unwrap(f, one, 1);
    return pat_result_ok(pat_result_err(r));
}

/* Result.and_then(f) -> Result (f returns a Result) */
static void *pat_result_and_then(void *self, Slot *args, int64_t nargs) {
    if (nargs != 1) pat_panic_msg("TypeError: and_then() takes 1 argument");
    void *f = args[0].p;
    if (enum_is(self, "Result", "Err")) return pat_result_ok(pat_retain(self));
    Slot one[1] = { slot_ptr(enum_payload0(self)) };
    return pat_result_ok(call_closure_unwrap(f, one, 1));
}

/* the stdlib's C methods, with the method signature the dispatch
 * table holds (words in and out, like a compiled method). Bit 40 of
 * nargs (the call site asks a compiled trampoline for changed `var`
 * arguments back) is masked here: these C builtins count their
 * arguments plainly. */
#define WORD_METHOD(f) \
    static Word f##_w(Word self, Slot *args, int64_t nargs) { return w_of(f(p_of(self), args, nargs & ~(((int64_t)1 << 40) | ((int64_t)1 << 41)))); }
WORD_METHOD(pat_list_map)
WORD_METHOD(pat_list_filter)
WORD_METHOD(pat_list_fold)
WORD_METHOD(pat_option_map)
WORD_METHOD(pat_option_and_then)
WORD_METHOD(pat_option_or_else)
WORD_METHOD(pat_result_map)
WORD_METHOD(pat_result_map_err)
WORD_METHOD(pat_result_and_then)

/* The value model's own tables: the shared small boxes, the prelude's
 * variants, the methods that take a closure. Run once, before the first
 * box and before the program's registrations, whose method of the same
 * name replaces one of these (platform.c, pat_init_once). */
void pat_core_init(void) {
    small_boxes_init();
    variants_init();
    pat_register_method("list", "map", pat_list_map_w);
    pat_register_method("list", "filter", pat_list_filter_w);
    pat_register_method("list", "fold", pat_list_fold_w);
    pat_register_method("Option", "map", pat_option_map_w);
    pat_register_method("Option", "and_then", pat_option_and_then_w);
    pat_register_method("Option", "or_else", pat_option_or_else_w);
    pat_register_method("Result", "map", pat_result_map_w);
    pat_register_method("Result", "map_err", pat_result_map_err_w);
    pat_register_method("Result", "and_then", pat_result_and_then_w);
}

void format_error(void *e, Out *f);

/* unwrap: Option -> panic on None; Result -> panic on Err, a fault
 * (RuntimeError) carrying the error's report: the error leaves the
 * declared channel here */
void *pat_unwrap(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_ENUM) {
        EnumData *ed = (EnumData *)o->u.e;
        if ((ed->vid == VID_NONE || ed->vid == VID_SOME)) {
            if (ed->vid == VID_SOME) return pat_retain(enum_payload0(v));
            pat_panic_msg("RuntimeError: called unwrap() on None");
        }
        if ((ed->vid == VID_OK || ed->vid == VID_ERR)) {
            if (ed->vid == VID_OK) return pat_retain(enum_payload0(v));
            Text text;
            Out *f = text_open(&text);
            out_str(f, "RuntimeError: called unwrap() on Err: ");
            format_error(enum_payload0(v), f);
            pat_panic_msg(f->p);
        }
    }
    pat_panic_msg("AttributeError: value has no unwrap()");
    return NULL;
}

/* unwrap-or-pass: a Result Ok yields its payload; anything else (a raw
 * builtin value, an Err is NOT passed through — see below) passes through
 * unchanged. Used by the binop call sites: operator impls are always
 * Result-returning, but builtin operands (int + int, ...) produce raw
 * values, so the call site unwraps-or-propagates uniformly. An Err
 * propagates via pat_raise_obj (the declared channel). */
void *pat_unwrap_or_pass(void *v) {
    int64_t vid = enum_vid(v);
    if (vid == VID_OK) return pat_retain(enum_payload0(v));
    if (vid == VID_ERR) pat_raise_obj(enum_payload0(v)); /* no unwinding yet: boundary */
    return pat_retain(v);
}

/* expect(msg): Option -> panic `RuntimeError: <msg>`; Result -> panic
 * `RuntimeError: <msg>: <the error's report>` */
void *pat_expect(void *v, void *msg) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_ENUM) {
        EnumData *ed = (EnumData *)o->u.e;
        if ((ed->vid == VID_NONE || ed->vid == VID_SOME)) {
            if (ed->vid == VID_SOME) return pat_retain(enum_payload0(v));
            Text text;
            Out *f = text_open(&text);
            out_str(f, "RuntimeError: ");
            display_to_stream(msg, f);
            pat_panic_msg(f->p);
        }
        if ((ed->vid == VID_OK || ed->vid == VID_ERR)) {
            if (ed->vid == VID_OK) return pat_retain(enum_payload0(v));
            Text text;
            Out *f = text_open(&text);
            out_str(f, "RuntimeError: ");
            display_to_stream(msg, f);
            out_str(f, ": ");
            format_error(enum_payload0(v), f);
            pat_panic_msg(f->p);
        }
    }
    pat_panic_msg("AttributeError: value has no expect()");
    return NULL;
}

/* unwrap/expect on the bad variant of an enum held by layout: the
 * payload box comes straight out of the aggregate — no enum box is
 * built. vid is the bad variant's (VID_NONE or VID_ERR); msg NULL for
 * unwrap. The messages are pat_unwrap's / pat_expect's, byte for byte. */
void *pat_unwrap_bad(int64_t vid, void *payload, void *msg) {
    Text text;
    Out *f = text_open(&text);
    if (vid == VID_ERR) {
        if (msg) {
            out_str(f, "RuntimeError: ");
            display_to_stream(msg, f);
            out_str(f, ": ");
        } else {
            out_str(f, "RuntimeError: called unwrap() on Err: ");
        }
        format_error(payload, f);
    } else {
        if (msg) {
            out_str(f, "RuntimeError: ");
            display_to_stream(msg, f);
        } else {
            out_str(f, "RuntimeError: called unwrap() on None");
        }
    }
    pat_panic_msg(f->p);
    return NULL;
}

void *pat_unwrap_or(void *v, void *dflt) {
    if (enum_is(v, "Option", "Some") || enum_is(v, "Result", "Ok")) return pat_retain(enum_payload0(v));
    return pat_retain(dflt);
}

/* `?` (Propagate): Result Ok -> payload, Err -> raise, non-Result ->
 * TypeError (like the interpreter) */
void *pat_propagate(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_ENUM) {
        EnumData *ed = (EnumData *)o->u.e;
        if ((ed->vid == VID_OK || ed->vid == VID_ERR)) {
            if (ed->vid == VID_OK) return pat_retain(enum_payload0(v));
            if (ed->vid == VID_ERR) {
                pat_raise_obj(enum_payload0(v)); /* no unwinding yet: boundary */
                return pat_box_none();
            }
        }
    }
    Text text;
    Out *f = text_open(&text);
    out_fmt(f, "TypeError: `?` on non-Result value of type %s", pat_type_name(v));
    pat_panic_msg(f->p);
    return NULL;
}

/* `with` (LetUnwrap): Result Ok -> payload, Err -> raise, non-Result ->
 * the value as-is (RAII) */
void *pat_with_unwrap(void *v) {
    Obj *o = (Obj *)v;
    if (o->tag == TAG_ENUM) {
        EnumData *ed = (EnumData *)o->u.e;
        if ((ed->vid == VID_OK || ed->vid == VID_ERR)) {
            if (ed->vid == VID_OK) return pat_retain(enum_payload0(v));
            if (ed->vid == VID_ERR) {
                pat_raise_obj(enum_payload0(v)); /* no unwinding yet: boundary */
                return pat_box_none();
            }
        }
    }
    return pat_retain(v);
}

/* The wasm target (WASI preview 1, one thread) has no threads, no
 * stack switching and no sockets: the thread pool, the async executor
 * and std.net are left out, and so is std.python (no dlopen). A
 * program that uses them fails to link, and patc names the feature. */

/* The builtin collection/str/Option/Result methods, dispatched on the
 * receiver's tag (the checker has already resolved the method; a user
 * method with the same name was found in g_methods first). Every
 * builtin returns a Result (the call site unwrap-or-propagates).
 * Returns NULL when the receiver's type has no such builtin method. */
void *builtin_method_dispatch(void *recv, const char *name, Slot *args, int64_t nargs) {
    Obj *o = (Obj *)recv;
    (void)nargs;
    if (o->tag == TAG_SIMD) {
        if (strcmp(name, "sum") == 0) return pat_result_ok(simd_reduce(o, '+'));
        if (strcmp(name, "min") == 0) return pat_result_ok(simd_reduce(o, 'm'));
        if (strcmp(name, "max") == 0) return pat_result_ok(simd_reduce(o, 'M'));
        if (strcmp(name, "maximum") == 0) return pat_result_ok(simd_extreme(o, (Obj *)args[0].p, 1));
        if (strcmp(name, "minimum") == 0) return pat_result_ok(simd_extreme(o, (Obj *)args[0].p, 0));
        if (strcmp(name, "saturating_add") == 0) return pat_result_ok(simd_saturating(o, (Obj *)args[0].p, '+'));
        if (strcmp(name, "saturating_sub") == 0) return pat_result_ok(simd_saturating(o, (Obj *)args[0].p, '-'));
        if (strcmp(name, "shift_lanes") == 0) return pat_result_ok(simd_shift_lanes(o, lane_bits((Obj *)args[0].p)));
        if (strcmp(name, "swap_bytes") == 0) return pat_result_ok(simd_swap_bytes(o));
        if (strcmp(name, "rotate_left") == 0) return pat_result_ok(simd_rotate(o, ((Obj *)args[0].p)->u.i, 1));
        if (strcmp(name, "rotate_right") == 0) return pat_result_ok(simd_rotate(o, ((Obj *)args[0].p)->u.i, 0));
    }
    /* the truncated remainder (the dividend's sign) on `int` and the
     * integer kinds: `%` floors */
    if ((o->tag == TAG_INT || IS_NUM_INT_TAG(o->tag)) && strcmp(name, "rem") == 0) {
        Obj *y = (Obj *)args[0].p;
        if (y->u.i == 0) pat_panic_msg("RuntimeError: division by zero");
        if (o->tag == TAG_U64) return pat_result_ok(box_num_int(TAG_U64, (int64_t)((uint64_t)o->u.i % (uint64_t)y->u.i)));
        int64_t r = y->u.i == -1 ? 0 : o->u.i % y->u.i;
        return pat_result_ok(o->tag == TAG_INT ? pat_box_int(r) : box_num_int((int64_t)o->tag, r));
    }
    if ((o->tag == TAG_INT || IS_NUM_INT_TAG(o->tag)) && strcmp(name, "swap_bytes") == 0) {
        int64_t r = swap_bits((int64_t)o->tag, o->u.i);
        return pat_result_ok(o->tag == TAG_INT ? pat_box_int(r) : box_num_int((int64_t)o->tag, r));
    }
    /* the bits rotated (the count modulo the width) */
    if ((o->tag == TAG_INT || IS_NUM_INT_TAG(o->tag)) && strncmp(name, "rotate_", 7) == 0) {
        int64_t r = rotate_bits((int64_t)o->tag, o->u.i, ((Obj *)args[0].p)->u.i, strcmp(name + 7, "left") == 0);
        return pat_result_ok(o->tag == TAG_INT ? pat_box_int(r) : box_num_int((int64_t)o->tag, r));
    }
    /* the high half of the double-width product */
    if ((o->tag == TAG_INT || IS_NUM_INT_TAG(o->tag)) && strcmp(name, "mul_high") == 0) {
        int64_t x = o->u.i, y = ((Obj *)args[0].p)->u.i, r;
        if (o->tag == TAG_U64) r = (int64_t)(uint64_t)(((unsigned __int128)(uint64_t)x * (uint64_t)y) >> 64);
        else if (o->tag == TAG_INT) r = (int64_t)(((__int128)x * y) >> 64);
        else if (num_signed((int64_t)o->tag)) r = (x * y) >> num_bits((int64_t)o->tag); /* below 2^62: exact */
        else r = (int64_t)(((uint64_t)x * (uint64_t)y) >> num_bits((int64_t)o->tag));
        return pat_result_ok(o->tag == TAG_INT ? pat_box_int(r) : box_num_int((int64_t)o->tag, r));
    }
    /* explicit wrapping arithmetic on `int` and the integer kinds */
    if ((o->tag == TAG_INT || IS_NUM_INT_TAG(o->tag)) && strncmp(name, "wrapping_", 9) == 0) {
        const char *w = name + 9;
        if (strcmp(w, "add") == 0) return pat_result_ok(wrapping_op(o, (Obj *)args[0].p, '+'));
        if (strcmp(w, "sub") == 0) return pat_result_ok(wrapping_op(o, (Obj *)args[0].p, '-'));
        if (strcmp(w, "mul") == 0) return pat_result_ok(wrapping_op(o, (Obj *)args[0].p, '*'));
        if (strcmp(w, "neg") == 0) return pat_result_ok(wrapping_op(o, NULL, 'n'));
    }
    /* a float's encoding, as the unsigned type of its width */
    if ((o->tag == TAG_FLOAT || IS_NUM_FLOAT_TAG(o->tag)) && strcmp(name, "to_bits") == 0)
        return pat_result_ok(box_num_int(o->tag == TAG_FLOAT ? TAG_U64 : o->tag == TAG_F32 ? TAG_U32 : TAG_U16, pat_float_to_bits(recv)));
    /* every Clone value: a deep copy (a user `clone` method is found
     * before this dispatch) */
    if (strcmp(name, "clone") == 0 && o->tag != TAG_ARC) return pat_result_ok(pat_clone(recv));
    if (tag_is_ext(o->tag)) return pat_ext_method(recv, name, args);
    switch (o->tag) {
    case TAG_LIST:
        if (strcmp(name, "append") == 0) { pat_list_append(recv, args[0].p); return pat_result_ok(pat_box_none()); }
        if (strcmp(name, "get") == 0) return pat_result_ok(pat_list_get_opt(recv, pat_unbox_int(args[0].p)));
        if (strcmp(name, "pop") == 0) return pat_result_ok(pat_list_pop(recv));
        /* l.reserve(n): capacity is the typed code's (runtime/core/list.pat) */
        if (strcmp(name, "reserve") == 0) return pat_result_ok(pat_box_none());
        if (strcmp(name, "clear") == 0) {
            while (((ListData *)o->u.l)->len > 0) pat_release(pat_list_pop(recv));
            return pat_result_ok(pat_box_none());
        }
        if (strcmp(name, "swap") == 0) {
            /* l.swap(i, j): exchange two elements in place (no copy) */
            ListData *ld = (ListData *)o->u.l;
            int64_t i = list_index(ld, pat_unbox_int(args[0].p)), j = list_index(ld, pat_unbox_int(args[1].p));
            Slot t = list_slot(ld, i);
            list_slot_set(ld, i, list_slot(ld, j));
            list_slot_set(ld, j, t);
            return pat_result_ok(pat_box_none());
        }
        if (strcmp(name, "contains") == 0) return pat_result_ok(pat_contains(recv, args[0].p));
        if (strcmp(name, "len") == 0) return pat_result_ok(pat_len(recv));
        if (strcmp(name, "clone") == 0) return pat_result_ok(pat_list_clone(recv));
        break;
    case TAG_DICT:
        if (strcmp(name, "set") == 0) { pat_dict_set(recv, args[0].p, args[1].p); return pat_result_ok(pat_box_none()); }
        if (strcmp(name, "get") == 0) return pat_result_ok(pat_dict_get_opt(recv, args[0].p));
        if (strcmp(name, "contains") == 0) return pat_result_ok(pat_contains(recv, args[0].p));
        if (strcmp(name, "keys") == 0) return pat_result_ok(pat_dict_keys(recv));
        if (strcmp(name, "values") == 0) return pat_result_ok(pat_dict_values(recv));
        if (strcmp(name, "items") == 0) return pat_result_ok(pat_dict_items(recv));
        if (strcmp(name, "len") == 0) return pat_result_ok(pat_len(recv));
        if (strcmp(name, "remove") == 0) return pat_result_ok(pat_dict_remove(recv, args[0].p));
        if (strcmp(name, "clear") == 0) { pat_dict_clear(recv); return pat_result_ok(pat_box_none()); }
        break;
    case TAG_SET:
        if (strcmp(name, "add") == 0) { pat_set_add(recv, args[0].p); return pat_result_ok(pat_box_none()); }
        if (strcmp(name, "contains") == 0) return pat_result_ok(pat_contains(recv, args[0].p));
        if (strcmp(name, "len") == 0) return pat_result_ok(pat_len(recv));
        if (strcmp(name, "remove") == 0) return pat_result_ok(pat_set_remove(recv, args[0].p));
        if (strcmp(name, "clear") == 0) { pat_set_clear(recv); return pat_result_ok(pat_box_none()); }
        break;
    case TAG_STR:
        if (strcmp(name, "len") == 0) return pat_result_ok(pat_len(recv));
        if (strcmp(name, "split") == 0) return pat_result_ok(pat_str_split(recv, args[0].p));
        if (strcmp(name, "contains") == 0) return pat_result_ok(pat_contains(recv, args[0].p));
        if (strcmp(name, "starts_with") == 0) return pat_result_ok(pat_str_starts_with(recv, args[0].p));
        if (strcmp(name, "ends_with") == 0) return pat_result_ok(pat_str_ends_with(recv, args[0].p));
        if (strcmp(name, "trim") == 0) return pat_result_ok(pat_str_trim(recv));
        if (strcmp(name, "reversed") == 0) return pat_result_ok(pat_str_reversed(recv));
        if (strcmp(name, "join") == 0) {
            /* sep.join(xs): the strings in order, the separator between two */
            int64_t n = list_len_of(args[0].p);
            size_t m = strlen(o->u.s), total = 0;
            for (int64_t i = 0; i < n; i++) {
                Obj *x = (Obj *)pat_list_get(args[0].p, i);
                total += strlen(x->u.s) + (i > 0 ? m : 0);
                pat_release(x);
            }
            char *out = (char *)malloc(total + 1), *p = out;
            if (!out) pat_panic_msg("out of memory");
            for (int64_t i = 0; i < n; i++) {
                Obj *x = (Obj *)pat_list_get(args[0].p, i);
                if (i > 0) { memcpy(p, o->u.s, m); p += m; }
                size_t b = strlen(x->u.s);
                memcpy(p, x->u.s, b);
                p += b;
                pat_release(x);
            }
            *p = 0;
            return pat_result_ok(box_str_take(out));
        }
        if (strcmp(name, "slice") == 0) return pat_result_ok(pat_str_slice(recv, pat_unbox_int(args[0].p), pat_unbox_int(args[1].p)));
        break;
    case TAG_PTR:
        if (strcmp(name, "is_null") == 0) return pat_result_ok(pat_box_bool(((PtrData *)o->u.pt)->p == NULL));
        break;
    case TAG_ENUM: {
        EnumData *ed = (EnumData *)o->u.e;
        if ((ed->vid == VID_NONE || ed->vid == VID_SOME)) {
            if (strcmp(name, "is_some") == 0) return pat_result_ok(pat_is_some(recv));
            if (strcmp(name, "is_none") == 0) return pat_result_ok(pat_is_none(recv));
            if (strcmp(name, "unwrap") == 0) return pat_result_ok(pat_unwrap(recv));
            if (strcmp(name, "expect") == 0) return pat_result_ok(pat_expect(recv, args[0].p));
            if (strcmp(name, "unwrap_or") == 0) return pat_result_ok(pat_unwrap_or(recv, args[0].p));
        }
        if ((ed->vid == VID_OK || ed->vid == VID_ERR)) {
            if (strcmp(name, "is_ok") == 0) return pat_result_ok(pat_is_ok(recv));
            if (strcmp(name, "is_err") == 0) return pat_result_ok(pat_is_err(recv));
            if (strcmp(name, "unwrap") == 0) return pat_result_ok(pat_unwrap(recv));
            if (strcmp(name, "expect") == 0) return pat_result_ok(pat_expect(recv, args[0].p));
            if (strcmp(name, "unwrap_or") == 0) return pat_result_ok(pat_unwrap_or(recv, args[0].p));
        }
        break;
    }
    }
    return NULL;
}

/* format an error value as `TypeName: message` — error classes format
 * via the Error trait's `message` method, like the interpreter */
void format_error(void *e, Out *f) {
    Obj *m = (Obj *)e;
    if (m->tag == TAG_STR) {
        out_str(f, m->u.s);
        return;
    }
    if (m->tag == TAG_EXCEPTION) {
        ExceptionData *xd = (ExceptionData *)m->u.x;
        out_fmt(f, "%s: %s", xd->type_name, xd->message);
        return;
    }
    if (m->tag == TAG_CLASS) {
        ClassData *cd = (ClassData *)m->u.c;
        for (int64_t i = 0; i < g_methods_len; i++) {
            if (strcmp(g_methods[i].class_name, cd->class_name) == 0 &&
                strcmp(g_methods[i].method_name, "message") == 0) {
                void *msg = p_of(g_methods[i].fn(w_of(e), NULL, 0));
                Obj *mo = (Obj *)msg;
                /* the trampoline returns a Result (Ok(str)) — unwrap it */
                if (mo->tag == TAG_ENUM) {
                    EnumData *ed = (EnumData *)mo->u.e;
                    if (ed->vid == VID_OK &&
                        ed->npayload > 0) {
                        mo = (Obj *)ed->payload[0].p;
                    }
                }
                if (mo->tag == TAG_STR) {
                    out_fmt(f, "%.*s: %s", SHOWN(cd->class_name), mo->u.s);
                    pat_release(msg);
                    return;
                }
                pat_release(msg);
            }
        }
        /* no `message` method: TypeName: <display> */
        out_fmt(f, "%.*s: ", SHOWN(cd->class_name));
        display_to_stream(e, f);
        return;
    }
    display_to_stream(e, f);
}

/* an error on a line of standard error, after `what`: each piece written
 * as it comes, so that the text shows around what the value's own methods
 * write (and up to the panic of one that panics) */
void pat_error_report(const char *what, void *e) {
    Out err = { NULL, 0, 0, 0, err_sink };
    out_str(&err, what);
    format_error(e, &err);
    out_str(&err, "\n");
}

/* raise: report at the runtime boundary (the error channel is
 * Result-returning — a raise is a `return Err`, so this is only reached
 * when an error escapes `main`) */
void pat_raise_obj(void *e) {
    console_put(CONSOLE_ERR, NULL, 0);
    pat_error_report("error: ", e);
#ifdef PAT_FREESTANDING
    pat_ending();
#endif
    pat_exit_now(1);
}

/* ----- drops (scope end, `del`, moves) ----- */

/* pat_drop(v): a scope-end drop is one holder letting go. NULL (a
 * moved-out or deleted slot) is a no-op. */
void pat_drop(void *v) { pat_release(v); }

/* destroy a value whose last reference is gone: run the type's drop
 * (a class's `drop(own self)`, a File's close, a guard's unlock, an
 * `own ptr`'s free), release the contents, free the box. The count is
 * pinned high meanwhile: a `drop` body sees `self` (and may hand it
 * to callees that retain and release it) without destroying it again. */
/* the size a box was allocated with (box_sized) */
static size_t box_size(Obj *o) {
    if (o->tag == TAG_CLASS) {
        int64_t n = ((ClassData *)o->u.c)->nfields;
        return sizeof(Obj) + sizeof(ClassData) + (size_t)(n > 0 ? n : 1) * sizeof(Slot);
    }
    if (o->tag == TAG_ENUM) return sizeof(Obj) + sizeof(EnumData) + (size_t)((EnumData *)o->u.e)->npayload * sizeof(Slot);
    if (o->tag == TAG_SIMD) return sizeof(Obj) + sizeof(SimdData) + (size_t)((SimdData *)o->u.l)->n * sizeof(int64_t);
    if (o->tag == TAG_STR) return sizeof(Obj) + sizeof(StrMeta) + (str_inline(o) ? (size_t)str_meta(o)->bytes + 1 : 0);
    return sizeof(Obj);
}

static void destroy(Obj *o) {
    __atomic_store_n(&o->rc, INT64_MAX / 2, __ATOMIC_RELEASE);
    switch (o->tag) {
    case TAG_STR:
        if (!str_inline(o)) free(o->u.s);
        break;
    case TAG_TYPE:
        free(o->u.s);
        break;
    case TAG_RANGE:
        free(o->u.rg);
        break;
    case TAG_LIST:
    case TAG_SET:
    case TAG_TUPLE: {
        ListData *ld = (ListData *)o->u.l;
        if (!list_raw(ld)) {
            for (int64_t i = 0; i < ld->len; i++) pat_release(ld->items[i].p);
        }
        free(ld->items);
        free(ld->index);
        free(ld);
        break;
    }
    case TAG_CLASS: {
        /* the data and the fields live in the box's allocation; the
         * class's drop method is its descriptor's (relaxed: written
         * before the instance existed, or by a later registration,
         * either function valid) */
        ClassData *cd = (ClassData *)o->u.c;
        void *drop = __atomic_load_n(&cd->desc->drop, __ATOMIC_RELAXED);
        if (drop) pat_release(p_of(((PatMethodFn)drop)(w_of(o), NULL, 0)));
        for (int64_t i = 0; i < cd->nfields; i++) {
            if (kind_tag(cd->kinds[i]) < 0) pat_release(cd->values[i].p);
        }
        break;
    }
    case TAG_DICT: {
        DictData *dd = (DictData *)o->u.d;
        for (int64_t i = 0; i < dd->len; i++) {
            if (!dict_raw_keys(dd)) pat_release(dd->keys[i].p);
            if (!dict_raw_vals(dd)) pat_release(dd->values[i].p);
        }
        free(dd->keys);
        free(dd->values);
        free(dd->index);
        free(dd);
        break;
    }
    case TAG_ENUM: {
        /* the data and the payload live in the box's allocation */
        EnumData *ed = (EnumData *)o->u.e;
        for (int64_t i = 0; i < ed->npayload; i++) pat_release(ed->payload[i].p);
        break;
    }
    case TAG_EXCEPTION: {
        ExceptionData *xd = (ExceptionData *)o->u.x;
        free(xd->type_name);
        free(xd->message);
        free(xd);
        break;
    }
    case TAG_FUNCTION: {
        ClosureData *cd = (ClosureData *)o->u.fn;
        for (int64_t i = 0; i < cd->ncaps; i++) pat_release(cd->caps[i].p);
        free(cd->caps);
        free(cd->name);
        free(cd);
        break;
    }
    case TAG_ARRAY:
        array_free((ArrayData *)o->u.ar);
        break;
    case TAG_TASK:
    case TAG_FUTURE:
    case TAG_GEN:
    case TAG_CHAN:
    case TAG_ARC:
    case TAG_MUTEX:
    case TAG_RWLOCK:
    case TAG_GUARD:
        pat_ext_drop(o);
        break;
    case TAG_PTR: {
        PtrData *pd = (PtrData *)o->u.pt;
        if (pd->owned && pd->p) free(pd->p);
        free(pd);
        break;
    }
    default:
        break; /* int, float, bool, none, char: the box only */
    }
    box_free(o, box_size(o));
}

void pat_release(void *v) {
    Obj *o = (Obj *)v;
    if (!g_atomic_rc) {
        if (!o || o->rc >= RC_PINNED || --o->rc != 0) return;
        if (g_memstats) g_live[o->tag]--;
        destroy(o);
        return;
    }
    if (!o || __atomic_load_n(&o->rc, __ATOMIC_RELAXED) >= RC_PINNED) return;
    if (__atomic_sub_fetch(&o->rc, 1, __ATOMIC_ACQ_REL) == 0) {
        if (g_memstats) __atomic_sub_fetch(&g_live[o->tag], 1, __ATOMIC_RELAXED);
        destroy(o);
    }
}

const char *tag_name(uint64_t tag) {
    switch (tag) {
        case TAG_INT: return "int";
        case TAG_FLOAT: return "float";
        case TAG_I8: case TAG_I16: case TAG_I32: case TAG_U8: case TAG_U16: case TAG_U32: case TAG_U64:
        case TAG_F16: case TAG_BF16: case TAG_F32: return num_name((int64_t)tag);
        case TAG_SIMD: return "simd";
        case TAG_BOOL: return "bool";
        case TAG_STR: return "str";
        case TAG_NONE: return "none";
        case TAG_LIST: return "list";
        case TAG_CLASS: return "class";
        case TAG_DICT: return "dict";
        case TAG_CHAR: return "char";
        case TAG_SET: return "set";
        case TAG_ENUM: return "enum";
        case TAG_EXCEPTION: return "exception";
        case TAG_FUNCTION: return "function";
        case TAG_ARRAY: return "ndarray";
        case TAG_TASK: return "task";
        case TAG_FUTURE: return "future";
        case TAG_GEN: return "Iterator";
        case TAG_TUPLE: return "tuple";
        case TAG_TYPE: return "type";
        case TAG_ARC: return "arc";
        case TAG_MUTEX: return "mutex";
        case TAG_RWLOCK: return "rwlock";
        case TAG_GUARD: return "guard";
        case TAG_PTR: return "ptr";
        case TAG_RANGE: return "range";
        case TAG_CHAN: return "channel";
        case TAG_ATOMIC: return "atomic";
    }
    return "?";
}

/* ----- ndarray[T, N] -----
 * Contiguous row-major elements of one storage kind (packed: a float32
 * array holds 4 bytes an element), with the rank and the extents. The
 * compiled code's operations are runtime/std/array.pat's; here: an array
 * freed, the .npy files, BLAS, a copy and the display of a value of
 * unknown type. */

ArrayData *array_of(void *v) { return (ArrayData *)((Obj *)v)->u.ar; }

/* the element count of extents and the bytes they take at a kind's
 * width (*size, *bytes): 0, or ARRAY_NEGATIVE for a negative extent,
 * ARRAY_TOO_LARGE when the count, the bytes or a stride overflows. A
 * zero extent counts as one in the overflow check, as NumPy's does: an
 * empty array's strides fit too. */
int array_extent_bytes(char kind, int64_t rank, const int64_t *shape, int64_t *size, size_t *bytes) {
    int64_t n = 1, span = 1;
    for (int64_t d = 0; d < rank; d++) {
        if (shape[d] < 0) return ARRAY_NEGATIVE;
        if (__builtin_mul_overflow(n, shape[d], &n)) return ARRAY_TOO_LARGE;
        if (__builtin_mul_overflow(span, shape[d] > 0 ? shape[d] : 1, &span)) return ARRAY_TOO_LARGE;
    }
    int64_t b;
    if (__builtin_mul_overflow(span, (int64_t)kind_width(kind), &b) || (uint64_t)b > (uint64_t)SIZE_MAX) return ARRAY_TOO_LARGE;
    *size = n;
    *bytes = (size_t)n * kind_width(kind);
    return 0;
}

void *array_alloc(char kind, int64_t rank, const int64_t *shape) {
    int64_t size;
    size_t bytes;
    int bad = array_extent_bytes(kind, rank, shape, &size, &bytes);
    if (bad == ARRAY_NEGATIVE) pat_panic_msg("RuntimeError: a negative ndarray extent");
    if (bad == ARRAY_TOO_LARGE) pat_panic_msg("RuntimeError: ndarray too large");
    ArrayData *ad = (ArrayData *)calloc(1, sizeof(ArrayData)); /* the pads zero */
    if (!ad) pat_panic_msg("out of memory");
    ad->kind = kind;
    ad->rank = rank;
    ad->shape = (int64_t *)malloc((size_t)(rank > 0 ? rank : 1) * sizeof(int64_t));
    if (!ad->shape) pat_panic_msg("out of memory");
    ad->size = size;
    for (int64_t d = 0; d < rank; d++) ad->shape[d] = shape[d];
    ad->strides = (int64_t *)malloc((size_t)(rank > 0 ? rank : 1) * sizeof(int64_t));
    if (!ad->strides) pat_panic_msg("out of memory");
    /* the extents' product, zeros counted as ones, fits (above) */
    for (int64_t d = rank - 1, step = 1; d >= 0; d--) {
        ad->strides[d] = step;
        step *= ad->shape[d] > 0 ? ad->shape[d] : 1;
    }
    ad->offset = 0;
    ad->base = NULL;
    ad->map = NULL;
    ad->map_len = 0;
    ad->contiguous = 1;
    ad->readonly = 0;
    ad->data = (Slot *)calloc(1, bytes > 0 ? bytes : kind_width(kind));
    if (!ad->data) pat_panic_msg("out of memory");
    Obj *o = box(TAG_ARRAY);
    o->u.ar = ad;
    return o;
}

void array_free(ArrayData *ad) {
    if (ad->base) pat_release(ad->base);
    else if (ad->map) {
        ArrayExtern *x = (ArrayExtern *)ad->map;
        if (x->release) x->release(x->ctx);
        free(x);
    }
    else free(ad->data);
    free(ad->shape);
    free(ad->strides);
    free(ad);
}

/* pat_array_extern(kind, rank, shape, data, readonly, release, ctx): a
 * contiguous row-major array over elements another library owns (a
 * Python module's NumPy buffer), not copied; `release(ctx)` runs when
 * the array is freed */
void *pat_array_extern(int64_t kind, int64_t rank, const int64_t *shape, void *data, int64_t readonly,
                       void (*release)(void *), void *ctx) {
    void *out = array_alloc((char)kind, rank, shape);
    ArrayData *ad = array_of(out);
    ArrayExtern *x = (ArrayExtern *)malloc(sizeof(ArrayExtern));
    if (!x) pat_panic_msg("out of memory");
    x->release = release;
    x->ctx = ctx;
    free(ad->data);
    ad->data = (Slot *)data;
    ad->map = x;
    ad->map_len = -1;
    ad->readonly = readonly != 0;
    return out;
}

/* an array's storage kind, rank and extents (pat_array_extern's kind) */
int64_t pat_array_kind(void *a) { return array_of(a)->kind; }
int64_t pat_array_rank(void *a) { return array_of(a)->rank; }
const int64_t *pat_array_shape(void *a) { return array_of(a)->shape; }

/* the elements of an array in row-major order, packed into dst (its
 * size times its kind's width bytes) */
void pat_array_copy_out(void *a, void *dst) {
    ArrayData *ad = array_of(a);
    size_t w = kind_width((char)ad->kind);
    if (ad->size <= 0) return;
    if (ad->contiguous) {
        memcpy(dst, arr_first(ad), (size_t)ad->size * w);
        return;
    }
    void *c = array_clone(ad);
    memcpy(dst, arr_first(array_of(c)), (size_t)ad->size * w);
    pat_release(c);
}

/* the position of logical (row-major) element i in the elements */
static int64_t arr_pos(ArrayData *ad, int64_t i) {
    if (ad->contiguous) return ad->offset + i;
    int64_t pos = ad->offset;
    for (int64_t d = ad->rank - 1; d >= 0; d--) {
        int64_t e = ad->shape[d];
        pos += (i % e) * ad->strides[d];
        i /= e;
    }
    return pos;
}

int64_t arr_get(ArrayData *ad, int64_t i) { return slot_at(ad->data, ad->kind, arr_pos(ad, i)).i; }

/* the elements of a contiguous array, from its first one */
void *arr_first(ArrayData *ad) { return (char *)ad->data + (size_t)ad->offset * kind_width(ad->kind); }

void *array_clone(ArrayData *ad) {
    void *out = array_alloc(ad->kind, ad->rank, ad->shape);
    ArrayData *o = array_of(out);
    if (ad->contiguous) {
        if (ad->size > 0) memcpy(o->data, arr_first(ad), (size_t)ad->size * kind_width(ad->kind));
    } else {
        for (int64_t i = 0; i < ad->size; i++) slot_put(o->data, o->kind, i, slot_bits(arr_get(ad, i)));
    }
    return out;
}

void array_display(ArrayData *ad, Out *f) {
    /* nested brackets, one level a dimension */
    if (ad->size == 0) {
        for (int64_t d = 0; d < ad->rank; d++) out_str(f, "[");
        for (int64_t d = 0; d < ad->rank; d++) out_str(f, "]");
        return;
    }
    for (int64_t i = 0; i < ad->size; i++) {
        /* the dimensions this element opens: those where it is first */
        int64_t starts = 0, rest = i;
        for (int64_t d = ad->rank - 1; d >= 0 && rest % ad->shape[d] == 0; d--) {
            starts++;
            rest /= ad->shape[d];
        }
        if (i > 0) out_str(f, ", ");
        for (int64_t s = 0; s < starts; s++) out_str(f, "[");
        void *e = box_of_bits(ad->kind, arr_get(ad, i));
        display_to_stream(e, f);
        pat_release(e);
        int64_t ends = 0;
        rest = i + 1;
        for (int64_t d = ad->rank - 1; d >= 0 && rest % ad->shape[d] == 0; d--) {
            ends++;
            rest /= ad->shape[d];
        }
        for (int64_t s = 0; s < ends; s++) out_str(f, "]");
    }
}

/* ----- UTF-8: bytes from outside the program ----- */

/* Are n bytes well-formed UTF-8 (no overlong form, no surrogate, nothing
 * past U+10FFFF: Rust's str::from_utf8, the interpreter's test)? 1 or 0. */
int64_t pat_utf8_valid(const uint8_t *p, int64_t n) {
    int64_t i = 0;
    while (i < n) {
        /* eight ASCII bytes at a time */
        if (i + 8 <= n) {
            uint64_t w;
            memcpy(&w, p + i, 8);
            if ((w & 0x8080808080808080ULL) == 0) { i += 8; continue; }
        }
        uint8_t c = p[i];
        if (c < 0x80) { i++; continue; }
        int k;
        uint32_t cp;
        if (c >= 0xC2 && c <= 0xDF) { k = 1; cp = c & 0x1F; }
        else if (c >= 0xE0 && c <= 0xEF) { k = 2; cp = c & 0x0F; }
        else if (c >= 0xF0 && c <= 0xF4) { k = 3; cp = c & 0x07; }
        else return 0;
        for (int j = 1; j <= k; j++) {
            if (i + j >= n || (p[i + j] & 0xC0) != 0x80) return 0;
            cp = (cp << 6) | (p[i + j] & 0x3F);
        }
        if ((k == 2 && (cp < 0x800 || (cp >= 0xD800 && cp <= 0xDFFF))) || (k == 3 && (cp < 0x10000 || cp > 0x10FFFF)))
            return 0;
        i += k + 1;
    }
    return 1;
}

/* The code points of n bytes when they are well-formed UTF-8, else -1:
 * pat_utf8_valid's walk, counting as it goes, so a string made from
 * outside bytes is checked and counted in one pass. */
int64_t pat_utf8_count_valid(const uint8_t *p, int64_t n) {
    int64_t i = 0, cps = 0;
    while (i < n) {
        /* eight ASCII bytes at a time */
        if (i + 8 <= n) {
            uint64_t w;
            memcpy(&w, p + i, 8);
            if ((w & 0x8080808080808080ULL) == 0) { i += 8; cps += 8; continue; }
        }
        uint8_t c = p[i];
        cps++;
        if (c < 0x80) { i++; continue; }
        int k;
        uint32_t cp;
        if (c >= 0xC2 && c <= 0xDF) { k = 1; cp = c & 0x1F; }
        else if (c >= 0xE0 && c <= 0xEF) { k = 2; cp = c & 0x0F; }
        else if (c >= 0xF0 && c <= 0xF4) { k = 3; cp = c & 0x07; }
        else return -1;
        for (int j = 1; j <= k; j++) {
            if (i + j >= n || (p[i + j] & 0xC0) != 0x80) return -1;
            cp = (cp << 6) | (p[i + j] & 0x3F);
        }
        if ((k == 2 && (cp < 0x800 || (cp >= 0xD800 && cp <= 0xDFFF))) || (k == 3 && (cp < 0x10000 || cp > 0x10FFFF)))
            return -1;
        i += k + 1;
    }
    return cps;
}

/* The bytes from outside the program (a file, a stream, a socket, a
 * terminal, a process) as UTF-8: each ill-formed sequence replaced by
 * U+FFFD, one for each maximal subpart of a well-formed sequence (the
 * Unicode practice Python's errors="replace" and Rust's from_utf8_lossy
 * follow). Writes to dst when it is not NULL; returns the length. */
int64_t pat_utf8_lossy(const uint8_t *p, int64_t n, uint8_t *dst) {
    int64_t i = 0, o = 0;
    while (i < n) {
        uint8_t c = p[i];
        int k = 0;
        uint8_t lo = 0x80, hi = 0xBF;
        if (c < 0x80) { if (dst) dst[o] = c; o++; i++; continue; }
        if (c >= 0xC2 && c <= 0xDF) k = 1;
        else if (c >= 0xE0 && c <= 0xEF) { k = 2; if (c == 0xE0) lo = 0xA0; if (c == 0xED) hi = 0x9F; }
        else if (c >= 0xF0 && c <= 0xF4) { k = 3; if (c == 0xF0) lo = 0x90; if (c == 0xF4) hi = 0x8F; }
        int j = 1;
        if (k > 0) {
            while (j <= k && i + j < n) {
                uint8_t b = p[i + j];
                if (j == 1 ? (b < lo || b > hi) : (b & 0xC0) != 0x80) break;
                j++;
            }
        }
        if (k > 0 && j == k + 1) {
            if (dst) memcpy(dst + o, p + i, (size_t)j);
            o += j;
            i += j;
        } else {
            if (dst) { dst[o] = 0xEF; dst[o + 1] = 0xBF; dst[o + 2] = 0xBD; }
            o += 3;
            i += j;
        }
    }
    return o;
}

/* ----- std.array: an element of any kind ----- */

/* An element of packed storage of any kind as a box (a box element: a
 * new reference), and one stored from a box: runtime/std/array.pat's
 * instance at a box type (float16, bfloat16) and its reads of a list. */
void *pat_array_box(void *items, int64_t kind, int64_t pos) {
    Slot e = slot_at((Slot *)items, (char)kind, pos);
    if (kind == 'b') return pat_retain(e.p);
    return box_of_bits((char)kind, e.i);
}

void pat_array_put(void *items, int64_t kind, int64_t pos, void *v) {
    slot_put((Slot *)items, (char)kind, pos, slot_bits(bits_of_box(v, (char)kind)));
}

/* `__native()`: this program is compiled (src/stdlib.rs) */
void *pat_native(void) { return pat_box_bool(1); }

/* `p.parse_float(i, j)` (std.ptr; runtime/core/str.pat's __ptr_parse_float):
 * the float n bytes spell, all of them — [+-] digits [. [digits]] or
 * [+-] . digits, then an optional [eE] [+-] digits; or [+-] inf, infinity
 * or nan in any case (nan: the quiet NaN, of either sign) — as its bits;
 * anything else (the empty range, a blank, `NA`) gives PARSE_NONE, a
 * signaling NaN no text gives. The value is correctly rounded, float(s)'s:
 * at most 19 significant digits making an integer below 2^53, times or
 * over a power of ten up to 10^22, both exact, round once (Clinger's fast
 * path); at most 19 digits and a power of ten up to 10^27 either way go
 * through span_wide's exact 128-bit product or quotient (not on wasm32
 * nor without a C library, which lack the 128-bit division); the others are strtod's on a
 * NUL-terminated copy (on the stack below 128 bytes). */
static int span_word(const uint8_t *t, int64_t n, const char *w) {
    int64_t k = (int64_t)strlen(w);
    if (n != k) return 0;
    for (int64_t i = 0; i < n; i++)
        if ((t[i] | 0x20) != (uint8_t)w[i]) return 0;
    return 1;
}

#if defined(__SIZEOF_INT128__) && !defined(__wasi__) && !defined(PAT_FREESTANDING)
/* w * 10^k, w below 10^19 and |k| <= 27, correctly rounded: 10^k is
 * 5^k * 2^k and 5^27 fits 64 bits, so w * 5^k is an exact 128-bit product
 * and w / 5^k a 128-bit quotient of at least 63 bits with a remainder;
 * the top 53 bits are rounded to nearest, ties to even, the bits below
 * and the remainder deciding. No subnormal or overflow in that range. */
static double span_wide(uint64_t w, int64_t k) {
    uint64_t p5 = 1;
    for (int64_t i = 0; i < (k < 0 ? -k : k); i++) p5 *= 5;
    unsigned __int128 q;
    int64_t e;
    int sticky = 0;
    if (k >= 0) {
        q = (unsigned __int128)w * p5;
        e = k;
    } else {
        int s = __builtin_clzll(w) + 63; /* w << s has 127 bits */
        unsigned __int128 a = (unsigned __int128)w << s;
        q = a / p5;
        sticky = a % p5 != 0;
        e = k - s;
    }
    uint64_t hi = (uint64_t)(q >> 64), lo = (uint64_t)q;
    int len = hi ? 128 - __builtin_clzll(hi) : 64 - __builtin_clzll(lo);
    if (len <= 53) return ldexp((double)lo, (int)e); /* exact (k >= 0 only) */
    int sh = len - 53;
    uint64_t m = (uint64_t)(q >> sh);
    unsigned __int128 rem = q & ((((unsigned __int128)1) << sh) - 1), half = ((unsigned __int128)1) << (sh - 1);
    if (rem > half || (rem == half && (sticky || (m & 1)))) m++;
    return ldexp((double)m, (int)(e + sh)); /* m == 2^53 is exact too */
}
#endif

int64_t pat_parse_float_span(const uint8_t *t, int64_t n) {
    static const double p10[23] = {1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11,
                                   1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22};
    if (n <= 0) return PARSE_NONE;
    int64_t i = 0;
    int neg = 0;
    if (t[0] == '+' || t[0] == '-') { neg = t[0] == '-'; i = 1; }
    uint64_t w = 0;
    int64_t nd = 0, sig = 0, scale = 0;
    int dropped = 0;
    while (i < n && t[i] >= '0' && t[i] <= '9') {
        int d = t[i] - '0';
        nd++;
        if (sig < 19) { if (w || d) { w = w * 10 + (uint64_t)d; sig++; } }
        else { dropped = 1; scale++; }
        i++;
    }
    if (i < n && t[i] == '.') {
        i++;
        while (i < n && t[i] >= '0' && t[i] <= '9') {
            int d = t[i] - '0';
            nd++;
            if (sig < 19) { if (w || d) { w = w * 10 + (uint64_t)d; sig++; } scale--; }
            else dropped = 1;
            i++;
        }
    }
    if (nd == 0) {
        /* the bits themselves: float("-nan") has the sign bit set */
        if (span_word(t + i, n - i, "inf") || span_word(t + i, n - i, "infinity"))
            return neg ? (int64_t)0xfff0000000000000ULL : (int64_t)0x7ff0000000000000LL;
        if (span_word(t + i, n - i, "nan"))
            return neg ? (int64_t)0xfff8000000000000ULL : (int64_t)0x7ff8000000000000LL;
        return PARSE_NONE;
    }
    if (i < n && (t[i] == 'e' || t[i] == 'E')) {
        i++;
        int eneg = 0;
        if (i < n && (t[i] == '+' || t[i] == '-')) { eneg = t[i] == '-'; i++; }
        int64_t e = 0, ed = 0;
        while (i < n && t[i] >= '0' && t[i] <= '9') {
            if (e < 100000) e = e * 10 + (t[i] - '0');
            ed++;
            i++;
        }
        if (ed == 0) return PARSE_NONE;
        scale += eneg ? -e : e;
    }
    if (i != n) return PARSE_NONE;
    double v;
    if (w == 0) {
        v = 0.0;
    } else if (!dropped && w <= ((uint64_t)1 << 53) && scale >= -22 && scale <= 22) {
        v = scale < 0 ? (double)w / p10[-scale] : (double)w * p10[scale];
#if defined(__SIZEOF_INT128__) && !defined(__wasi__) && !defined(PAT_FREESTANDING)
    } else if (!dropped && scale >= -27 && scale <= 27) {
        v = span_wide(w, scale);
#endif
    } else {
        char stack[128];
        char *s = n < (int64_t)sizeof stack ? stack : (char *)malloc((size_t)n + 1);
        if (!s) pat_panic_msg("out of memory");
        memcpy(s, t, (size_t)n);
        s[n] = 0;
        v = strtod(neg ? s + 1 : s, NULL);
        if (s != stack) free(s);
    }
    if (neg) v = -v;
    int64_t b;
    memcpy(&b, &v, 8);
    return b;
}
