/* What a program without an operating system has under its generators, for
 * tests/freestanding_target.rs: setjmp and longjmp keep every register they
 * must, and a panic under a boundary goes back to it. */
#include "../../runtime/c/context.h"

#if defined(__aarch64__)
/* x19 to x29 and d8 to d15 from `in`, a setjmp, every one of them zero, the
 * stack pointer lower, a longjmp of 0; then the same registers to `out`,
 * whose place is on the stack, and what setjmp gave. x30 is the way back
 * here. */
void through_a_jump(uint64_t *at, const uint64_t *in, uint64_t *out);
__asm__(
    ".text\n.p2align 2\n.globl " ASM_NAME(through_a_jump) "\n" ASM_NAME(through_a_jump) ":\n"
    "  stp x29, x30, [sp, #-176]!\n"
    "  stp x19, x20, [sp, #16]\n  stp x21, x22, [sp, #32]\n  stp x23, x24, [sp, #48]\n"
    "  stp x25, x26, [sp, #64]\n  stp x27, x28, [sp, #80]\n"
    "  stp d8, d9, [sp, #96]\n  stp d10, d11, [sp, #112]\n  stp d12, d13, [sp, #128]\n  stp d14, d15, [sp, #144]\n"
    "  stp x2, x0, [sp, #160]\n"
    "  ldp x19, x20, [x1, #0]\n  ldp x21, x22, [x1, #16]\n  ldp x23, x24, [x1, #32]\n"
    "  ldp x25, x26, [x1, #48]\n  ldp x27, x28, [x1, #64]\n  ldr x29, [x1, #80]\n"
    "  ldp d8, d9, [x1, #88]\n  ldp d10, d11, [x1, #104]\n  ldp d12, d13, [x1, #120]\n  ldp d14, d15, [x1, #136]\n"
    "  bl " ASM_NAME(pat_setjmp) "\n"
    "  cbnz w0, 1f\n"
    "  ldr x0, [sp, #168]\n"
    "  mov x19, #0\n  mov x20, #0\n  mov x21, #0\n  mov x22, #0\n  mov x23, #0\n  mov x24, #0\n"
    "  mov x25, #0\n  mov x26, #0\n  mov x27, #0\n  mov x28, #0\n  mov x29, #0\n"
    "  fmov d8, xzr\n  fmov d9, xzr\n  fmov d10, xzr\n  fmov d11, xzr\n"
    "  fmov d12, xzr\n  fmov d13, xzr\n  fmov d14, xzr\n  fmov d15, xzr\n"
    "  sub sp, sp, #256\n  mov w1, #0\n"
    "  bl " ASM_NAME(pat_longjmp) "\n  brk #1\n"
    "1:\n  ldr x9, [sp, #160]\n"
    "  stp x19, x20, [x9, #0]\n  stp x21, x22, [x9, #16]\n  stp x23, x24, [x9, #32]\n"
    "  stp x25, x26, [x9, #48]\n  stp x27, x28, [x9, #64]\n  str x29, [x9, #80]\n"
    "  stp d8, d9, [x9, #88]\n  stp d10, d11, [x9, #104]\n  stp d12, d13, [x9, #120]\n  stp d14, d15, [x9, #136]\n"
    "  mov w0, w0\n  str x0, [x9, #152]\n"
    "  ldp x19, x20, [sp, #16]\n  ldp x21, x22, [sp, #32]\n  ldp x23, x24, [sp, #48]\n"
    "  ldp x25, x26, [sp, #64]\n  ldp x27, x28, [sp, #80]\n"
    "  ldp d8, d9, [sp, #96]\n  ldp d10, d11, [sp, #112]\n  ldp d12, d13, [sp, #128]\n  ldp d14, d15, [sp, #144]\n"
    "  ldp x29, x30, [sp], #176\n  ret\n");

/* how many of the nineteen registers a jump loses, and 100 when setjmp does
 * not give 1 for a longjmp of 0 */
int64_t registers_lost(void) {
    jmp_buf at;
    uint64_t in[19], out[20];
    for (uint64_t i = 0; i < 19; i++) in[i] = 0x0101010101010101ull * (i + 1);
    through_a_jump(at, in, out);
    int64_t lost = out[19] == 1 ? 0 : 100;
    for (int i = 0; i < 19; i++) lost += out[i] != in[i];
    return lost;
}
#else
int64_t registers_lost(void) { return 0; }
#endif

/* the program's */
void step(int64_t n);

/* step(n) under a boundary, as platform.c has one around a task: 0, or 1
 * when it panicked, its text shown */
int64_t under_a_boundary(int64_t n) {
    jmp_buf here;
    jmp_buf *jump = t_panic_jmp;
    PatFrame *frames = t_frames, *floor = t_frames_floor;
    int64_t caught = 0;
    t_panic_jmp = &here;
    t_frames_floor = frames;
    if (setjmp(here) == 0) {
        step(n);
    } else {
        caught = 1;
        pat_console_write(CONSOLE_OUT, "caught: ", 8);
        pat_console_write(CONSOLE_OUT, t_panic_msg, (int64_t)strlen(t_panic_msg));
        pat_console_write(CONSOLE_OUT, "\n", 1);
    }
    t_panic_jmp = jump;
    t_frames = frames;
    t_frames_floor = floor;
    return caught;
}
