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

#define CHILD "a child process"
#define PROCESS "this function of std.process"
#define SOCKET_ "a socket"
#define TLS "std.net's TLS (and std.http, which runs over it)"
#define PTY "std.pty"
#define PYTHON "std.python"

REFUSED(pat_win_fileno, "a file's descriptor (`fileno`)")
REFUSED(pat_win_kill, PROCESS)
REFUSED(pat_win_accept, SOCKET_)
REFUSED(pat_win_recv, SOCKET_)
REFUSED(pat_win_send, SOCKET_)
REFUSED(pat_win_getsockname, SOCKET_)

int64_t pat_stream_can(void *f, int64_t writes) {
    (void)f, (void)writes;
    refused(CHILD);
}
REFUSED(pat_proc_start, CHILD)
REFUSED(pat_proc_start_piped, CHILD)
REFUSED(pat_proc_open, CHILD)
REFUSED(pat_proc_spawn_fds, CHILD)
REFUSED(pat_proc_spawn_group, CHILD)
REFUSED(pat_proc_communicate, CHILD)
REFUSED(pat_proc_wait_for, CHILD)
REFUSED(pat_proc_wait, CHILD)
REFUSED(pat_proc_poll, CHILD)
REFUSED(pat_proc_kill, CHILD)
REFUSED(pat_proc_interrupt, CHILD)
REFUSED(pat_proc_setsid, PROCESS)
REFUSED(pat_proc_signal, PROCESS)
REFUSED(pat_getuid, PROCESS)
REFUSED(pat_pipe, PROCESS)
REFUSED(pat_close_fd, PROCESS)
REFUSED(pat_fd_check, PROCESS)
REFUSED(pat_fd_poll, PROCESS)
REFUSED(pat_fd_read, PROCESS)
REFUSED(pat_fd_write, PROCESS)
REFUSED(pat_fd_set_blocking, PROCESS)
REFUSED(pat_fd_socketpair, PROCESS)
REFUSED(pat_fd_open, PROCESS)
REFUSED(pat_fd_pread, PROCESS)
REFUSED(pat_fd_pwrite, PROCESS)
REFUSED(pat_fd_listen_unix, PROCESS)
REFUSED(pat_fd_connect_unix, PROCESS)
REFUSED(pat_fd_accept, PROCESS)

REFUSED(pat_sock_open, SOCKET_)
REFUSED(pat_sock_connect_for, SOCKET_)
REFUSED(pat_sock_prepare, SOCKET_)
REFUSED(pat_sock_wait, SOCKET_)
REFUSED(pat_sock_wait_for, SOCKET_)
REFUSED(pat_sock_wait_until, SOCKET_)
REFUSED(pat_sock_addr, SOCKET_)
REFUSED(pat_sock_accept, SOCKET_)
REFUSED(pat_sock_port, SOCKET_)
REFUSED(pat_sock_is_unix, SOCKET_)
REFUSED(pat_sock_peer_uid, SOCKET_)
int64_t pat_sock_open_unix(const char *path, int64_t listener) { return (void)path, (void)listener, -PAT_E_UNIX_SOCKET; }
int64_t pat_sock_listen_unix_mode(const char *path, int64_t mode) { return (void)path, (void)mode, -PAT_E_UNIX_SOCKET; }

REFUSED(pat_tls_client, TLS)
REFUSED(pat_tls_plain, TLS)
REFUSED(pat_tls_server_config, TLS)
REFUSED(pat_tls_server_config_free, TLS)
REFUSED(pat_tls_server, TLS)
REFUSED(pat_tls_handshake, TLS)
REFUSED(pat_tls_read, TLS)
REFUSED(pat_tls_write, TLS)
REFUSED(pat_tls_fd, TLS)
REFUSED(pat_tls_error, TLS)
REFUSED(pat_tls_last_error, TLS)
REFUSED(pat_tls_close, TLS)

REFUSED(pat_pty_start, PTY)
REFUSED(pat_pty_read, PTY)
REFUSED(pat_pty_write, PTY)
REFUSED(pat_pty_resize, PTY)
REFUSED(pat_pty_reap, PTY)
REFUSED(pat_pty_wait, PTY)
