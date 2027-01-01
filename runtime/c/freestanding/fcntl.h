/* Included by zlib's gzguts.h (runtime/vendor/zlib): what its functions on
 * gzip files open, read, write and close by, for a target without a C
 * library (gzfile.c). */
#pragma once
#include <stddef.h>

int pat_gz_file_open(const char *path, int mode);
int pat_gz_file_read(int fd, void *to, unsigned n);
int pat_gz_file_write(int fd, const void *p, unsigned n);
int pat_gz_file_close(int fd);

/* the platform module's modes of `open`; a file written is a new one */
#define O_RDONLY 0
#define O_WRONLY 1
#define O_CREAT 0
#define O_TRUNC 0
#define O_APPEND 0

#define open(path, flags, permissions) pat_gz_file_open(path, flags)
#define read(fd, to, n) pat_gz_file_read(fd, to, n)
#define write(fd, p, n) pat_gz_file_write(fd, p, n)
#define close(fd) pat_gz_file_close(fd)
#define lseek(fd, offset, whence) (-1) /* no file goes back */

/* the texts of zlib's errors, which nothing shows, and gzprintf's, which
 * nothing calls */
#define NO_STRERROR
#define snprintf(to, n, ...) ((void)(n), *(to) = 0)
#define vsnprintf(to, n, ...) ((void)(n), *(to) = 0)
