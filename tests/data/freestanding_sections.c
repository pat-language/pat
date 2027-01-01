/* A system for the programs of tests/freestanding_target.rs, on the host's:
 * the functions of program.txt, and what its platform module stands on
 * (tests/data/freestanding_platform.pat). The variables READ_MOST (the
 * bytes, or the names, one read gives), READ_FAILS (the errno of a read)
 * and READ_FAILS_AT (which one, from 1) set how a read answers; those of a
 * write, a mkdir, a close and of the memory are at theirs. */
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <signal.h>
#include <spawn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static int g_argc;
static char **g_argv;

static long setting(const char *name, long otherwise) {
    const char *v = getenv(name);
    return v ? atol(v) : otherwise;
}

/* The memory of a program: what the host gives, MEMORY bytes in all when
 * that is set, whatever is freed. */
static int there_is(size_t n) {
    static long given;
    long most = setting("MEMORY", 0);
    if (!most) return 1;
    if (n > (size_t)(most - given)) return 0;
    given += (long)n;
    return 1;
}
void *program_malloc(size_t n) { return there_is(n) ? malloc(n) : NULL; }
void *program_calloc(size_t n, size_t size) { return there_is(n * size) ? calloc(n, size) : NULL; }
void *program_realloc(void *p, size_t n) { return there_is(n) ? realloc(p, n) : NULL; }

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

/* The system under tests/data/freestanding_platform.pat: one function, its
 * calls by number. An error is the host's errno under Linux's number,
 * negated. */
enum { ARGS, READ, OPEN, WRITE, CLOSE, ABOUT, MKDIR, REMOVE, RENAME, CLOCK, START, WAIT, BACK, POLL, STACK, UNSTACK, READY, PIPE, CONNECT, LISTEN, ACCEPT, ADDRESSES, DATE, RANDOM };
static const char *const NAMES[] = {"args", "read", "open", "write", "close", "about", "mkdir", "remove", "rename", "clock", "start", "wait", "back", "poll", "stack", "unstack", "ready", "pipe", "connect", "listen", "accept", "addresses", "date", "random"};
#define OWN (-4096)
#define OWN_OUTPUT (-4095)
#define OWN_ERRORS (-4094)

/* a call that breaks what sections.txt says, or that would never end */
static _Noreturn void wrong(const char *what) {
    dprintf(2, "the system: %s\n", what);
    _exit(93);
}

/* A pipe between two tasks: the file `pipe:x`, opened to be written and to be
 * read, holds PIPE bytes. A read of an empty one that is written still, and a
 * write of a full one, would stop the program for good. */
typedef struct Pipe {
    char name[32], *bytes;
    int64_t room, used;
    int readers, writers, ended; /* ended: its last writer closed it */
    struct Pipe *next;
} Pipe;
static Pipe *g_pipes;

static Pipe *pipe_of(const char *name) {
    for (Pipe *p = g_pipes; p; p = p->next)
        if (strcmp(p->name, name) == 0) return p;
    Pipe *p = calloc(1, sizeof *p);
    strncpy(p->name, name, sizeof p->name - 1);
    p->room = setting("PIPE", 100);
    p->bytes = malloc((size_t)p->room);
    p->next = g_pipes;
    return g_pipes = p;
}

/* an open file, directory or end of one of the host's pipes; its number is
 * its place, from 0. `given`: a child had it. `net`: one of the host's
 * sockets, that does not block; the numbers of its two ends, once there are
 * some, or the error that made none. */
enum { MAKING = 1, MADE, LISTENING };
#define FILES 1024
static struct { int used, fd, mode, end, given, net, looks; int64_t taken, error, ends[4]; DIR *dir; Pipe *pipe; } g_open[FILES];
static int is_open(int64_t file) { return file >= 0 && file < FILES && g_open[file].used; }

static int64_t error_of_host(void) {
    static const int numbers[][2] = {{ENOTEMPTY, 39}, {ELOOP, 40}, {ENAMETOOLONG, 36}, {EAGAIN, 11}, {EADDRINUSE, 98}, {EADDRNOTAVAIL, 99}, {ENETUNREACH, 101}, {ECONNRESET, 104}, {ENOTCONN, 107}, {ETIMEDOUT, 110}, {ECONNREFUSED, 111}, {EHOSTUNREACH, 113}};
    for (size_t i = 0; i < sizeof numbers / sizeof *numbers; i++)
        if (errno == numbers[i][0]) return -numbers[i][1];
    return -errno;
}
static int64_t told(int r) { return r < 0 ? error_of_host() : 0; }

/* n bytes at p as a C text; the caller's bytes go on after them */
static char *text(int64_t p, int64_t n) {
    char *t = strndup((const char *)(intptr_t)p, (size_t)n);
    if ((int64_t)strlen(t) != n) _exit(98);
    return t;
}

static int64_t sys_args(char *to, int64_t n) {
    int64_t all = 0;
    for (int i = 0; i < g_argc; i++)
        for (const char *p = g_argv[i];; p++) {
            if (all < n) to[all] = *p;
            all++;
            if (!*p) break;
        }
    return all;
}

static int fd_of(int64_t file) {
    if (file <= OWN_ERRORS && file >= OWN) return (int)(file - OWN);
    return is_open(file) ? g_open[file].fd : -1;
}

static int64_t sys_read(int64_t file, char *to, int64_t n) {
    static long reads;
    if (n < 1 || n > 4096) _exit(97);
    if (++reads == setting("READ_FAILS_AT", 0)) return -setting("READ_FAILS", EIO);
    if (is_open(file) && g_open[file].pipe) {
        Pipe *p = g_open[file].pipe;
        if (!p->used && !p->ended) wrong("a read that would wait for ever");
        if (n > p->used) n = p->used;
        memcpy(to, p->bytes, (size_t)n);
        memmove(p->bytes, p->bytes + n, (size_t)(p->used -= n));
        return n;
    }
    if (is_open(file) && g_open[file].dir) {
        if (n != 4096) _exit(96);
        int64_t all = 0, names = setting("READ_MOST", 1 << 20);
        for (struct dirent *e; all < 3000 && names-- > 0 && (e = readdir(g_open[file].dir));) {
            strcpy(to + all, e->d_name);
            all += (int64_t)strlen(e->d_name) + 1;
        }
        return all;
    }
    long most = setting("READ_MOST", 1 << 20);
    ssize_t k = read(fd_of(file), to, (size_t)(n < most ? n : most));
    if (k < 0 && errno == EAGAIN) wrong("a read that would wait for ever");
    if (k > 0 && file >= 0) g_open[file].taken += k;
    return k < 0 ? error_of_host() : k;
}

/* The next bytes to one of the host's pipes: what fits, once something does. */
static ssize_t write_what_fits(int fd, const char *bytes, size_t n) {
    int how = fcntl(fd, F_GETFL);
    for (size_t k = n;; k = k > 1 ? k / 2 : n) {
        struct pollfd f = {fd, POLLOUT, 0};
        poll(&f, 1, -1);
        fcntl(fd, F_SETFL, how | O_NONBLOCK);
        ssize_t done = write(fd, bytes, k);
        int e = errno;
        fcntl(fd, F_SETFL, how);
        errno = e;
        if (done >= 0 || e != EAGAIN) return done;
    }
}

/* WRITE_MOST: the bytes one write takes; DISK: those there is room for;
 * WRITE_FAILS: the errno of the write WRITE_FAILS_AT */
static int64_t sys_write(int64_t file, const char *bytes, int64_t n) {
    static long writes, written;
    if (n < 1 || n > 4096) _exit(95);
    if (file < 0 && getenv("OWN_FAILS")) return -9; /* a system that knows no such number */
    if (++writes == setting("WRITE_FAILS_AT", 0)) return -setting("WRITE_FAILS", EIO);
    long most = setting("WRITE_MOST", 1 << 20), room = setting("DISK", 1 << 30) - written;
    if (room <= 0) return -28;
    if (n > most) n = most;
    if (n > room) n = room;
    if (is_open(file) && g_open[file].pipe) {
        Pipe *p = g_open[file].pipe;
        if (p->ended == 2) return -32; /* no one reads it any more */
        if (p->used == p->room) wrong("a write that would wait for ever");
        if (n > p->room - p->used) n = p->room - p->used;
        memcpy(p->bytes + p->used, bytes, (size_t)n);
        p->used += n;
        return n;
    }
    ssize_t k = is_open(file) && g_open[file].end && !g_open[file].net ? write_what_fits(fd_of(file), bytes, (size_t)n) : write(fd_of(file), bytes, (size_t)n);
    if (k < 0 && errno == EAGAIN) wrong("a write that would wait for ever");
    if (k > 0) written += k;
    return k < 0 ? error_of_host() : k;
}

static int64_t a_number(void) {
    int at = 0;
    while (at < FILES && g_open[at].used) at++;
    return at < FILES ? at : -EMFILE;
}

/* a number for one of the host's descriptors, which no child inherits */
static int64_t number_of(int fd, int mode, int end) {
    int64_t at = a_number();
    if (at < 0) _exit(89);
    fcntl(fd, F_SETFD, FD_CLOEXEC);
    memset(&g_open[at], 0, sizeof g_open[at]);
    g_open[at].used = 1, g_open[at].fd = fd, g_open[at].mode = mode, g_open[at].end = end;
    return at;
}

/* PIPE_FAILS: the errno of the call PIPE_FAILS_AT, which writes no number
 * that is one */
static int64_t sys_pipe(int64_t *ends) {
    static long calls;
    int fd[2];
    ends[0] = ends[1] = 777777;
    if (++calls == setting("PIPE_FAILS_AT", 0)) return -setting("PIPE_FAILS", EMFILE);
    if (pipe(fd)) return error_of_host();
    ends[0] = number_of(fd[0], 0, 1);
    ends[1] = number_of(fd[1], 1, 1);
    return 0;
}

/* the n bytes at `host`, and a port, as one of the host's addresses; 0, or an error */
static int64_t place(int64_t host, int64_t n, int64_t port, struct sockaddr_in *to) {
    if (port < 0 || port > 65535) wrong("a port that is none");
    struct addrinfo wants = {.ai_family = AF_INET, .ai_socktype = SOCK_STREAM}, *found;
    char *t = text(host, n);
    int e = getaddrinfo(t, NULL, &wants, &found);
    free(t);
    if (e) return -2;
    memcpy(to, found->ai_addr, sizeof *to);
    to->sin_port = htons((uint16_t)port);
    freeaddrinfo(found);
    return 0;
}

/* a number for a socket, -1 for none */
static int64_t socket_number(int fd, int net) {
    int64_t at = number_of(fd, 2, 1);
    fcntl(fd, F_SETFL, O_NONBLOCK);
    g_open[at].net = net;
    return at;
}

static void ends_of(int64_t at, int other) {
    struct sockaddr_in a = {0};
    socklen_t n = sizeof a;
    if ((other ? getpeername : getsockname)(g_open[at].fd, (struct sockaddr *)&a, &n) == 0) {
        g_open[at].ends[2 * other] = ntohl(a.sin_addr.s_addr);
        g_open[at].ends[2 * other + 1] = ntohs(a.sin_port);
    }
}

/* CONNECT_FAILS: the errno of the call CONNECT_FAILS_AT; MAKING_FAILS: that
 * of every connection, told once it is not made; CONNECT_LOOKS: how many times
 * `ready` says that a connection is being made */
static int64_t sys_connect(int64_t host, int64_t n, int64_t port) {
    static long calls;
    if (++calls == setting("CONNECT_FAILS_AT", 0)) return -setting("CONNECT_FAILS", EMFILE);
    struct sockaddr_in to;
    int64_t error = place(host, n, port, &to);
    if (getenv("MAKING_FAILS")) error = -setting("MAKING_FAILS", 111);
    int fd = error ? -1 : socket(AF_INET, SOCK_STREAM, 0);
    int64_t at = socket_number(fd, MAKING);
    if (!error && connect(fd, (struct sockaddr *)&to, sizeof to) && errno != EINPROGRESS) error = error_of_host();
    g_open[at].error = error;
    g_open[at].looks = (int)setting("CONNECT_LOOKS", 2);
    return at;
}

static int64_t sys_listen(int64_t host, int64_t n, int64_t port) {
    struct sockaddr_in at;
    int64_t error = place(host, n, port, &at);
    if (error) return error;
    int fd = socket(AF_INET, SOCK_STREAM, 0), one = 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
    if (bind(fd, (struct sockaddr *)&at, sizeof at) || listen(fd, 128)) {
        error = error_of_host();
        close(fd);
        return error;
    }
    int64_t number = socket_number(fd, LISTENING);
    ends_of(number, 0);
    return number;
}

/* ACCEPT_FAILS: the errno of the calls ACCEPT_FAILS_AT, 2 * ACCEPT_FAILS_AT... */
static int64_t sys_accept(int64_t file) {
    static long calls;
    if (!is_open(file)) return -EBADF;
    if (g_open[file].net != LISTENING) return -EINVAL;
    long at = setting("ACCEPT_FAILS_AT", 0);
    if (at && ++calls % at == 0) return -setting("ACCEPT_FAILS", 11);
    int fd = accept(g_open[file].fd, NULL, NULL);
    if (fd < 0) return error_of_host();
    int64_t number = socket_number(fd, MADE);
    ends_of(number, 0), ends_of(number, 1);
    return number;
}

static int64_t sys_addresses(int64_t file, int64_t *out) {
    if (!is_open(file)) return -EBADF;
    if (!g_open[file].net) return -EINVAL;
    if (g_open[file].net == MAKING) wrong("the addresses of a connection that is being made");
    if (g_open[file].error) return g_open[file].error;
    memcpy(out, g_open[file].ends, sizeof g_open[file].ends);
    return 0;
}

/* Is the connection made, or not to be? Its two ends are known from then on. */
static int is_over(int64_t file) {
    if (g_open[file].net != MAKING) return 1;
    if (g_open[file].looks-- > 0) return 0;
    if (!g_open[file].error) {
        struct pollfd f = {g_open[file].fd, POLLOUT, 0};
        if (poll(&f, 1, 0) == 0) return 0;
        int e = 0;
        socklen_t n = sizeof e;
        getsockopt(f.fd, SOL_SOCKET, SO_ERROR, &e, &n);
        errno = e;
        g_open[file].error = e ? error_of_host() : 0;
        ends_of(file, 0), ends_of(file, 1);
    }
    g_open[file].net = MADE;
    return 1;
}

/* /etc/ssl/cert.pem is AUTHORITIES, and without it nowhere: never the host's */
static const char *certs(const char *name) {
    if (strcmp(name, "/etc/ssl/cert.pem") != 0) return name;
    const char *set = getenv("AUTHORITIES");
    return set ? set : "no/such/file";
}

static int64_t sys_open(int64_t name, int64_t n, int64_t mode) {
    static const int flags[] = {O_RDONLY, O_WRONLY | O_CREAT | O_TRUNC, O_WRONLY | O_CREAT | O_APPEND};
    int64_t at = a_number();
    if (at < 0) return at;
    char *t = text(name, n);
    struct stat s;
    int fd = -1;
    DIR *dir = NULL;
    Pipe *pipe = NULL;
    if (strncmp(t, "pipe:", 5) == 0) {
        pipe = pipe_of(t);
        if (mode == 0) pipe->readers++;
        else pipe->writers++;
    } else if (mode == 3) {
        dir = opendir(t);
    } else if (stat(certs(t), &s) == 0 && S_ISDIR(s.st_mode)) {
        errno = EISDIR;
    } else {
        fd = open(certs(t), flags[mode], 0644);
    }
    free(t);
    if (fd < 0 && !dir && !pipe) return error_of_host();
    number_of(fd, (int)mode, 0);
    g_open[at].dir = dir, g_open[at].pipe = pipe;
    return at;
}

/* CLOSE_FAILS: the errno of every close, which closes all the same;
 * CHILD_FAILS: that of a file a child had, whose last writes failed;
 * CLOSE_ANY: the program may close what is not open */
static int64_t sys_close(int64_t file) {
    if (!is_open(file)) {
        if (!getenv("CLOSE_ANY")) wrong("a close of what is not open");
        return -EBADF;
    }
    g_open[file].used = 0;
    if (g_open[file].pipe) {
        Pipe *p = g_open[file].pipe;
        if (g_open[file].mode == 0) p->ended = --p->readers ? p->ended : 2;
        else p->ended = --p->writers ? p->ended : 1;
        return 0;
    }
    if (g_open[file].fd < 0 && g_open[file].net) return 0; /* a host that is none */
    int r = g_open[file].dir ? closedir(g_open[file].dir) : close(g_open[file].fd);
    if (g_open[file].given && !g_open[file].end && getenv("CHILD_FAILS")) return -setting("CHILD_FAILS", EIO);
    return getenv("CLOSE_FAILS") ? -setting("CLOSE_FAILS", EIO) : told(r);
}

static int64_t sys_about(int64_t name, int64_t n, int64_t *out) {
    struct stat s;
    char *t = text(name, n);
    int r = stat(certs(t), &s);
    free(t);
    if (r < 0) return error_of_host();
    out[0] = S_ISREG(s.st_mode) ? 1 : S_ISDIR(s.st_mode) ? 2 : 3;
    out[1] = s.st_size;
#ifdef __APPLE__
    out[2] = (int64_t)s.st_mtimespec.tv_sec * 1000000000 + s.st_mtimespec.tv_nsec;
#else
    out[2] = (int64_t)s.st_mtim.tv_sec * 1000000000 + s.st_mtim.tv_nsec;
#endif
    return 0;
}

/* MKDIR_FAILS: the errno of the mkdir MKDIR_FAILS_AT */
static int64_t sys_mkdir(int64_t name, int64_t n) {
    static long made;
    if (++made == setting("MKDIR_FAILS_AT", 0)) return -setting("MKDIR_FAILS", EIO);
    char *t = text(name, n);
    int64_t r = told(mkdir(t, 0755));
    free(t);
    return r;
}

static int64_t sys_rename(int64_t name, int64_t n, int64_t to, int64_t m) {
    char *a = text(name, n), *b = text(to, m);
    int64_t r = told(rename(a, b));
    free(a), free(b);
    return r;
}

/* a file open for reading, or this program's own input, back by n bytes
 * at most what was read */
static int64_t sys_back(int64_t file, int64_t n) {
    if (file != OWN && (fd_of(file) < 0 || g_open[file].mode != 0)) return -EBADF;
    if (file != OWN && g_open[file].end) return -29;
    if (n < 0 || (file != OWN && n > g_open[file].taken)) return -EINVAL;
    if (lseek(fd_of(file), -n, SEEK_CUR) < 0) return -29;
    if (file != OWN) g_open[file].taken -= n;
    return 0;
}

/* a child's file: open, in the direction it is for */
static int childs(int64_t file, int own, int writes) {
    if (file == OWN) return own;
    if (fd_of(file) < 0 || g_open[file].dir || (g_open[file].mode != 0) != writes) _exit(94);
    return g_open[file].fd;
}

/* a program that shows its texts: its status is the second, `none` is no
 * program and `odd` an error without a text; `copy` shows its input after
 * them, as many bytes as its status, and `!` with its errors. `slow` still
 * runs the first two times it is asked; `lost` is a child the system does not
 * know. A status is given once. With CHILDREN=real, a child is one of the
 * host's programs. */
#define CHILDREN 256
static int64_t g_status[CHILDREN];
static int g_children, g_running[CHILDREN];
static pid_t g_pid[CHILDREN]; /* the host's, 0 for a program of ours */

static int64_t sys_ended(int64_t child, int waits) {
    if (child < 40 || child >= 40 + g_children) return -ECHILD;
    if (g_pid[child - 40]) {
        int status;
        pid_t r = waitpid(g_pid[child - 40], &status, waits ? 0 : WNOHANG);
        return r < 0 ? error_of_host() : r == 0 ? OWN : WIFEXITED(status) ? WEXITSTATUS(status) : 256;
    }
    if (!waits && g_running[child - 40]-- > 0) return OWN;
    int64_t status = g_status[child - 40];
    g_status[child - 40] = -ECHILD;
    return status;
}

/* one of the host's programs, on these descriptors and no other */
static int64_t start_real(const char *texts, int64_t n, const int *fds) {
    extern char **environ;
    char *argv[64];
    int count = 0;
    for (int64_t at = 0; at < n && count < 63; at += (int64_t)strlen(texts + at) + 1) argv[count++] = (char *)texts + at;
    argv[count] = NULL;
    posix_spawn_file_actions_t files;
    posix_spawn_file_actions_init(&files);
    for (int i = 0; i < 3; i++)
        if (fds[i] != i) posix_spawn_file_actions_adddup2(&files, fds[i], i);
    posix_spawnattr_t attr;
    posix_spawnattr_init(&attr);
    sigset_t sigs;
    sigemptyset(&sigs);
    sigaddset(&sigs, SIGPIPE);
    posix_spawnattr_setsigdefault(&attr, &sigs);
    posix_spawnattr_setflags(&attr, POSIX_SPAWN_SETSIGDEF);
    int e = posix_spawnp(&g_pid[g_children], argv[0], &files, &attr, argv, environ);
    posix_spawn_file_actions_destroy(&files);
    posix_spawnattr_destroy(&attr);
    if (e) {
        g_pid[g_children] = 0;
        return -e;
    }
    return 40 + g_children++;
}

static int64_t sys_start(const char *texts, int64_t n, int64_t input, int64_t output, int64_t errors) {
    int in = childs(input, 0, 0), out = childs(output, 1, 1), err = childs(errors, 2, 1);
    if (g_children == CHILDREN) return -EAGAIN;
    if (n < 1 || n > 4096) return -E2BIG;
    int64_t files[] = {input, output, errors};
    for (int i = 0; i < 3; i++)
        if (files[i] != OWN) g_open[files[i]].given = 1;
    if (getenv("CHILDREN")) return start_real(texts, n, (int[]){in, out, err});
    if (strcmp(texts, "none") == 0) return -ENOENT;
    if (strcmp(texts, "odd") == 0) return -777;
    int64_t second = (int64_t)strlen(texts) + 1;
    g_status[g_children] = strcmp(texts, "lost") == 0 ? -ECHILD : second < n ? atol(texts + second) : 0;
    g_running[g_children] = strcmp(texts, "slow") == 0 ? 2 : 0;
    for (int64_t i = 0; i < n; i++) put(out, texts[i] ? texts + i : "|", 1);
    put(out, "\n", 1);
    if (strcmp(texts, "copy") == 0) {
        char c;
        for (int64_t i = 0; i < g_status[g_children] && read(in, &c, 1) == 1; i++) put(out, &c, 1);
        put(err, "!", 1);
    }
    return 40 + g_children++;
}

/* The stacks: STACKS, how many the system has room for (error 12 past
 * them). Each is over a page that is not mapped, and full of bytes that are
 * not zero. The trace shows how many there are. */
static void *g_stacks[1024];
static size_t g_sizes[1024];
static int g_nstacks;

static int64_t sys_stack(int64_t bytes) {
    if (bytes != 2 << 20 && bytes != 8 << 20) _exit(92);
    if (g_nstacks >= setting("STACKS", 1024)) return -12;
    size_t page = (size_t)sysconf(_SC_PAGESIZE);
    char *p = mmap(NULL, (size_t)bytes + page, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (p == MAP_FAILED || mprotect(p, page, PROT_NONE)) _exit(91);
    size_t top = bytes > 1 << 21 ? 1 << 18 : (size_t)bytes; /* of a large one, what is used */
    memset(p + page + bytes - top, 0xa5, top);
    g_sizes[g_nstacks] = (size_t)bytes;
    g_stacks[g_nstacks++] = p + page;
    return (int64_t)(intptr_t)(p + page);
}

static int64_t sys_unstack(int64_t address) {
    int at = 0;
    while (at < g_nstacks && (int64_t)(intptr_t)g_stacks[at] != address) at++;
    if (at == g_nstacks) _exit(90);
    size_t page = (size_t)sysconf(_SC_PAGESIZE), bytes = g_sizes[at];
    g_stacks[at] = g_stacks[--g_nstacks];
    g_sizes[at] = g_sizes[g_nstacks];
    return told(munmap((char *)(intptr_t)address - page, bytes + page));
}

/* The clock: 1.5 s after the last look; or, with CLOCK=still, moved by
 * `ready` alone, to the time it waits until, so that a program sleeps in no
 * time; or, with CLOCK=real, the host's. */
static int64_t g_now = 5000000000;
static int64_t sys_clock(void) {
    const char *how = getenv("CLOCK");
    if (!how) return g_now += 1500000000;
    if (strcmp(how, "still") == 0) return g_now;
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (int64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

/* The date: DATE, or the host's */
static int64_t sys_date(void) {
    const char *set = getenv("DATE");
    if (set) return atoll(set);
    struct timespec t;
    clock_gettime(CLOCK_REALTIME, &t);
    return (int64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

/* Random bytes that a test can know: 0, 1, 2... over the whole run.
 * RANDOM_FAILS: the errno of the call RANDOM_FAILS_AT, which writes some */
static int64_t sys_random(uint8_t *to, int64_t n) {
    static long calls;
    static uint8_t next;
    if (n < 1 || n > 256) wrong("random: how many bytes");
    if (++calls == setting("RANDOM_FAILS_AT", 0)) return to[0] = 99, -setting("RANDOM_FAILS", EIO);
    while (n-- > 0) *to++ = next++;
    return 0;
}

/* Is it there? A child runs for as many looks as g_running says. */
static int is_there(const int64_t *thing, int *outside) {
    int64_t kind = thing[0], which = thing[1];
    if (kind == 2) {
        if (which < 40 || which >= 40 + g_children) return 1;
        *outside = 1; /* it ends by itself */
        if (g_pid[which - 40]) {
            siginfo_t info = {0};
            return waitid(P_PID, (id_t)g_pid[which - 40], &info, WEXITED | WNOHANG | WNOWAIT) < 0 || info.si_pid != 0;
        }
        return g_running[which - 40]-- <= 0;
    }
    if (is_open(which) && g_open[which].pipe) {
        Pipe *p = g_open[which].pipe;
        return kind == 0 ? p->used > 0 || p->ended : p->used < p->room || p->ended == 2;
    }
    if (is_open(which) && !is_over(which)) return *outside = 1, 0;
    struct pollfd f = {fd_of(which), kind == 0 ? POLLIN : POLLOUT, 0};
    if (f.fd < 0) return 1;
    *outside = 1;
    return poll(&f, 1, 0) != 0;
}

/* READY_FAILS: the errno of the call READY_FAILS_AT */
static int64_t sys_ready(int64_t *things, int64_t n, int64_t until) {
    static long calls;
    if (n < 0 || n > 128) wrong("ready: how many things");
    if (until < -1) wrong("ready: until when");
    if (n == 0 && until == -1) wrong("ready: for nothing, for ever");
    if (n > 0 && !things) wrong("ready: no things");
    if (++calls == setting("READY_FAILS_AT", 0)) return -setting("READY_FAILS", EINTR);
    int still = getenv("CLOCK") && strcmp(getenv("CLOCK"), "still") == 0;
    for (int look = 0;; look++) {
        int64_t there = 0;
        int outside = 0;
        for (int64_t i = 0; i < n; i++) {
            if (things[3 * i] < 0 || things[3 * i] > 2) wrong("ready: a thing of no kind");
            there += things[3 * i + 2] = is_there(things + 3 * i, &outside);
        }
        if (there) return there;
        if (until >= 0 && sys_clock() >= until) return 0;
        if (until < 0 && !outside) wrong("ready: for what nobody else can do");
        if (until >= 0 && still && (!outside || look == 20)) {
            g_now = until;
            return 0;
        }
        usleep(500);
    }
}

static int64_t answer(int64_t call, int64_t a, int64_t b, int64_t c, int64_t d, int64_t e) {
    char *t;
    int64_t r;
    switch (call) {
    case ARGS: return sys_args((char *)(intptr_t)a, b);
    case READ: return sys_read(a, (char *)(intptr_t)b, c);
    case OPEN: return sys_open(a, b, c);
    case WRITE: return sys_write(a, (const char *)(intptr_t)b, c);
    case CLOSE: return sys_close(a);
    case ABOUT: return sys_about(a, b, (int64_t *)(intptr_t)c);
    case MKDIR: return sys_mkdir(a, b);
    case REMOVE: t = text(a, b), r = told(remove(t)), free(t); return r;
    case RENAME: return sys_rename(a, b, c, d);
    case CLOCK: return sys_clock();
    case START: return sys_start((const char *)(intptr_t)a, b, c, d, e);
    case WAIT: return sys_ended(a, 1);
    case POLL: return sys_ended(a, 0);
    case BACK: return sys_back(a, b);
    case STACK: return sys_stack(a);
    case UNSTACK: return sys_unstack(a);
    case READY: return sys_ready((int64_t *)(intptr_t)a, b, c);
    case PIPE: return sys_pipe((int64_t *)(intptr_t)a);
    case CONNECT: return sys_connect(a, b, c);
    case LISTEN: return sys_listen(a, b, c);
    case ACCEPT: return sys_accept(a);
    case ADDRESSES: return sys_addresses(a, (int64_t *)(intptr_t)b);
    case DATE: return sys_date();
    case RANDOM: return sys_random((uint8_t *)(intptr_t)a, b);
    default: _exit(93);
    }
}

/* TRACE: each call and its answer, with the errors */
int64_t system_call(int64_t call, int64_t a, int64_t b, int64_t c, int64_t d, int64_t e) {
    int64_t r = answer(call, a, b, c, d, e);
    if (getenv("TRACE")) dprintf(2, "%s %lld\n", NAMES[call], (long long)(r < 0 || (call != STACK && call != UNSTACK) ? r : g_nstacks));
    return r;
}

int64_t pat_start(void);

/* (a program that comes to the end of its `main` has closed its files) */
int main(int argc, char **argv) {
    g_argc = argc;
    g_argv = argv;
    signal(SIGPIPE, SIG_IGN);
    int64_t code = pat_start();
    for (int i = 0; i < FILES; i++)
        if (g_open[i].used) wrong("a number that nobody closed");
    pat_exit_now(code);
}
