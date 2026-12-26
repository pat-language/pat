/* The host of tests/data/library/callback.pat. */
#include <stdint.h>
#include <stdio.h>

int64_t name_len(int64_t);

int64_t host_start(int64_t i) { return name_len(i); }

int main(void) {
    printf("first %lld\n", (long long)name_len(0));
    printf("then %lld\n", (long long)name_len(1));
    return 0;
}
