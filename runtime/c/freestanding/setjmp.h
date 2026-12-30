/* setjmp, for a target without a C library: a panic under a boundary
 * (context.h) goes back to it so. setjmp.c has the two functions, under
 * names that a C library linked beside does not have. */
#pragma once
#include <stdint.h>

/* aarch64: x19 to x30, sp, d8 to d15; x86-64: fewer */
typedef uint64_t jmp_buf[22];

int pat_setjmp(jmp_buf at) __attribute__((returns_twice));
_Noreturn void pat_longjmp(jmp_buf at, int value);
#define setjmp(at) pat_setjmp(at)
#define longjmp(at, value) pat_longjmp(at, value)
