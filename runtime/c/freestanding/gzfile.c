/* Under runtime/std/gz.pat, on a system that pat knows by its platform module
 * (sections.txt): the files of zlib's gz functions, over the section `files`.
 *
 * gz.pat calls the C library's stdio and descriptors, which are `pat_gz_*`
 * here, and zlib, whose functions are `z_*` (Z_PREFIX;
 * src/codegen/freestanding.rs): the plain names are the program's. zlib reads
 * every file, plain text too, as it reads a pipe on the other systems: from
 * its first byte on, with no way back. */
#include <zlib.h>
#include <fcntl.h>
#include "../internal.h"
#include "streams.h"

int64_t pat_sys_open(const char *name, int64_t n, int64_t mode);
int64_t pat_sys_read(int64_t file, uint8_t *to, int64_t n);
int64_t pat_sys_write(int64_t file, const char *bytes, int64_t n);
int64_t pat_sys_close(int64_t file);
int64_t pat_fs_fopen(const char *path, int64_t n, const char *mode); /* files.c */

/* errors: Linux's numbers */
#define E_IO 5
#define E_NO_MEMORY 12
#define E_DIRECTORY 21

/* in the place of a file's number: a directory, which opens and gives error 21
 * to each read, as on the other systems */
#define DIRECTORY (-1)

/* A file open here, by a descriptor: zlib keeps it as an int, which the
 * system's number may not be. The last holder that closes it closes the
 * file. */
typedef struct Held {
    int64_t number;
    int fd, holders;
    struct Held *next;
} Held;
static Held *g_held; /* the last opened first, whose descriptor is the highest */

static int64_t g_error; /* the errno of the last call that failed */
int64_t pat_gz_errno(void) { return g_error; }

/* -1, for an error that the system gave */
static int failed(int64_t result) {
    g_error = -result;
    return -1;
}

static Held **held(int fd) {
    Held **at = &g_held;
    while (*at && (*at)->fd != fd) at = &(*at)->next;
    return at;
}

static Held *opened(const char *path, int64_t mode) {
    Held *h = malloc(sizeof *h);
    if (!h) return failed(-E_NO_MEMORY), NULL;
    int64_t number = pat_sys_open(path, (int64_t)strlen(path), mode);
    if (number == -E_DIRECTORY && mode == O_RDONLY) number = DIRECTORY;
    else if (number < 0) {
        free(h);
        return failed(number), NULL;
    }
    *h = (Held){number, g_held ? g_held->fd + 1 : 0, 1, g_held};
    return g_held = h;
}

int pat_gz_file_open(const char *path, int mode) {
    Held *h = opened(path, mode);
    return h ? h->fd : -1;
}

int pat_gz_file_close(int fd) {
    Held **at = held(fd), *h = *at;
    if (!h) return failed(-E_BAD_FILE);
    if (--h->holders) return 0;
    *at = h->next;
    int64_t r = h->number == DIRECTORY ? 0 : pat_sys_close(h->number);
    free(h);
    return r < 0 ? failed(r) : 0;
}

/* the number of a descriptor that `kind` (green.h) is asked of, once it would
 * not wait: the other tasks run meanwhile */
static int64_t ready_number(int fd, int64_t kind) {
    Held *h = *held(fd);
    if (!h) return -E_BAD_FILE;
    int64_t number = h->number;
    if (number == DIRECTORY) return -E_DIRECTORY;
    if (pat_tasks) pat_tasks->wait_for(kind, number);
    return number;
}

int pat_gz_file_read(int fd, void *to, unsigned n) {
    int64_t number = ready_number(fd, GT_READ);
    int64_t r = number < 0 ? number : pat_sys_read(number, to, n < PAGE ? n : PAGE);
    return r < 0 ? failed(r) : (int)(r < n ? r : n);
}

int pat_gz_file_write(int fd, const void *p, unsigned n) {
    int64_t number = ready_number(fd, GT_WRITE);
    int64_t r = number < 0 ? number : pat_sys_write(number, p, n < PAGE ? n : PAGE);
    if (r == 0) r = -E_IO; /* it would never end */
    return r < 0 ? failed(r) : (int)r;
}

/* ----- what gz.pat calls ----- */

/* "rb": what a gzip or a plain file is read by, a `Held`; "wb": the stream of
 * a BGZF file, a `Stream` */
void *pat_gz_fopen(const char *path, const char *mode) {
    if (mode[0] == 'r') return opened(path, O_RDONLY);
    int64_t s = pat_fs_fopen(path, (int64_t)strlen(path), mode);
    return s < 0 ? failed(s), NULL : (void *)(intptr_t)s;
}

int32_t pat_gz_fclose(void *f) {
    for (Held *h = g_held; h; h = h->next)
        if (h == f) return pat_gz_file_close(h->fd);
    int64_t e = pat_stream_close(f);
    return e ? failed(e < 0 ? e : -e) : 0;
}

int64_t pat_gz_stream_number(void *f) { return ((Held *)f)->fd; }

/* no file goes back: gz.pat has zlib read it as a pipe */
int64_t pat_gz_lseek(int32_t fd, int64_t offset, int32_t whence) { return (void)fd, (void)offset, (void)whence, -1; }

int32_t pat_gz_dup(int32_t fd) {
    Held *h = *held(fd);
    if (!h) return failed(-E_BAD_FILE);
    h->holders++;
    return fd;
}

/* a stream has its page (pages.c) */
int32_t pat_gz_setvbuf(void *f, char *buf, int32_t mode, int64_t size) { return (void)f, (void)buf, (void)mode, (void)size, 0; }

/* zlib's reader, or its writer, of a descriptor, which is closed when there is
 * none */
gzFile pat_gz_dopen(int32_t fd, const char *mode) {
    gzFile gz = gzdopen(fd, mode);
    if (!gz) pat_gz_file_close(fd);
    return gz;
}

/* (malloc gives no errno here) */
int32_t pat_gz_write(gzFile gz, const uint8_t *p, uint32_t n) {
    int32_t done = gzwrite(gz, p, n);
    int e = Z_OK;
    if (done != (int32_t)n) gzerror(gz, &e);
    if (e == Z_MEM_ERROR) g_error = E_NO_MEMORY;
    return done;
}

int32_t pat_gz_close(gzFile gz) {
    int32_t r = gzclose(gz);
    if (r == Z_MEM_ERROR) g_error = E_NO_MEMORY;
    return r;
}
