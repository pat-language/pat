/* The section `date` (sections.txt): std.time's time_ns() and
 * local_utc_offset(), what std.datetime stands on. */
#include "../internal.h"

int64_t pat_sys_date(void);

void *pat_time_ns(void) { return pat_box_int(pat_sys_date()); }

/* there are no time zones: local time is UTC */
void *pat_local_utc_offset(void *t) {
    (void)t;
    return pat_box_int(0);
}
