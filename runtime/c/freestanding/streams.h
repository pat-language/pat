/* The streams under a `File` of runtime/std/fs.pat, on a system that pat
 * knows by its platform module (sections.txt). */
#pragma once
#include "../internal.h"
#include "../green.h"

/* This program's own standard stream, where a file's number is asked: no
 * file's number, and no error's either (those are above -4096). */
#define OWN_STREAM (-4096)
/* The same for its standard output and its standard error, which a program
 * with tasks waits for and writes a piece at a time (tasks.c). */
#define OWN_OUTPUT (-4095)
#define OWN_ERRORS (-4094)

/* error: Linux's number */
#define E_BAD_FILE 9

/* the most bytes one call moves */
#define PAGE 4096

typedef struct Stream {
    int64_t number;
    char *page;         /* what is written and not sent yet, the bytes from `sent` to `used`; NULL for a file that is read */
    int64_t used, sent;
    GtMutex busy;       /* a task writes the file, waiting for room maybe */
    int64_t *word;      /* the File's error word, while it is open */
    int64_t err;        /* the errno of a page sent late, without one */
    struct Stream *next;
} Stream;

/* what gives a stream's bytes (`read` of sections.txt), once the program
 * has a stream to read */
extern int64_t (*pat_stream_source)(int64_t file, uint8_t *to, int64_t n);

/* pages.c: a stream to read, or to write, NULL without memory for it. It has
 * its number from pat_stream_has on; one that got none is given back by
 * pat_stream_free. */
Stream *pat_stream_new(int writes);
void pat_stream_has(Stream *s, int64_t number);
void pat_stream_free(Stream *s);

/* pages.c's part, once the program has such a stream: a program that has none
 * is not linked with it. */
extern void (*pat_files_send)(void);
extern int64_t (*pat_files_close)(Stream *s);
/* all that one of them holds, waiting for room: 0, or the errno */
extern int64_t (*pat_files_finish)(Stream *s);

/* streams.c: the text of an error's number */
char *strerror(int e);

/* core.c: what the end of the program runs, whichever end it is */
extern void (*pat_at_end)(void);
