/* The string functions core.c uses, for a target without a C library: it
 * gives them (symbols.txt). */
#pragma once
#include <stddef.h>

void *memchr(const void *s, int c, size_t n);
void *memcpy(void *to, const void *from, size_t n);
void *memmove(void *to, const void *from, size_t n);
void *memset(void *p, int c, size_t n);
char *strchr(const char *s, int c);
int strcmp(const char *a, const char *b);
size_t strcspn(const char *s, const char *any);
char *strdup(const char *s);
size_t strlen(const char *s);
int strncmp(const char *a, const char *b, size_t n);
char *strpbrk(const char *s, const char *any);
char *strstr(const char *s, const char *part);
