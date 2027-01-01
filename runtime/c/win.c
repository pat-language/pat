/* pat runtime on Windows x86-64: the functions of win.h and win_jump.h over
 * Windows's own, and the stacks of contexts. Its decisions are the
 * interpreter's (src/interp/win.rs): the same names, the same errors. */
#include "win_own.h"
#include <winioctl.h>
#include <tlhelp32.h>
#include <bcrypt.h>
#ifndef PAT_JIT
#include <corecrt_startup.h>
#endif
#include "context.h"

/* ----- errors ----- */

static __thread int t_errno;
int *pat_win_errno(void) { return &t_errno; }

int failed_with(DWORD e) {
    t_errno = e ? (int)e : EIO;
    return -1;
}
int failed(void) { return failed_with(GetLastError()); }

/* the error of the C library's last call: Windows's number under it
 * (_doserrno, 0 before the call) or, where it has none, the one for what
 * the C library found itself */
static void c_failed(void) {
    unsigned long under = _doserrno;
    if (under) t_errno = (int)under;
    else if (*_errno() == 9) t_errno = EBADF;           /* the C library's EBADF */
    else if (*_errno() == 28) t_errno = ERROR_DISK_FULL; /* its ENOSPC */
    else if (*_errno() == 22) t_errno = EINVAL;
    else t_errno = EIO;
}
static void c_call(void) {
    _doserrno = 0;
    *_errno() = 0;
}

const char *pat_win_strerror(int e) {
    static __thread char text[1024];
    wchar_t w[512];
    DWORD n = FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, NULL, (DWORD)e, 0x0800, w, 512, NULL);
    while (n > 0 && (w[n - 1] == ' ' || w[n - 1] == '\r' || w[n - 1] == '\n' || w[n - 1] == '\t')) n--;
    int k = n ? WideCharToMultiByte(CP_UTF8, 0, w, (int)n, text, sizeof text - 1, NULL, NULL) : 0;
    if (k > 0) text[k] = 0;
    else snprintf(text, sizeof text, "OS Error %d", e);
    return text;
}

/* ----- names ----- */

wchar_t *wide_of(const char *s) {
    int n = MultiByteToWideChar(CP_UTF8, 0, s, -1, NULL, 0);
    wchar_t *w = (wchar_t *)malloc((size_t)(n + 1) * sizeof(wchar_t));
    if (!w) pat_panic_msg("out of memory");
    if (MultiByteToWideChar(CP_UTF8, 0, s, -1, w, n) == 0) w[0] = 0;
    return w;
}

char *utf8_of(const wchar_t *w) {
    int n = WideCharToMultiByte(CP_UTF8, 0, w, -1, NULL, 0, NULL, NULL);
    char *s = (char *)malloc((size_t)n + 1);
    if (!s) pat_panic_msg("out of memory");
    if (WideCharToMultiByte(CP_UTF8, 0, w, -1, s, n, NULL, NULL) == 0) s[0] = 0;
    return s;
}

/* one near Windows's 260 characters is made absolute, under `\\?\`, which
 * has room for 32767 */
wchar_t *path_of(const char *path) {
    wchar_t *w = wide_of(path);
    size_t n = wcslen(w);
    if (n < 240 || wcsncmp(w, L"\\\\?\\", 4) == 0) return w;
    DWORD room = GetFullPathNameW(w, 0, NULL, NULL);
    wchar_t *full = (wchar_t *)malloc(((size_t)room + 8) * sizeof(wchar_t));
    if (!full) pat_panic_msg("out of memory");
    int share = w[0] == '\\' && w[1] == '\\';
    /* `\\host\share\x` is `\\?\UNC\host\share\x` */
    wcscpy(full, share ? L"\\\\?\\UNC" : L"\\\\?\\");
    size_t at = wcslen(full) - (share ? 1 : 0);
    wchar_t kept = full[at];
    DWORD k = room ? GetFullPathNameW(w, room, full + at, NULL) : 0;
    if (share) full[at] = kept; /* one of the two leading `\` */
    if (k == 0 || k >= room) {
        free(full);
        return w;
    }
    free(w);
    return full;
}

/* whether a component names the same file without `\\?\`: no device's name,
 * no dot or space at its end (src/paths.rs, plain_windows_name) */
static int plain_name(const wchar_t *s, size_t n) {
    if (n == 0) return 1;
    if (s[n - 1] == '.' || s[n - 1] == ' ') return 0;
    size_t k = 0;
    while (k < n && s[k] != '.') k++;
    while (k > 0 && s[k - 1] == ' ') k--;
    static const wchar_t *const devices[] = { L"CON", L"PRN", L"AUX", L"NUL", L"CONIN$", L"CONOUT$" };
    for (size_t i = 0; i < 6; i++)
        if (k == wcslen(devices[i]) && _wcsnicmp(s, devices[i], k) == 0) return 0;
    if (k == 4 && (_wcsnicmp(s, L"COM", 3) == 0 || _wcsnicmp(s, L"LPT", 3) == 0)
        && ((s[3] >= '1' && s[3] <= '9') || s[3] == 0xB9 || s[3] == 0xB2 || s[3] == 0xB3)) return 0;
    return 1;
}

/* a path as text without its `\\?\` where the plain one names the same
 * file, its drive in upper case (src/paths.rs, plain_windows_path) */
static char *plain_path(wchar_t *w) {
    if (wcsncmp(w, L"\\\\?\\", 4) == 0 && wcslen(w) < 260) {
        wchar_t *rest = w + 4, *names;
        int share = wcsncmp(rest, L"UNC\\", 4) == 0;
        names = share ? rest + 4 : rest[0] && rest[1] == ':' && rest[2] == '\\' ? rest + 3 : NULL;
        int plain = names != NULL;
        for (wchar_t *at = names; plain && at; ) {
            wchar_t *end = wcschr(at, '\\');
            plain = plain_name(at, end ? (size_t)(end - at) : wcslen(at));
            at = end ? end + 1 : NULL;
        }
        if (plain) {
            w = share ? rest + 2 : rest;
            if (share) w[0] = '\\';
        }
    }
    if (w[0] >= 'a' && w[0] <= 'z' && w[1] == ':') w[0] = (wchar_t)(w[0] - 'a' + 'A');
    return utf8_of(w);
}

/* ----- descriptors and files ----- */

#define SHARED (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)

/* a handle on what a path names, to ask about it: `follow` a link */
static HANDLE handle_on(const char *path, DWORD wanted, int follow) {
    wchar_t *w = path_of(path);
    HANDLE h = CreateFileW(w, wanted, SHARED, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | (follow ? 0 : FILE_FLAG_OPEN_REPARSE_POINT), NULL);
    if (h == INVALID_HANDLE_VALUE) failed();
    free(w);
    return h;
}

/* a file others may read, write and remove while it is open */
int pat_win_open(const char *path, int flags) {
    int how = flags & (O_RDONLY | O_WRONLY | O_RDWR);
    DWORD wanted = how == O_RDWR ? GENERIC_READ | GENERIC_WRITE : how == O_WRONLY ? GENERIC_WRITE : GENERIC_READ;
    if (flags & O_APPEND) wanted = (wanted & ~GENERIC_WRITE) | (FILE_GENERIC_WRITE & ~FILE_WRITE_DATA);
    DWORD making = !(flags & O_CREAT) ? OPEN_EXISTING : flags & O_EXCL ? CREATE_NEW : OPEN_ALWAYS;
    wchar_t *w = path_of(path);
    HANDLE h = CreateFileW(w, wanted, SHARED, NULL, making, FILE_ATTRIBUTE_NORMAL, NULL);
    if (h == INVALID_HANDLE_VALUE) failed();
    free(w);
    if (h == INVALID_HANDLE_VALUE) return -1;
    if (flags & O_TRUNC) {
        FILE_END_OF_FILE_INFO empty = { { { 0, 0 } } };
        if (GetFileType(h) == FILE_TYPE_DISK && !SetFileInformationByHandle(h, FileEndOfFileInfo, &empty, sizeof empty)) {
            failed();
            CloseHandle(h);
            return -1;
        }
    }
    c_call();
    int fd = _open_osfhandle((intptr_t)h, _O_BINARY);
    if (fd < 0) {
        t_errno = ERROR_TOO_MANY_OPEN_FILES;
        CloseHandle(h);
    }
    return fd;
}

/* what a console gave and a read has not taken yet, UTF-8 */
static pthread_mutex_t g_typed_mu = PTHREAD_MUTEX_INITIALIZER;
static char g_typed[4 * 1024];
static size_t g_typed_at, g_typed_end;

/* A line typed at a console, which its bytes in the console's code page
 * would lose; Ctrl-Z at its start is the end of the input. */
static int64_t console_read(HANDLE h, char *to, size_t n) {
    pthread_mutex_lock(&g_typed_mu);
    int64_t got = -1;
    if (g_typed_at == g_typed_end) {
        wchar_t w[1024 + 1];
        DWORD k = 0;
        g_typed_at = g_typed_end = 0;
        if (!ReadConsoleW(h, w, 1024, &k, NULL)) {
            failed();
            goto done;
        }
        /* half of a character of two words: the other half follows */
        DWORD more = 0;
        if (k > 0 && w[k - 1] >= 0xD800 && w[k - 1] < 0xDC00 && ReadConsoleW(h, w + k, 1, &more, NULL)) k += more;
        if (k > 0 && w[0] != 0x1A) g_typed_end = (size_t)WideCharToMultiByte(CP_UTF8, 0, w, (int)k, g_typed, sizeof g_typed, NULL, NULL);
    }
    got = (int64_t)(g_typed_end - g_typed_at);
    if ((size_t)got > n) got = (int64_t)n;
    memcpy(to, g_typed + g_typed_at, (size_t)got);
    g_typed_at += (size_t)got;
done:
    pthread_mutex_unlock(&g_typed_mu);
    return got;
}

/* bytes at the handle's place, or at `at`: 0 at the end, as a pipe whose
 * other side is closed */
static int64_t handle_read(HANDLE h, void *to, size_t n, OVERLAPPED *at) {
    DWORD got = 0;
    if (ReadFile(h, to, n > 0x40000000 ? 0x40000000 : (DWORD)n, &got, at)) return got;
    DWORD e = GetLastError();
    if (e == ERROR_BROKEN_PIPE || e == ERROR_HANDLE_EOF) return 0;
    return failed();
}

#ifdef _UCRT
/* (the UCRT ends the program for a descriptor that is not open) */
_CRTIMP _invalid_parameter_handler __cdecl _set_thread_local_invalid_parameter_handler(_invalid_parameter_handler on);
static void no_report(const wchar_t *what, const wchar_t *function, const wchar_t *file, unsigned line, uintptr_t unused) {
    (void)what, (void)function, (void)file, (void)line, (void)unused;
}
#define UNREPORTED(call)                                                                                 \
    _invalid_parameter_handler was = _set_thread_local_invalid_parameter_handler(no_report);             \
    call;                                                                                                \
    _set_thread_local_invalid_parameter_handler(was)
#else
#define UNREPORTED(call) call
#endif

HANDLE handle_of(int fd) {
    HANDLE h = INVALID_HANDLE_VALUE;
    if (fd >= 0) {
        UNREPORTED(h = (HANDLE)_get_osfhandle(fd));
    }
    /* (-2: a standard stream the program was started without) */
    if (h == INVALID_HANDLE_VALUE || h == (HANDLE)(intptr_t)-2 || !h) {
        t_errno = EBADF;
        return NULL;
    }
    return h;
}

int pat_win_close(int fd) {
    if (is_socket(fd)) return pat_win_close_socket(fd);
    c_call();
    int r = -1;
    if (fd >= 0) {
        UNREPORTED(r = _close(fd));
    }
    if (r == 0) return 0;
    c_failed();
    return -1;
}

int64_t pat_win_read(int fd, void *to, size_t n) {
    if (is_socket(fd)) return pat_win_recv(fd, to, (int64_t)n, 0);
    HANDLE h = handle_of(fd);
    if (!h) return -1;
    DWORD mode, there = 0;
    if (pat_win_waits_not(fd) && PeekNamedPipe(h, NULL, 0, NULL, &there, NULL) && !there) {
        t_errno = EAGAIN;
        return -1;
    }
    if (n > 0 && GetConsoleMode(h, &mode)) return console_read(h, (char *)to, n);
    return handle_read(h, to, n, NULL);
}

int64_t pat_win_pread(int fd, void *to, size_t n, int64_t at) {
    HANDLE h = handle_of(fd);
    if (!h) return -1;
    OVERLAPPED o;
    memset(&o, 0, sizeof o);
    o.Offset = (DWORD)at;
    o.OffsetHigh = (DWORD)(at >> 32);
    return handle_read(h, to, n, &o);
}

/* (a pipe's place, or a console's, is an error as on the other systems) */
int64_t pat_win_seek(int fd, int64_t by, int from) {
    HANDLE h = handle_of(fd);
    if (!h) return -1;
    if (GetFileType(h) != FILE_TYPE_DISK) {
        t_errno = ERROR_SEEK;
        return -1;
    }
    LARGE_INTEGER to, now;
    to.QuadPart = by;
    if (!SetFilePointerEx(h, to, &now, (DWORD)from)) return failed();
    return now.QuadPart;
}

static int about(HANDLE h, struct stat *st, int follow) {
    BY_HANDLE_FILE_INFORMATION i;
    if (!GetFileInformationByHandle(h, &i)) return failed();
    int link = 0;
    if (!follow && (i.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)) {
        /* a link by its tag, another name for a file (a symbolic link, a
         * junction), or a file with something added */
        FILE_ATTRIBUTE_TAG_INFO t;
        link = GetFileInformationByHandleEx(h, FileAttributeTagInfo, &t, sizeof t) && (t.ReparseTag & 0x20000000);
    }
    st->st_mode = link ? 4 : i.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY ? 2 : 1;
    st->st_size = (int64_t)i.nFileSizeHigh << 32 | i.nFileSizeLow;
    int64_t t = ((int64_t)i.ftLastWriteTime.dwHighDateTime << 32 | i.ftLastWriteTime.dwLowDateTime) - 116444736000000000;
    st->st_mtim.tv_sec = t / 10000000;
    st->st_mtim.tv_nsec = (long)(t % 10000000 * 100);
    return 0;
}

static int about_path(const char *path, struct stat *st, int follow) {
    HANDLE h = handle_on(path, FILE_READ_ATTRIBUTES, follow);
    if (h == INVALID_HANDLE_VALUE) return -1;
    int r = about(h, st, follow);
    CloseHandle(h);
    return r;
}

int stat(const char *path, struct stat *st) { return about_path(path, st, 1); }
int pat_win_lstat(const char *path, struct stat *st) { return about_path(path, st, 0); }

int pat_win_fstat(int fd, struct stat *st) {
    HANDLE h = handle_of(fd);
    if (!h) return -1;
    if (GetFileType(h) != FILE_TYPE_DISK) {
        memset(st, 0, sizeof *st);
        st->st_mode = 3;
        return 0;
    }
    return about(h, st, 1);
}

int pat_win_exists(const char *path) {
    struct stat st;
    return stat(path, &st) == 0;
}

char *pat_win_getcwd(void) {
    DWORD n = GetCurrentDirectoryW(0, NULL);
    wchar_t *w = n ? (wchar_t *)malloc((size_t)n * sizeof(wchar_t)) : NULL;
    if (!w || GetCurrentDirectoryW(n, w) == 0) {
        failed();
        free(w);
        return NULL;
    }
    char *s = utf8_of(w);
    free(w);
    return s;
}

int pat_win_mkdir(const char *path) {
    wchar_t *w = path_of(path);
    int r = CreateDirectoryW(w, NULL) ? 0 : failed();
    free(w);
    return r;
}

static int is_directory(const char *path) {
    struct stat st;
    return stat(path, &st) == 0 && S_ISDIR(st.st_mode);
}

int pat_win_mkdirs(const char *path) {
    if (!*path || pat_win_mkdir(path) == 0) return 0;
    int e = t_errno;
    if (e != ERROR_PATH_NOT_FOUND && e != ERROR_FILE_NOT_FOUND) return is_directory(path) ? 0 : e;
    /* the directory above it first */
    char *above = strdup(path);
    if (!above) pat_panic_msg("out of memory");
    size_t n = strlen(above);
    while (n > 0 && (above[n - 1] == '/' || above[n - 1] == '\\')) n--;
    while (n > 0 && above[n - 1] != '/' && above[n - 1] != '\\') n--;
    while (n > 0 && (above[n - 1] == '/' || above[n - 1] == '\\')) n--;
    above[n] = 0;
    int failed_above = n ? pat_win_mkdirs(above) : e;
    free(above);
    if (failed_above) return failed_above;
    if (pat_win_mkdir(path) == 0) return 0;
    e = t_errno;
    return is_directory(path) ? 0 : e;
}

/* a file, an empty directory, or a link to either, not followed */
int pat_win_remove(const char *path) {
    wchar_t *w = path_of(path);
    DWORD a = GetFileAttributesW(w);
    int r = a == INVALID_FILE_ATTRIBUTES || !(a & FILE_ATTRIBUTE_DIRECTORY ? RemoveDirectoryW(w) : DeleteFileW(w)) ? failed() : 0;
    free(w);
    return r;
}

/* onto an existing file too, one that is open included */
int pat_win_rename(const char *from, const char *to) {
    wchar_t *a = path_of(from), *b = path_of(to);
    int r = MoveFileExW(a, b, MOVEFILE_REPLACE_EXISTING) ? 0 : failed();
    if (r && t_errno == ERROR_ACCESS_DENIED) {
        HANDLE h = CreateFileW(a, DELETE, SHARED, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
        if (h != INVALID_HANDLE_VALUE) {
            typedef struct {
                DWORD flags;
                HANDLE root;
                DWORD bytes;
                wchar_t name[1];
            } Renaming; /* FILE_RENAME_INFO */
            size_t n = wcslen(b) * sizeof(wchar_t);
            Renaming *i = (Renaming *)calloc(1, sizeof(Renaming) + n);
            if (!i) pat_panic_msg("out of memory");
            i->flags = 1 | 2 | 0x40; /* replace, POSIX's way, a read-only one too */
            i->bytes = (DWORD)n;
            memcpy(i->name, b, n);
            if (SetFileInformationByHandle(h, (FILE_INFO_BY_HANDLE_CLASS)22 /* FileRenameInfoEx */, i, (DWORD)(sizeof(Renaming) + n))) r = 0;
            free(i);
            CloseHandle(h);
        }
    }
    free(a);
    free(b);
    return r;
}

char *pat_win_realpath(const char *path) {
    HANDLE h = handle_on(path, 0, 1);
    if (h == INVALID_HANDLE_VALUE) return NULL;
    DWORD n = GetFinalPathNameByHandleW(h, NULL, 0, 0);
    wchar_t *w = n ? (wchar_t *)malloc(((size_t)n + 1) * sizeof(wchar_t)) : NULL;
    char *s = NULL;
    if (w && GetFinalPathNameByHandleW(h, w, n + 1, 0)) s = plain_path(w);
    else failed();
    free(w);
    CloseHandle(h);
    return s;
}

/* a symbolic link's target, or a junction's, as stored */
int64_t pat_win_readlink(const char *path, char *to, size_t room) {
    HANDLE h = handle_on(path, 0, 0);
    if (h == INVALID_HANDLE_VALUE) return -1;
    /* REPARSE_DATA_BUFFER: the tag, two lengths, then where the target is
     * in the names that follow */
    union {
        DWORD tag;
        WORD half[8192];
    } r;
    DWORD got;
    BOOL read_ = DeviceIoControl(h, FSCTL_GET_REPARSE_POINT, NULL, 0, &r, sizeof r, &got, NULL);
    if (!read_) failed();
    CloseHandle(h);
    if (!read_) return -1;
    size_t names = r.tag == IO_REPARSE_TAG_SYMLINK ? 10 : r.tag == IO_REPARSE_TAG_MOUNT_POINT ? 8 : 0;
    if (!names) {
        t_errno = ERROR_NOT_A_REPARSE_POINT;
        return -1;
    }
    size_t at = names + r.half[4] / 2u, n = r.half[5] / 2u;
    if (at + n >= sizeof r / sizeof(WORD)) {
        t_errno = EIO;
        return -1;
    }
    wchar_t *w = (wchar_t *)&r.half[at];
    w[n] = 0;
    if (wcsncmp(w, L"\\??\\", 4) == 0) w[1] = '\\'; /* NT's own form of `\\?\` */
    char *s = plain_path(w);
    size_t k = strlen(s);
    if (k > room) k = room;
    memcpy(to, s, k);
    free(s);
    return (int64_t)k;
}

struct PatDir {
    HANDLE h;
    WIN32_FIND_DATAW next;
    int has; /* `next` is an entry not given yet */
    struct dirent e;
};

DIR *opendir(const char *path) {
    size_t n = strlen(path);
    char *all = (char *)malloc(n + 3);
    DIR *d = (DIR *)calloc(1, sizeof(DIR));
    if (!all || !d) pat_panic_msg("out of memory");
    memcpy(all, path, n);
    if (n && path[n - 1] != '/' && path[n - 1] != '\\') all[n++] = '\\';
    strcpy(all + n, "*");
    wchar_t *w = path_of(all);
    d->h = FindFirstFileW(w, &d->next);
    free(w);
    free(all);
    d->has = d->h != INVALID_HANDLE_VALUE;
    /* (a drive's empty root has no entry at all) */
    if (!d->has && (n <= 1 || GetLastError() != ERROR_FILE_NOT_FOUND)) {
        failed();
        free(d);
        return NULL;
    }
    return d;
}

struct dirent *readdir(DIR *d) {
    if (d->h == INVALID_HANDLE_VALUE) return NULL;
    if (!d->has && !FindNextFileW(d->h, &d->next)) {
        if (GetLastError() != ERROR_NO_MORE_FILES) failed();
        return NULL;
    }
    d->has = 0;
    if (!WideCharToMultiByte(CP_UTF8, 0, d->next.cFileName, -1, d->e.d_name, sizeof d->e.d_name, NULL, NULL)) d->e.d_name[0] = 0;
    return &d->e;
}

int closedir(DIR *d) {
    if (d->h != INVALID_HANDLE_VALUE) FindClose(d->h);
    free(d);
    return 0;
}

void *pat_win_map(int fd) {
    HANDLE h = handle_of(fd);
    HANDLE m = h ? CreateFileMappingW(h, NULL, PAGE_READONLY, 0, 0, NULL) : NULL;
    void *at = m ? MapViewOfFile(m, FILE_MAP_READ, 0, 0, 0) : NULL;
    if (!at) failed();
    if (m) CloseHandle(m);
    return at ? at : MAP_FAILED;
}
void pat_win_unmap(void *at) { UnmapViewOfFile(at); }

/* ----- streams ----- */

/* What a stream's buffer holds goes, unwritten. */
void pat_win_drop(FILE *f) {
#ifdef _UCRT
    struct {
        char *at, *start;
        int left;
    } *b = (void *)f; /* the first fields, which the header keeps to itself */
#else
    struct {
        char *at;
        int left;
        char *start;
    } *b = (void *)f;
#endif
    b->at = b->start;
    b->left = 0;
}

/* standard output is a console: what it is given waits for the end of the
 * line, as on the other systems (the C library would send each byte alone,
 * the halves of a character apart) */
static int g_console_out;

/* a stream's write that failed. (One that a full pipe which does not wait
 * took nothing of is a full disk's for the C library.) */
static void stream_failed(FILE *f) {
    c_failed();
    if (t_errno == ERROR_DISK_FULL && f && GetFileType(handle_of(_fileno(f))) == FILE_TYPE_PIPE) t_errno = EAGAIN;
}

size_t pat_win_fwrite(const void *p, size_t size, size_t n, FILE *f) {
    c_call();
    if (f == stderr) {
        /* standard error has no buffer: a text goes in one piece */
        size_t bytes = size * n, done = 0;
        if (fflush(stderr)) c_failed();
        while (done < bytes) {
            unsigned k = bytes - done > 0x4000 ? 0x4000 : (unsigned)(bytes - done);
            int w = _write(2, (const char *)p + done, k);
            if (w <= 0) {
                c_failed();
                return size ? done / size : 0;
            }
            done += (size_t)w;
        }
        return n;
    }
    size_t w;
    UNREPORTED(w = fwrite(p, size, n, f));
    if (w != n) stream_failed(f);
    else if (g_console_out && f == stdout && memchr(p, '\n', size * n) && fflush(f)) {
        c_failed();
        return 0;
    }
    return w;
}

int pat_win_fflush(FILE *f) {
    c_call();
    int r;
    UNREPORTED(r = fflush(f));
    if (r) stream_failed(f);
    return r;
}

int pat_win_fclose(FILE *f) {
    c_call();
    int r;
    UNREPORTED(r = fclose(f));
    if (r) c_failed();
    return r;
}

/* a stream over a descriptor, of bytes */
FILE *pat_win_fdopen(int fd, const char *mode) {
    char m[4] = { mode[0], strchr(mode, '+') ? '+' : 'b', strchr(mode, '+') ? 'b' : 0, 0 };
    c_call();
    FILE *f = _fdopen(fd, m);
    if (!f) c_failed();
    return f;
}

int pat_win_fprintf(FILE *f, const char *format, ...) {
    va_list a, b;
    va_start(a, format);
    va_copy(b, a);
    int n = vsnprintf(NULL, 0, format, a);
    va_end(a);
    char *text = n >= 0 ? (char *)malloc((size_t)n + 1) : NULL;
    if (text) {
        vsnprintf(text, (size_t)n + 1, format, b);
        pat_win_fwrite(text, 1, (size_t)n, f);
        free(text);
    }
    va_end(b);
    return n;
}

/* ----- the process ----- */

static UINT g_code_page; /* the console's own, 0: left as it is */
static void console_back(void) {
    fflush(stdout);
    SetConsoleOutputCP(g_code_page);
}

/* Ctrl-C: the snippet that runs takes it, or the process ends */
static int (*g_on_interrupt)(void);
static BOOL WINAPI interrupted(DWORD what) {
    if (what == CTRL_C_EVENT && g_on_interrupt && g_on_interrupt()) return TRUE;
    if (g_code_page) SetConsoleOutputCP(g_code_page);
    return FALSE;
}
void pat_win_on_interrupt(int (*on)(void)) { g_on_interrupt = on; }

#ifndef PAT_JIT
/* A stack that overflows ends the program with its reason, on what
 * pat_win_thread kept of it. (`pat` has Rust's report.) */
static LONG WINAPI overflowed(EXCEPTION_POINTERS *e) {
    static const char text[] = "the program has overflowed its stack\n";
    if (e->ExceptionRecord->ExceptionCode != EXCEPTION_STACK_OVERFLOW) return EXCEPTION_CONTINUE_SEARCH;
    DWORD n;
    WriteFile(GetStdHandle(STD_ERROR_HANDLE), text, sizeof text - 1, &n, NULL);
    TerminateProcess(GetCurrentProcess(), EXCEPTION_STACK_OVERFLOW);
    return EXCEPTION_CONTINUE_SEARCH;
}

/* `exit` ends the program while its other threads (the pool's workers) run,
 * as on the other systems. winpthreads gives its thread-local index back in
 * an `atexit` of its own, and aborts in a thread that asks for it after,
 * which it sees by TlsSetValue: such a thread waits here for the process to
 * end. (`__imp_TlsSetValue` is the pointer that its static library calls
 * TlsSetValue through; this one takes the place of kernel32's.) */
static DWORD g_exiting; /* the thread that exits */
static void exit_begins(void) { g_exiting = GetCurrentThreadId(); }
static BOOL WINAPI set_local(DWORD index, void *value) {
    typedef BOOL(WINAPI * Set)(DWORD, void *);
    static Set set;
    if (index == TLS_OUT_OF_INDEXES && g_exiting) {
        if (GetCurrentThreadId() != g_exiting) Sleep(INFINITE);
        return TRUE;
    }
    if (!set) set = (Set)(void *)GetProcAddress(GetModuleHandleW(L"kernel32"), "TlsSetValue");
    return set(index, value);
}
BOOL(WINAPI *__imp_TlsSetValue)(DWORD, void *) = set_local;

/* the program's arguments, UTF-8 */
char **pat_win_arguments(int *argc) {
    _configure_wide_argv(_crt_argv_unexpanded_arguments);
    int n = *__p___argc();
    char **all = (char **)calloc((size_t)n + 1, sizeof(char *));
    if (!all) pat_panic_msg("out of memory");
    for (int i = 0; i < n; i++) all[i] = utf8_of((*__p___wargv())[i]);
    *argc = n;
    return all;
}
#endif

void pat_win_start(void) {
    static int done;
    if (done) return;
    done = 1;
    /* a crash ends the program at once: no window waits for an answer */
    SetErrorMode(SetErrorMode(0) | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
#ifndef PAT_JIT
    AddVectoredExceptionHandler(0, overflowed);
    atexit(exit_begins);
#endif
    for (int fd = 0; fd < 3; fd++)
        if (_get_osfhandle(fd) >= 0) _setmode(fd, _O_BINARY);
    DWORD mode;
    g_console_out = GetConsoleMode((HANDLE)_get_osfhandle(1), &mode) != 0;
    if (g_console_out) setvbuf(stdout, NULL, _IOFBF, 65536);
    if (g_console_out || GetConsoleMode((HANDLE)_get_osfhandle(2), &mode)) {
        g_code_page = GetConsoleOutputCP();
        SetConsoleOutputCP(CP_UTF8);
        atexit(console_back);
    }
    SetConsoleCtrlHandler(interrupted, TRUE);
    pat_win_thread();
}

void pat_win_thread(void) {
    ULONG room = 0x8000;
    SetThreadStackGuarantee(&room);
}

static DWORD WINAPI wait_parent(void *parent) {
    WaitForSingleObject(parent, INFINITE);
    _exit(0);
    return 0;
}
void pat_win_end_with_parent(void) {
    HANDLE all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    PROCESSENTRY32W p;
    p.dwSize = sizeof p;
    DWORD me = GetCurrentProcessId(), parent = 0;
    for (BOOL more = Process32FirstW(all, &p); more && !parent; more = Process32NextW(all, &p))
        if (p.th32ProcessID == me) parent = p.th32ParentProcessID;
    CloseHandle(all);
    HANDLE h = parent ? OpenProcess(SYNCHRONIZE, FALSE, parent) : NULL;
    if (h) CloseHandle(CreateThread(NULL, 65536, wait_parent, h, 0, NULL));
}

void pat_win_exit_now(int code) { _exit(code); }

long pat_win_processors(void) { return (long)GetActiveProcessorCount(ALL_PROCESSOR_GROUPS); }

/* an environment variable's text, UTF-8: it stays (another value is
 * another text) */
char *pat_win_getenv(const char *name) {
    typedef struct Kept {
        struct Kept *next;
        char *name, *value;
    } Kept;
    static Kept *kept;
    static pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
    if (!*name || strchr(name, '=')) return NULL;
    wchar_t *w = wide_of(name), *v = NULL;
    DWORD room = 0, n;
    SetLastError(0);
    while ((n = GetEnvironmentVariableW(w, v, room)) >= room && n > 0) {
        room = n + 1;
        v = (wchar_t *)realloc(v, (size_t)room * sizeof(wchar_t));
        if (!v) pat_panic_msg("out of memory");
    }
    int none = n == 0 && GetLastError() == ERROR_ENVVAR_NOT_FOUND;
    free(w);
    if (none) {
        free(v);
        return NULL;
    }
    char *value = n ? utf8_of(v) : strdup("");
    free(v);
    pthread_mutex_lock(&mu);
    Kept *k = kept;
    while (k && strcmp(k->name, name) != 0) k = k->next;
    if (!k) {
        k = (Kept *)calloc(1, sizeof(Kept));
        if (!k) pat_panic_msg("out of memory");
        k->name = strdup(name);
        k->next = kept;
        kept = k;
    }
    if (k->value && strcmp(k->value, value) == 0) free(value);
    else k->value = value;
    value = k->value;
    pthread_mutex_unlock(&mu);
    return value;
}

static int set_variable(const char *name, const char *value) {
    if (!*name || strchr(name, '=')) {
        t_errno = EINVAL;
        return -1;
    }
    wchar_t *n = wide_of(name), *v = value ? wide_of(value) : NULL;
    int r = SetEnvironmentVariableW(n, v) || (!v && GetLastError() == ERROR_ENVVAR_NOT_FOUND) ? 0 : failed();
    free(n);
    free(v);
    return r;
}
int pat_win_setenv(const char *name, const char *value, int over) {
    if (!over && pat_win_getenv(name)) return 0;
    return set_variable(name, value);
}
int pat_win_unsetenv(const char *name) { return set_variable(name, NULL); }

int pat_win_getentropy(void *to, size_t n) {
    return BCryptGenRandom(NULL, (PUCHAR)to, (ULONG)n, BCRYPT_USE_SYSTEM_PREFERRED_RNG) == 0 ? 0 : -1;
}

/* a wait to the half millisecond where Windows has such a timer (10 1803) */
void pat_win_sleep(double seconds) {
    if (!(seconds > 0)) return;
    HANDLE t = CreateWaitableTimerExW(NULL, NULL, 2 /* high resolution */, TIMER_ALL_ACCESS);
    LARGE_INTEGER until;
    until.QuadPart = seconds > 9e11 ? INT64_MIN + 1 : -(int64_t)(seconds * 1e7) - 1; /* from now */
    if (t && SetWaitableTimer(t, &until, 0, NULL, NULL, FALSE)) WaitForSingleObject(t, INFINITE);
    else Sleep(seconds > 4e6 ? INFINITE : (DWORD)(seconds * 1000.0) + 1);
    if (t) CloseHandle(t);
}

/* the local time zone's offset at t, by the rules Windows has for the zone
 * in that year; a time outside its calendar (1601 to 30827) is taken as
 * the nearest in it */
int64_t pat_win_utc_offset(int64_t t) {
    const int64_t epoch = 11644473600, day = 86400, last = 910670515200;
    int64_t s = t > last ? last : t < -epoch ? -epoch : t;
    s += epoch;
    if (s < day) s = day;
    if (s > last - day) s = last - day;
    ULARGE_INTEGER u;
    u.QuadPart = (uint64_t)s * 10000000;
    FILETIME ft = { u.LowPart, u.HighPart }, back;
    SYSTEMTIME utc, local;
    if (!FileTimeToSystemTime(&ft, &utc) || !SystemTimeToTzSpecificLocalTime(NULL, &utc, &local) || !SystemTimeToFileTime(&local, &back)) return 0;
    u.LowPart = back.dwLowDateTime;
    u.HighPart = back.dwHighDateTime;
    return (int64_t)(u.QuadPart / 10000000) - s;
}

int64_t pat_proc_getpid(void) { return (int64_t)GetCurrentProcessId(); }

int64_t pat_proc_exe_path(uint8_t *buf, int64_t n) {
    wchar_t w[32768];
    DWORD k = GetModuleFileNameW(NULL, w, 32768);
    if (k == 0 || k >= 32768) return failed(), -(int64_t)t_errno;
    char *p = utf8_of(w), *real = pat_win_realpath(p);
    if (real) {
        free(p);
        p = real;
    }
    int64_t len = (int64_t)strlen(p);
    if (len > n) len = -(int64_t)ERROR_FILENAME_EXCED_RANGE;
    else memcpy(buf, p, (size_t)len);
    free(p);
    return len;
}

/* ----- zlib: its uLong has 32 bits, runtime/std's words 64 ----- */

int64_t pat_win_crc32(int64_t crc, const uint8_t *p, uint32_t n) { return (int64_t)crc32((uLong)crc, p, n); }
int64_t pat_win_compress_bound(int64_t n) { return n > 0xFFFFFFFF ? n + n / 1000 + 64 : (int64_t)compressBound((uLong)n); }
int pat_win_compress2(uint8_t *to, int64_t *room, const uint8_t *from, int64_t n, int level) {
    if (n > 0xFFFFFFFF) return Z_BUF_ERROR;
    uLongf k = *room > 0xFFFFFFFF ? 0xFFFFFFFF : (uLongf)*room;
    int r = compress2(to, &k, from, (uLong)n, level);
    *room = (int64_t)k;
    return r;
}
void *pat_win_gzopen(const char *path, const char *mode) {
    int fd = pat_win_open(path, mode[0] == 'r' ? O_RDONLY : O_WRONLY | O_CREAT | (mode[0] == 'a' ? O_APPEND : O_TRUNC));
    if (fd < 0) return NULL;
    gzFile g = gzdopen(fd, mode);
    if (!g) _close(fd);
    return g;
}

/* ----- the stacks of contexts (context.h) -----
 * One is reserved whole, and has memory at its top with a guard page below:
 * the system gives it more, a page at a time, as it does a thread's, while
 * the thread's TEB says it runs there (pat_coro_switch). The last pages end
 * in a stack overflow, reported as the thread's own is. */

void *pat_stack_map(size_t bytes) {
    char *at = (char *)VirtualAlloc(NULL, bytes, MEM_RESERVE, PAGE_READWRITE);
    if (!at) return NULL;
    size_t top = 32768, guard = 4096;
    DWORD was;
    if (!VirtualAlloc(at + bytes - top, top, MEM_COMMIT, PAGE_READWRITE) || !VirtualProtect(at + bytes - top, guard, PAGE_READWRITE | PAGE_GUARD, &was)) {
        VirtualFree(at, 0, MEM_RELEASE);
        return NULL;
    }
    return at;
}
void pat_stack_unmap(void *stack, size_t bytes) { (void)bytes, VirtualFree(stack, 0, MEM_RELEASE); }

void *pat_stack_limit(void *in) {
    MEMORY_BASIC_INFORMATION m;
    if (!VirtualQuery(in, &m, sizeof m)) return in;
    char *at = (char *)m.AllocationBase;
    while (VirtualQuery(at, &m, sizeof m) && (m.State != MEM_COMMIT || (m.Protect & PAGE_GUARD))) at += m.RegionSize;
    return at;
}

/* ----- win_jump.h ----- */

__asm__(
    ".text\n.p2align 4\n.globl pat_setjmp\npat_setjmp:\n"
    "  movq %rbx, (%rcx)\n  movq %rbp, 8(%rcx)\n  movq %rdi, 16(%rcx)\n  movq %rsi, 24(%rcx)\n"
    "  movq %r12, 32(%rcx)\n  movq %r13, 40(%rcx)\n  movq %r14, 48(%rcx)\n  movq %r15, 56(%rcx)\n"
    "  leaq 8(%rsp), %rax\n  movq %rax, 64(%rcx)\n  movq (%rsp), %rax\n  movq %rax, 72(%rcx)\n"
    "  movq %gs:0x08, %rax\n  movq %rax, 80(%rcx)\n  movq %gs:0x10, %rax\n  movq %rax, 88(%rcx)\n  movq %gs:0x1478, %rax\n  movq %rax, 96(%rcx)\n"
    "  movups %xmm6, 104(%rcx)\n  movups %xmm7, 120(%rcx)\n  movups %xmm8, 136(%rcx)\n  movups %xmm9, 152(%rcx)\n  movups %xmm10, 168(%rcx)\n"
    "  movups %xmm11, 184(%rcx)\n  movups %xmm12, 200(%rcx)\n  movups %xmm13, 216(%rcx)\n  movups %xmm14, 232(%rcx)\n  movups %xmm15, 248(%rcx)\n"
    "  xorl %eax, %eax\n  ret\n"
    ".p2align 4\n.globl pat_jump_to\npat_jump_to:\n"
    "  movups 104(%rcx), %xmm6\n  movups 120(%rcx), %xmm7\n  movups 136(%rcx), %xmm8\n  movups 152(%rcx), %xmm9\n  movups 168(%rcx), %xmm10\n"
    "  movups 184(%rcx), %xmm11\n  movups 200(%rcx), %xmm12\n  movups 216(%rcx), %xmm13\n  movups 232(%rcx), %xmm14\n  movups 248(%rcx), %xmm15\n"
    "  movq (%rcx), %rbx\n  movq 8(%rcx), %rbp\n  movq 16(%rcx), %rdi\n  movq 24(%rcx), %rsi\n"
    "  movq 32(%rcx), %r12\n  movq 40(%rcx), %r13\n  movq 48(%rcx), %r14\n  movq 56(%rcx), %r15\n"
    "  movq 80(%rcx), %r8\n  movq 88(%rcx), %r9\n  movq 96(%rcx), %r10\n"
    "  movl %edx, %eax\n  movq 72(%rcx), %r11\n  movq 64(%rcx), %rsp\n"
    "  movq %r8, %gs:0x08\n  movq %r9, %gs:0x10\n  movq %r10, %gs:0x1478\n"
    "  jmpq *%r11\n");
_Noreturn void pat_jump_to(uint64_t *at, int value);

/* the limit is the one the stack jumped to has now: it may have grown */
void pat_longjmp(pat_jmp_buf at, int value) {
    uint64_t base, limit;
    __asm__("movq %%gs:0x08, %0\n movq %%gs:0x10, %1" : "=r"(base), "=r"(limit));
    at[11] = base == at[10] ? limit : (uint64_t)(uintptr_t)pat_stack_limit((void *)(uintptr_t)at[8]);
    pat_jump_to(at, value ? value : 1);
}
