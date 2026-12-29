/* What several sections (sections.txt) stand on: the streams under a `File`
 * of runtime/std/fs.pat, and the text of an error's number. Nothing here is
 * asked of the system. Standard output has no buffer: a flush has nothing
 * to do. */
#include "../internal.h"

void pat_files_settle(void) {}

/* a standard stream: an address, not null, that nothing reads */
void *pat_stdio(int64_t which) {
    static char streams[3];
    return &streams[which == 0 || which == 2 ? which : 1];
}

/* what a File reads: standard input, once a program has it (stdin.c). A
 * File's methods are in every program that has one, a child's too. */
int64_t (*pat_stream_source)(char *to, int64_t n);

int64_t pat_stream_read(int64_t fd, uint8_t *to, int64_t n) {
    (void)fd;
    int64_t got = pat_stream_source ? pat_stream_source((char *)to, n) : 0;
    return got > n ? n : got;
}

int32_t pat_fclose(void *f) { (void)f; return 0; }
int64_t pat_stream_close(void *f) { (void)f; return 0; }
void pat_stream_watch(void *f, int64_t *word) { (void)f; (void)word; }

__attribute__((weak)) int fflush(void *f) { (void)f; return 0; }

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
        {19, "No such device"},
        {20, "Not a directory"},
        {21, "Is a directory"},
        {22, "Invalid argument"},
        {23, "Too many open files in system"},
        {24, "Too many open files"},
        {26, "Text file busy"},
        {27, "File too large"},
        {28, "No space left on device"},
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
