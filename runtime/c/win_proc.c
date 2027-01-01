/* pat runtime on Windows: std.process's platform layer (runtime/std/process.pat
 * has the rest; platform.c has POSIX's, and says what each function gives):
 * child processes on pipes, and raw descriptors. */
#include "win_own.h"

/* ----- descriptors ----- */

/* The pipes whose reads answer at once (`set_blocking`): one bit for each
 * number of the C library's. */
#define NUMBERS 8192
static uint32_t g_waits_not[NUMBERS / 32];
int pat_win_waits_not(int fd) { return fd >= 0 && fd < NUMBERS && (__atomic_load_n(&g_waits_not[fd / 32], __ATOMIC_RELAXED) >> (fd % 32) & 1); }
static void set_waits_not(int fd, int not) {
    if (fd < 0 || fd >= NUMBERS) return;
    uint32_t bit = 1u << (fd % 32);
    if (not) __atomic_fetch_or(&g_waits_not[fd / 32], bit, __ATOMIC_RELAXED);
    else __atomic_fetch_and(&g_waits_not[fd / 32], ~bit, __ATOMIC_RELAXED);
}

void pat_win_in_pool(LPTHREAD_START_ROUTINE work, void *with) {
    if (!QueueUserWorkItem(work, with, WT_EXECUTELONGFUNCTION)) pat_panic_msg("RuntimeError: Windows gives no thread for a wait");
}

/* What `NtQueryInformationFile` says of a pipe (ntifs.h). */
typedef struct {
    ULONG type, configuration, most, instances, in_quota, to_read, out_quota, room, state, end;
} PipeInfo;
int pat_win_pipe_room(HANDLE h) {
    typedef NTSTATUS(NTAPI * Query)(HANDLE, IO_STATUS_BLOCK *, void *, ULONG, int);
    static Query query;
    if (!query) query = (Query)(void *)GetProcAddress(GetModuleHandleW(L"ntdll"), "NtQueryInformationFile");
    PipeInfo p;
    IO_STATUS_BLOCK io;
    if (query(h, &io, &p, sizeof p, 24 /* FilePipeLocalInformation */) != 0) return 1; /* (the write says it) */
    if (p.state != 3 /* connected */) return -1;
    return p.room > 0x7fffffff ? 0x7fffffff : (int)p.room;
}

static int is_pipe(HANDLE h) { return GetFileType(h) == FILE_TYPE_PIPE; }
/* an end of a pipe that is read */
static int is_read_end(HANDLE h) { return PeekNamedPipe(h, NULL, 0, NULL, NULL, NULL) || GetLastError() != ERROR_ACCESS_DENIED; }

/* a descriptor of the C library's over a handle, which it owns from then
 * on; -1 and the error, the handle closed */
static int number_of(HANDLE h, int flags) {
    int fd = _open_osfhandle((intptr_t)h, _O_BINARY | flags);
    if (fd < 0) {
        CloseHandle(h);
        return failed_with(ERROR_TOO_MANY_OPEN_FILES);
    }
    set_waits_not(fd, 0);
    return fd;
}

int64_t pat_win_write(int fd, const void *from, size_t n) {
    if (is_socket(fd)) return pat_win_send(fd, from, (int64_t)n, 0);
    HANDLE h = handle_of(fd);
    if (!h) return -1;
    DWORD k = n > 0x40000000 ? 0x40000000 : (DWORD)n, done = 0, how;
    if (!n || !is_pipe(h) || !GetNamedPipeHandleStateW(h, &how, NULL, NULL, NULL, NULL, 0) || !(how & PIPE_NOWAIT)) return WriteFile(h, from, k, &done, NULL) ? (int64_t)done : failed();
    /* A pipe that does not wait takes the whole of a write, or nothing:
     * less is asked until it takes some. */
    if (k > 65536) k = 65536;
    for (;;) {
        if (!WriteFile(h, from, k, &done, NULL)) return failed();
        if (done) return done;
        int room = pat_win_pipe_room(h);
        k = room > 0 && (DWORD)room < k ? (DWORD)room : k / 2;
        if (!k) return failed_with(EAGAIN);
    }
}

int pat_win_fileno(void *f) { return _fileno((FILE *)f); }

static int64_t error_of(int64_t r) { return r < 0 ? -(int64_t)*pat_win_errno() : r; }

int64_t pat_pipe(int64_t *out) {
    HANDLE r, w;
    if (!CreatePipe(&r, &w, NULL, 65536)) return GetLastError();
    int from = number_of(r, _O_RDONLY);
    if (from < 0) {
        CloseHandle(w);
        return *pat_win_errno();
    }
    int to = number_of(w, 0);
    if (to < 0) {
        pat_win_close(from);
        return ERROR_TOO_MANY_OPEN_FILES;
    }
    out[0] = from;
    out[1] = to;
    return 0;
}

int64_t pat_close_fd(int64_t fd) { return pat_win_close((int)fd) ? *pat_win_errno() : 0; }

int64_t pat_fd_check(int64_t fd) { return is_socket(fd) ? WSAEOPNOTSUPP /* (a stream is not made over one) */ : handle_of((int)fd) ? 0 : EBADF; }

int64_t pat_fd_poll(const int64_t *fds, int64_t *want, int64_t n, int64_t timeout_ms) {
    struct pollfd *p = (struct pollfd *)calloc((size_t)n + 1, sizeof *p);
    if (!p) return -ERROR_NOT_ENOUGH_MEMORY;
    for (int64_t i = 0; i < n; i++) {
        p[i].fd = (int)fds[i];
        p[i].events = want[i] == 2 ? POLLOUT : POLLIN;
    }
    int r = pat_win_poll(p, (nfds_t)n, timeout_ms < 0 ? -1 : timeout_ms > INT32_MAX ? INT32_MAX : (int)timeout_ms);
    for (int64_t i = 0; i < n; i++) want[i] = r > 0 && p[i].revents != 0;
    free(p);
    return error_of(r);
}

int64_t pat_fd_read(int64_t fd, uint8_t *buf, int64_t n) { return error_of(pat_win_read((int)fd, buf, (size_t)n)); }
int64_t pat_fd_write(int64_t fd, const uint8_t *p, int64_t n) { return error_of(pat_win_write((int)fd, p, (size_t)n)); }

int64_t pat_fd_set_blocking(int64_t fd, int64_t blocking) {
    if (is_socket(fd)) {
        pat_win_net();
        u_long not = !blocking;
        return ioctlsocket(socket_of(fd), FIONBIO, &not) ? WSAGetLastError() : 0;
    }
    HANDLE h = handle_of((int)fd);
    if (!h) return EBADF;
    /* (a file, or a console, is as it is) */
    if (!is_pipe(h)) return 0;
    if (is_read_end(h)) {
        set_waits_not((int)fd, !blocking);
        return 0;
    }
    DWORD how = blocking ? PIPE_WAIT : PIPE_NOWAIT;
    return SetNamedPipeHandleState(h, &how, NULL, NULL) ? 0 : GetLastError();
}

int64_t pat_fd_open(const char *path, int64_t how, int64_t perm, int64_t follow) {
    (void)perm;
    wchar_t *w = path_of(path);
    HANDLE h = CreateFileW(w, how == 0 ? GENERIC_READ : how == 1 ? GENERIC_READ | GENERIC_WRITE : GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, how == 2 ? CREATE_NEW : OPEN_EXISTING,
                           FILE_ATTRIBUTE_NORMAL | (follow ? 0 : FILE_FLAG_OPEN_REPARSE_POINT), NULL);
    DWORD e = h == INVALID_HANDLE_VALUE ? GetLastError() : 0;
    free(w);
    if (e) return -(int64_t)e;
    FILE_ATTRIBUTE_TAG_INFO t;
    /* (another name for a file, as a link's tag says: win.c, `about`) */
    if (!follow && GetFileInformationByHandleEx(h, FileAttributeTagInfo, &t, sizeof t) && (t.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) && (t.ReparseTag & 0x20000000)) {
        CloseHandle(h);
        return -ERROR_STOPPED_ON_SYMLINK;
    }
    return error_of(number_of(h, how == 0 ? _O_RDONLY : 0));
}

/* A read or a write at an offset moves the descriptor's own position: it is
 * put back. */
static int64_t at_offset(int64_t fd, uint8_t *to, const uint8_t *from, int64_t n, int64_t off) {
    HANDLE h = is_socket(fd) ? NULL : handle_of((int)fd);
    if (!h) return -EBADF;
    LARGE_INTEGER none = { .QuadPart = 0 }, was;
    if (GetFileType(h) != FILE_TYPE_DISK) return -ERROR_SEEK;
    if (!SetFilePointerEx(h, none, &was, FILE_CURRENT)) return -(int64_t)GetLastError();
    int64_t done = 0;
    DWORD e = 0;
    do {
        OVERLAPPED at;
        memset(&at, 0, sizeof at);
        at.Offset = (DWORD)(off + done);
        at.OffsetHigh = (DWORD)((uint64_t)(off + done) >> 32);
        DWORD k = n - done > 0x40000000 ? 0x40000000 : (DWORD)(n - done), got = 0;
        if (!(to ? ReadFile(h, to, k, &got, &at) : WriteFile(h, from + done, k, &got, &at))) e = GetLastError();
        done += got;
    } while (!to && !e && done < n);
    SetFilePointerEx(h, was, NULL, FILE_BEGIN);
    return e && e != ERROR_HANDLE_EOF ? -(int64_t)e : done;
}

int64_t pat_fd_pread(int64_t fd, uint8_t *buf, int64_t n, int64_t off) { return off < 0 ? -EINVAL : at_offset(fd, buf, NULL, n, off); }
int64_t pat_fd_pwrite(int64_t fd, const uint8_t *p, int64_t n, int64_t off) {
    int64_t r = off < 0 ? -EINVAL : at_offset(fd, NULL, p, n, off);
    return r < 0 ? -r : 0;
}

/* Whether a child can read a stream's file, or write it (platform.c). */
int64_t pat_stream_can(void *f, int64_t writes) {
    HANDLE h = handle_of(_fileno((FILE *)f));
    if (!h) return -2;
    typedef struct {
        ULONG attributes;
        ACCESS_MASK access;
        ULONG handles, pointers, reserved[10];
    } Basic; /* PUBLIC_OBJECT_BASIC_INFORMATION */
    typedef NTSTATUS(NTAPI * Query)(HANDLE, int, void *, ULONG, ULONG *);
    Query query = (Query)(void *)GetProcAddress(GetModuleHandleW(L"ntdll"), "NtQueryObject");
    Basic b;
    if (query(h, 0 /* ObjectBasicInformation */, &b, sizeof b, NULL) != 0) return 0;
    return b.access & (writes ? FILE_WRITE_DATA | FILE_APPEND_DATA : FILE_READ_DATA) ? 0 : -3;
}

/* ----- what a child is started with ----- */

typedef struct {
    wchar_t *p;
    size_t n, room;
} Text;
static void text_add(Text *t, const wchar_t *s, size_t n) {
    if (t->n + n + 1 > t->room) {
        t->room = (t->n + n + 1) * 2;
        t->p = (wchar_t *)realloc(t->p, t->room * sizeof(wchar_t));
        if (!t->p) pat_panic_msg("out of memory");
    }
    memcpy(t->p + t->n, s, n * sizeof(wchar_t));
    t->n += n;
    t->p[t->n] = 0;
}
static void text_char(Text *t, wchar_t c, size_t times) {
    while (times--) text_add(t, &c, 1);
}

/* An argument on a command line, as the C runtime takes it apart
 * (CommandLineToArgvW's rules): quoted when it is empty, holds a blank or
 * `quoted` says so; a `"` has a `\` before it, and the `\`s that come before
 * a `"` are doubled. */
static void add_argument(Text *t, const wchar_t *s, int quoted) {
    if (t->n) text_char(t, ' ', 1);
    quoted = quoted || !*s || wcspbrk(s, L" \t\n\v") != NULL;
    if (quoted) text_char(t, '"', 1);
    for (;; s++) {
        size_t slashes = wcsspn(s, L"\\");
        s += slashes;
        if (!*s) {
            text_char(t, '\\', quoted ? 2 * slashes : slashes);
            break;
        }
        text_char(t, '\\', *s == '"' ? 2 * slashes + 1 : slashes);
        text_add(t, s, 1);
    }
    if (quoted) text_char(t, '"', 1);
}

/* The command line of a .bat or .cmd file, which cmd.exe reads before the
 * file does. Within quotes its `&`, `|`, `<`, `>`, `^`, `(` and `)` are plain
 * characters; a `"`, a `%` and the end of a line are not, whatever is done:
 * an argument that holds one is refused. cmd.exe is Windows's own, without
 * its registry's commands (/d), with `!` plain (/v:off). 0, or the error. */
static DWORD batch_line(Text *t, const wchar_t *script, wchar_t **args, int64_t n) {
    static const wchar_t live[] = L"\"%\r\n";
    wchar_t cmd[MAX_PATH + 16];
    UINT k = GetSystemDirectoryW(cmd, MAX_PATH);
    if (!k || k >= MAX_PATH) return ERROR_PATH_NOT_FOUND;
    if (wcspbrk(script, live)) return ERROR_BAD_ARGUMENTS;
    text_char(t, '"', 1);
    text_add(t, cmd, k);
    static const wchar_t how[] = L"\\cmd.exe\" /d /e:on /v:off /s /c \"\"";
    text_add(t, how, wcslen(how));
    text_add(t, script, wcslen(script));
    text_char(t, '"', 1);
    for (int64_t i = 0; i < n; i++) {
        if (wcspbrk(args[i], live)) return ERROR_BAD_ARGUMENTS;
        /* (letters, digits and these mean nothing to cmd.exe) */
        int plain = 1;
        for (const wchar_t *c = args[i]; *c; c++) plain = plain && ((*c < 128 && iswalnum(*c)) || wcschr(L"-_./\\:@+#", *c) || *c >= 0xA1);
        add_argument(t, args[i], !plain || (*args[i] && args[i][wcslen(args[i]) - 1] == '\\'));
    }
    text_char(t, '"', 1);
    return 0;
}

static const wchar_t *const RUN[] = { L".com", L".exe", L".bat", L".cmd" };
static const wchar_t *extension_of(const wchar_t *path) {
    const wchar_t *dot = NULL;
    for (const wchar_t *c = path; *c; c++) dot = *c == '.' ? c : *c == '/' || *c == '\\' || *c == ':' ? NULL : dot;
    return dot ? dot : L"";
}

static int is_program(const wchar_t *path) {
    DWORD a = GetFileAttributesW(path);
    return a != INVALID_FILE_ATTRIBUTES && !(a & FILE_ATTRIBUTE_DIRECTORY);
}

/* `name` in the directory `dir` ("": as it is): as it is when it has an
 * extension, then with each that Windows runs, in PATHEXT's usual order. The
 * full path (malloc'd), or NULL. */
static wchar_t *program_in(const wchar_t *dir, size_t n, const wchar_t *name) {
    for (int i = *extension_of(name) ? -1 : 0; i < 4; i++) {
        Text t = { 0 };
        text_add(&t, dir, n);
        if (n && dir[n - 1] != '\\' && dir[n - 1] != '/') text_char(&t, '\\', 1);
        text_add(&t, name, wcslen(name));
        if (i >= 0) text_add(&t, RUN[i], 4);
        /* (GetFullPathNameW takes the dots and the blanks off the end: what
         * is left is the file's name, and its true extension) */
        DWORD room = is_program(t.p) ? GetFullPathNameW(t.p, 0, NULL, NULL) : 0;
        wchar_t *full = room ? (wchar_t *)malloc(room * sizeof(wchar_t)) : NULL;
        if (full && GetFullPathNameW(t.p, room, full, NULL) >= room) {
            free(full);
            full = NULL;
        }
        free(t.p);
        if (full) return full;
    }
    return NULL;
}

/* The program `name` names: one with a `/`, a `\` or a drive from `cwd`
 * ("": this process's directory), another in PATH's directories and nowhere
 * else. NULL for none. */
static wchar_t *find_program(const wchar_t *name, const wchar_t *cwd) {
    if (!*name) return NULL;
    if (wcspbrk(name, L"/\\:")) {
        int whole = name[0] == '/' || name[0] == '\\' || name[1] == ':';
        return program_in(whole ? L"" : cwd, whole ? 0 : wcslen(cwd), name);
    }
    DWORD room = GetEnvironmentVariableW(L"PATH", NULL, 0);
    wchar_t *path = room ? (wchar_t *)malloc(room * sizeof(wchar_t)) : NULL, *found = NULL;
    if (path && GetEnvironmentVariableW(L"PATH", path, room) < room) {
        for (wchar_t *at = path; at && !found;) {
            wchar_t *end = wcschr(at, ';');
            size_t n = end ? (size_t)(end - at) : wcslen(at);
            wchar_t *dir = at;
            at = end ? end + 1 : NULL;
            /* (a directory may be between quotes) */
            if (n > 1 && dir[0] == '"' && dir[n - 1] == '"') dir++, n -= 2;
            if (n) found = program_in(dir, n, name);
        }
    }
    free(path);
    return found;
}

static int by_name(const void *a, const void *b) {
    const wchar_t *x = *(wchar_t *const *)a, *y = *(wchar_t *const *)b;
    const wchar_t *i = wcschr(x + 1, '='), *j = wcschr(y + 1, '=');
    return CompareStringOrdinal(x, i ? (int)(i - x) : -1, y, j ? (int)(j - y) : -1, TRUE) - CSTR_EQUAL;
}

/* This process's variables with the `m` of `env` (`K=V`, each ended by a
 * NUL) set over them, in the order Windows wants; NULL for no change. */
static wchar_t *environment_with(const char *env, int64_t m) {
    if (!m) return NULL;
    wchar_t *own = GetEnvironmentStringsW();
    size_t n = 0;
    for (const wchar_t *s = own; s && *s; s += wcslen(s) + 1) n++;
    wchar_t **all = (wchar_t **)calloc(n + (size_t)m, sizeof(wchar_t *));
    if (!all) pat_panic_msg("out of memory");
    size_t k = 0;
    for (int64_t i = 0; i < m; i++, env += strlen(env) + 1) {
        wchar_t *v = wide_of(env);
        /* (a name that is there twice, as Windows compares them, has its
         * last value) */
        size_t j = 0;
        while (j < k && by_name(&all[j], &v) != 0) j++;
        if (j < k) free(all[j]);
        else k++;
        all[j] = v;
    }
    size_t set = k;
    for (wchar_t *s = own; s && *s; s += wcslen(s) + 1) {
        size_t j = 0;
        while (j < set && by_name(&all[j], &s) != 0) j++;
        if (j == set) all[k++] = s;
    }
    wchar_t **sorted = (wchar_t **)malloc(k * sizeof(wchar_t *));
    if (!sorted) pat_panic_msg("out of memory");
    memcpy(sorted, all, k * sizeof(wchar_t *));
    qsort(sorted, k, sizeof(wchar_t *), by_name);
    Text t = { 0 };
    for (size_t i = 0; i < k; i++) text_add(&t, sorted[i], wcslen(sorted[i]) + 1);
    text_char(&t, 0, 1);
    for (size_t i = 0; i < set; i++) free(all[i]);
    free(sorted);
    free(all);
    FreeEnvironmentStringsW(own);
    return t.p;
}

/* ----- the children ----- */

/* Those started and not waited for yet: the handle keeps the number from
 * being another process's. `job` holds a child and what it starts
 * (run_process with a time limit). */
typedef struct Child {
    struct Child *next;
    DWORD pid;
    HANDLE process, job;
} Child;
static Child *g_children;
static pthread_mutex_t g_children_mu = PTHREAD_MUTEX_INITIALIZER;

static Child **child_of(int64_t pid) {
    Child **at = &g_children;
    while (*at && (int64_t)(*at)->pid != pid) at = &(*at)->next;
    return at;
}

/* a handle of its own on a child, or NULL */
static HANDLE child_handle(int64_t pid, int of_job) {
    HANDLE h = NULL;
    pthread_mutex_lock(&g_children_mu);
    Child *c = *child_of(pid);
    HANDLE from = !c ? NULL : of_job ? c->job : c->process;
    if (from) DuplicateHandle(GetCurrentProcess(), from, GetCurrentProcess(), &h, 0, FALSE, DUPLICATE_SAME_ACCESS);
    pthread_mutex_unlock(&g_children_mu);
    return h;
}

/* Wait at most `ms` for a child to end: its exit status, and it is let go;
 * -2 when it runs; -1 for no child. */
static int64_t child_wait(int64_t pid, DWORD ms) {
    HANDLE h = child_handle(pid, 0);
    if (!h) return -1;
    DWORD r = WaitForSingleObject(h, ms), code = 0;
    CloseHandle(h);
    if (r == WAIT_TIMEOUT) return -2;
    pthread_mutex_lock(&g_children_mu);
    Child **at = child_of(pid), *c = *at;
    if (c) *at = c->next;
    pthread_mutex_unlock(&g_children_mu);
    if (!c) return -1; /* (another task waited for it too) */
    BOOL known = GetExitCodeProcess(c->process, &code);
    CloseHandle(c->process);
    if (c->job) CloseHandle(c->job);
    free(c);
    return known ? (int64_t)code : -1;
}

enum { STREAM_PIPE = -1, STREAM_OWN = -4096 }; /* platform.c's */
enum { KILLED = 128 }; /* and the signal's number: the status of a child ended by it */

/* What the C runtime of a child finds its descriptors in (STARTUPINFO's
 * lpReserved2, as its `_spawn` functions fill it): their count, a byte of
 * flags for each, a handle for each. */
static BYTE *numbers_for(const int64_t *keep, const HANDLE *kept, int64_t n, WORD *size) {
    int64_t top = 0;
    for (int64_t i = 0; i < n; i++)
        if (!is_socket(keep[i]) && keep[i] + 1 > top) top = keep[i] + 1;
    size_t bytes = sizeof(int) + (size_t)top * (1 + sizeof(HANDLE));
    *size = 0;
    if (!top || bytes > 0xFFFF) return NULL;
    BYTE *all = (BYTE *)calloc(1, bytes);
    if (!all) pat_panic_msg("out of memory");
    int count = (int)top;
    memcpy(all, &count, sizeof count);
    BYTE *flags = all + sizeof count, *handles = flags + top;
    memset(handles, 0xFF, (size_t)top * sizeof(HANDLE)); /* INVALID_HANDLE_VALUE */
    for (int64_t i = 0; i < n; i++) {
        if (is_socket(keep[i])) continue;
        DWORD type = GetFileType(kept[i]);
        flags[keep[i]] = (BYTE)(1 /* open */ | (type == FILE_TYPE_PIPE ? 8 : type == FILE_TYPE_CHAR ? 0x40 : 0));
        memcpy(handles + (size_t)keep[i] * sizeof(HANDLE), &kept[i], sizeof(HANDLE));
    }
    *size = (WORD)bytes;
    return all;
}

/* a copy of a handle that a child can have */
static HANDLE for_child(HANDLE h) {
    HANDLE copy = NULL;
    return h && DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &copy, 0, TRUE, DUPLICATE_SAME_ACCESS) ? copy : NULL;
}

/* A socket is given to a child under its own number, its handle's: it can be
 * inherited meanwhile, one start at a time. */
static pthread_mutex_t g_sockets_mu = PTHREAD_MUTEX_INITIALIZER;

static DWORD create(const wchar_t *program, wchar_t *line, const wchar_t *cwd, wchar_t *env, const HANDLE *std, HANDLE *handles, DWORD count, BYTE *numbers, WORD size, HANDLE job, PROCESS_INFORMATION *made) {
    STARTUPINFOEXW s;
    memset(&s, 0, sizeof s);
    s.StartupInfo.cb = sizeof s;
    s.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    s.StartupInfo.hStdInput = std[0];
    s.StartupInfo.hStdOutput = std[1];
    s.StartupInfo.hStdError = std[2];
    s.StartupInfo.lpReserved2 = numbers;
    s.StartupInfo.cbReserved2 = size;
    SIZE_T room = 0;
    InitializeProcThreadAttributeList(NULL, 2, 0, &room);
    s.lpAttributeList = (LPPROC_THREAD_ATTRIBUTE_LIST)malloc(room);
    if (!s.lpAttributeList) pat_panic_msg("out of memory");
    DWORD e = 0;
    if (!InitializeProcThreadAttributeList(s.lpAttributeList, 2, 0, &room)) {
        e = GetLastError();
        free(s.lpAttributeList);
        return e;
    }
    /* the handles the child has: these, and no other that can be inherited */
    if (count && !UpdateProcThreadAttribute(s.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles, count * sizeof(HANDLE), NULL, NULL)) e = GetLastError();
    if (!e && job && !UpdateProcThreadAttribute(s.lpAttributeList, 0, 0x0002000D /* PROC_THREAD_ATTRIBUTE_JOB_LIST */, &job, sizeof job, NULL, NULL)) e = GetLastError();
    /* (a program without a console starts one without a window) */
    DWORD how = EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | (GetConsoleCP() ? 0 : CREATE_NO_WINDOW);
    if (!e && !CreateProcessW(program, line, NULL, NULL, count > 0, how, env, *cwd ? cwd : NULL, &s.StartupInfo, made)) e = GetLastError();
    DeleteProcThreadAttributeList(s.lpAttributeList);
    free(s.lpAttributeList);
    return e;
}

/* platform.c's proc_spawn. With `group`, a job holds the child and what it
 * starts. */
static int64_t proc_spawn(const char *args, const char *cwd, const char *env, const int64_t *keep, int64_t nkeep, int64_t *out, int group) {
    HANDLE ours[3] = { NULL, NULL, NULL }, std[3] = { NULL, NULL, NULL };
    int64_t argc = out[0];
    DWORD e = 0;
    HANDLE *handles = (HANDLE *)calloc((size_t)nkeep + 3, sizeof(HANDLE)), *kept = (HANDLE *)calloc((size_t)nkeep + 1, sizeof(HANDLE));
    wchar_t **argv = (wchar_t **)calloc((size_t)argc + 1, sizeof(wchar_t *));
    if (!handles || !kept || !argv) pat_panic_msg("out of memory");
    for (int64_t i = 0; i < argc; i++, args += strlen(args) + 1) argv[i] = wide_of(args);
    wchar_t *dir = wide_of(cwd ? cwd : ""), *program = find_program(argv[0], dir);
    Text line = { 0 };
    if (!program) e = ERROR_FILE_NOT_FOUND;
    else if (_wcsicmp(extension_of(program), L".bat") == 0 || _wcsicmp(extension_of(program), L".cmd") == 0) {
        e = batch_line(&line, program, argv + 1, argc - 1);
        wchar_t cmd[MAX_PATH + 16];
        wcscpy(cmd + GetSystemDirectoryW(cmd, MAX_PATH), L"\\cmd.exe");
        free(program);
        program = _wcsdup(cmd);
    } else {
        /* (the program's name has other rules: no `"` is in a file's) */
        text_char(&line, '"', 1);
        text_add(&line, argv[0], wcslen(argv[0]));
        text_char(&line, '"', 1);
        for (int64_t i = 1; i < argc; i++) add_argument(&line, argv[i], 0);
    }
    DWORD count = 0;
    for (int i = 0; i < 3 && !e; i++) {
        HANDLE theirs = NULL;
        if (out[2 + i] == STREAM_PIPE) {
            if (!(i ? CreatePipe(&ours[i], &theirs, NULL, 65536) : CreatePipe(&theirs, &ours[i], NULL, 65536)) || !SetHandleInformation(theirs, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT)) e = GetLastError();
        } else {
            /* (one that this process has not, the child has not either) */
            theirs = for_child(handle_of(out[2 + i] >= 0 ? (int)out[2 + i] : i));
            if (!theirs && out[2 + i] >= 0) e = EBADF;
        }
        std[i] = theirs;
        if (theirs) handles[count++] = theirs;
    }
    int sockets = 0;
    for (int64_t k = 0; k < nkeep && !e; k++) {
        int again = 0;
        for (int64_t j = 0; j < k; j++) again = again || keep[j] == keep[k];
        if (is_socket(keep[k])) {
            kept[k] = (HANDLE)socket_of(keep[k]);
            if (!sockets++) pthread_mutex_lock(&g_sockets_mu);
            if (!SetHandleInformation(kept[k], HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT)) e = EBADF, kept[k] = NULL;
        } else {
            kept[k] = for_child(handle_of((int)keep[k]));
            if (!kept[k]) e = EBADF;
        }
        if (kept[k] && !(again && is_socket(keep[k]))) handles[count++] = kept[k];
    }
    PROCESS_INFORMATION made;
    Child *c = (Child *)calloc(1, sizeof(Child));
    if (!c) pat_panic_msg("out of memory");
    if (!e && group && !(c->job = CreateJobObjectW(NULL, NULL))) e = GetLastError();
    int ends[3] = { -1, -1, -1 };
    for (int i = 0; i < 3 && !e; i++) {
        if (!ours[i]) continue;
        ends[i] = number_of(ours[i], i ? _O_RDONLY : 0);
        ours[i] = NULL;
        if (ends[i] < 0) e = ERROR_TOO_MANY_OPEN_FILES;
    }
    if (!e) {
        wchar_t *vars = environment_with(env, out[1]);
        WORD size;
        BYTE *numbers = numbers_for(keep, kept, nkeep, &size);
        e = create(program, line.p, dir, vars, std, handles, count, numbers, size, c->job, &made);
        free(numbers);
        free(vars);
    }
    for (int64_t k = 0; k < nkeep; k++) {
        if (!kept[k]) continue;
        if (is_socket(keep[k])) SetHandleInformation(kept[k], HANDLE_FLAG_INHERIT, 0);
        else CloseHandle(kept[k]);
    }
    if (sockets) pthread_mutex_unlock(&g_sockets_mu);
    for (int i = 0; i < 3; i++) {
        if (std[i]) CloseHandle(std[i]);
        if (ours[i]) CloseHandle(ours[i]);
        if (e && ends[i] >= 0) pat_win_close(ends[i]);
    }
    for (int64_t i = 0; i < argc; i++) free(argv[i]);
    free(argv), free(dir), free(program), free(line.p), free(handles), free(kept);
    if (e) {
        if (c->job) CloseHandle(c->job);
        free(c);
        return e;
    }
    CloseHandle(made.hThread);
    c->pid = made.dwProcessId;
    c->process = made.hProcess;
    pthread_mutex_lock(&g_children_mu);
    c->next = g_children;
    g_children = c;
    pthread_mutex_unlock(&g_children_mu);
    out[0] = c->pid;
    for (int i = 0; i < 3; i++) out[1 + i] = ends[i];
    return 0;
}

int64_t pat_proc_spawn_fds(const char *args, const char *cwd, const char *env, const int64_t *keep, int64_t nkeep, int64_t *out) { return proc_spawn(args, cwd, env, keep, nkeep, out, 0); }
int64_t pat_proc_spawn_group(const char *args, const char *cwd, const char *env, const int64_t *keep, int64_t nkeep, int64_t *out) { return proc_spawn(args, cwd, env, keep, nkeep, out, 1); }

int64_t pat_proc_start_piped(const char *args, int64_t count, int64_t *io) {
    int64_t w[5] = { count, 0, io[0], io[1], io[2] };
    int64_t e = proc_spawn(args, "", "", NULL, 0, w, 0);
    if (!e) memcpy(io, w, 4 * sizeof *io);
    return e;
}

int64_t pat_proc_start(const char *args, int64_t count, int64_t *io) {
    int64_t w[4] = { io[0], io[1], io[2], 0 };
    int64_t e = pat_proc_start_piped(args, count, w);
    io[0] = w[0];
    return e;
}

void *pat_fdopen(int64_t fd, const char *mode);
int64_t pat_proc_open(const char *args, int64_t count, int64_t *io) {
    int64_t e = pat_proc_start_piped(args, count, io);
    for (int i = 1; i < 4 && !e; i++) {
        void *f = io[i] < 0 ? NULL : pat_fdopen(io[i], i == 1 ? "w" : "r");
        if (!f && io[i] >= 0) pat_panic_msg("out of memory");
        io[i] = (int64_t)(intptr_t)f;
    }
    return e;
}

int64_t pat_proc_wait(int64_t pid) { return child_wait(pid, INFINITE); }
int64_t pat_proc_poll(int64_t pid) { return child_wait(pid, 0); }
int64_t pat_proc_wait_for(int64_t pid, int64_t ms) { return child_wait(pid, ms <= 0 ? 0 : ms > 0x7FFFFFFF ? 0x7FFFFFFF : (DWORD)ms); }

/* Windows has no signals: a process is ended, with the status a signal's
 * end has on the other systems. */
static int64_t end_child(int64_t pid, UINT status) {
    HANDLE h = child_handle(pid, 0);
    if (!h) return -1;
    TerminateProcess(h, status); /* (it may have ended) */
    CloseHandle(h);
    return 0;
}
int64_t pat_proc_kill(int64_t pid) { return end_child(pid, KILLED + 9); }
int64_t pat_proc_signal(int64_t pid, int64_t sig);
int64_t pat_proc_interrupt(int64_t pid) { return pat_proc_signal(pid, 2) ? -1 : 0; }

int64_t pat_proc_signal(int64_t pid, int64_t sig) {
    /* the signals that end a process that does nothing about them: HUP, INT,
     * QUIT, ABRT, KILL, TERM */
    if (pid <= 0 || (sig && !(sig > 0 && sig < 16 && (1 << sig & (1 << 1 | 1 << 2 | 1 << 3 | 1 << 6 | 1 << 9 | 1 << 15))))) return ERROR_NOT_SUPPORTED;
    HANDLE h = child_handle(pid, 0);
    if (h) {
        CloseHandle(h);
        return sig ? (end_child(pid, (UINT)(KILLED + sig)), 0) : 0;
    }
    /* (Windows takes a number that is not one, 4 apart, for the one under it) */
    if (pid > 0xFFFFFFFF || pid % 4) return ERROR_INVALID_PARAMETER;
    h = OpenProcess(SYNCHRONIZE | (sig ? PROCESS_TERMINATE : 0), FALSE, (DWORD)pid);
    if (!h) {
        DWORD e = GetLastError();
        return e == ERROR_ACCESS_DENIED && !sig ? 0 : e; /* (another user's is there) */
    }
    int64_t e = 0;
    if (WaitForSingleObject(h, 0) == WAIT_OBJECT_0) e = ERROR_INVALID_PARAMETER; /* (it ended) */
    else if (sig && !TerminateProcess(h, (UINT)(KILLED + sig))) e = GetLastError();
    CloseHandle(h);
    return e;
}

int64_t pat_proc_setsid(void) { return -ERROR_NOT_SUPPORTED; }

/* ----- run_process ----- */

/* One stream of a child, in a thread of the pool: what it writes is read to
 * its end, or what it reads is written. */
typedef struct {
    HANDLE pipe, thread, done;
    char *p;
    size_t n, room;
    int write;
    DWORD error;
    LONG state, stop; /* state: 0 before it runs, 1 in it, 2 after, 3 when it
                          touches nothing of this any more */
} Stream;

static DWORD WINAPI stream_run(void *with) {
    Stream *s = (Stream *)with;
    DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &s->thread, 0, FALSE, DUPLICATE_SAME_ACCESS);
    InterlockedExchange(&s->state, 1);
    for (size_t at = 0; !InterlockedCompareExchange(&s->stop, 0, 0);) {
        DWORD k = 0;
        if (s->write) {
            if (at == s->n || !WriteFile(s->pipe, s->p + at, s->n - at > 65536 ? 65536 : (DWORD)(s->n - at), &k, NULL)) break; /* (the rest is dropped) */
            at += k;
            continue;
        }
        if (s->room - s->n < 65536) {
            s->room = s->room ? s->room * 2 : 65536;
            s->p = (char *)realloc(s->p, s->room);
            if (!s->p) pat_panic_msg("out of memory");
        }
        if (!ReadFile(s->pipe, s->p + s->n, (DWORD)(s->room - s->n > 0x40000000 ? 0x40000000 : s->room - s->n), &k, NULL)) {
            DWORD e = GetLastError();
            s->error = e == ERROR_BROKEN_PIPE ? 0 : e;
            break;
        }
        s->n += k;
    }
    /* (the end of the child's input) */
    CloseHandle(s->pipe);
    InterlockedExchange(&s->state, 2);
    SetEvent(s->done);
    InterlockedExchange(&s->state, 3);
    return 0;
}

int64_t pat_proc_communicate(int64_t pid, const int64_t *io, int64_t *out) {
    ULONGLONG start = GetTickCount64(), limit = io[5] > 0 ? (ULONGLONG)io[5] : 0;
    Stream s[3];
    HANDLE done = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!done) pat_panic_msg("RuntimeError: too many handles are open");
    memset(s, 0, sizeof s);
    for (int i = 0; i < 3; i++) {
        /* (the thread has the handle alone: its end closes it) */
        HANDLE h = handle_of((int)io[i]);
        DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &s[i].pipe, 0, FALSE, DUPLICATE_SAME_ACCESS);
        pat_win_close((int)io[i]);
        s[i].done = done;
    }
    s[0].write = 1;
    s[0].p = (char *)(intptr_t)io[3];
    s[0].n = (size_t)io[4];
    if (!s[0].n) {
        CloseHandle(s[0].pipe);
        s[0].state = 3;
    }
    for (int i = 0; i < 3; i++)
        if (!s[i].state) pat_win_in_pool(stream_run, &s[i]);
    int timed_out = 0;
    DWORD e = 0;
    for (;;) {
        int left = 0;
        for (int i = 0; i < 3; i++) {
            if (InterlockedCompareExchange(&s[i].state, 2, 2) < 2) left++;
            else if (s[i].error) e = s[i].error;
        }
        if (!left || e || timed_out) break;
        ULONGLONG spent = GetTickCount64() - start;
        DWORD ms = !limit ? INFINITE : spent >= limit ? 0 : limit - spent > 0x7FFFFFFF ? 0x7FFFFFFF : (DWORD)(limit - spent);
        if (WaitForSingleObject(done, ms) == WAIT_TIMEOUT) timed_out = 1;
    }
    int64_t status = -1;
    if (!e && !timed_out) {
        ULONGLONG spent = GetTickCount64() - start;
        status = limit ? pat_proc_wait_for(pid, spent < limit ? (int64_t)(limit - spent) : 0) : pat_proc_wait(pid);
        timed_out = status == -2;
    }
    if (e || timed_out) {
        HANDLE job = child_handle(pid, 1);
        if (job) {
            TerminateJobObject(job, KILLED + 9);
            CloseHandle(job);
        }
        pat_proc_kill(pid);
        pat_proc_wait(pid);
        status = -1;
    }
    for (int i = 0; i < 3; i++) {
        InterlockedExchange(&s[i].stop, 1);
        while (InterlockedCompareExchange(&s[i].state, 3, 3) != 3) {
            if (InterlockedCompareExchange(&s[i].state, 1, 1) == 1) CancelSynchronousIo(s[i].thread);
            WaitForSingleObject(done, 1);
        }
        if (s[i].thread) CloseHandle(s[i].thread);
    }
    CloseHandle(done);
    out[0] = status;
    out[1] = out[2] = out[3] = out[4] = 0;
    if (e || timed_out) {
        free(s[1].p);
        free(s[2].p);
        return timed_out ? -1 : (int64_t)e;
    }
    out[1] = (int64_t)(intptr_t)s[1].p;
    out[2] = (int64_t)s[1].n;
    out[3] = (int64_t)(intptr_t)s[2].p;
    out[4] = (int64_t)s[2].n;
    return 0;
}

int pat_win_kill(int pid, int sig) {
    int64_t e = pat_proc_signal(pid, sig);
    return e ? failed_with((DWORD)e) : 0;
}
