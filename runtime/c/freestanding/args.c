/* The section `args` (sections.txt): std.args' argv(). */
#include "../internal.h"

int64_t pat_sys_args(char *to, int64_t n);

/* argv(): the program's arguments without its name, as platform.c's */
void *pat_argv(void) {
    char few[256], *texts = few;
    int64_t n = pat_sys_args(few, sizeof few - 1);
    if (n > (int64_t)sizeof few - 1) {
        int64_t room = n;
        texts = malloc((size_t)room + 1);
        if (!texts) pat_panic_msg("out of memory");
        n = pat_sys_args(texts, room);
        if (n > room) n = room;
    }
    if (n < 0) n = 0;
    texts[n] = 0; /* the last text ends, whatever came */
    void *out = pat_list_new();
    for (int64_t at = 0; at < n;) {
        if (at) list_take(out, pat_box_str(texts + at));
        at += (int64_t)strlen(texts + at) + 1;
    }
    if (texts != few) free(texts);
    return out;
}
