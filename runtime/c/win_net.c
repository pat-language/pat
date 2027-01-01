/* pat runtime on Windows: std.net's platform layer (runtime/std/net.pat has
 * the rest; platform.c has POSIX's) and `poll`, which the executor
 * (executor.c) and std.process's poll_fds wait by.
 *
 * `poll` waits on sockets, pipes, consoles and the time together, in one
 * WaitForMultipleObjects of a few events:
 *   - every socket by one request to Winsock's driver (AFD), which is what
 *     WSAPoll and select are made of, here with an event for its end;
 *   - a pipe by a thread of the system's pool, in a read of no byte or a
 *     flush, which end when the pipe has data or has room;
 *   - the time by a timer of half a millisecond's resolution (WSAPoll's own
 *     timeout has the clock's, 15.6 ms).
 * Nothing runs while it waits. */
#include "win_own.h"
#include <afunix.h>
#include <mstcpip.h>
#ifndef SIO_BASE_HANDLE
#define SIO_BASE_HANDLE _WSAIOR(IOC_WS2, 34)
#endif

/* ----- sockets ----- */

static pthread_once_t g_net_once = PTHREAD_ONCE_INIT;
static void net_start(void) {
    WSADATA d;
    WSAStartup(MAKEWORD(2, 2), &d);
}
void pat_win_net(void) { pthread_once(&g_net_once, net_start); }

/* the error of Winsock's last call, kept: -1 */
static int net_failed(void) {
    int e = WSAGetLastError();
    return failed_with(e == WSAEWOULDBLOCK ? EAGAIN : (DWORD)e);
}

/* a socket's descriptor; -1 and the error for none */
static int descriptor_of(SOCKET s) {
    if (s == INVALID_SOCKET) return net_failed();
    if (s >= PAT_WIN_SOCKET) { /* (a handle has 32 bits, and they are small numbers) */
        closesocket(s);
        return failed_with(WSAEMFILE);
    }
    return (int)s + PAT_WIN_SOCKET;
}

/* a stream socket, which no child gets */
static SOCKET new_socket(int family, int protocol) {
    pat_win_net();
    return WSASocketW(family, SOCK_STREAM, protocol, NULL, 0, WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT);
}

static void set_waits(SOCKET s, int waits) {
    u_long not = !waits;
    ioctlsocket(s, FIONBIO, &not);
}

int pat_win_close_socket(int fd) { return closesocket(socket_of(fd)) ? net_failed() : 0; }

/* a connection is as its listener is: it waits or not, and no child gets it */
int pat_win_accept(int fd, void *address, void *length) {
    if (!is_socket(fd)) return failed_with(WSAENOTSOCK);
    SOCKET s = accept(socket_of(fd), (struct sockaddr *)address, (int *)length);
    if (s != INVALID_SOCKET) SetHandleInformation((HANDLE)s, HANDLE_FLAG_INHERIT, 0);
    return descriptor_of(s);
}

static int at_most(int64_t n) { return n > 1 << 30 ? 1 << 30 : (int)n; }

int64_t pat_win_recv(int fd, void *to, int64_t n, int flags) {
    if (!is_socket(fd)) return failed_with(WSAENOTSOCK);
    pat_win_net();
    int r = recv(socket_of(fd), (char *)to, at_most(n), flags);
    return r < 0 ? net_failed() : r;
}

int64_t pat_win_send(int fd, const void *from, int64_t n, int flags) {
    if (!is_socket(fd)) return failed_with(WSAENOTSOCK);
    pat_win_net();
    int r = send(socket_of(fd), (const char *)from, at_most(n), flags);
    return r < 0 ? net_failed() : r;
}

int pat_win_getsockname(int fd, void *address, void *length) {
    return getsockname(socket_of(fd), (struct sockaddr *)address, (int *)length) ? net_failed() : 0;
}

void pat_win_no_delay(int fd) {
    BOOL one = TRUE;
    setsockopt(socket_of(fd), IPPROTO_TCP, TCP_NODELAY, (char *)&one, sizeof one);
}

/* executor.c */
void aio_wait_fd(int fd, int events);
int aio_wait_fd_for(int fd, int events, double seconds);
double pat_mono_now(void);

/* The functions below are platform.c's, which says what each does. */

int64_t pat_sock_prepare(int64_t fd) {
    set_waits(socket_of(fd), 0);
    return 0;
}

int64_t pat_sock_wait(int64_t fd, int64_t write) {
    int e = *pat_win_errno();
    if (e != EAGAIN) return e;
    aio_wait_fd((int)fd, write ? POLLOUT : POLLIN);
    return 0;
}

int64_t pat_sock_wait_until(int64_t fd, int64_t write, double deadline) {
    int e = *pat_win_errno();
    if (e != EAGAIN) return e;
    int events = write ? POLLOUT : POLLIN;
    if (deadline < 0) {
        aio_wait_fd((int)fd, events);
        return 0;
    }
    double left = deadline - pat_mono_now();
    return left > 0 && aio_wait_fd_for((int)fd, events, left) ? 0 : -1;
}

int64_t pat_sock_wait_for(int64_t fd, int64_t write, double seconds) { return aio_wait_fd_for((int)fd, write ? POLLOUT : POLLIN, seconds) ? 0 : 1; }

/* A connection to this machine that nobody takes is refused at once:
 * Windows would ask three times, two seconds in all, for each address
 * (`localhost` has two). */
static void refuse_at_once(SOCKET s, const struct sockaddr *a) {
    static const unsigned char six[16] = { [15] = 1 };
    int own = a->sa_family == AF_INET ? (ntohl(((const struct sockaddr_in *)a)->sin_addr.s_addr) >> 24) == 127 : a->sa_family == AF_INET6 && memcmp(&((const struct sockaddr_in6 *)a)->sin6_addr, six, 16) == 0;
    if (!own) return;
    TCP_INITIAL_RTO_PARAMETERS once = { .Rtt = (USHORT)-1 /* the system's */, .MaxSynRetransmissions = (UCHAR)-2 /* TCP_INITIAL_RTO_NO_SYN_RETRANSMISSIONS */ };
    DWORD n;
    WSAIoctl(s, SIO_TCP_INITIAL_RTO, &once, sizeof once, NULL, 0, &n, NULL, NULL);
}

/* connect without waiting for more than `seconds` (negative: no limit),
 * the coroutine suspended: 0, or the error */
static DWORD connect_for(SOCKET s, const struct sockaddr *a, int n, double seconds) {
    set_waits(s, 0);
    if (connect(s, a, n) == 0) return 0;
    DWORD e = (DWORD)WSAGetLastError();
    if (e != WSAEWOULDBLOCK) return e;
    if (!aio_wait_fd_for((int)s + PAT_WIN_SOCKET, POLLOUT, seconds)) return WSAETIMEDOUT;
    int so = 0, len = sizeof so;
    if (getsockopt(s, SOL_SOCKET, SO_ERROR, (char *)&so, &len)) return (DWORD)WSAGetLastError();
    return (DWORD)so;
}

static int64_t sock_open(const char *host, int64_t port, int64_t listener, double seconds) {
    if (port < 0 || port > 65535) return -WSAEINVAL;
    pat_win_net();
    wchar_t ports[16], *name = wide_of(host);
    swprintf(ports, 16, L"%d", (int)port);
    ADDRINFOW hints, *all = NULL;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    if (listener) hints.ai_flags = AI_PASSIVE;
    int e = GetAddrInfoW(name, ports, &hints, &all);
    free(name);
    if (e) return -(int64_t)e;
    SOCKET s = INVALID_SOCKET;
    for (ADDRINFOW *a = all; a; a = a->ai_next) {
        s = new_socket(a->ai_family, a->ai_protocol);
        if (s == INVALID_SOCKET) {
            e = WSAGetLastError();
            continue;
        }
        if (listener) {
            /* (an address that another program listens at is refused; on
             * Windows SO_REUSEADDR would share it) */
            BOOL alone = TRUE;
            setsockopt(s, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (char *)&alone, sizeof alone);
            e = bind(s, a->ai_addr, (int)a->ai_addrlen) || listen(s, 128) ? WSAGetLastError() : 0;
            set_waits(s, 0);
        } else {
            refuse_at_once(s, a->ai_addr);
            e = (int)connect_for(s, a->ai_addr, (int)a->ai_addrlen, seconds);
        }
        if (!e) break;
        closesocket(s);
        s = INVALID_SOCKET;
        if (listener) break;
    }
    FreeAddrInfoW(all);
    if (s == INVALID_SOCKET) return -(int64_t)(e ? e : WSAECONNREFUSED);
    int fd = descriptor_of(s);
    return fd < 0 ? -(int64_t)*pat_win_errno() : fd;
}

int64_t pat_sock_open(const char *host, int64_t port, int64_t listener) { return sock_open(host, port, listener, -1); }
int64_t pat_sock_connect_for(const char *host, int64_t port, double seconds) { return sock_open(host, port, 0, seconds); }

/* A Unix domain socket at a path (UTF-8, as every path here), connected or
 * bound and listening; `waits` as std.process's do: the descriptor, or the
 * error, negated. */
static int64_t open_unix(const char *path, int listener, int waits) {
    struct sockaddr_un a;
    memset(&a, 0, sizeof a);
    a.sun_family = AF_UNIX;
    if (strlen(path) >= sizeof a.sun_path) return -ERROR_FILENAME_EXCED_RANGE;
    strcpy(a.sun_path, path);
    SOCKET s = new_socket(AF_UNIX, 0);
    if (s == INVALID_SOCKET) return -(int64_t)WSAGetLastError();
    DWORD e;
    if (listener) e = bind(s, (struct sockaddr *)&a, sizeof a) || listen(s, 128) ? (DWORD)WSAGetLastError() : 0;
    else e = connect_for(s, (struct sockaddr *)&a, sizeof a, -1);
    if (e) {
        closesocket(s);
        return -(int64_t)e;
    }
    set_waits(s, waits);
    int fd = descriptor_of(s);
    return fd < 0 ? -(int64_t)*pat_win_errno() : fd;
}

int64_t pat_sock_open_unix(const char *path, int64_t listener) { return open_unix(path, listener != 0, 0); }
int64_t pat_fd_listen_unix(const char *path) { return open_unix(path, 1, 0); }
int64_t pat_fd_connect_unix(const char *path) { return open_unix(path, 0, 1); }

/* (a socket's file has no permission bits, and its peer no user id) */
int64_t pat_sock_listen_unix_mode(const char *path, int64_t mode) { return (void)path, (void)mode, -ERROR_NOT_SUPPORTED; }
int64_t pat_sock_peer_uid(int64_t fd) { return (void)fd, -ERROR_NOT_SUPPORTED; }

static int address_of(int64_t fd, int peer, struct sockaddr_storage *a, int *n) {
    *n = sizeof *a;
    memset(a, 0, sizeof *a);
    return (peer ? getpeername : getsockname)(socket_of(fd), (struct sockaddr *)a, n) ? -WSAGetLastError() : 0;
}

int64_t pat_sock_is_unix(int64_t fd) {
    struct sockaddr_storage a;
    int n, e = address_of(fd, 0, &a, &n);
    return e ? e : a.ss_family == AF_UNIX;
}

int64_t pat_sock_addr(int64_t fd, int64_t peer, uint8_t *buf) {
    struct sockaddr_storage a;
    buf[0] = 0;
    int n, e = address_of(fd, peer != 0, &a, &n);
    if (e) return e;
    if (a.ss_family == AF_UNIX) {
        snprintf((char *)buf, 128, "%.108s", ((struct sockaddr_un *)&a)->sun_path);
        return 0;
    }
    char port[16];
    if (getnameinfo((struct sockaddr *)&a, n, (char *)buf, 128, port, sizeof port, NI_NUMERICHOST | NI_NUMERICSERV)) return -WSAEINVAL;
    return atoi(port);
}

/* std.process's accept_fd: a connection that waits */
int64_t pat_fd_accept(int64_t fd) {
    int c = pat_win_accept((int)fd, NULL, NULL);
    if (c < 0) {
        int e = *pat_win_errno();
        return e == WSAECONNABORTED || e == WSAECONNRESET ? -EAGAIN : -(int64_t)e;
    }
    set_waits(socket_of(c), 1);
    return c;
}

/* std.process's socketpair: Windows has none, so a listener made for one
 * connection, at a path of its own in the user's directory of temporary
 * files, which no other process reaches */
int64_t pat_fd_socketpair(int64_t *out) {
    wchar_t dir[MAX_PATH + 1];
    DWORD n = GetTempPathW(MAX_PATH + 1, dir);
    if (!n || n > MAX_PATH) return ERROR_PATH_NOT_FOUND;
    static LONG count;
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    wchar_t path[MAX_PATH + 64];
    swprintf(path, MAX_PATH + 64, L"%lspat%lx-%lx-%llx", dir, GetCurrentProcessId(), InterlockedIncrement(&count), (unsigned long long)t.QuadPart);
    char *name = utf8_of(path);
    int64_t l = open_unix(name, 1, 1), e = l < 0 ? -l : 0;
    if (!e) {
        int64_t a = open_unix(name, 0, 1);
        if (a < 0) e = -a;
        else {
            int b = pat_win_accept((int)l, NULL, NULL);
            if (b < 0) {
                e = *pat_win_errno();
                pat_win_close_socket((int)a);
            }
            out[0] = a;
            out[1] = b;
        }
        pat_win_close_socket((int)l);
        DeleteFileW(path);
    }
    free(name);
    return e;
}

/* ----- std.net's TLS: what tls.c has for the other systems ----- */

int64_t pat_sock_accept(int64_t fd) {
    int c = pat_win_accept((int)fd, NULL, NULL);
    if (c >= 0) {
        set_waits(socket_of(c), 0);
        return c;
    }
    int e = *pat_win_errno();
    return e == EAGAIN || e == WSAECONNABORTED || e == WSAECONNRESET ? -1 : -(1000 + (int64_t)e);
}

int64_t pat_sock_port(int64_t fd) {
    struct sockaddr_storage a;
    int n;
    if (address_of(fd, 0, &a, &n)) return 0;
    if (a.ss_family == AF_INET) return ntohs(((struct sockaddr_in *)&a)->sin_port);
    if (a.ss_family == AF_INET6) return ntohs(((struct sockaddr_in6 *)&a)->sin6_port);
    return 0;
}

/* ----- poll ----- */

/* AFD's request, as libuv and Rust's mio make it: the sockets, each with
 * what is asked of it; AFD gives back those that are ready, with what they
 * are ready for. */
typedef struct {
    HANDLE socket;
    ULONG events;
    NTSTATUS status;
} AfdOne;
typedef struct {
    LARGE_INTEGER timeout;
    ULONG count, exclusive;
    AfdOne one[];
} AfdPoll;
#define IOCTL_AFD_POLL 0x00012024
enum { AFD_RECEIVE = 1, AFD_SEND = 4, AFD_DISCONNECT = 8, AFD_ABORT = 0x10, AFD_LOCAL_CLOSE = 0x20, AFD_ACCEPT = 0x80, AFD_CONNECT_FAIL = 0x100 };

typedef NTSTATUS(NTAPI *CreateFileFn)(HANDLE *, ACCESS_MASK, OBJECT_ATTRIBUTES *, IO_STATUS_BLOCK *, LARGE_INTEGER *, ULONG, ULONG, ULONG, ULONG, void *, ULONG);
typedef NTSTATUS(NTAPI *ControlFn)(HANDLE, HANDLE, void *, void *, IO_STATUS_BLOCK *, ULONG, void *, ULONG, void *, ULONG);
static HANDLE g_afd;
static ControlFn g_control;
static pthread_once_t g_afd_once = PTHREAD_ONCE_INIT;
static void afd_open(void) {
    HMODULE nt = GetModuleHandleW(L"ntdll");
    CreateFileFn create = (CreateFileFn)(void *)GetProcAddress(nt, "NtCreateFile");
    g_control = (ControlFn)(void *)GetProcAddress(nt, "NtDeviceIoControlFile");
    static wchar_t text[] = L"\\Device\\Afd\\Pat";
    UNICODE_STRING name = { sizeof text - sizeof *text, sizeof text, text };
    OBJECT_ATTRIBUTES what;
    InitializeObjectAttributes(&what, &name, 0, NULL, NULL);
    IO_STATUS_BLOCK io;
    if (create(&g_afd, SYNCHRONIZE, &what, &io, NULL, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_OPEN, 0, NULL, 0) != 0) pat_panic_msg("RuntimeError: cannot open Winsock's driver");
}

/* What a wait takes, kept for the next one. */
typedef struct Waiting {
    struct Waiting *next;
    HANDLE net, pipes, timer; /* the sockets' answer, a pipe's, the time */
    AfdPoll *asked;
    size_t room;
} Waiting;
static Waiting *g_waiting;
static pthread_mutex_t g_waiting_mu = PTHREAD_MUTEX_INITIALIZER;

static Waiting *waiting_take(void) {
    pthread_mutex_lock(&g_waiting_mu);
    Waiting *w = g_waiting;
    if (w) g_waiting = w->next;
    pthread_mutex_unlock(&g_waiting_mu);
    if (w) return w;
    w = (Waiting *)calloc(1, sizeof *w);
    if (!w) pat_panic_msg("out of memory");
    w->net = CreateEventW(NULL, FALSE, FALSE, NULL);
    w->pipes = CreateEventW(NULL, FALSE, FALSE, NULL);
    w->timer = CreateWaitableTimerExW(NULL, NULL, 2 /* high resolution: Windows 10 1803 */, TIMER_ALL_ACCESS);
    if (!w->timer) w->timer = CreateWaitableTimerExW(NULL, NULL, 0, TIMER_ALL_ACCESS);
    if (!w->net || !w->pipes || !w->timer) pat_panic_msg("RuntimeError: too many handles are open");
    return w;
}

static void waiting_give(Waiting *w) {
    pthread_mutex_lock(&g_waiting_mu);
    w->next = g_waiting;
    g_waiting = w;
    pthread_mutex_unlock(&g_waiting_mu);
}

/* A pipe's wait, in a thread of the pool. */
typedef struct {
    HANDLE pipe, thread, done; /* `done`: the waiter's event */
    struct pollfd *of;
    int write, drained; /* a flush that ended: the pipe is empty */
    LONG state;         /* 0 before it runs, 1 in its wait, 2 after */
} PipeWait;

static DWORD WINAPI pipe_wait(void *with) {
    PipeWait *p = (PipeWait *)with;
    DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &p->thread, 0, FALSE, DUPLICATE_SAME_ACCESS);
    InterlockedExchange(&p->state, 1);
    char none;
    DWORD n;
    if (p->write) p->drained = FlushFileBuffers(p->pipe);
    else ReadFile(p->pipe, &none, 0, &n, NULL);
    HANDLE done = p->done;
    InterlockedExchange(&p->state, 2);
    SetEvent(done);
    return 0;
}

/* The waits end: those that go on are cancelled (a cancel that comes before
 * the wait's system call is lost, so it is made again). */
static void pipes_end(PipeWait *all, int n, HANDLE done) {
    for (int i = 0; i < n; i++) {
        for (int turn = 0; InterlockedCompareExchange(&all[i].state, 2, 2) != 2; turn++) {
            if (InterlockedCompareExchange(&all[i].state, 1, 1) == 1) CancelSynchronousIo(all[i].thread);
            WaitForSingleObject(done, turn < 8 ? 0 : 1);
        }
        CloseHandle(all[i].thread);
    }
    ResetEvent(done);
}

/* What a descriptor other than a socket is ready for now, of `events`. */
static short ready_now(HANDLE h, DWORD type, short events) {
    if (type == FILE_TYPE_PIPE) {
        short r = 0;
        DWORD there = 0;
        if (events & POLLIN) {
            if (!PeekNamedPipe(h, NULL, 0, NULL, &there, NULL)) r |= GetLastError() == ERROR_BROKEN_PIPE ? POLLHUP : POLLERR;
            else if (there) r |= POLLIN;
        }
        if (events & POLLOUT) {
            int room = pat_win_pipe_room(h);
            if (room) r |= room > 0 ? POLLOUT : POLLERR;
        }
        return r;
    }
    DWORD n;
    if (type == FILE_TYPE_CHAR && (events & POLLIN) && GetNumberOfConsoleInputEvents(h, &n)) {
        /* a console: a key pressed is something to read; the rest (a key
         * let go, the mouse, the window) is taken away */
        INPUT_RECORD e;
        while (PeekConsoleInputW(h, &e, 1, &n) && n) {
            if (e.EventType == KEY_EVENT && e.Event.KeyEvent.bKeyDown) return events;
            ReadConsoleInputW(h, &e, 1, &n);
        }
        return events & POLLOUT;
    }
    return events & (POLLIN | POLLOUT);
}

/* The request of the sockets among `fds`: STATUS_PENDING, 0 when some are
 * ready or `now`, or the error. */
static NTSTATUS ask_sockets(Waiting *w, const struct pollfd *fds, nfds_t n, int count, int now, int base, IO_STATUS_BLOCK *io) {
    size_t size = sizeof(AfdPoll) + (size_t)count * sizeof(AfdOne);
    if (size > w->room) {
        free(w->asked);
        w->asked = (AfdPoll *)malloc(w->room = size * 2);
        if (!w->asked) pat_panic_msg("out of memory");
    }
    AfdPoll *a = w->asked;
    a->timeout.QuadPart = now ? 0 : INT64_MAX;
    a->count = (ULONG)count;
    a->exclusive = 0;
    int k = 0;
    for (nfds_t i = 0; i < n; i++) {
        if (!is_socket(fds[i].fd)) continue;
        SOCKET s = socket_of(fds[i].fd), under;
        DWORD got;
        /* (a provider between the program and Winsock has sockets of its
         * own over the system's) */
        if (base && WSAIoctl(s, SIO_BASE_HANDLE, NULL, 0, &under, sizeof under, &got, NULL, NULL) == 0) s = under;
        a->one[k].socket = (HANDLE)s;
        a->one[k].events = AFD_ABORT | AFD_CONNECT_FAIL | AFD_LOCAL_CLOSE | (fds[i].events & POLLIN ? AFD_RECEIVE | AFD_ACCEPT | AFD_DISCONNECT : 0) | (fds[i].events & POLLOUT ? AFD_SEND : 0);
        a->one[k++].status = 0;
    }
    ResetEvent(w->net);
    memset(io, 0, sizeof *io);
    return g_control(g_afd, w->net, NULL, io, io, IOCTL_AFD_POLL, a, (ULONG)size, a, (ULONG)size);
}

/* AFD's answer, in the sockets' `revents`; AFD keeps their order. */
static void sockets_answer(const AfdPoll *a, struct pollfd *fds, nfds_t n, int base) {
    ULONG k = 0;
    for (nfds_t i = 0; i < n && k < a->count; i++) {
        if (!is_socket(fds[i].fd)) continue;
        SOCKET s = socket_of(fds[i].fd), under;
        DWORD got;
        if (base && WSAIoctl(s, SIO_BASE_HANDLE, NULL, 0, &under, sizeof under, &got, NULL, NULL) == 0) s = under;
        /* (one that is there twice has an answer for each of its places
         * that is ready: what was asked tells them apart) */
        ULONG e = a->one[k].events;
        ULONG mine = AFD_ABORT | AFD_CONNECT_FAIL | AFD_LOCAL_CLOSE | (fds[i].events & POLLIN ? AFD_RECEIVE | AFD_ACCEPT | AFD_DISCONNECT : 0) | (fds[i].events & POLLOUT ? AFD_SEND : 0);
        if (a->one[k].socket != (HANDLE)s || !(e & mine)) continue;
        k++;
        if (e & (AFD_RECEIVE | AFD_ACCEPT | AFD_DISCONNECT)) fds[i].revents |= POLLIN;
        if (e & AFD_SEND) fds[i].revents |= POLLOUT;
        if (e & (AFD_ABORT | AFD_CONNECT_FAIL)) fds[i].revents |= POLLERR;
        if (e & AFD_LOCAL_CLOSE) fds[i].revents |= POLLNVAL;
    }
}

static int count_ready(const struct pollfd *fds, nfds_t n) {
    int ready = 0;
    for (nfds_t i = 0; i < n; i++) ready += fds[i].revents != 0;
    return ready;
}

/* The pipes' waits, as many as `all` has room for. */
static int pipes_start(PipeWait *all, struct pollfd *fds, nfds_t n, HANDLE done) {
    int k = 0;
    for (nfds_t i = 0; i < n; i++) {
        HANDLE h = fds[i].fd >= 0 && !is_socket(fds[i].fd) ? handle_of(fds[i].fd) : NULL;
        if (!h || GetFileType(h) != FILE_TYPE_PIPE) continue;
        for (int write = 0; write < 2; write++) {
            if (!(fds[i].events & (write ? POLLOUT : POLLIN))) continue;
            all[k] = (PipeWait){ .pipe = h, .done = done, .of = &fds[i], .write = write };
            pat_win_in_pool(pipe_wait, &all[k++]);
        }
    }
    return k;
}

/* One wait, at most until `until` (a time of pat_mono_now; 0: a look,
 * negative: no limit). It may end early with nothing ready. */
static int poll_once(struct pollfd *fds, nfds_t n, double until) {
    int sockets = 0, pipes = 0, look = until == 0;
    HANDLE console = NULL;
    for (nfds_t i = 0; i < n; i++) {
        fds[i].revents = 0;
        if (fds[i].fd < 0) continue;
        if (is_socket(fds[i].fd)) {
            sockets++;
            continue;
        }
        HANDLE h = handle_of(fds[i].fd);
        DWORD type = h ? GetFileType(h) : 0;
        fds[i].revents = h ? ready_now(h, type, fds[i].events) : POLLNVAL;
        if (fds[i].revents) look = 1;
        else if (type == FILE_TYPE_PIPE) pipes += ((fds[i].events & POLLIN) != 0) + ((fds[i].events & POLLOUT) != 0);
        else console = h;
    }
    if (!sockets && look) return count_ready(fds, n);
    Waiting *w = waiting_take();
    IO_STATUS_BLOCK io;
    NTSTATUS asked = STATUS_PENDING;
    int base = 0;
    if (sockets) {
        pat_win_net();
        pthread_once(&g_afd_once, afd_open);
        asked = ask_sockets(w, fds, n, sockets, look, 0, &io);
        if (asked < 0) asked = ask_sockets(w, fds, n, sockets, look, base = 1, &io);
        if (asked < 0) {
            /* one of them is no socket any more: it is the one that is
             * ready, and the program's call on it says why */
            for (nfds_t i = 0; i < n; i++) {
                int kind, len = sizeof kind;
                if (is_socket(fds[i].fd) && getsockopt(socket_of(fds[i].fd), SOL_SOCKET, SO_TYPE, (char *)&kind, &len)) fds[i].revents = POLLNVAL;
            }
            waiting_give(w);
            int ready = count_ready(fds, n);
            return ready ? ready : failed_with(WSAENOTSOCK);
        }
    }
    if (asked == STATUS_PENDING) {
        HANDLE all[4];
        DWORD k = 0;
        PipeWait *in_pool = NULL;
        int started = 0;
        if (sockets) all[k++] = w->net;
        if (!look && pipes) {
            in_pool = (PipeWait *)calloc((size_t)pipes, sizeof(PipeWait));
            if (!in_pool) pat_panic_msg("out of memory");
            started = pipes_start(in_pool, fds, n, w->pipes);
            all[k++] = w->pipes;
        }
        if (!look && console) all[k++] = console;
        if (!look && until > 0) {
            double left = until - pat_mono_now();
            LARGE_INTEGER t;
            t.QuadPart = left > 9e11 ? INT64_MIN + 1 : left > 0 ? -(int64_t)(left * 1e7) - 1 : -1; /* from now */
            SetWaitableTimer(w->timer, &t, 0, NULL, NULL, FALSE);
            all[k++] = w->timer;
        }
        DWORD r = k ? WaitForMultipleObjects(k, all, FALSE, INFINITE) : (Sleep(INFINITE), 0);
        if (sockets) {
            if (r != WAIT_OBJECT_0) {
                CancelIoEx(g_afd, (OVERLAPPED *)&io);
                WaitForSingleObject(w->net, INFINITE);
            }
            asked = io.Status;
        }
        if (started) pipes_end(in_pool, started, w->pipes);
        for (int i = 0; i < started; i++)
            if (in_pool[i].drained) in_pool[i].of->revents |= POLLOUT;
        free(in_pool);
    }
    /* (cancelled, or out of time: it has no answer) */
    if (sockets && asked == 0) sockets_answer(w->asked, fds, n, base);
    waiting_give(w);
    for (nfds_t i = 0; i < n; i++) {
        HANDLE h;
        if (fds[i].revents || fds[i].fd < 0 || is_socket(fds[i].fd)) continue;
        h = handle_of(fds[i].fd);
        fds[i].revents = h ? ready_now(h, GetFileType(h), fds[i].events) : POLLNVAL;
    }
    return count_ready(fds, n);
}

int pat_win_poll(struct pollfd *fds, nfds_t n, int ms) {
    double until = ms > 0 ? pat_mono_now() + ms / 1000.0 : ms;
    for (;;) {
        int r = poll_once(fds, n, until);
        if (r || ms == 0 || (ms > 0 && pat_mono_now() >= until)) return r;
    }
}
