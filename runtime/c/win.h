/* pat runtime on Windows: the POSIX functions platform.c calls, over
 * Windows's own (win.c), so that platform.c reads the same on every system.
 *
 * Names are UTF-8 text. Files are read and written as bytes. `errno` here
 * is a word of this layer's, and an error's number is Windows's
 * (GetLastError), as in the interpreter: "The system cannot find the file
 * specified. (os error 2)". The few errors platform.c tests by name have
 * Windows's number for them. */
#ifndef PAT_RUNTIME_WIN_H
#define PAT_RUNTIME_WIN_H

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <stdarg.h>
#include <errno.h>
#include <fcntl.h>
#include <io.h>
#include <direct.h>
#include <process.h>
#include <sys/types.h>
#include <sys/stat.h>
#include <time.h>
#include <pthread.h>
#include <zlib.h>

/* ----- errors ----- */
int *pat_win_errno(void);
#undef errno
#define errno (*pat_win_errno())
#undef ENOENT
#undef EBADF
#undef EIO
#undef EINVAL
#undef EEXIST
#undef EINTR
#undef EAGAIN
#undef EISDIR
#define ENOENT 2       /* ERROR_FILE_NOT_FOUND */
#define EISDIR 5       /* ERROR_ACCESS_DENIED: what opening a directory gives */
#define EBADF 6        /* ERROR_INVALID_HANDLE */
#define EIO 31         /* ERROR_GEN_FAILURE */
#define EINVAL 87      /* ERROR_INVALID_PARAMETER */
#define EEXIST 183     /* ERROR_ALREADY_EXISTS */
#define EAGAIN 10035   /* WSAEWOULDBLOCK: a pipe's too, which has no other */
/* what Windows has no place for, and never gives */
#define EINTR 4097
/* a file's permission bits, which Windows has not: pat_fs_error's text */
#define PAT_E_MODE 4099

const char *pat_win_strerror(int e);
#define strerror pat_win_strerror

/* ----- descriptors and files ----- */
/* a socket's descriptor is its handle's number from here up (win_own.h) */
#define PAT_WIN_SOCKET 0x40000000
#undef S_ISREG
#undef S_ISDIR
#define S_ISREG(m) ((m) == 1)
#define S_ISDIR(m) ((m) == 2)
#define S_ISLNK(m) ((m) == 4)
#undef S_ISBLK
#define S_ISBLK(m) 0
#define O_CLOEXEC 0 /* no handle of a file goes to a child */
#undef stat
#undef fstat
#undef lseek
#undef off_t
#define stat pat_win_stat
#define off_t int64_t
struct stat { /* st_mode: the kind alone, S_ISREG's number */
    uint32_t st_mode;
    int64_t st_size;
    struct timespec st_mtim;
};
int pat_win_open(const char *path, int flags);
int pat_win_close(int fd);
int64_t pat_win_read(int fd, void *to, size_t n);
int64_t pat_win_write(int fd, const void *from, size_t n);
int64_t pat_win_pread(int fd, void *to, size_t n, int64_t at);
int64_t pat_win_seek(int fd, int64_t by, int from);
int pat_win_fstat(int fd, struct stat *st);
int stat(const char *path, struct stat *st);
int pat_win_lstat(const char *path, struct stat *st);
int pat_win_exists(const char *path);
char *pat_win_getcwd(void);
int pat_win_mkdir(const char *path);
/* with the missing directories above it: 0, or the errno */
int pat_win_mkdirs(const char *path);
int pat_win_remove(const char *path);
int pat_win_rename(const char *from, const char *to);
char *pat_win_realpath(const char *path);
int64_t pat_win_readlink(const char *path, char *to, size_t room);
#define open(path, flags, ...) pat_win_open(path, flags)
#define close pat_win_close
#define read pat_win_read
#define pread pat_win_pread
#define lseek pat_win_seek
#define fstat pat_win_fstat
#define lstat pat_win_lstat
#define access(path, what) (pat_win_exists(path) ? 0 : -1)
#define F_OK 0
#define getcwd(to, room) pat_win_getcwd()
#define mkdir(path, mode) pat_win_mkdir(path)
#define remove pat_win_remove
#define rename pat_win_rename
#define realpath(path, to) pat_win_realpath(path)
#define readlink pat_win_readlink

/* a directory read an entry at a time */
struct dirent {
    char d_name[1024];
};
typedef struct PatDir DIR;
#define opendir pat_win_opendir
#define readdir pat_win_readdir
#define closedir pat_win_closedir
DIR *opendir(const char *path);
struct dirent *readdir(DIR *d);
int closedir(DIR *d);

/* a file mapped to be read, whole */
#define PROT_READ 1
#define MAP_PRIVATE 2
#define MAP_FAILED ((void *)-1)
void *pat_win_map(int fd);
void pat_win_unmap(void *at);
#define mmap(at, n, prot, flags, fd, from) pat_win_map(fd)
#define munmap(at, n) pat_win_unmap(at)

/* ----- streams ----- */
void pat_win_drop(FILE *f);
size_t pat_win_fwrite(const void *p, size_t size, size_t n, FILE *f);
int pat_win_fflush(FILE *f);
int pat_win_fclose(FILE *f);
FILE *pat_win_fdopen(int fd, const char *mode);
int pat_win_fprintf(FILE *f, const char *format, ...) __attribute__((format(__MINGW_PRINTF_FORMAT, 2, 3)));
#undef fprintf
#undef fdopen
#undef ftell
#undef fseek
#define fwrite pat_win_fwrite
#define fflush pat_win_fflush
#define fclose pat_win_fclose
#define fdopen pat_win_fdopen
#define fprintf pat_win_fprintf
#define ftell _ftelli64
#define fseek _fseeki64

/* ----- the process ----- */
/* the program's start: standard streams as bytes, UTF-8 on a console */
void pat_win_start(void);
/* a compiled program's arguments, UTF-8 */
char **pat_win_arguments(int *argc);
/* a thread's: its stack keeps room for the report of an overflow */
void pat_win_thread(void);
/* Ctrl-C calls `on`, which says whether it took it; else it ends the
 * program */
void pat_win_on_interrupt(int (*on)(void));
char *pat_win_getenv(const char *name);
#define getenv pat_win_getenv
#define _exit pat_win_exit_now
_Noreturn void pat_win_exit_now(int code);
void pat_win_sleep(double seconds);
long pat_win_processors(void);
#define _SC_NPROCESSORS_ONLN 0
#define sysconf(what) pat_win_processors()
#define nanosleep(t, rest) pat_win_sleep((double)(t)->tv_sec + (double)(t)->tv_nsec * 1e-9)
int64_t pat_win_utc_offset(int64_t t);
/* the process ends when the one that started it has */
void pat_win_end_with_parent(void);
#define pause() pat_win_sleep(3600)

/* ----- sockets and `poll` (win_net.c) ----- */
struct pollfd {
    int fd;
    short events, revents;
};
typedef unsigned long nfds_t;
#define POLLIN 1
#define POLLOUT 4
#define POLLERR 8
#define POLLHUP 16
#define POLLNVAL 32
/* a socket, a pipe, a console or a file */
int pat_win_poll(struct pollfd *fds, nfds_t n, int ms);
#define poll pat_win_poll

int pat_win_accept(int fd, void *address, void *length);
int64_t pat_win_recv(int fd, void *to, int64_t n, int flags);
int64_t pat_win_send(int fd, const void *from, int64_t n, int flags);
int pat_win_getsockname(int fd, void *address, void *length);
/* what is sent goes at once, however small (TCP_NODELAY) */
void pat_win_no_delay(int fd);

#endif /* PAT_RUNTIME_WIN_H */
