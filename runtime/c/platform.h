/* pat runtime: what the platform layer (platform.c), tasks (tasks.h) and
 * std.dataframe's kernels (dataframe.c) share beyond internal.h: the
 * system's headers, and the names of the threads' functions. core.c, which
 * knows no operating system, does not include this. */
#ifndef PAT_RUNTIME_PLATFORM_H
#define PAT_RUNTIME_PLATFORM_H

#include <stdio.h>
#include <pthread.h>
#ifdef _WIN32
#include <locale.h>
#include <regex.h>
#include "win.h" /* the headers' part below */
#else
#include <unistd.h>
#include <errno.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <time.h>
#include <regex.h>
#include <locale.h>
#ifndef __wasi__
#include <zlib.h>
#include <dlfcn.h>
#include <netdb.h>
#include <poll.h>
#include <sys/mman.h>
#if defined(__linux__) && defined(__GLIBC__)
#include <malloc.h>
#endif
#include <sys/socket.h>
#include <sys/un.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <arpa/inet.h>
#endif
#endif /* !_WIN32 */
#include "internal.h"

/* Sockets, child processes, pseudo-terminals and libpython as POSIX has
 * them: WASI has none of them, and Windows its own (win_net.c, win_proc.c;
 * win_refused.c says which it has not yet). */
#if !defined(__wasi__) && !defined(_WIN32)
#define PAT_POSIX
#endif

/* One thread runs everything (context.h; wasm with tasks, channels, async
 * and generators, src/codegen/wasm.rs): the pool's threads are green
 * threads there, and pthread's names are the green ones'. */
#ifdef PAT_ONE_THREAD
#include <poll.h>
#include "green.h"
#endif

#endif /* PAT_RUNTIME_PLATFORM_H */
