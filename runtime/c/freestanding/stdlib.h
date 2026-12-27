/* The allocator and the number readers core.c uses, for a target without a
 * C library: it gives them (symbols.txt). */
#pragma once
#include <stddef.h>

void *malloc(size_t n);
void *calloc(size_t n, size_t size);
void *realloc(void *p, size_t n);
void free(void *p);
double strtod(const char *s, char **end);
long long strtoll(const char *s, char **end, int base);
