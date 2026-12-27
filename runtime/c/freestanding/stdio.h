/* A float's digits at a given precision, the one function of stdio.h
 * core.c uses, for a target without a C library: it gives it
 * (symbols.txt). core.c asks for "%.*e", "%.*E", "%.*f" and "%.17g". */
#pragma once
#include <stddef.h>

int snprintf(char *to, size_t n, const char *format, ...) __attribute__((format(printf, 3, 4)));
