/* Calls tests/data/library/counts.pat's exports, the first ones from two
 * threads at once. */
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

int64_t bump(void), bump_twice(void), word_len(int64_t), table(int64_t), total(void);
double speed_up(double);
const char *history(void);

static int ready = 0;

static void *first(void *arg) {
    __atomic_add_fetch(&ready, 1, __ATOMIC_ACQ_REL);
    while (__atomic_load_n(&ready, __ATOMIC_ACQUIRE) < 2) {}
    *(int64_t *)arg = word_len(2) * 100 + total();
    return NULL;
}

int main(void) {
    pthread_t t[2];
    int64_t got[2] = { 0, 0 };
    for (int i = 0; i < 2; i++) pthread_create(&t[i], NULL, first, &got[i]);
    for (int i = 0; i < 2; i++) pthread_join(t[i], NULL);
    printf("threads %lld %lld\n", (long long)got[0], (long long)got[1]);
    long long a = bump(), b = bump_twice(), c = bump();
    printf("bump %lld %lld %lld\n", a, b, c);
    printf("rate %.2f", speed_up(1.0));
    printf(" %.2f\n", speed_up(1.0));
    printf("table %lld\n", (long long)table(1));
    printf("history %s\n", history());
    return 0;
}
