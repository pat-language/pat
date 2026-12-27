/* A float's digits at a given precision, for a target without a C library
 * (symbols.txt). core.c asks for "%.*e", "%.*E", "%.*f" and "%.17g". */
#pragma once
#include <stddef.h>

int snprintf(char *to, size_t n, const char *format, ...) __attribute__((format(printf, 3, 4)));
/* named by CORE-MATH's debugging functions, which nothing calls */
int printf(const char *format, ...) __attribute__((format(printf, 1, 2)));
