/* pat runtime, shared internals: the value model (runtime.c),
 * std.dataframe's kernels (dataframe.c) and the platform layer
 * (platform.c) include this. The types, the tag enum, the pure helpers
 * and the prototypes of everything that crosses the file boundary; the
 * shared globals (the allocator's free lists, the memory statistics, the
 * panic capture) are defined in runtime.c.
 */
#ifndef PAT_RUNTIME_INTERNAL_H
#define PAT_RUNTIME_INTERNAL_H

#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <math.h>
#include <pthread.h>
#ifndef __wasi__
#include <setjmp.h>
#endif
#include <unistd.h>
#include <errno.h>
#include <fcntl.h>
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
#include "text.h"

/* A variable each thread has its own of. PAT_FREESTANDING is defined by
 * the build of a target without an operating system whose one core runs
 * everything the program does: there a plain variable does. Every other
 * build, wasm's included, leaves it undefined. */
#ifdef PAT_FREESTANDING
#define PAT_TLS
#else
#define PAT_TLS __thread
#endif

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

/* A slot of an element or argument array: a counted reference or the
 * payload bits of a raw scalar, 64 bits on every target. The compiled
 * code reads and writes these arrays with an 8-byte stride; on a
 * 32-bit target (wasm32) a pointer fills the low half (little-endian),
 * which is what the compiled code's truncating conversion reads. */
typedef union {
    void *p;
    int64_t i;
} Slot;
_Static_assert(sizeof(Slot) == 8, "a slot is 64 bits");

/* a slot holding a reference (zero-extended: the compiled code compares
 * whole 64-bit words) */
static inline Slot slot_ptr(void *p) {
    Slot s;
    s.i = (int64_t)(uintptr_t)p;
    return s;
}

/* a slot holding raw payload bits */
static inline Slot slot_bits(int64_t bits) {
    Slot s;
    s.i = bits;
    return s;
}

/* A value handle as the compiled code passes it: a 64-bit word on every
 * target (a pointer, zero-extended where pointers are narrower). The
 * C functions the compiled code calls back — methods, operators,
 * trampolines — take and return words, so their types match the
 * compiled functions' exactly (wasm checks indirect call types). */
typedef int64_t Word;
static inline Word w_of(void *p) { return (Word)(uintptr_t)p; }
static inline void *p_of(Word w) { return (void *)(uintptr_t)w; }

/* a trampoline (closures, spawned and async work): unpacks the
 * captures and the arguments and calls the function */
typedef Word (*PatTrampFn)(Slot *caps, Slot *args, int64_t nargs);

/* PTR_PAD follows a pointer field whose offset the backends rely on:
 * on a 32-bit target it fills the field to 8 bytes */
#if UINTPTR_MAX == 0xffffffffu
#define PTR_PAD(n) uint32_t _pad##n;
#else
#define PTR_PAD(n)
#endif

typedef struct {
    uint64_t tag;
    int64_t rc;
    union {
        int64_t i;
        double f;
        uint8_t b;
        char *s;
        void *l; /* list: pointer to ListData */
        void *c; /* class instance: pointer to ClassData */
        void *d; /* dict: pointer to DictData */
        void *e; /* enum instance: pointer to EnumData */
        void *x; /* exception: pointer to ExceptionData */
        void *fn; /* closure: pointer to ClosureData */
        void *t; /* task: pointer to TaskData */
        void *fu; /* future: pointer to FutureData */
        void *gen; /* generator: pointer to GenData */
        void *pt; /* ptr[T]: PtrData */
        void *rg; /* range: RangeData */
        void *ar; /* ndarray: ArrayData */
    } u;
} Obj;

/* ndarray[T, N]: the storage kind of the elements, the rank, the
 * element count, the extents and the strides (in elements), the first
 * element's position in the packed elements. An array owns its
 * elements (malloc'd, or lent, a mapped file among them: `map` gives
 * them back); a view reads its base's, which it keeps alive. Twelve words, which
 * runtime/std/array.pat reads and writes by number. */
typedef struct {
    int64_t kind;
    int64_t rank;
    int64_t size;
    int64_t *shape;
    PTR_PAD(0)
    int64_t *strides;
    PTR_PAD(1)
    int64_t offset;
    Slot *data;
    PTR_PAD(2)
    void *base;         /* a view: the owning array (retained); else NULL */
    PTR_PAD(3)
    void *map;          /* lent elements: their ArrayExtern; else NULL */
    PTR_PAD(4)
    int64_t map_len;    /* a mapped file's length, -1 for other lent elements */
    int64_t contiguous; /* row-major without gaps: element i is at offset + i */
    int64_t readonly;   /* a mapped file or a broadcast view */
} ArrayData;

/* the elements of an array that are not its own (another library's, a
 * mapped file's): the function that gives them back, run once, when the
 * array is freed, and its context. malloc'd, freed after the call (a
 * context may be the rest of the same allocation). */
typedef struct {
    void (*release)(void *);
    void *ctx;
} ArrayExtern;

enum { TAG_INT = 0, TAG_FLOAT = 1, TAG_BOOL = 2, TAG_STR = 3, TAG_NONE = 4, TAG_LIST = 5, TAG_CLASS = 6, TAG_DICT = 7, TAG_CHAR = 8, TAG_SET = 9, TAG_ENUM = 10, TAG_EXCEPTION = 11, TAG_FUNCTION = 12, TAG_TASK = 14, TAG_FUTURE = 15, TAG_TUPLE = 16, TAG_TYPE = 17, TAG_ARC = 18, TAG_MUTEX = 19, TAG_RWLOCK = 20, TAG_GUARD = 21, TAG_PTR = 22, TAG_RANGE = 23,
       /* the fixed-width numerics (src/num.rs, Num::tag): an integer
        * kind's box holds its value in u.i (sign- or zero-extended,
        * uint64 as its bits), a float kind's in u.f (rounded to it) */
       TAG_I8 = 25, TAG_I16 = 26, TAG_I32 = 27, TAG_U8 = 28, TAG_U16 = 29, TAG_U32 = 30, TAG_U64 = 31,
       TAG_F16 = 32, TAG_BF16 = 33, TAG_F32 = 34,
       /* simd[T, N]: SimdData just past the box */
       TAG_SIMD = 35,
       /* ndarray[T, N]: ArrayData */
       TAG_ARRAY = 37,
       /* std.sync's Channel (u: its ChanData) and Atomic (u.i: the
        * value, read and written atomically) */
       TAG_CHAN = 38, TAG_ATOMIC = 39,
       /* a generator (u.gen: its GenData, platform.c) */
       TAG_GEN = 40 };
/* the kinds platform.c owns (tasks, futures, generators, channels, locks,
 * guards, atomics): the value model reaches them by the pat_ext_*
 * functions below alone */
static inline int tag_is_ext(uint64_t t) {
    return t == TAG_TASK || t == TAG_FUTURE || (t >= TAG_ARC && t <= TAG_GUARD) || (t >= TAG_CHAN && t <= TAG_GEN);
}
#define IS_NUM_TAG(t) ((t) >= TAG_I8 && (t) <= TAG_F32)
#define IS_NUM_INT_TAG(t) ((t) >= TAG_I8 && (t) <= TAG_U64)
#define IS_NUM_FLOAT_TAG(t) ((t) >= TAG_F16 && (t) <= TAG_F32)
const char *num_name(int64_t tag);
void pat_int_overflow(void);
/* a tuple shares the list representation (ListData, immutable by the
 * checker); a type value (`int`, a class name, `type(x)`) is its name
 * in u.s */

/* a list is a growable array. A list whose static element type is a
 * scalar (`list[int]`, `list[float]`, `list[bool]`, `list[char]` —
 * `kind` 'i', 'f', 'o', 'c') holds the payload bits of its elements
 * directly, no boxes: the compiled code appends, reads, writes and
 * iterates it raw; the dynamic accessors box on the way out and unbox
 * on the way in. Any other list ('b') holds counted references. Every
 * list operation accepts either kind: a list the runtime builds for a
 * scalar element type (`keys()` of a `dict[int, ...]`, say) is boxed,
 * and the raw accessors convert. */
typedef struct {
    Slot *items;
    PTR_PAD(0)
    int64_t len;
    int64_t cap;
    char kind;
    /* a set's hash index over its elements (like DictData's: positions
     * or -1, a power of two above twice the length); NULL for a list
     * (the runtime library in Pat reads its words: runtime/core/set.pat) */
    int64_t *index;
    PTR_PAD(1)
    int64_t index_cap;
} ListData;

/* a class instance: named fields. A field declared with a scalar type
 * (`int`, `float`, `bool`, `char` — `kinds[i]` is 'i', 'f', 'o', 'c')
 * holds its payload bits in `values[i]` directly, no box: the compiled
 * code reads and writes it raw; the dynamic accessors box on the way
 * out and unbox on the way in. Any other field ('b') holds a counted
 * reference to a box. */
/* what every instance of a class shares: its name,
 * fields and storage kinds, interned once, and its `drop` method, found
 * when the descriptor is made and replaced when `drop` is registered
 * again (runtime.c, class_desc_slow and pat_register_method) */
typedef struct {
    const char *name;
    const char *field_names;
    const char *kinds;
    int64_t nfields;
    void *drop; /* PatMethodFn, NULL without a drop method (atomic accesses) */
} ClassDesc;

typedef struct {
    const char *class_name;
    PTR_PAD(0)
    const char *field_names; /* comma-separated, e.g. "x,y" */
    PTR_PAD(1)
    int64_t nfields;
    Slot *values;      /* just past this struct, in the box's allocation */
    PTR_PAD(2)
    const char *kinds; /* one char per field */
    PTR_PAD(3)
    ClassDesc *desc;
    PTR_PAD(4)
} ClassData;

/* An instance is one allocation (pat_class_new, the only maker of a
 * TAG_CLASS box): the Obj, its ClassData right after it (Obj.u.c ==
 * o + 1), then the field slots (ClassData.values == cd + 1). Field i's
 * slot is so at a constant offset from the box, CLASS_SLOTS + 8 * i,
 * where the compiled code reads and writes a field of a known class
 * (src/lir/lower.rs, field_slot_addr); the runtime's accessors by name
 * go through Obj.u.c and ClassData.values. The pointers are padded to 8
 * bytes (PTR_PAD) so the offset is the same on a 32-bit target. */
#define CLASS_SLOTS 72
_Static_assert(sizeof(Obj) + sizeof(ClassData) == CLASS_SLOTS, "the backends address a class instance's field slots at box + 72");

/* the backends read and write a raw list element inline — through
 * Obj.u.l at offset 16, then ListData.items at 0, .len at 8, .cap at
 * 16, .kind at 24 */
_Static_assert(offsetof(Obj, u) == 16, "the backends load a value's data at offset 16");
_Static_assert(offsetof(ListData, items) == 0 && offsetof(ListData, len) == 8 && offsetof(ListData, cap) == 16 && offsetof(ListData, kind) == 24,
               "the backends access a list's items, len, cap and kind at offsets 0, 8, 16 and 24");

/* a dict: (key, value) pairs in insertion order (iteration, display,
 * keys()/values()/items() follow it, like the interpreter; a removal
 * moves the later pairs down one place), found
 * through an open-addressing hash index over the pairs: `index[h]`
 * holds a key's hash and its pair's position (-1: empty), `index_cap` a
 * power of two kept above twice the length. Keys that compare equal
 * hash alike (value_hash). A probe compares the hashes in the index and
 * reads a key only on a match — and not at all for a raw integer,
 * boolean or char key, whose hash (mix64) is a bijection. */
typedef struct {
    uint64_t h;
    int64_t at;
} DictSlot;

/* its words are read by the runtime library in Pat (runtime/core/dict.pat):
 * the pointers padded to 8 bytes on a 32-bit target */
typedef struct {
    Slot *keys;
    PTR_PAD(0)
    Slot *values;
    PTR_PAD(1)
    int64_t len;
    int64_t cap;
    DictSlot *index;
    PTR_PAD(2)
    int64_t index_cap;
    /* two words kept where the remembered last key was: the kinds stay
     * at bytes 64 and 65, where programs that walk values read them
     * (../patdyn's dyn.pat reads this layout, as dict.pat does) */
    int64_t reserved[2];
    /* storage kinds ('i', 'f', 'o', 'c' raw payloads, 'b' boxes) of the
     * keys and of the values: a dict[int, float] holds no boxes */
    char kkind;
    char vkind;
} DictData;
_Static_assert(offsetof(DictData, len) == 16 && offsetof(DictData, index) == 32 && offsetof(DictData, index_cap) == 40 && offsetof(DictData, kkind) == 64,
               "runtime/core/dict.pat reads a dict's words 0 to 5 and its kinds at byte 64");

/* a set reuses the ListData layout (a growable array of tagged objects,
 * matching the interpreter's Vec-backed set); the tag distinguishes the
 * display/equality/iteration behavior. A literal, set() and add() keep
 * the first of equal elements (spec/stdlib.md, set[T]). */

/* an enum instance: a variant of a nominal sum type, with a payload */
/* an enum value: the names are the interned variant's
 * (never freed), `vid` its index in the variant table, the payload in
 * the same allocation as the box; a variant without payload is one
 * immortal value (never allocated twice) */
typedef struct {
    const char *enum_name;
    PTR_PAD(1)
    const char *variant;
    PTR_PAD(2)
    Slot *payload; /* word 2: the compiled code reads an Option's or a Result's */
    PTR_PAD(3)
    int64_t npayload;
    int64_t vid; /* word 4 */
} EnumData;

/* simd[T, N] (see the simd section): the lanes' box tag and carried
 * bits, in the box's allocation */
typedef struct {
    int64_t lane_tag;
    int64_t n;
    int64_t bits[];
} SimdData;

void *lane_box(int64_t tag, int64_t bits);
void *simd_binop(Obj *x, Obj *y, char op);
void *simd_neg(Obj *x);
void *simd_reduce(Obj *x, char op);
void simd_display(Obj *x, Out *f);
void display_to_stream(void *a, Out *f);
int64_t pat_chan_len(int64_t c);

/* the prelude's variants, interned first: their indices are constants */
/* the backends know these four (codegen, `box_to_agg`) */
enum { VID_NONE = 0, VID_SOME = 1, VID_OK = 2, VID_ERR = 3 };

/* an exception value: a builtin error type (ValueError, IoError, ...)
 * with a message (like the interpreter's Value::Exception); runtime/
 * value.pat reads the message at word 1 */
typedef struct {
    char *type_name;
    PTR_PAD(0)
    char *message;
    PTR_PAD(1)
} ExceptionData;
/* a closure: a trampoline function pointer plus the captured values
 * (a shared-borrow snapshot taken at creation). The trampoline has the
 * method-trampoline signature: i64 tramp(Slot *caps, Slot *args,
 * int64_t nargs) — it unpacks the captures and the call arguments and
 * calls the lifted lambda function. `name` is set for function values
 * (`f = helper` — displayed `<fn helper>`); NULL for lambdas
 * (`<lambda>`). */
typedef struct {
    void *tramp;
    PTR_PAD(0)
    Slot *caps; /* word 1 */
    PTR_PAD(1)
    int64_t ncaps;
    char *name;
    PTR_PAD(2)
    /* the typed entry (word 4): (caps, the arguments at their types) to
     * the result at its type, called directly by a call site whose
     * static type's ABI hashes to `sig` (word 5); NULL and 0 when none */
    void *direct;
    PTR_PAD(3)
    int64_t sig;
    /* appended (words 6+): for dynamic calls (pat_call_closure), the
     * argument count and one kind byte per argument — 'b' boxed (any
     * tag, unchecked), 'i'/'f'/'o'/'c'/'p' the scalar/ptr tags, or a
     * fixed-width numeric's tag (25..34) — so a mismatch panics instead
     * of the callee reading the box as another layout */
    int64_t nargs;
    PTR_PAD(4)
    /* static (a codegen string), not freed; a top-level function's has,
     * after its nargs kind bytes, a NUL and its parameter names joined
     * with commas (patdyn's fn_param_names), then a NUL and the
     * parameters' constraints (`int[ge=1]`): a JSON array, null or an
     * object a parameter, or nothing when none has any (patdyn's
     * fn_param_constraints), then a NUL and the parameters' literal
     * defaults: a JSON array, `[value]` or `[]` a parameter, or nothing
     * when none has one (patdyn's fn_param_defaults) */
    char *kinds;
} ClosureData;

/* ptr[T] (std.ptr, FFI): a raw C pointer; `owned` for `own ptr[T]`
 * (freed on drop with the C allocator — "whoever allocates,
 * deallocates"; passing it to an `own ptr` parameter releases it). */
typedef struct {
    void *p;
    int owned;
} PtrData;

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

void *pat_box_char(int64_t cp);
double pat_unbox_float(void *v);
uint8_t pat_truthy(void *a);
void *pat_index_get(void *v, void *key);
void pat_index_set(void *v, void *key, void *value);
void *pat_pow(void *a, void *b);
void *pat_int(void *v);
void *pat_float(void *v);
void *pat_char(void *v);
void pat_raise_obj(void *e);
void *pat_unwrap(void *v);
void *pat_result_ok(void *v);
void *pat_enum_new(const char *enum_name, const char *variant, Slot *payload, int64_t npayload);
const char *pat_type_name(void *v);
void *builtin_method_dispatch(void *recv, const char *name, Slot *args, int64_t nargs);
void *pat_unwrap_or_pass(void *v);
void *pat_set_new_k(int64_t kind);
void pat_set_add_raw(void *set, int64_t tag, int64_t bits);
void pat_set_add(void *set, void *elem);
void *pat_dict_new_k(int64_t kkind, int64_t vkind);
void pat_dict_put(void *dict, int64_t ktag, int64_t k, int64_t vtag, int64_t v);
void *pat_class_new(const char *class_name, const char *field_names, int64_t nfields, const char *kinds);
void *pat_clone(void *v);

void pat_panic_msg(const char *msg);
/* pat_panic_msg of a text the caller hands over (malloc'd, or a panic's
 * text as the runtime keeps it: freed by pat_panic_text_free) */
void pat_panic_take(char *m);
/* free a panic's text (the static one of an out-of-memory panic stays) */
void pat_panic_text_free(char *m);
/* PAT_DEBUG_PTR=1: compiled std.ptr dereferences check for a null pointer
 * and panic (the interpreter always does) instead of faulting */
extern int pat_ptr_debug;
int pat_ptr_debug_flag(void);
void array_display(ArrayData *ad, Out *f);
void *array_clone(ArrayData *ad);
void array_free(ArrayData *ad);
int64_t arr_get(ArrayData *ad, int64_t i);

typedef struct {
    int64_t start, stop, step;
} RangeData;

/* the number of values, exact (up to 2^64 - 1): the distance from the
 * start toward the stop and the step's size, in unsigned 64 bits (they
 * cannot overflow: the span of two int64 fits) */
static uint64_t range_count(RangeData *r) {
    int up = r->step > 0;
    if (up ? r->stop <= r->start : r->start <= r->stop) return 0;
    uint64_t span = up ? (uint64_t)r->stop - (uint64_t)r->start : (uint64_t)r->start - (uint64_t)r->stop;
    uint64_t step = up ? (uint64_t)r->step : -(uint64_t)r->step;
    return (span - 1) / step + 1;
}

/* the number of values, saturated: a count beyond an int's range
 * (range(-2**63, 2**63 - 1)) is never reached by a loop */
static int64_t range_len(RangeData *r) {
    uint64_t n = range_count(r);
    return n > (uint64_t)INT64_MAX ? INT64_MAX : (int64_t)n;
}

/* len() of a range: its count, an overflow beyond an int's range */
static int64_t range_len_exact(RangeData *r) {
    uint64_t n = range_count(r);
    if (n > (uint64_t)INT64_MAX) pat_panic_msg("RuntimeError: integer overflow");
    return (int64_t)n;
}

/* the value at position i, counted from the end when negative (against
 * the exact count) */
static int64_t range_at(RangeData *r, int64_t i) {
    uint64_t n = range_count(r);
    /* -1 is the last: m = -(i + 1) positions back from it */
    uint64_t m = i < 0 ? (uint64_t)(-(i + 1)) : (uint64_t)i;
    if (m >= n) pat_panic_msg("IndexError: range index out of bounds");
    uint64_t at = i < 0 ? n - 1 - m : m;
    /* the element is in range; the product alone may not be */
    return (int64_t)((uint64_t)r->start + at * (uint64_t)r->step);
}

static int range_contains(RangeData *r, int64_t x) {
    int inside = r->step > 0 ? (r->start <= x && x < r->stop) : (r->stop < x && x <= r->start);
    if (!inside) return 0;
    uint64_t span = r->step > 0 ? (uint64_t)x - (uint64_t)r->start : (uint64_t)r->start - (uint64_t)x;
    uint64_t step = r->step > 0 ? (uint64_t)r->step : -(uint64_t)r->step;
    return span % step == 0;
}


/* write a Unicode code point as UTF-8 (1-4 bytes + NUL) into out (>= 5 bytes) */
static void cp_to_utf8(uint32_t cp, char *out) {
    if (cp < 0x80) {
        out[0] = (char)cp;
        out[1] = 0;
    } else if (cp < 0x800) {
        out[0] = (char)(0xC0 | (cp >> 6));
        out[1] = (char)(0x80 | (cp & 0x3F));
        out[2] = 0;
    } else if (cp < 0x10000) {
        out[0] = (char)(0xE0 | (cp >> 12));
        out[1] = (char)(0x80 | ((cp >> 6) & 0x3F));
        out[2] = (char)(0x80 | (cp & 0x3F));
        out[3] = 0;
    } else {
        out[0] = (char)(0xF0 | (cp >> 18));
        out[1] = (char)(0x80 | ((cp >> 12) & 0x3F));
        out[2] = (char)(0x80 | ((cp >> 6) & 0x3F));
        out[3] = (char)(0x80 | (cp & 0x3F));
        out[4] = 0;
    }
}

/* the number of Unicode code points in a UTF-8 string */
static int64_t str_codepoints(const char *s) {
    int64_t n = 0;
    for (const char *p = s; *p; ) {
        unsigned char c = (unsigned char)*p;
        p += (c & 0x80) == 0 ? 1 : (c & 0xE0) == 0xC0 ? 2 : (c & 0xF0) == 0xE0 ? 3 : 4;
        n++;
    }
    return n;
}

/* the code point at index idx (caller bounds-checks; negative idx counts
 * from the end) */
static uint32_t str_codepoint_at(const char *s, int64_t idx) {
    if (idx < 0) idx = str_codepoints(s) + idx;
    for (const char *p = s; *p; ) {
        unsigned char c = (unsigned char)*p;
        int clen = (c & 0x80) == 0 ? 1 : (c & 0xE0) == 0xC0 ? 2 : (c & 0xF0) == 0xE0 ? 3 : 4;
        if (idx == 0) {
            uint32_t cp = (uint32_t)(unsigned char)p[0];
            if (clen == 1) return cp;
            if (clen == 2) return ((cp & 0x1F) << 6) | ((uint32_t)(unsigned char)p[1] & 0x3F);
            if (clen == 3) return ((cp & 0x0F) << 12) | (((uint32_t)(unsigned char)p[1] & 0x3F) << 6) | ((uint32_t)(unsigned char)p[2] & 0x3F);
            return ((cp & 0x07) << 18) | (((uint32_t)(unsigned char)p[1] & 0x3F) << 12) | (((uint32_t)(unsigned char)p[2] & 0x3F) << 6) | ((uint32_t)(unsigned char)p[3] & 0x3F);
        }
        p += clen;
        idx--;
    }
    return 0;
}

/* s[i]: the i-th code point (negative from the end), in one walk for a
 * non-negative index; out of bounds panics */
static int64_t str_index(const char *s, int64_t i) {
    if (i < 0) i += str_codepoints(s);
    if (i >= 0) {
        int64_t k = 0;
        for (const char *p = s; *p; k++) {
            unsigned char c = (unsigned char)*p;
            int clen = (c & 0x80) == 0 ? 1 : (c & 0xE0) == 0xC0 ? 2 : (c & 0xF0) == 0xE0 ? 3 : 4;
            if (k == i) return (int64_t)str_codepoint_at(p, 0);
            p += clen;
        }
    }
    pat_panic_msg("IndexError: string index out of bounds");
    return 0;
}

/* live and allocated boxes per tag (PAT_MEMSTATS=1 prints them at
 * exit: a live count that grows with the work is a leak; an allocation
 * count shows what the compiled code boxes) */
#define TAG_COUNT (TAG_ATOMIC + 1)
extern int64_t g_live[TAG_COUNT];
extern int64_t g_alloc[TAG_COUNT];

/* counting is on only under PAT_MEMSTATS: read once when the runtime is
 * loaded (before any box), so an ordinary run pays one predictable
 * branch per allocation, not two atomic increments on shared lines */
extern int g_memstats;


/* Freed small boxes are kept per thread, by 16-byte size class, and
 * handed out again: most boxes are short-lived and of a few sizes.
 * Compiled out under AddressSanitizer (it must see every free). */
#if defined(__SANITIZE_ADDRESS__)
#define BOX_FREELIST 0
#elif defined(__has_feature)
#if __has_feature(address_sanitizer)
#define BOX_FREELIST 0
#endif
#endif
#ifndef BOX_FREELIST
#define BOX_FREELIST 1
#endif
/* One thread or several. While only the program's thread can touch a
 * box, the reference counts are plain integers (no atomic instruction)
 * and the free lists are plain globals (no thread-local lookup): before
 * the first task, and again whenever the pool is idle (no task queued,
 * none running). A task's submission sets g_atomic_rc under the pool's
 * lock before queueing it (pool_start, before its first pthread_create);
 * the program's thread clears it under that lock when it sees the pool
 * idle, at the end of a join, a Task's drop or a wait on a channel
 * (platform.c, pool_quiet_check, which gives the argument). A library
 * keeps it set: its C or Python callers may come from several threads.
 * Its writes are relaxed atomic stores (flag_set): no access races (the
 * argument), but a plain store of 0 and of 1 lets LLVM's link-time
 * optimizer shrink the int to a bool, and every test then costs an
 * instruction more on arm64 (ldrb, cmp, b.eq for ldr, cbnz): 22 million
 * of pystone's 1,860 with the pool linked. */
extern int g_atomic_rc;
static inline void flag_set(int v) { __atomic_store_n(&g_atomic_rc, v, __ATOMIC_RELAXED); }

#define FL_CLASSES 16 /* sizes up to 256 bytes */
#define FL_MAX 1024   /* boxes kept per class and thread */
typedef struct {
    void *fl[FL_CLASSES + 1];
    int n[FL_CLASSES + 1];
} FreeLists;
extern PAT_TLS FreeLists t_fls;
/* the free lists while the program's thread is the only one touching
 * boxes (what they hold when the pool is busy stays there, as the
 * thread's t_fls does meanwhile: at most FL_MAX boxes a class each) */
extern FreeLists g_fls;

static size_t fl_class(size_t size) { return (size + 15) / 16; }









/* a fresh box of a tag and `extra` zeroed bytes after it (a string's
 * lengths), its payload left to the caller: the runtime library written
 * in Pat (runtime/core/list.pat, dict.pat, set.pat, str.pat) builds its
 * lists, dicts, sets and strings in it */


/* give a fresh box another tag (a list built as a tuple): the memory
 * statistics move with it */


const char *tag_name(uint64_t tag);




/* the trampoline signatures the compiled code calls back with */
typedef Word (*PatMethodFn)(Word self, Slot *args, int64_t nargs);
typedef Word (*PatOperatorFn)(Word a, Word b);

/* the task, future and channel boxes (defined in platform.c's sections;
 * the value model reads them: join/await, drops) */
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

struct PatFrame;

typedef struct Coro {
    void *sp;              /* the saved stack pointer while switched out */
    struct PatFrame *frames; /* the panic frames of its stack, while switched out */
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

/* the panic capture inside a pool task (platform.c sets t_panic_jmp, and
 * pat_panic_end longjmps back to the pool loop) */
#ifndef __wasi__
extern PAT_TLS jmp_buf *t_panic_jmp;
#endif
extern PAT_TLS char *t_panic_msg;

/* panic unwinding (spec/types.md): a panic runs `drop` for every owned
 * value in scope. The compiled modes keep a shadow stack: each function
 * with owning slots pushes a frame at entry (its slot addresses, zeroed
 * where empty) and pops it at every exit; pat_panic_msg walks the frames
 * innermost first, releasing every slot that still holds a value, before
 * reporting (or longjmping to a pool task's boundary) */
#define PAT_FRAME_INLINE 8
typedef struct PatFrame {
    struct PatFrame *prev;
    void *inl[PAT_FRAME_INLINE]; /* the first slot addresses, inline (no
                                    * allocation for the common case) */
    void **slots;   /* inl while nslots <= PAT_FRAME_INLINE, else a heap copy */
    int64_t nslots;
    int64_t cap;
} PatFrame;
extern PAT_TLS PatFrame *t_frames;
/* the frames below a panic boundary that resumes its caller (a
 * framework's catching call, a pool task, a REPL snippet): the walk stops
 * there, those frames' functions go on with their values */
extern PAT_TLS PatFrame *t_frames_floor;
extern PAT_TLS int t_in_panic_walk;
/* above 0 while an error leaving a function releases its values (a
 * raise propagating, pat_unwind_drop): a task handle let go then is
 * detached, as one a panic's walk lets go (spec/stdlib.md, std.task) */
extern PAT_TLS int t_unwinding;
void pat_unwind_drop(void *v);
void pat_unwind_enter(void);
void pat_unwind_leave(void);
void pat_frame_push(PatFrame *f);
void pat_frame_pop(void);
void pat_frame_add(void *slot_addr, int64_t idx);

/* every top-level function of the runtime, visible in both files */
__int128 __multi3(__int128 a, __int128 b);
__int128 __ashlti3(__int128 a, int n);
unsigned __int128 __lshrti3(unsigned __int128 a, int n);
/* std.math's hypot (CORE-MATH's, runtime/vendor/core-math): eigh's loops */
double cr_hypot(double x, double y);
/* float `**` (runtime/c/math.c): pat_pow, pat_pow_float, num_binop */
double pat_powd(double x, double y);
float pat_powf32(float x, float y);
void __sanitizer_finish_switch_fiber(void *fake_stack_save, const void **bottom_old, size_t *size_old);
void __sanitizer_start_switch_fiber(void **fake_stack_save, const void *bottom, size_t size);
int main(int argc, char **argv);
void *pat_add(void *a, void *b);
void *pat_argv(void);
void *pat_array_box(void *items, int64_t kind, int64_t pos);
void pat_array_put(void *items, int64_t kind, int64_t pos, void *v);
int64_t pat_atomic_add(int64_t a, int64_t d);
int64_t pat_atomic_cas(int64_t a, int64_t expected, int64_t v);
int64_t pat_atomic_load(int64_t a);
void pat_atomic_store(int64_t a, int64_t v);
void *pat_await(void *v);
void *pat_bitand(void *a, void *b);
void *pat_bitnot(void *a);
void *pat_bitor(void *a, void *b);
void *pat_bitxor(void *a, void *b);
void *pat_block_on(void *v);
void *pat_box_bool(uint8_t v);
void *pat_box_char(int64_t cp);
void *pat_box_float(double v);
void *pat_box_int(int64_t v);
void *pat_box_new(int64_t tag, int64_t extra);
void *pat_box_none(void);
void *pat_box_num(int64_t tag, int64_t bits);
void *pat_box_ptr(void *p, int64_t owned);
void *pat_box_str(const char *s);
void *pat_call_closure(void *closure, Slot *args, int64_t nargs);
void *pat_call_method(void *recv, const char *name, Slot *args, int64_t nargs);
void pat_chan_close(int64_t c);
void pat_chan_commit(int64_t c);
int64_t pat_chan_len(int64_t c);
int64_t pat_chan_new(int64_t bound, int64_t kind);
int64_t pat_chan_reserve(int64_t c);
int64_t pat_chan_take(int64_t c, int64_t block);
void pat_chan_taken(int64_t c);
void *pat_char(void *v);
int64_t pat_char_of_int(int64_t i);
int64_t pat_char_raw(void *v);
void *pat_class_new(const char *class_name, const char *field_names, int64_t nfields, const char *kinds);
void *pat_closure_new(void *tramp, void *direct, int64_t sig, Slot *caps, int64_t ncaps, int64_t nargs, const char *kinds);
void *pat_contains(void *v, void *x);
void pat_coro_main(Coro *c);
void pat_coro_switch(void **save, void *to);
void *pat_display(void *v);
void *pat_div(void *a, void *b);
int64_t pat_div_int(int64_t a, int64_t b);
void pat_drop(void *v);
void pat_ensure_init(void);
uint8_t pat_enum_is_variant(void *v, const char *variant);
void *pat_enum_new(const char *enum_name, const char *variant, Slot *payload, int64_t npayload);
void *pat_enum_payload(void *v, int64_t i);
void *pat_eq(void *a, void *b);
uint8_t pat_error_is(void *v, const char *type_name);
void *pat_exception_new(const char *type_name, void *msg);
void *pat_expect(void *v, void *msg);
void *pat_field_get(void *obj, const char *name);
void *pat_field_get_i(void *obj, int64_t idx);
int64_t pat_field_get_raw(void *obj, int64_t idx, int64_t tag);
void pat_field_set(void *obj, const char *name, void *value);
void pat_field_set_i(void *obj, int64_t idx, void *value);
void pat_field_set_raw(void *obj, int64_t idx, int64_t tag, int64_t bits);
void *pat_float(void *v);
double pat_float_raw(void *v);
int64_t pat_float_to_int(double f);
int64_t pat_fmt_float(double v, int64_t tag, char *out);
void *pat_format(void *v, void *spec);
void *pat_fn_new(void *tramp, void *direct, int64_t sig, const char *name, int64_t nargs, const char *kinds);
void *pat_future_new(void *tramp, Slot *args, int64_t nargs);
int64_t pat_gen_kind(void *gen);
void *pat_gen_list(void *gen);
void *pat_gen_new(void *tramp, Slot *args, int64_t nargs, int64_t kind);
int64_t pat_gen_resume(void *gen);
void *pat_gen_take_error(void *gen);
int64_t pat_gen_value(void *gen);
void *pat_gen_yield(int64_t item);
void *pat_gather(void *futures);
void *pat_spawn_local(void *fut, const char *site);
void *pat_ge(void *a, void *b);
int64_t pat_gemm(int64_t kind, int64_t ta, int64_t tb, int64_t m, int64_t n, int64_t k, int64_t xa, int64_t lda, int64_t ya,
                 int64_t ldb, int64_t outa);
void *pat_global_get(const char *name);
void *pat_global_find(const char *name);
int64_t pat_value_encode(void *v, unsigned char **out, int64_t *len);
void *pat_value_decode(const unsigned char *p, int64_t len);
int64_t pat_proc_spawn_fds(const char *args, const char *cwd, const char *env, const int64_t *keep, int64_t nkeep, int64_t *out);
int64_t pat_proc_spawn(const char *args, const char *cwd, const char *env, int64_t *out);
int64_t pat_pipe(int64_t *out);
int64_t pat_close_fd(int64_t fd);
int64_t pat_fd_check(int64_t fd);
int64_t pat_fd_poll(const int64_t *fds, int64_t *want, int64_t n, int64_t timeout_ms);
int64_t pat_fd_read(int64_t fd, uint8_t *buf, int64_t n);
int64_t pat_fd_write(int64_t fd, const uint8_t *p, int64_t n);
int64_t pat_fd_set_blocking(int64_t fd, int64_t blocking);
int64_t pat_fd_socketpair(int64_t *out);
int64_t pat_fd_open(const char *path, int64_t how, int64_t perm, int64_t follow);
int64_t pat_fd_pread(int64_t fd, uint8_t *buf, int64_t n, int64_t off);
int64_t pat_fd_pwrite(int64_t fd, const uint8_t *p, int64_t n, int64_t off);
int64_t pat_fd_listen_unix(const char *path);
int64_t pat_fd_connect_unix(const char *path);
int64_t pat_fd_accept(int64_t fd);
int64_t pat_proc_exe_path(uint8_t *buf, int64_t n);
int64_t pat_proc_getpid(void);
int64_t pat_proc_setsid(void);
int64_t pat_proc_signal(int64_t pid, int64_t sig);
int64_t pat_proc_poll(int64_t pid);
int64_t pat_proc_wait(int64_t pid);
int64_t pat_bgzf_block(int64_t fd, int64_t at, uint8_t *out, uint8_t *scratch, int64_t *csize);
int64_t pat_proc_kill(int64_t pid);
int64_t pat_proc_interrupt(int64_t pid);
int64_t pat_pty_start(const char *args, int64_t cols, int64_t rows, const char *cwd, const char *env, int64_t *out);
int64_t pat_pty_resize(int64_t fd, int64_t cols, int64_t rows);
int64_t pat_pty_read(int64_t fd, uint8_t *buf, int64_t n);
int64_t pat_pty_write(int64_t fd, const uint8_t *buf, int64_t n);
int64_t pat_pty_wait(int64_t fd, int64_t write, int64_t stop);
int64_t pat_pty_reap(int64_t pid, int64_t fd, int64_t stop);
void *pat_global_get_i(int64_t i, const char *name);
void pat_global_set(const char *name, void *value);
void pat_global_cell(const char *name, int64_t *cell, int64_t kind);
void pat_global_set_i(int64_t i, void *value);
void *pat_gt(void *a, void *b);
void *pat_index_get(void *v, void *key);
void *pat_index_get_i(void *v, int64_t i);
void pat_index_set(void *v, void *key, void *value);
void pat_index_set_i(void *v, int64_t i, void *value);
void pat_init(void);
void *pat_int(void *v);
void pat_int_overflow(void);
int64_t pat_int_raw(void *v);
void *pat_is_err(void *v);
void *pat_is_none(void *v);
void *pat_is_ok(void *v);
void *pat_is_some(void *v);
void *pat_iter_get(void *v, int64_t i);
int64_t pat_iter_get_raw(void *v, int64_t i, int64_t tag);
int64_t pat_iter_len(void *v);
void *pat_iter_next(void *v, int64_t i);
int pat_jit_repl(void (*init)(void), Word (*mainf)(void));
int pat_jit_run(void (*init)(void), Word (*mainf)(void), int64_t throws, int argc, char **argv);
void *pat_le(void *a, void *b);
void *pat_len(void *v);
int64_t pat_len_raw(void *v);
void *pat_load_npy(void *path, void *kind_box, void *rank_box);
int64_t pat_lock_acquire(int64_t lock, int64_t kind);
int64_t pat_lock_new(int64_t rw);
void *pat_lt(void *a, void *b);
void *pat_map_npy(void *path, void *kind_box, void *rank_box);
void *pat_mod(void *a, void *b);
double pat_mod_float(double a, double b);
double pat_floordiv_float(double a, double b);
void *pat_floordiv(void *a, void *b);
void *pat_mul(void *a, void *b);
void *pat_ne(void *a, void *b);
void *pat_neg(void *a);
void *pat_num_convert(int64_t tag, void *v);
double pat_num_round(int64_t tag, double x);
double pat_num_round_int(int64_t tag, int64_t v, int64_t is_u64);
void pat_panic_obj(void *msg);
void *pat_par_map(void *xs, void *f);
double pat_perf_counter(void);
void pat_exit(int64_t code);
void *pat_time_ns(void);
void *pat_local_utc_offset(void *t);
void *pat_pow(void *a, void *b);
double pat_pow_float(double a, double b);
int64_t pat_pow_int(int64_t a, int64_t b);
void *pat_propagate(void *v);
void *pat_ptr_null(void);
void pat_ptr_release(void *v);
void pat_ptr_free(void *v);
void *pat_ptr_realloc(void *p, int64_t n, int64_t w);
void *pat_ptr_resize(void *v, int64_t n, int64_t w);
void *pat_py_eval(void *expr);
void *pat_py_run(void *code);
void pat_raise_obj(void *e);
void *pat_range(int64_t lo, int64_t hi, int64_t step);
void pat_range_check_step(int64_t step);
void *pat_re_compile(const char *pattern, char *err, int64_t *groups);
int64_t pat_re_exec(void *re, const char *text, int64_t at, int64_t len, int64_t *m, int64_t n);
void pat_re_check_text(void *re, const char *text, int64_t len);
void pat_register_display(const char *class_name, PatMethodFn fn);
void pat_register_method(const char *class_name, const char *method_name, PatMethodFn fn);
void pat_register_operator(const char *class_name, const char *trait_name, const char *symbol, PatOperatorFn fn);
void pat_release(void *v);
void *pat_result_err(void *e);
uint8_t pat_result_is_err(void *v);
void *pat_result_ok(void *v);
void *pat_save_npy(void *path, void *a);
void pat_set_threads(int64_t n);
void *pat_shl(void *a, void *b);
int64_t pat_shl_int(int64_t a, int64_t b);
void *pat_shr(void *a, void *b);
int64_t pat_shr_int(int64_t a, int64_t b);
void *pat_simd_alloc(int64_t lane_tag, int64_t n);
int64_t *pat_simd_bits(void *v);
void *pat_simd_from_bits(int64_t lane_tag, int64_t n, const int64_t *bits);
void *pat_simd_load(int64_t lane_tag, int64_t n, const void *addr);
void *pat_simd_new(void *x, int64_t n);
void pat_simd_store(void *x, void *addr);
void *pat_sleep(void *secs);
void *pat_slice(void *v, int64_t lo, int64_t hi);
int64_t pat_sock_open(const char *host, int64_t port, int64_t listener);
/* std.dataframe's C kernels (dataframe.c; runtime/std/dataframe.pat
 * declares them as __c_pat_df_*; the extern prefix strips to these
 * symbols) and the mode flag (1 in the compiled modes, 0 in the interpreter) */
void *pat_native(void);
void *pat_df_list_new(char kind, int64_t n);
void *pat_df_list_new_nz(char kind, int64_t n);
void pat_df_binop(int64_t packed, int64_t la, int64_t lb, int64_t ow, int64_t n);
void pat_df_scalar(int64_t packed, int64_t la, int64_t si, double sf, int64_t ow, int64_t n);
int64_t pat_df_select(int64_t mw, int64_t ow, int64_t n, int64_t base);
void pat_df_gather(char k, int64_t sw, int64_t iw, int64_t ow, int64_t n);
int64_t pat_df_gather_into(int64_t k, int64_t sw, int64_t iw, int64_t ow, int64_t lo, int64_t hi);
int64_t pat_df_gather_na(int64_t k, int64_t sw, int64_t iw, int64_t ow, int64_t lo, int64_t hi);
void pat_df_fillna(int64_t packed, int64_t aw, int64_t fw, int64_t ow, int64_t n);
void pat_df_flags(int64_t k, int64_t aw, int64_t ow, int64_t n, int64_t neg);
/* the CSV parse kernel (read_df's native path): parse returns a CsvChunk
 * word; packed = keepn | (has_header << 32), keep_word a list[int] box
 * (keepn < 0: all columns) */
int64_t pat_df_csv_parse(int64_t tp, int64_t tlen, int64_t lo, int64_t hi, int64_t keep_word, int64_t packed);
int64_t pat_df_csv_ncols(int64_t cw);
int64_t pat_df_csv_nrows(int64_t cw);
int64_t pat_df_csv_nhdr(int64_t cw);
int64_t pat_df_csv_err(int64_t cw);
int64_t pat_df_csv_infer(int64_t cw, int64_t j);
void pat_df_csv_col(int64_t cw, int64_t j, int64_t kind, int64_t tp, int64_t ow, int64_t base);
void pat_df_csv_header(int64_t cw, int64_t tp, int64_t ow);
void pat_df_csv_free(int64_t cw);
void pat_df_concat(int64_t ow, int64_t parts_word, int64_t nparts);
int64_t pat_df_gids(char k, int64_t kw, int64_t gw);

int64_t pat_df_group_flat(int64_t gw, int64_t ng, int64_t selw);
int64_t pat_df_firsts(int64_t bw, int64_t ng);
int64_t pat_df_agg_groups(int64_t aw, int64_t bw, int64_t ng, int64_t packed, int64_t glo, int64_t ghi);
int64_t pat_df_list_concat(int64_t pw);
int64_t pat_df_sort_range(int64_t k, int64_t kw, int64_t lo, int64_t n, int64_t desc);
void pat_df_merge(int64_t k, int64_t partsw, int64_t kw, int64_t ow, int64_t n, int64_t desc);
int64_t pat_df_join_build(char k, int64_t rw);
void pat_df_join_free(int64_t h);
int64_t pat_df_join_probe(int64_t hpack, int64_t lw, int64_t lo, int64_t hi);
int64_t pat_df_parquet_prep(int64_t namesw, int64_t kindsw, int64_t colsw);
void pat_df_parquet_free(int64_t colsp);
int64_t pat_df_gids_local(char k, int64_t kw, int64_t selw, int64_t lo, int64_t hi, int64_t gw);
int64_t pat_df_gids_merge(int64_t hword, int64_t cword, int64_t gw, int64_t selw);
int64_t pat_df_share_col(int64_t w);
int64_t pat_df_share_cols(int64_t cw);
int64_t pat_df_compose(int64_t sw, int64_t iw);
/* the Arrow C Data Interface stream helpers (the stream comes from the
 * parquet shim; these only call through its callbacks) */
int64_t pat_arrow_stream_schema(int64_t stream);
int64_t pat_arrow_schema_nchildren(int64_t sw);
int64_t pat_arrow_schema_field(int64_t sw, int64_t i);
void pat_arrow_schema_release(int64_t sw);
int64_t pat_arrow_stream_next(int64_t stream);
int64_t pat_arrow_batch_len(int64_t bw);
int64_t pat_arrow_col(int64_t bw, int64_t i);
void pat_arrow_batch_release(int64_t bw);
void pat_arrow_stream_release(int64_t stream);
int64_t pat_arrow_col_import(int64_t aw, int64_t fmtw, int64_t ow, int64_t base, int64_t lo, int64_t hi);
int64_t pat_arrow_batch_import(int64_t bw, int64_t fmtsw, int64_t owsw, int64_t base, int64_t lo, int64_t hi);
int64_t pat_df_compose_into(int64_t sw, int64_t iw, int64_t ow, int64_t lo, int64_t hi);
int64_t pat_df_topk(int64_t k, int64_t kw, int64_t kk, int64_t desc);
int64_t pat_sock_prepare(int64_t fd);
int64_t pat_sock_wait(int64_t fd, int64_t write);
int64_t pat_sock_wait_until(int64_t fd, int64_t write, double deadline);
int64_t pat_sock_wait_for(int64_t fd, int64_t write, double seconds);
int64_t pat_sock_connect_for(const char *host, int64_t port, double seconds);
void *pat_spawn_async(void *tramp, Slot *args, int64_t nargs, const char *site);
int64_t *pat_stdin_cell(void);
int64_t pat_utf8_valid(const uint8_t *p, int64_t n);
int64_t pat_utf8_count_valid(const uint8_t *p, int64_t n);
int64_t pat_utf8_lossy(const uint8_t *p, int64_t n, uint8_t *dst);
int64_t pat_pread_full(int64_t fd, uint8_t *buf, int64_t n, int64_t at);
int64_t pat_open_read(const char *path);
void pat_files_settle(void);
void pat_error_report(const char *what, void *e);
int32_t pat_fclose(void *f);
void *pat_fopen(const char *path, const char *mode);
void *pat_fdopen(int32_t fd, const char *mode);
void *pat_stdio(int64_t which);
/* What the value model needs of the platform to write and to end
 * (platform.c). pat_console_write writes n bytes to standard output
 * (CONSOLE_OUT), to standard error after what was written to standard
 * output (CONSOLE_ERR; no byte: that alone), or to standard error as it
 * is (CONSOLE_ERR_MORE: the pieces of a report begun). The bytes of one
 * call stay together whatever other tasks write. */
#define CONSOLE_OUT 1
#define CONSOLE_ERR 2
#define CONSOLE_ERR_MORE 3
void pat_console_write(int64_t which, const char *p, int64_t n);
/* the process ends with that status, what was written shown (`cold`, as
 * the C library's exit is to the compiler: the code before it is kept out
 * of the way) */
_Noreturn void pat_exit_now(int64_t code) __attribute__((cold));
/* the end of a panic whose drops have run: its text (malloc'd, or a
 * panic's own) goes to the boundary around the call, or else to standard
 * error, and the process ends */
_Noreturn void pat_panic_end(char *text) __attribute__((cold));
/* the one lock over the class and variant tables (runtime.c), taken to
 * add to them; a lookup that finds what it looks for reads them without
 * it. Not reentrant: what runs under it is the tables' own code, and a
 * panic there lets go of it first (its walk runs the program's drops,
 * which may add a variant). */
void pat_core_lock(void);
void pat_core_unlock(void);
/* the bytes a malloc'd block has room for, 0 where the C library does not
 * tell */
size_t pat_usable_size(void *p);
/* What the value model asks of a box of a kind platform.c owns
 * (tag_is_ext). pat_ext_drop releases what it holds, the box itself left
 * to the caller; pat_ext_method gives a method's Result, or NULL for a
 * name it has not; pat_ext_next, of a box pat_ext_is_iterator says is
 * one, the next item as Ok(Some(item)), Ok(None) or Err(e). */
void pat_ext_drop(void *box);
void pat_ext_display(void *box, Out *to);
void *pat_ext_method(void *box, const char *name, Slot *args);
int pat_ext_is_iterator(void *box);
void *pat_ext_next(void *box);
const char *pat_str_cstr(void *v);
void *pat_str_from_cstr(const char *s);
void *pat_str_lit(const char *s, int64_t n);
void *pat_sub(void *a, void *b);
void *pat_task_join(void *task);
void pat_task_detach(void *task);
void pat_future_detach(void *fut);
uint8_t pat_truthy(void *a);
void *pat_tuple_new(Slot *items, int64_t n);
void *pat_type_named(const char *name);
void *pat_type_of(void *v);
int64_t pat_unbox_char(void *v);
double pat_unbox_float(void *v);
int64_t pat_unbox_int(void *v);
void *pat_unbox_ptr(void *v);
void *pat_unwrap(void *v);
void *pat_unwrap_bad(int64_t vid, void *payload, void *msg);
void *pat_unwrap_or(void *v, void *dflt);
void *pat_unwrap_or_pass(void *v);
int64_t pat_value_hash(void *v);
void *pat_with_unwrap(void *v);
void pat_yield_now(void);


/* added by the cross-file fixup */
void *box(uint64_t tag);
void *box_of_bits(char kind, int64_t bits);
void *exception_text(const char *type_name, const char *text);
void *list_item_box(ListData *ld, int64_t i, int *fresh);
void list_take(void *list, void *elem);
void pat_list_append(void *list, void *elem);
void *pat_list_new(void);
Slot slot_at(const Slot *items, char kind, int64_t i);

/* added by the cross-file fixup */
void *arr_first(ArrayData *ad);
void *array_alloc(char kind, int64_t rank, const int64_t *shape);
/* array_extent_bytes's verdicts */
#define ARRAY_NEGATIVE 1
#define ARRAY_TOO_LARGE 2
int array_extent_bytes(char kind, int64_t rank, const int64_t *shape, int64_t *size, size_t *bytes);
ArrayData *array_of(void *v);
void *pat_array_extern(int64_t kind, int64_t rank, const int64_t *shape, void *data, int64_t readonly, void (*release)(void *), void *ctx);
int64_t bits_of_box(void *v, char kind);
void *pat_list_map(void *self, Slot *args, int64_t nargs);
void slot_put(Slot *items, char kind, int64_t i, Slot s);

/* added by the cross-file fixup */
void *pat_list_filter(void *self, Slot *args, int64_t nargs);
void *pat_list_fold(void *self, Slot *args, int64_t nargs);
void *pat_option_and_then(void *self, Slot *args, int64_t nargs);
void *pat_option_map(void *self, Slot *args, int64_t nargs);
void *pat_option_or_else(void *self, Slot *args, int64_t nargs);
void *pat_result_and_then(void *self, Slot *args, int64_t nargs);
void *pat_result_map(void *self, Slot *args, int64_t nargs);
void *pat_result_map_err(void *self, Slot *args, int64_t nargs);

/* added by the cross-file fixup */
void pat_mem_report(void);

size_t kind_width(char k);

/* room for one more element in a list */
static inline void list_grow(ListData *ld) {
    if (ld->len == ld->cap) {
        ld->cap = ld->cap == 0 ? 4 : ld->cap * 2;
        ld->items = (Slot *)realloc(ld->items, (size_t)ld->cap * kind_width(ld->kind));
        if (!ld->items) pat_panic_msg("out of memory");
    }
}

/* ----- what runtime.c and dataframe.c share, inline in both -----
 *
 * The JIT's library and dev builds compile each source on its own, and the
 * dataframe kernels call these once a row. pat_retain and pat_mod_int are
 * C99 inline functions: runtime.c, which declares them without `inline`,
 * holds the exported ones. */

/* a count this high is pinned (an immortal value: none, true, false, a
 * variant without payload; a value whose drop is running): retain and
 * release leave it alone, no atomic on its shared cache line */
#define RC_PINNED (INT64_MAX / 8)

/* (retain and release are inlined into the program at every count
 * operation; they test the flag first, then the null: 1% fewer
 * instructions in pystone with the pool linked than the other order) */
inline void *pat_retain(void *v) {
    Obj *o = (Obj *)v;
    if (g_atomic_rc) {
        if (o && __atomic_load_n(&o->rc, __ATOMIC_RELAXED) < RC_PINNED) __atomic_add_fetch(&o->rc, 1, __ATOMIC_RELAXED);
    } else if (o && o->rc < RC_PINNED) {
        o->rc++;
    }
    return v;
}

/* A str box holds, after the Obj, its text's length in bytes and in
 * code points: equal for ASCII text, where code point i is byte i — so
 * indexing and iterating an ASCII string is O(1) a character, and
 * len() is O(1) for any. */
typedef struct {
    int64_t bytes, cps;
} StrMeta;

static StrMeta *str_meta(Obj *o) { return (StrMeta *)(o + 1); }

/* the code points of `bytes` bytes of UTF-8: eight bytes at a time
 * while they are ASCII (no high bit in the word) */
static int64_t utf8_count(const char *s, int64_t bytes) {
    int64_t cps = 0, i = 0;
    for (; i + 8 <= bytes; i += 8) {
        uint64_t w;
        memcpy(&w, s + i, 8);
        if ((w & 0x8080808080808080ULL) == 0) {
            cps += 8;
            continue;
        }
        for (int j = 0; j < 8; j++) cps += ((unsigned char)s[i + j] & 0xC0) != 0x80;
    }
    for (; i < bytes; i++) cps += ((unsigned char)s[i] & 0xC0) != 0x80;
    return cps;
}

void *box_sized(uint64_t tag, size_t size);

/* a str box over a malloc'd buffer of `bytes` bytes (NUL-terminated)
 * the box takes; `cps` its code points, or -1 to count them */
static void *box_str_n(char *s, int64_t bytes, int64_t cps) {
    Obj *o = (Obj *)box_sized(TAG_STR, sizeof(Obj) + sizeof(StrMeta));
    o->u.s = s;
    str_meta(o)->bytes = bytes;
    str_meta(o)->cps = cps >= 0 ? cps : utf8_count(s, bytes);
    return o;
}

/* a % b on int64: the remainder of //, with the divisor's sign */
inline int64_t pat_mod_int(int64_t a, int64_t b) {
    if (b == 0) pat_panic_msg("RuntimeError: division by zero");
    if (b == -1) return 0;
    int64_t r = a % b;
    return (r != 0 && ((r ^ b) < 0)) ? r + b : r;
}

#endif /* PAT_RUNTIME_INTERNAL_H */
