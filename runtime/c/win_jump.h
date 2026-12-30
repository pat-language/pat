/* setjmp and longjmp on Windows x86-64 (win.c). The C library's longjmp
 * unwinds the frames it leaves by their unwind tables, which the code of
 * `pat run` has none of; this one restores the registers a call keeps, and
 * the stack the thread runs on: a panic in a coroutine may end in a
 * boundary on another stack. */
#ifndef PAT_RUNTIME_WIN_JUMP_H
#define PAT_RUNTIME_WIN_JUMP_H

#include <stdint.h>
#include <setjmp.h>

/* rbx, rbp, rdi, rsi, r12 to r15, rsp, the return address; the stack's
 * base, limit and reservation (pat_coro_switch); xmm6 to xmm15 */
typedef uint64_t pat_jmp_buf[33];

int pat_setjmp(pat_jmp_buf at) __attribute__((returns_twice));
_Noreturn void pat_longjmp(pat_jmp_buf at, int value);

#undef setjmp
#undef longjmp
#define jmp_buf pat_jmp_buf
#define setjmp(at) pat_setjmp(at)
#define longjmp(at, value) pat_longjmp(at, value)

#endif /* PAT_RUNTIME_WIN_JUMP_H */
