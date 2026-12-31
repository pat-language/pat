/* The stream of a `File` over what the system knows by a number, a file or an
 * end of a pipe (the sections `files` and `pipes`). One that is written has a
 * page of memory: it is sent when it is full, when the stream is closed,
 * before the program's next operation on files, before it starts a program,
 * and at its end. */
#include "../internal.h"
#include "streams.h"

int64_t pat_sys_write(int64_t file, const char *bytes, int64_t n);
int64_t pat_sys_read(int64_t file, uint8_t *to, int64_t n);
int64_t pat_sys_close(int64_t file);

#define E_IO 5 /* Linux's number */

/* the number of a stream that has been closed */
#define NO_FILE (-1)

static Stream *g_files; /* the streams open for writing */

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
    s->number = NO_FILE;
    while (s->busy.waiters.head) { /* tasks that were to write it find it closed */
        let_go(s);
        hold(s);
    }
    int64_t e = pat_sys_close(number);
    free(s);
    return kept ? kept : e < 0 ? e : 0;
}

Stream *pat_stream_new(int writes) {
    pat_stream_source = pat_sys_read;
    pat_files_send = send_all;
    pat_files_close = close_file;
    pat_files_finish = finish_file;
    pat_at_end = send_at_end;
    Stream *s = calloc(1, sizeof *s);
    if (s && writes && !(s->page = malloc(PAGE))) {
        free(s);
        return NULL;
    }
    return s;
}

void pat_stream_free(Stream *s) {
    free(s->page);
    free(s);
}

void pat_stream_has(Stream *s, int64_t number) {
    s->number = number;
    if (s->page) {
        s->next = g_files;
        g_files = s;
    }
}

/* a File's write: 0, or the errno */
int64_t pat_stream_write(void *f, const uint8_t *p, int64_t n) {
    Stream *s = f;
    if (!s->page) return E_BAD_FILE;
    int64_t e = 0;
    hold(s);
    if (s->number == NO_FILE) e = E_BAD_FILE; /* closed meanwhile */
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
