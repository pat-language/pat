/* pat runtime: std.math of a float32 — an ndarray[float32]'s elements
 * (runtime/std/array.pat in compiled programs, src/interp/array.rs in the
 * interpreter, which calls this same function: build.rs links this file
 * into pat with CORE-MATH's). The std.math functions of a float are
 * CORE-MATH's cr_* themselves (runtime/vendor/core-math), called by name.
 */
#include <math.h>
#ifndef PAT_FREESTANDING
#include <stdio.h>
#include <stdlib.h>
#endif
#include <stdint.h>

float cr_expf(float);
float cr_expm1f(float);
float cr_logf(float);
float cr_log2f(float);
float cr_log10f(float);
float cr_log1pf(float);
float cr_sinf(float);
float cr_cosf(float);
float cr_tanf(float);
float cr_asinf(float);
float cr_acosf(float);
float cr_atanf(float);
float cr_sinhf(float);
float cr_coshf(float);
float cr_tanhf(float);
float cr_cbrtf(float);
float cr_erff(float);
float cr_erfcf(float);
float pat_erfinvf(float);
float pat_erfcinvf(float);
float pat_ndtrf(float);
float pat_ndtrif(float);

/* f(x) of the float32 value x carries, f the function's position in
 * src/num.rs's MATH1: CORE-MATH's binary32 function, correctly rounded at
 * float32, where std.math's function is (the float function's result
 * rounded again to float32 is not on every input); the exact operations
 * and the functions not yet CORE-MATH's (libm) at float, rounded. A double
 * in and out: a compiled loop keeps it in a register (a C float result
 * would be boxed). */
double pat_math1_f32(int64_t f, double x) {
    float v = (float)x;
    switch (f) {
    case 0: return (float)sqrt(v);
    case 1: return cr_cbrtf(v);
    case 2: return cr_expf(v);
    case 3: return cr_logf(v);
    case 4: return cr_log2f(v);
    case 5: return cr_log10f(v);
    case 6: return cr_sinf(v);
    case 7: return cr_cosf(v);
    case 8: return cr_tanf(v);
    case 9: return cr_asinf(v);
    case 10: return cr_acosf(v);
    case 11: return cr_atanf(v);
    case 12: return cr_sinhf(v);
    case 13: return cr_coshf(v);
    case 14: return cr_tanhf(v);
    case 15: return (float)floor(v);
    case 16: return (float)ceil(v);
    case 17: return (float)trunc(v);
    case 18: return (float)fabs(v);
    case 19: return cr_log1pf(v);
    case 20: return cr_expm1f(v);
    case 21: return cr_erff(v);
    case 22: return cr_erfcf(v);
    case 23: return pat_erfinvf(v);
    case 24: return pat_erfcinvf(v);
    case 25: return pat_ndtrf(v);
    case 26: return pat_ndtrif(v);
    default:
        /* an index MATH1 does not have: the two tables out of step (this
         * file is linked into the compiler too, where no pat panic is) */
#ifdef PAT_FREESTANDING
        __builtin_trap();
#else
        fprintf(stderr, "internal error: pat_math1_f32: no function %lld\n", (long long)f);
        abort();
#endif
    }
}

double cr_pow(double, double);
float cr_powf(float, float);

/* A float power `x ** y`, every mode's (src/num.rs's float_pow calls it in
 * the interpreter; core.c's pat_pow_float, pat_pow and num_binop in
 * compiled code): CORE-MATH's pow, correctly rounded, but for the
 * exponents whose correctly rounded power is one IEEE operation, which
 * libm and LLVM also special-case: y == 2 is x * x (the exact square
 * rounded once), y == 0.5 is sqrt(x) (correctly rounded) except where pow
 * and sqrt differ (pow(-0, 0.5) = +0 and pow(-inf, 0.5) = +inf, C's Annex
 * F; sqrt gives -0 and NaN), y == 1 is x, y == -1 is 1 / x (one rounding;
 * pow(+-0, -1) = +-inf and pow(+-inf, -1) = +-0 as the division gives).
 * Each is the same value cr_pow returns, about ten times faster. */
double pat_powd(double x, double y) {
    if (y == 2.0) return x * x;
    if (y == 0.5) return x == 0.0 ? 0.0 : x == -INFINITY ? INFINITY : sqrt(x);
    if (y == 1.0) return x;
    if (y == -1.0) return 1.0 / x;
    return cr_pow(x, y);
}

/* `x ** y` of float32s: the same shortcuts, at float32, else CORE-MATH's
 * powf. */
float pat_powf32(float x, float y) {
    if (y == 2.0f) return x * x;
    if (y == 0.5f) return x == 0.0f ? 0.0f : x == -INFINITY ? INFINITY : sqrtf(x);
    if (y == 1.0f) return x;
    if (y == -1.0f) return 1.0f / x;
    return cr_powf(x, y);
}

#if defined(__FreeBSD__)
/* C23's roundeven, which CORE-MATH calls (__builtin_roundeven without
 * SSE4.1) and FreeBSD 14's libm lacks: x rounded to the nearest integer,
 * a tie to the even one. x - trunc(x) and x / 2 are exact. */
double roundeven(double x) {
    double r = round(x);
    if (fabs(x - trunc(x)) == 0.5) r = 2.0 * round(x / 2.0);
    return r;
}
#endif
