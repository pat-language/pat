/* A system for the programs of tests/freestanding_target.rs, on the host's:
 * the functions of program.txt and sections.txt. The variables READ_MOST
 * (the bytes one read gives), READ_FAILS (the errno of a read) and
 * READ_FAILS_AT (which one, from 1) set how standard input answers. */
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int g_argc;
static char **g_argv;

static long setting(const char *name, long otherwise) {
    const char *v = getenv(name);
    return v ? atol(v) : otherwise;
}

static void put(int fd, const char *p, int64_t n) {
    while (n > 0) {
        ssize_t k = write(fd, p, (size_t)n);
        if (k <= 0) _exit(99);
        p += k, n -= k;
    }
}

void pat_console_write(int64_t which, const char *p, int64_t n) { put(which == 1 ? 1 : 2, p, n); }
_Noreturn void pat_exit_now(int64_t code) { _exit((int)code); }
_Noreturn void pat_panic_end(char *text) {
    put(2, "panic: ", 7);
    put(2, text, (int64_t)strlen(text));
    put(2, "\n", 1);
    _exit(1);
}

int64_t pat_sys_args(char *to, int64_t n) {
    int64_t all = 0;
    for (int i = 0; i < g_argc; i++)
        for (const char *p = g_argv[i];; p++) {
            if (all < n) to[all] = *p;
            all++;
            if (!*p) break;
        }
    return all;
}

int64_t pat_sys_stdin(char *to, int64_t n) {
    static long reads;
    long most = setting("READ_MOST", 1 << 20);
    if (++reads == setting("READ_FAILS_AT", 0)) return -setting("READ_FAILS", EIO);
    ssize_t k = read(0, to, (size_t)(n < most ? n : most));
    return k < 0 ? -errno : k;
}

/* 1.5 s after the last look */
int64_t pat_sys_clock(void) {
    static int64_t now = 5000000000;
    return now += 1500000000;
}

int64_t pat_start(void);

int main(int argc, char **argv) {
    g_argc = argc;
    g_argv = argv;
    pat_exit_now(pat_start());
}
