/* pat runtime on Windows: the functions of the platform layer that it has
 * not yet. Each says so where it is called, a panic of the program with the
 * interpreter's words (src/interp/win.rs, `feature_of`); whatever its
 * arguments, which it does not read: internal.h, which has them, is not
 * included. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include "win.h"

void pat_panic_msg(const char *msg);

_Noreturn static void refused(const char *what) {
    char text[256];
    snprintf(text, sizeof text, "RuntimeError: %s is not supported on Windows yet", what);
    pat_panic_msg(text);
    abort();
}
#define REFUSED(name, what) void name(void) { refused(what); }

#define PROCESS "this function of std.process"
#define PTY "std.pty"

REFUSED(pat_getuid, PROCESS)

REFUSED(pat_pty_start, PTY)
REFUSED(pat_pty_read, PTY)
REFUSED(pat_pty_write, PTY)
REFUSED(pat_pty_resize, PTY)
REFUSED(pat_pty_reap, PTY)
REFUSED(pat_pty_wait, PTY)
