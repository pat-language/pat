/* The section `stacks` (sections.txt): the stacks of generators
 * (context.h). */
#include "../context.h"

int64_t pat_sys_stack(int64_t bytes);
int64_t pat_sys_unstack(int64_t address);

void *pat_stack_map(size_t bytes) {
    int64_t address = pat_sys_stack((int64_t)bytes);
    return address > 0 ? (void *)(intptr_t)address : NULL;
}

/* (an error leaves the program without a use for the stack all the same) */
void pat_stack_unmap(void *stack, size_t bytes) {
    (void)bytes;
    pat_sys_unstack((int64_t)(intptr_t)stack);
}
