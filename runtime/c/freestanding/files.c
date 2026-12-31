/* The section `files` (sections.txt): what runtime/std/fs.pat asks of the
 * system. */
#include "../internal.h"
#include "streams.h"

int64_t pat_sys_open(const char *name, int64_t n, int64_t mode);
int64_t pat_sys_read(int64_t file, uint8_t *to, int64_t n);
int64_t pat_sys_close(int64_t file);
int64_t pat_sys_about(const char *name, int64_t n, int64_t *out);
int64_t pat_sys_mkdir(const char *name, int64_t n);
int64_t pat_sys_remove(const char *name, int64_t n);
int64_t pat_sys_rename(const char *name, int64_t n, const char *to, int64_t m);

enum { TO_READ, TO_WRITE, TO_ADD, TO_LIST };

/* errors: Linux's numbers */
#define E_IO 5
#define E_NO_MEMORY 12
#define E_EXISTS 17

static char *add(char *to, const char *text, size_t n) { return (char *)memcpy(to, text, n) + n; }

/* The text of an IoError of runtime/std/fs.pat, malloc'd: `what path:
 * reason (os error e)`. */
char *pat_fs_error(const char *what, const char *path, int64_t n, int64_t e) {
    if (e == PAT_E_NUL) return pat_name_nul_text(what, path, n);
    int64_t code = e > 0 ? e : E_IO;
    const char *why = strerror((int)code);
    char *text = malloc(strlen(what) + (size_t)n + strlen(why) + 40);
    if (!text) pat_panic_msg("out of memory");
    char *at = add(add(add(text, what, strlen(what)), " ", 1), path, (size_t)n);
    at = add(add(at, ": ", 2), why, strlen(why));
    char digits[20];
    int k = 20;
    for (int64_t c = code; c; c /= 10) digits[--k] = (char)('0' + c % 10);
    at = add(add(add(at, " (os error ", 11), digits + k, (size_t)(20 - k)), ")", 1);
    *at = 0;
    return text;
}

/* a call's errno, 0 when it went well */
static int64_t errno_of(int64_t result) { return result < 0 ? -result : 0; }

/* the stream's address, or an error; the mode is "r", "w" or "a" */
int64_t pat_fs_fopen(const char *path, int64_t n, const char *mode) {
    if (pat_name_has_nul(path, n)) return -PAT_E_NUL;
    int64_t how = mode[0] == 'r' ? TO_READ : mode[0] == 'w' ? TO_WRITE : TO_ADD;
    Stream *s = pat_stream_new(how != TO_READ);
    if (!s) return -E_NO_MEMORY;
    int64_t number = pat_sys_open(path, n, how);
    if (number < 0) {
        pat_stream_free(s);
        return number;
    }
    pat_stream_has(s, number);
    return (int64_t)(intptr_t)s;
}

/* out: the kind (1 a file, 2 a directory, 3 anything else), the size, the
 * time in nanoseconds. 0, or the errno. */
int64_t pat_fs_stat(const char *path, int64_t n, int64_t *out) {
    return pat_name_has_nul(path, n) ? PAT_E_NUL : errno_of(pat_sys_about(path, n, out));
}

int64_t pat_fs_exists(const char *path, int64_t n) {
    int64_t out[3];
    return pat_fs_stat(path, n, out) == 0;
}

/* with parents, the missing directories above it too, and a directory
 * that exists is success. 0, or the errno. */
int64_t pat_fs_mkdir(const char *path, int64_t n, int64_t parents) {
    if (pat_name_has_nul(path, n)) return PAT_E_NUL;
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
    return pat_name_has_nul(path, n) ? PAT_E_NUL : errno_of(pat_sys_remove(path, n));
}

int64_t pat_fs_rename(const char *src, int64_t n, const char *dst, int64_t m) {
    return pat_name_has_nul(src, n) || pat_name_has_nul(dst, m) ? PAT_E_NUL : errno_of(pat_sys_rename(src, n, dst, m));
}

/* a directory's names but `.` and `..`, each ended by a zero, in a malloc'd
 * block whose address goes to out[0]: their bytes, or an error */
int64_t pat_fs_list(const char *path, int64_t n, int64_t *out) {
    if (pat_name_has_nul(path, n)) return -PAT_E_NUL;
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
