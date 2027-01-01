/* pat runtime on Windows: what win.c (files, the process), win_net.c
 * (sockets, `poll`) and win_proc.c (child processes, descriptors) share.
 *
 * A descriptor is a number of the C library's, which streams are made over;
 * a socket's is its handle's own number from PAT_WIN_SOCKET up: the C
 * library has room for some thousands, a server may hold more, and a child
 * that is given the handle knows it by the same number. */
#ifndef PAT_RUNTIME_WIN_OWN_H
#define PAT_RUNTIME_WIN_OWN_H

#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <winternl.h>
/* (win.h has the names of POSIX's `poll`) */
#undef POLLIN
#undef POLLOUT
#undef POLLERR
#undef POLLHUP
#undef POLLNVAL
#define pollfd pat_pollfd
#include "win.h"

/* the C library's own functions */
#undef errno
#undef strerror
#undef fwrite
#undef fflush
#undef fclose
#undef fdopen
#undef fprintf
#undef getenv
#undef close
#undef read
#undef _exit

_Noreturn void pat_panic_msg(const char *msg);

/* An error is kept for pat_win_errno (EIO for none), or the one of Windows's
 * last call: -1. */
int failed_with(DWORD e);
int failed(void);

/* A text or a path for Windows's calls, and back (malloc'd). */
wchar_t *wide_of(const char *s);
char *utf8_of(const wchar_t *w);
wchar_t *path_of(const char *path);

static inline int is_socket(int64_t fd) { return fd >= PAT_WIN_SOCKET; }
static inline SOCKET socket_of(int64_t fd) { return (SOCKET)(fd - PAT_WIN_SOCKET); }

/* The handle under a descriptor of the C library's; NULL and the error for
 * one that is not open. */
HANDLE handle_of(int fd);

/* win_net.c */
int pat_win_close_socket(int fd);
/* Winsock is started, once for the process. */
void pat_win_net(void);

/* win_proc.c: whether a pipe's reads answer at once (`set_blocking`). */
int pat_win_waits_not(int fd);
/* Whether a pipe can be written now: 1, 0 for a full one, -1 for one that
 * nobody reads. */
int pat_win_pipe_room(HANDLE h);

/* Work for a thread of the system's pool, which may block there for long. */
void pat_win_in_pool(LPTHREAD_START_ROUTINE work, void *with);

#endif /* PAT_RUNTIME_WIN_OWN_H */
