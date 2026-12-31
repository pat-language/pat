/* A panic of the core without an operating system, on this machine: its
 * text is whole up to 1023 bytes, and it asks for no memory
 * (tests/freestanding_target.rs). */
#ifdef _WIN32
/* (the start of a program asks for memory for its arguments there) */
#define malloc core_malloc
#define calloc core_calloc
#define realloc core_realloc
#define free core_free
#endif
#include "../../runtime/c/core.c"

int printf(const char *f, ...);
int fflush(void *stream);
void _exit(int code);

static int g_asked = 0;
void *malloc(size_t n) { g_asked++; return 0; }
void *calloc(size_t n, size_t m) { g_asked++; return 0; }
void *realloc(void *p, size_t n) { g_asked++; return 0; }
void free(void *p) { g_asked++; }

/* the runtime's other boxes: none here */
void pat_ext_drop(void *box) {}

/* no boundary stops the panic */
void pat_panic_caught(char *text) {}

void pat_panic_end(char *text) {
    size_t n = 0;
    while (text[n]) n++;
    printf("%d %d %.12s\n", g_asked, (int)n, text);
    fflush(0);
    _exit(0);
}

int main(int argc, char **argv) {
    static char text[3000];
    size_t n = 0;
    for (char *c = argv[1]; *c; c++) n = n * 10 + (size_t)(*c - '0');
    for (size_t i = 0; i < n; i++) text[i] = (char)('a' + i % 26);
    g_asked = 0;
    pat_panic_msg(text);
    return 1;
}
