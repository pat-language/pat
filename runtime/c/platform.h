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

/* Sockets, child processes, pseudo-terminals and libpython: WASI has none
 * of them, and Windows none yet (win.c says so where one is used). */
#if !defined(__wasi__) && !defined(_WIN32)
#define PAT_POSIX
#endif

/* One thread runs everything (context.h; wasm with tasks, channels, async
 * and generators, src/codegen/wasm.rs): the pool's threads are green
 * threads there, so the pthread calls below are the green ones: a mutex or
 * a condition waited on lets the other green threads run. */
#ifdef PAT_ONE_THREAD
#include <poll.h>
int gt_create(pthread_t *th, const pthread_attr_t *attr, void *(*fn)(void *), void *arg);
int gt_detach(pthread_t th);
int gt_attr_init(pthread_attr_t *a);
int gt_attr_destroy(pthread_attr_t *a);
int gt_attr_setstacksize(pthread_attr_t *a, size_t n);
int gt_mutex_init(pthread_mutex_t *m, const pthread_mutexattr_t *a);
int gt_mutex_destroy(pthread_mutex_t *m);
int gt_mutex_lock(pthread_mutex_t *m);
int gt_mutex_unlock(pthread_mutex_t *m);
int gt_cond_init(pthread_cond_t *c, const pthread_condattr_t *a);
int gt_cond_destroy(pthread_cond_t *c);
int gt_cond_wait(pthread_cond_t *c, pthread_mutex_t *m);
int gt_cond_timedwait(pthread_cond_t *c, pthread_mutex_t *m, const struct timespec *until);
int gt_cond_signal(pthread_cond_t *c);
int gt_cond_broadcast(pthread_cond_t *c);
int gt_rwlock_init(pthread_rwlock_t *l, const pthread_rwlockattr_t *a);
int gt_rwlock_rdlock(pthread_rwlock_t *l);
int gt_rwlock_wrlock(pthread_rwlock_t *l);
int gt_rwlock_unlock(pthread_rwlock_t *l);
#define pthread_create gt_create
#define pthread_detach gt_detach
#define pthread_attr_init gt_attr_init
#define pthread_attr_destroy gt_attr_destroy
#define pthread_attr_setstacksize gt_attr_setstacksize
#define pthread_mutex_init gt_mutex_init
#define pthread_mutex_destroy gt_mutex_destroy
#define pthread_mutex_lock gt_mutex_lock
#define pthread_mutex_unlock gt_mutex_unlock
#define pthread_cond_init gt_cond_init
#define pthread_cond_destroy gt_cond_destroy
#define pthread_cond_wait gt_cond_wait
#define pthread_cond_timedwait gt_cond_timedwait
#define pthread_cond_signal gt_cond_signal
#define pthread_cond_broadcast gt_cond_broadcast
#define pthread_rwlock_init gt_rwlock_init
#define pthread_rwlock_rdlock gt_rwlock_rdlock
#define pthread_rwlock_wrlock gt_rwlock_wrlock
#define pthread_rwlock_unlock gt_rwlock_unlock
#endif

#endif /* PAT_RUNTIME_PLATFORM_H */
