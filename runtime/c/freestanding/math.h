/* The float functions the runtime uses, for a target without a C library:
 * support.c gives those that are not one instruction. The macros are the
 * compiler's. */
#pragma once

double ceil(double x);
double copysign(double x, double sign);
double fabs(double x);
double floor(double x);
double fma(double x, double y, double z);
float fmaf(float x, float y, float z);
double fmod(double x, double y);
double frexp(double x, int *exponent);
double ldexp(double x, int exponent);
double nearbyint(double x);
double rint(double x);
double round(double x);
double roundeven(double x);
double trunc(double x);

#define sqrt(x) __builtin_sqrt(x)
#define sqrtf(x) __builtin_sqrtf(x)

/* erfinv.c takes its starting values from log and log1p, and refines them:
 * CORE-MATH's do */
double cr_log(double x);
double cr_log1p(double x);
#define log(x) cr_log(x)
#define log1p(x) cr_log1p(x)

/* the exponent of a finite x that is not 0 */
static inline int ilogb(double x) {
    int e;
    frexp(x, &e);
    return e - 1;
}

#define INFINITY __builtin_inff()
#define NAN __builtin_nanf("")
#define isfinite(x) __builtin_isfinite(x)
#define isinf(x) __builtin_isinf(x)
#define isnan(x) __builtin_isnan(x)
#define signbit(x) __builtin_signbit(x)
