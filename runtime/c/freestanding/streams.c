/* What several sections (sections.txt) stand on: the streams under a `File`
 * of runtime/std/fs.pat, and the text of an error's number. Standard output
 * has no buffer: a flush has nothing to do. */
#include "../internal.h"
#include "streams.h"

int64_t (*pat_stream_source)(int64_t file, uint8_t *to, int64_t n);
void (*pat_files_send)(void);
int64_t (*pat_files_close)(Stream *s);
int64_t (*pat_files_finish)(Stream *s);

/* send what every open file holds; a failure waits for the file's next
 * write, or its close, and so does, while there are other tasks, what a file
 * has no room for: a task that reads it at the other end may be the one that
 * is here */
void pat_files_settle(void) {
    if (pat_files_send) pat_files_send();
}

static Stream g_standard[3] = {{.number = OWN_STREAM}, {.number = OWN_STREAM}, {.number = OWN_STREAM}};

void *pat_stdio(int64_t which) { return &g_standard[which == 0 || which == 2 ? which : 1]; }

int64_t pat_stream_number(void *f) { return ((Stream *)f)->number; }
int64_t pat_stream_room(void) { return PAGE; }

/* Whether a child can read a stream's file, or write it: 0, or -3 when it is
 * open the other way. Of the program's own streams, a File stands on standard
 * input alone. */
int64_t pat_stream_can(void *f, int64_t writes) {
    Stream *s = f;
    if ((s->page != NULL) != (writes != 0)) return -3;
    if (s->page && pat_files_finish) pat_files_finish(s); /* the child's writes come after */
    return 0;
}

/* all that a stream holds is sent, however long it waits for room; an error
 * is in the File's error word */
void pat_stream_flush(void *f) {
    if (pat_files_finish) pat_files_finish(f);
}

/* One task at a time reads standard input: the others wait for it to let the
 * reader go, and those that do not read it run meanwhile. */
static GtMutex g_reading;
void pat_stdin_lock(void) {
    if (pat_tasks) pat_tasks->lock(&g_reading);
}
void pat_stdin_unlock(void) {
    if (pat_tasks) pat_tasks->unlock(&g_reading);
}

/* what a File reads next: how many bytes, 0 at the end, or an error */
int64_t pat_stream_read(int64_t file, uint8_t *to, int64_t n) {
    if (n > PAGE) n = PAGE;
    if (pat_tasks) pat_tasks->wait_for(GT_READ, file);
    int64_t got = pat_stream_source ? pat_stream_source(file, to, n) : 0;
    return got > n ? n : got;
}

/* 0, the errno of a write that failed, or that of the close itself,
 * negated; a standard stream stays open */
int64_t pat_stream_close(void *f) {
    Stream *s = f;
    return s->number == OWN_STREAM || !pat_files_close ? 0 : pat_files_close(s);
}

int32_t pat_fclose(void *f) { return pat_stream_close(f) == 0 ? 0 : -1; }

void pat_stream_watch(void *f, int64_t *word) { ((Stream *)f)->word = word; }

__attribute__((weak)) int fflush(void *f) { (void)f; return 0; }

/* `flush()`: the program's own fflush where it has one */
void pat_console_flush(void) { fflush(pat_stdio(1)); }

/* Linux's numbers, with the C library's words */
__attribute__((weak)) char *strerror(int e) {
    static const struct { int e; const char *text; } texts[] = {
        {1, "Operation not permitted"},
        {2, "No such file or directory"},
        {3, "No such process"},
        {4, "Interrupted system call"},
        {5, "Input/output error"},
        {7, "Argument list too long"},
        {8, "Exec format error"},
        {9, "Bad file descriptor"},
        {10, "No child processes"},
        {11, "Resource temporarily unavailable"},
        {12, "Cannot allocate memory"},
        {13, "Permission denied"},
        {14, "Bad address"},
        {16, "Device or resource busy"},
        {17, "File exists"},
        {18, "Invalid cross-device link"},
        {19, "No such device"},
        {20, "Not a directory"},
        {21, "Is a directory"},
        {22, "Invalid argument"},
        {23, "Too many open files in system"},
        {24, "Too many open files"},
        {26, "Text file busy"},
        {27, "File too large"},
        {28, "No space left on device"},
        {29, "Illegal seek"},
        {30, "Read-only file system"},
        {32, "Broken pipe"},
        {36, "File name too long"},
        {38, "Function not implemented"},
        {39, "Directory not empty"},
        {95, "Operation not supported"},
    };
    for (size_t i = 0; i < sizeof texts / sizeof *texts; i++)
        if (texts[i].e == e) return (char *)texts[i].text;
    return "Unknown error";
}
