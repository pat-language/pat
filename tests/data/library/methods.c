/* The runtime's methods that take a closure, called by name on a boxed
 * receiver (tests/data/library/early.pat's library): each of the nine is
 * in the method table once the first exported call has returned. */
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef union { int64_t i; double f; void *p; } Slot;
typedef int64_t Word;

int64_t probe(int64_t);
void *pat_box_int(int64_t v);
int64_t pat_unbox_int(void *v);
void *pat_list_new(void);
void pat_list_append(void *list, void *elem);
void *pat_enum_new(const char *enum_name, const char *variant, Slot *payload, int64_t n);
void *pat_enum_payload(void *v, int64_t i);
void *pat_result_ok(void *v);
void *pat_closure_new(void *tramp, void *direct, int64_t sig, Slot *caps, int64_t ncaps, int64_t nargs, const char *kinds);
void *pat_call_method(void *recv, const char *name, Slot *args, int64_t nargs);
void *pat_display(void *v);
const char *pat_str_cstr(void *v);
void pat_release(void *v);

static Word ok(void *v) { return (Word)(uintptr_t)pat_result_ok(v); }
static void *one(const char *e, const char *v, void *x) {
    Slot s[1] = { { .p = x } };
    return pat_enum_new(e, v, s, 1);
}

/* the closures: x + 1, x > 1, the sum, Some(x), 42, Ok(x) */
static Word inc(Slot *caps, Slot *a, int64_t n) { return ok(pat_box_int(pat_unbox_int(a[0].p) + 1)); }
void *pat_box_bool(uint8_t v);
static Word above(Slot *caps, Slot *a, int64_t n) { return ok(pat_box_bool(pat_unbox_int(a[0].p) > 1)); }
static Word sum(Slot *caps, Slot *a, int64_t n) { return ok(pat_box_int(pat_unbox_int(a[0].p) + pat_unbox_int(a[1].p))); }
static Word some(Slot *caps, Slot *a, int64_t n) { return ok(one("Option", "Some", pat_box_int(pat_unbox_int(a[0].p) + 1))); }
static Word other(Slot *caps, Slot *a, int64_t n) { return ok(pat_box_int(42)); }
static Word okay(Slot *caps, Slot *a, int64_t n) { return ok(one("Result", "Ok", pat_box_int(pat_unbox_int(a[0].p) + 1))); }

static void call(void *recv, const char *name, void *first, Word (*f)(Slot *, Slot *, int64_t), int64_t nargs) {
    void *c = pat_closure_new((void *)f, NULL, 0, NULL, 0, nargs, NULL);
    Slot a[2] = { { .p = first ? first : c }, { .p = c } };
    void *r = pat_call_method(recv, name, a, first ? 2 : 1);
    void *d = pat_display(pat_enum_payload(r, 0));
    printf("%s %s\n", name, pat_str_cstr(d));
    pat_release(d);
    pat_release(r);
    pat_release(c);
}

int main(void) {
    probe(4);
    void *l = pat_list_new();
    for (int i = 1; i < 4; i++) pat_list_append(l, pat_box_int(i));
    void *s = one("Option", "Some", pat_box_int(5)), *n = pat_enum_new("Option", "None", NULL, 0);
    void *o = one("Result", "Ok", pat_box_int(7)), *e = one("Result", "Err", pat_box_int(8));
    call(l, "map", NULL, inc, 1);
    call(l, "filter", NULL, above, 1);
    call(l, "fold", pat_box_int(10), sum, 2);
    call(s, "map", NULL, inc, 1);
    call(s, "and_then", NULL, some, 1);
    call(n, "or_else", NULL, other, 0);
    call(o, "map", NULL, inc, 1);
    call(e, "map_err", NULL, inc, 1);
    call(o, "and_then", NULL, okay, 1);
    return 0;
}
