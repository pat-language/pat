/* The float functions' results on a sample, a hash a function: math.c,
 * erfinv.c and CORE-MATH compiled with runtime/c/freestanding's headers
 * print what the host's build of them prints
 * (tests/freestanding_target.rs). */
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#define ONE(X) X(cr_acos) X(cr_asin) X(cr_atan) X(cr_cbrt) X(cr_cos) X(cr_cosh) X(cr_erf) X(cr_erfc) X(cr_exp) X(cr_expm1) X(cr_log) \
    X(cr_log10) X(cr_log1p) X(cr_log2) X(cr_sin) X(cr_sinh) X(cr_tan) X(cr_tanh) X(pat_erfinv) X(pat_erfcinv) X(pat_ndtr) X(pat_ndtri)
#define TWO(X) X(cr_atan2) X(cr_hypot) X(pat_powd)
#define DECLARE1(f) double f(double);
#define DECLARE2(f) double f(double, double);
ONE(DECLARE1)
TWO(DECLARE2)
double pat_math1_f32(int64_t f, double x);
float pat_powf32(float x, float y);

static uint64_t r, h;
static uint64_t rnd(void) { r ^= r << 13; r ^= r >> 7; r ^= r << 17; return r; }

/* any bits, a number in [0, 1), one of ordinary size, a small integer or half */
static double value(void) {
    uint64_t u = rnd();
    double x;
    switch (rnd() % 4) {
    case 0: memcpy(&x, &u, 8); return x;
    case 1: return (double)(u >> 11) * 0x1p-53;
    case 2: return ((double)(u >> 11) * 0x1p-53 - 0.5) * (double)(1 << rnd() % 11);
    default: return ((double)(u % 81) - 40) / 2;
    }
}

static void add(double x) {
    uint64_t u;
    if (x != x) x = 0x1.23456p-7; /* a NaN is a NaN */
    memcpy(&u, &x, 8);
    h = (h ^ u) * 0x100000001b3ull;
    h ^= h >> 29;
}

#define START() (r = 88172645463325252ull, h = 0xcbf29ce484222325ull)
#define RUN1(f) START(); for (int i = 0; i < CASES; i++) add(f(value())); printf(#f " %016llx\n", (unsigned long long)h);
#define RUN2(f) START(); for (int i = 0; i < CASES; i++) { double x = value(); add(f(x, value())); } printf(#f " %016llx\n", (unsigned long long)h);

int main(void) {
    ONE(RUN1)
    TWO(RUN2)
    for (int f = 0; f < 27; f++) {
        START();
        for (int i = 0; i < CASES; i++) add(pat_math1_f32(f, (float)value()));
        printf("pat_math1_f32 %d %016llx\n", f, (unsigned long long)h);
    }
    START();
    for (int i = 0; i < CASES; i++) { float x = (float)value(); add(pat_powf32(x, (float)value())); }
    printf("pat_powf32 %016llx\n", (unsigned long long)h);
    return 0;
}
