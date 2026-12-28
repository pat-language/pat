/* The section `clock` (sections.txt): std.time's perf_counter(). */
#include "../internal.h"

int64_t pat_sys_clock(void);

double pat_perf_counter(void) {
    int64_t t = pat_sys_clock();
    return (double)(t / 1000000000) + (double)(t % 1000000000) * 1e-9;
}
