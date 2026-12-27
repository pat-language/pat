/* The string functions core.c uses, for a target without a C library: it
 * gives them (symbols.txt). */
#pragma once
#include <stddef.h>

int memcmp(const void *a, const void *b, size_t n);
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

/* a copy or a fill of a few bytes known in advance is instructions, any
 * other a call: what the compiler does by itself where it takes these names
 * for the C library's (-ffreestanding says they are not) */
#define memcpy(to, from, n) __builtin_memcpy(to, from, n)
#define memmove(to, from, n) __builtin_memmove(to, from, n)
#define memset(p, c, n) __builtin_memset(p, c, n)
