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
#define E_NO_MEMORY 12
#define E_EXISTS 17

static Stream *g_files; /* the files open for writing */

/* the next bytes to a file, n of them or fewer: how many, or an error */
static int64_t send_some(int64_t file, const char *p, int64_t n) {
    int64_t done = pat_sys_write(file, p, n < PAGE ? n : PAGE);
    return done ? done : -E_IO; /* it would never end */
}

/* send n bytes, the other tasks running while there is no room: 0, or the
 * errno */
static int64_t send_bytes(int64_t file, const char *p, int64_t n) {
    while (n > 0) {
        if (pat_tasks) pat_tasks->wait_for(GT_WRITE, file);
        int64_t done = send_some(file, p, n);
        if (done < 0) return -done;
        p += done;
        n -= done;
    }
    return 0;
}

/* Send what a file holds: 0, or the errno; what is not sent then is lost.
 * What is sent is counted as it goes: the end of the program sends the rest,
 * wherever a task was. `waits`: for room, else what there is room for. */
static int64_t send_page(Stream *s, int waits) {
    while (s->sent < s->used) {
        if (pat_tasks && waits) pat_tasks->wait_for(GT_WRITE, s->number);
        else if (pat_tasks && !pat_tasks->look(GT_WRITE, s->number)) return 0;
        int64_t done = send_some(s->number, s->page + s->sent, s->used - s->sent);
        if (done < 0) {
            s->used = s->sent = 0;
            return -done;
        }
        s->sent += done;
    }
    s->used = s->sent = 0;
    return 0;
}

/* one task at a time writes a file */
static void hold(Stream *s) {
    if (pat_tasks) pat_tasks->lock(&s->busy);
}
static void let_go(Stream *s) {
    if (pat_tasks) pat_tasks->unlock(&s->busy);
}

/* an errno nobody has asked for: the file's next write or its close says it */
static void keep_error(Stream *s, int64_t e) {
    int64_t *kept = s->word ? s->word : &s->err;
    if (e && !*kept) *kept = e;
}

/* (it waits for nothing while there are tasks: the list of the files stays as
 * it is; a file that a task is writing is that task's) */
static void send_all(void) {
    for (Stream *s = g_files; s; s = s->next)
        if (s->used && !(pat_tasks && s->busy.held)) keep_error(s, send_page(s, 0));
}

/* The end of the program: what every file holds, whoever writes it, the ones
 * that have room first. A file may be closed during a wait: the list is read
 * again after it. */
static void send_at_end(void) {
    for (Stream *full;;) {
        full = NULL;
        for (Stream *s = g_files; s; s = s->next) {
            if (s->used) keep_error(s, send_page(s, 0));
            if (s->used && !full) full = s;
        }
        if (!full) return;
        pat_tasks->wait_for(GT_WRITE, full->number);
    }
}

static int64_t finish_file(Stream *s) {
    hold(s);
    keep_error(s, send_page(s, 1));
    let_go(s);
    return 0;
}

static int64_t close_file(Stream *s) {
    int64_t kept = 0;
    if (s->page) {
        hold(s);
        kept = s->word ? *s->word : s->err;
        int64_t e = send_page(s, 1);
        if (!kept) kept = e;
        Stream **at = &g_files;
        while (*at != s) at = &(*at)->next;
        *at = s->next;
        free(s->page);
    }
    int64_t number = s->number;
    s->number = GIVEN_FILE;
    while (s->busy.waiters.head) { /* tasks that were to write it find it closed */
        let_go(s);
        hold(s);
    }
    int64_t e = number == GIVEN_FILE ? 0 : pat_sys_close(number);
    free(s);
    return kept ? kept : e < 0 ? e : 0;
}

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
    pat_stream_source = pat_sys_read;
    pat_files_send = send_all;
    pat_files_close = close_file;
    pat_files_finish = finish_file;
    pat_at_end = send_at_end;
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
    if (!s->page || s->number == GIVEN_FILE) return E_BAD_FILE;
    int64_t e = 0;
    hold(s);
    if (s->number == GIVEN_FILE) e = E_BAD_FILE; /* closed meanwhile */
    while (n > 0 && !e) {
        if (s->sent) e = send_page(s, 1); /* a page begun goes first */
        else if (!s->used && n >= PAGE) {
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
            if (s->used == PAGE) e = send_page(s, 1);
        }
    }
    let_go(s);
    return e;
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
