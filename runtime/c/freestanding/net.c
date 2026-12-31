/* The section `net` (sections.txt): std.net's TCP, the C functions under
 * runtime/std/net.pat. A call that would wait does nothing and says so by its
 * error, as on a socket that does not block; net.pat then waits by
 * pat_sock_wait, and the other futures and tasks run. The functions that
 * net.pat calls by the C library's names are pat_net_* here
 * (src/codegen/freestanding.rs): those names stay the program's. */
#include "../tasks.h"
#include "streams.h"

int64_t pat_sys_connect(const char *host, int64_t n, int64_t port);
int64_t pat_sys_listen(const char *host, int64_t n, int64_t port);
int64_t pat_sys_accept(int64_t file);
int64_t pat_sys_addresses(int64_t file, int64_t *out);
int64_t pat_sys_read(int64_t file, uint8_t *to, int64_t n);
int64_t pat_sys_write(int64_t file, const uint8_t *bytes, int64_t n);
int64_t pat_sys_close(int64_t file);

/* errors: Linux's numbers */
#define E_INTERRUPTED 4
#define E_IO 5
#define E_AGAIN 11
#define E_INVALID 22
#define E_TIMED_OUT 110

/* what pat_sock_wait gives once the time has come (net.pat's __net_error) */
#define TIMED_OUT (-1)

static int64_t g_error; /* the errno of the last call that failed */

int64_t pat_net_error(void) { return g_error; }

/* a call's result, -1 for an error */
static int64_t told(int64_t result) {
    if (result >= 0) return result;
    g_error = -result;
    return -1;
}

/* the other tasks have a turn: one that always has bytes to move does not
 * keep them out */
static void turn(void) {
    if (gt_alone()) return;
    if (gt_place) gt_place(1);
    gt_yield();
    if (gt_place) gt_place(-1);
}

/* would a read (GT_READ) or a write (GT_WRITE) come back at once? */
static int is_there(int64_t kind, int64_t number) {
    GtThing it = { kind, number, 0 };
    int64_t there = pat_system_waits(&it, 1, 0);
    if (there < 0) pat_wait_failed(there);
    return there != 0;
}

/* Wait until a number can be read (`write` 0) or written (1), for `seconds` at
 * most (negative: no limit): 0 when it can, 1 when the time has come. */
int64_t pat_sock_wait_for(int64_t number, int64_t write, double seconds) {
    double deadline = seconds < 0 ? -1 : pat_mono_now() + seconds;
    while (!is_there(write ? GT_WRITE : GT_READ, number)) {
        if (deadline >= 0 && pat_mono_now() >= deadline) return 1;
        aio_wait_number(number, write != 0, deadline);
    }
    return 0;
}

/* ----- a connection made, a listener ----- */

/* The number of a connection to host:port, made, or of a listener there; or
 * an error. The system looks the host up. */
int64_t pat_sock_open(const char *host, int64_t port, int64_t listener) {
    if (port < 0 || port > 65535) return -E_INVALID;
    int64_t n = (int64_t)strlen(host), ends[4];
    if (listener) return pat_sys_listen(host, n, port);
    int64_t number = pat_sys_connect(host, n, port);
    if (number < 0) return number;
    aio_wait_number(number, 1, -1);
    int64_t r = pat_sys_addresses(number, ends);
    if (r >= 0) return number;
    pat_sys_close(number);
    return r;
}

/* The same for a connection that has `seconds` to be made (negative: no
 * limit), the search for its host among them. */
int64_t pat_sock_connect_for(const char *host, int64_t port, double seconds) {
    if (port < 0 || port > 65535) return -E_INVALID;
    int64_t number = pat_sys_connect(host, (int64_t)strlen(host), port), ends[4];
    if (number < 0) return number;
    int64_t r = pat_sock_wait_for(number, 1, seconds) ? -E_TIMED_OUT : pat_sys_addresses(number, ends);
    if (r >= 0) return number;
    pat_sys_close(number);
    return r;
}

/* the flags of `send`: none */
int64_t pat_sock_prepare(int64_t number) { return (void)number, 0; }

int32_t pat_net_accept(int32_t number, uint8_t *address, uint8_t *length) {
    (void)address, (void)length;
    turn();
    return (int32_t)told(pat_sys_accept(number));
}

int32_t pat_net_close(int32_t number) { return (int32_t)told(pat_sys_close(number)); }

/* ----- the bytes ----- */

int64_t pat_net_recv(int32_t number, uint8_t *to, int64_t n, int32_t flags) {
    (void)flags;
    turn();
    if (!is_there(GT_READ, number)) return told(-E_AGAIN);
    if (n > PAGE) n = PAGE;
    int64_t got = told(pat_sys_read(number, to, n));
    return got > n ? n : got;
}

int64_t pat_net_send(int32_t number, const uint8_t *bytes, int64_t n, int32_t flags) {
    (void)flags;
    turn();
    if (!is_there(GT_WRITE, number)) return told(-E_AGAIN);
    if (n > PAGE) n = PAGE;
    int64_t done = pat_sys_write(number, bytes, n);
    return told(done == 0 || done > n ? -E_IO : done); /* (it would never end) */
}

/* After a call that failed: 0 once it is worth another try, its errno when it
 * did not fail for want of waiting, or TIMED_OUT when `deadline`, a time of
 * perf_counter() (negative: none), has come. */
int64_t pat_sock_wait_until(int64_t number, int64_t write, double deadline) {
    if (g_error != E_AGAIN && g_error != E_INTERRUPTED) return g_error;
    if (deadline >= 0 && pat_mono_now() >= deadline) return TIMED_OUT;
    aio_wait_number(number, write != 0, deadline);
    return 0;
}

int64_t pat_sock_wait(int64_t number, int64_t write) { return pat_sock_wait_until(number, write, -1); }

/* ----- the addresses ----- */

/* one end's address as text into buf (a peer's, or its own), its port as the
 * result, or an error */
int64_t pat_sock_addr(int64_t number, int64_t peer, uint8_t *buf) {
    int64_t ends[4], *end = ends + (peer ? 2 : 0);
    buf[0] = 0;
    int64_t r = pat_sys_addresses(number, ends);
    if (r < 0) return r;
    int part[4];
    for (int i = 0; i < 4; i++) part[i] = (int)(end[0] >> (24 - 8 * i) & 255);
    out_into((char *)buf, 16, "%d.%d.%d.%d", part[0], part[1], part[2], part[3]);
    return end[1];
}

/* This end's address as a `sockaddr_in` of the BSDs has it, where
 * `Listener.port()` reads the port: the length, the family (2), the port, the
 * highest byte first. */
int32_t pat_net_getsockname(int32_t number, uint8_t *to, int64_t *length) {
    int64_t ends[4];
    (void)length;
    memset(to, 0, 16);
    if (told(pat_sys_addresses(number, ends)) < 0) return -1;
    to[0] = 16;
    to[1] = 2;
    to[2] = (uint8_t)(ends[1] >> 8);
    to[3] = (uint8_t)ends[1];
    return 0;
}

/* ----- the errors ----- */

/* streams.c's texts, and those that connections alone have */
const char *pat_net_strerror(int32_t e) {
    switch (e) {
    case 98: return "Address already in use";
    case 99: return "Cannot assign requested address";
    case 101: return "Network is unreachable";
    case 104: return "Connection reset by peer";
    case 107: return "Transport endpoint is not connected";
    case 110: return "Connection timed out";
    case 111: return "Connection refused";
    case 113: return "No route to host";
    default: return strerror(e);
    }
}
