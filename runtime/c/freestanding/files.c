/* The section `files` (sections.txt): what runtime/std/fs.pat asks of the
 * system. A file that is written has a page of memory: it is sent when it
 * is full, when the file is closed, before the program's next operation on
 * files, before it starts a program, and at its end. */
#include "../internal.h"
#include "streams.h"

int64_t pat_sys_open(const char *name, int64_t n, int64_t mode);
int64_t pat_sys_write(int64_t file, const char *bytes, int64_t n);
int64_t pat_sys_read(int64_t file, uint8_t *to, int64_t n);
int64_t pat_sys_close(int64_t file);
int64_t pat_sys_about(const char *name, int64_t n, int64_t *out);
int64_t pat_sys_mkdir(const char *name, int64_t n);
int64_t pat_sys_remove(const char *name, int64_t n);
int64_t pat_sys_rename(const char *name, int64_t n, const char *to, int64_t m);

enum { TO_READ, TO_WRITE, TO_ADD, TO_LIST };

/* errors: Linux's numbers */
#define E_IO 5
#define E_BAD_FILE 9
#define E_NO_MEMORY 12
#define E_EXISTS 17
/* a name that holds a NUL (pat_fs_error has its text) */
#define E_NUL 4096

static Stream *g_files; /* the files open for writing */

/* send n bytes: 0, or the errno */
static int64_t send_bytes(int64_t file, const char *p, int64_t n) {
    while (n > 0) {
        int64_t done = pat_sys_write(file, p, n < PAGE ? n : PAGE);
        if (done < 0) return -done;
        if (done == 0) return E_IO; /* it would never end */
        p += done;
        n -= done;
    }
    return 0;
}

/* send what a file holds: 0, or the errno; what is not sent is lost */
static int64_t send_page(Stream *s) {
    int64_t n = s->used;
    s->used = 0;
    return send_bytes(s->number, s->page, n);
}

static void send_all(void) {
    for (Stream *s = g_files; s; s = s->next) {
        if (!s->used) continue;
        int64_t e = send_page(s);
        int64_t *kept = s->word ? s->word : &s->err;
        if (e && !*kept) *kept = e;
    }
}

static int64_t close_file(Stream *s) {
    int64_t kept = 0;
    if (s->page) {
        kept = s->word ? *s->word : s->err;
        int64_t e = send_page(s);
        if (!kept) kept = e;
        Stream **at = &g_files;
        while (*at != s) at = &(*at)->next;
        *at = s->next;
        free(s->page);
    }
    int64_t e = pat_sys_close(s->number);
    free(s);
    return kept ? kept : e < 0 ? e : 0;
}

static char *add(char *to, const char *text, size_t n) { return (char *)memcpy(to, text, n) + n; }

/* The text of an IoError of runtime/std/fs.pat, malloc'd: `what path:
 * reason (os error e)`. An exception's text ends at a NUL: the one of a
 * name is written \0. */
char *pat_fs_error(const char *what, const char *path, int64_t n, int64_t e) {
    int64_t code = e > 0 ? e : E_IO;
    const char *why = code == E_NUL ? "file name contained an unexpected NUL byte" : strerror((int)code);
    char *text = malloc(strlen(what) + 2 * (size_t)n + strlen(why) + 40);
    if (!text) pat_panic_msg("out of memory");
    char *at = add(add(text, what, strlen(what)), " ", 1);
    for (int64_t i = 0; i < n; i++) at = path[i] ? add(at, path + i, 1) : add(at, "\\0", 2);
    at = add(add(at, ": ", 2), why, strlen(why));
    if (code != E_NUL) {
        char digits[20];
        int k = 20;
        for (int64_t c = code; c; c /= 10) digits[--k] = (char)('0' + c % 10);
        at = add(add(add(at, " (os error ", 11), digits + k, (size_t)(20 - k)), ")", 1);
    }
    *at = 0;
    return text;
}

static int has_nul(const char *name, int64_t n) { return (int64_t)strlen(name) != n; }

/* a call's errno, 0 when it went well */
static int64_t errno_of(int64_t result) { return result < 0 ? -result : 0; }

/* the stream's address, or an error; the mode is "r", "w" or "a" */
int64_t pat_fs_fopen(const char *path, int64_t n, const char *mode) {
    if (has_nul(path, n)) return -E_NUL;
    pat_stream_source = pat_sys_read;
    pat_files_send = send_all;
    pat_files_close = close_file;
    pat_at_end = send_all;
    Stream *s = calloc(1, sizeof *s);
    if (!s) return -E_NO_MEMORY;
    int64_t how = mode[0] == 'r' ? TO_READ : mode[0] == 'w' ? TO_WRITE : TO_ADD;
    if (how != TO_READ && !(s->page = malloc(PAGE))) {
        free(s);
        return -E_NO_MEMORY;
    }
    s->number = pat_sys_open(path, n, how);
    if (s->number < 0) {
        int64_t e = s->number;
        free(s->page);
        free(s);
        return e;
    }
    if (s->page) {
        s->next = g_files;
        g_files = s;
    }
    return (int64_t)(intptr_t)s;
}

/* a File's write: 0, or the errno */
int64_t pat_stream_write(void *f, const uint8_t *p, int64_t n) {
    Stream *s = f;
    if (!s->page) return E_BAD_FILE;
    while (n > 0) {
        int64_t e = 0;
        if (!s->used && n >= PAGE) {
            int64_t pages = n - n % PAGE;
            e = send_bytes(s->number, (const char *)p, pages);
            p += pages;
            n -= pages;
        } else {
            int64_t k = PAGE - s->used < n ? PAGE - s->used : n;
            memcpy(s->page + s->used, p, (size_t)k);
            s->used += k;
            p += k;
            n -= k;
            if (s->used == PAGE) e = send_page(s);
        }
        if (e) return e;
    }
    return 0;
}

/* out: the kind (1 a file, 2 a directory, 3 anything else), the size, the
 * time in nanoseconds. 0, or the errno. */
int64_t pat_fs_stat(const char *path, int64_t n, int64_t *out) {
    return has_nul(path, n) ? E_NUL : errno_of(pat_sys_about(path, n, out));
}

int64_t pat_fs_exists(const char *path, int64_t n) {
    int64_t out[3];
    return pat_fs_stat(path, n, out) == 0;
}

/* with parents, the missing directories above it too, and a directory
 * that exists is success. 0, or the errno. */
int64_t pat_fs_mkdir(const char *path, int64_t n, int64_t parents) {
    if (has_nul(path, n)) return E_NUL;
    if (!parents) return errno_of(pat_sys_mkdir(path, n));
    while (n > 1 && path[n - 1] == '/') n--;
    for (int64_t i = 1; i <= n; i++) {
        if (i < n && (path[i] != '/' || path[i - 1] == '/')) continue;
        int64_t e = errno_of(pat_sys_mkdir(path, i));
        if (e && e != E_EXISTS) return e;
    }
    int64_t out[3], e = errno_of(pat_sys_about(path, n, out));
    return e ? e : out[0] == 2 ? 0 : E_EXISTS;
}

int64_t pat_fs_remove(const char *path, int64_t n) {
    return has_nul(path, n) ? E_NUL : errno_of(pat_sys_remove(path, n));
}

int64_t pat_fs_rename(const char *src, int64_t n, const char *dst, int64_t m) {
    return has_nul(src, n) || has_nul(dst, m) ? E_NUL : errno_of(pat_sys_rename(src, n, dst, m));
}

/* a directory's names but `.` and `..`, each ended by a zero, in a malloc'd
 * block whose address goes to out[0]: their bytes, or an error */
int64_t pat_fs_list(const char *path, int64_t n, int64_t *out) {
    if (has_nul(path, n)) return -E_NUL;
    int64_t dir = pat_sys_open(path, n, TO_LIST);
    if (dir < 0) return dir;
    int64_t room = PAGE, all = 0, got = 0;
    char *names = malloc(PAGE);
    if (!names) got = -E_NO_MEMORY;
    while (names) {
        if (room - all < PAGE) {
            char *more = realloc(names, (size_t)room * 2);
            if (!more) {
                got = -E_NO_MEMORY;
                break;
            }
            names = more;
            room *= 2;
        }
        got = pat_sys_read(dir, (uint8_t *)names + all, PAGE);
        if (got <= 0) break;
        int64_t end = all + (got < PAGE ? got : PAGE);
        for (int64_t at = all; at < end;) {
            char *name = names + at;
            int64_t k = 0;
            while (at + k < end && name[k]) k++;
            at += k + 1;
            if (!k || at > end || (name[0] == '.' && (k == 1 || (k == 2 && name[1] == '.')))) continue;
            memmove(names + all, name, (size_t)k + 1);
            all += k + 1;
        }
    }
    int64_t e = pat_sys_close(dir);
    if (got == 0 && e < 0) got = e;
    if (got < 0) {
        free(names);
        return got;
    }
    out[0] = (int64_t)(intptr_t)names;
    return all;
}
