/* Under runtime/std/tls.pat: what runtime/c/tls.c has for plain TCP, which is
 * std.http's http://, over the connections of net.c; and what the TLS client
 * (runtime/std/tls13.pat) moves its bytes by. A connection's handle is its
 * number and 1. */
#include "../tasks.h"
#include "streams.h"

int64_t pat_sys_read(int64_t file, uint8_t *to, int64_t n);
int64_t pat_sys_write(int64_t file, const uint8_t *bytes, int64_t n);
int64_t pat_net_recv(int32_t number, uint8_t *to, int64_t n, int32_t flags);
int64_t pat_net_send(int32_t number, const uint8_t *bytes, int64_t n, int32_t flags);
int32_t pat_net_close(int32_t number);
int64_t pat_net_error(void);
const char *pat_net_strerror(int32_t e);

#define E_INTERRUPTED 4
#define E_IO 5
#define E_AGAIN 11

int64_t pat_tls_plain(int64_t number) { return number + 1; }
int64_t pat_tls_fd(int64_t h) { return h - 1; }
int64_t pat_tls_handshake(int64_t h) { return (void)h, 0; }
void pat_tls_close(int64_t h) { pat_net_close((int32_t)(h - 1)); }

/* the bytes moved, `wait` when there is something to wait for, -3 for an
 * error */
static int64_t moved(int64_t n, int64_t wait) {
    if (n >= 0) return n;
    int64_t e = pat_net_error();
    return e == E_AGAIN || e == E_INTERRUPTED ? wait : -3;
}

int64_t pat_tls_read(int64_t h, uint8_t *to, int64_t n) { return n <= 0 ? 0 : moved(pat_net_recv((int32_t)(h - 1), to, n, 0), -1); }
int64_t pat_tls_write(int64_t h, const uint8_t *bytes, int64_t n) { return n <= 0 ? 0 : moved(pat_net_send((int32_t)(h - 1), bytes, n, 0), -2); }

/* the text of the read or the write that has just failed: it is copied before
 * another task runs */
const char *pat_tls_error(int64_t h) {
    static char text[80];
    (void)h;
    int e = (int)pat_net_error();
    out_into(text, sizeof text, "%s (os error %d)", pat_net_strerror(e), e);
    return text;
}

/* ----- for the TLS client ----- */

/* The other tasks have a turn, as before each `recv` and `send` of net.c. The
 * client asks for it where its state is whole: no task runs inside the two
 * functions below, so two that share a connection do not mix its records. */
void pat_tls_turn(void) {
    if (gt_alone()) return;
    if (gt_place) gt_place(1);
    gt_yield();
    if (gt_place) gt_place(-1);
}

/* What the client's connections share: whether a task reads the system's
 * authorities; the address of their list, once it has; the address of the
 * text of pat_tls_last_error. Tasks run one at a time, and the client comes
 * here where no other can. */
int64_t *pat_tls_shared(void) {
    static int64_t words[3];
    return words;
}

static int is_there(int64_t kind, int64_t h) {
    GtThing it = { kind, h - 1, 0 };
    int64_t there = pat_system_waits(&it, 1, 0);
    if (there < 0) pat_wait_failed(there);
    return there != 0;
}

/* The bytes moved by one call of the system, or an error, negated: 11 when
 * there is something to wait for. */
int64_t pat_tls_get(int64_t h, uint8_t *to, int64_t n) {
    if (!is_there(GT_READ, h)) return -E_AGAIN;
    int64_t got = pat_sys_read(h - 1, to, n < PAGE ? n : PAGE);
    return got == -E_INTERRUPTED ? -E_AGAIN : got > n ? n : got;
}

int64_t pat_tls_put(int64_t h, const uint8_t *bytes, int64_t n) {
    if (!is_there(GT_WRITE, h)) return -E_AGAIN;
    if (n > PAGE) n = PAGE;
    int64_t done = pat_sys_write(h - 1, bytes, n);
    return done == -E_INTERRUPTED ? -E_AGAIN : done == 0 || done > n ? -E_IO : done; /* (it would never end) */
}
