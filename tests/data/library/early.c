/* A constructor that calls an exported function of early.pat before main:
 * linked into the program, or into a host of the library (HOST). */
#include <stdint.h>
#include <stdio.h>

int64_t probe(int64_t);

__attribute__((constructor)) static void early(void) {
    printf("early %lld\n", (long long)probe(5));
    fflush(stdout);
}

int64_t early_here(void) { return 1; }

#ifdef HOST
int main(void) {
    printf("host %lld\n", (long long)probe(6));
    return 0;
}
#endif
