/* Under runtime/std/tls.pat for std.http alone, on a system without TLS: what
 * runtime/c/tls.c has for http://, over the connections of net.c. A
 * connection's handle is its number and 1. */
#include "../tasks.h"
#include "streams.h"

int64_t pat_net_recv(int32_t number, uint8_t *to, int64_t n, int32_t flags);
int64_t pat_net_send(int32_t number, const uint8_t *bytes, int64_t n, int32_t flags);
int32_t pat_net_close(int32_t number);
int64_t pat_net_error(void);
const char *pat_net_strerror(int32_t e);

#define E_INTERRUPTED 4
#define E_AGAIN 11

/* `__tls_there()` of tls.pat: an https:// URL is an IoError before anything is
 * connected. No handle of TLS is asked for after that. */
int8_t pat_tls_there(void) { return 0; }
const char *pat_tls_last_error(void) { return "this target has no TLS"; }
int64_t pat_tls_client(int64_t number, const char *host, const char *ca_file) { return (void)number, (void)host, (void)ca_file, 0; }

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
