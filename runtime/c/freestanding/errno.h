/* errno, for a target without a C library: CORE-MATH's functions set it and
 * nothing reads it, so each file has its own and the compiler drops it. */
#pragma once
static int errno __attribute__((unused));
#define EDOM 33
#define ERANGE 34
