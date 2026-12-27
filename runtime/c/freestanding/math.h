/* The float functions core.c uses, for a target without a C library: it
 * gives them (symbols.txt). The macros are the compiler's. */
#pragma once

double copysign(double x, double sign);
double fabs(double x);
double floor(double x);
double fmod(double x, double y);
double frexp(double x, int *exponent);
double ldexp(double x, int exponent);
double nearbyint(double x);
double trunc(double x);

#define INFINITY __builtin_inff()
#define isfinite(x) __builtin_isfinite(x)
#define isinf(x) __builtin_isinf(x)
#define isnan(x) __builtin_isnan(x)
#define signbit(x) __builtin_signbit(x)
