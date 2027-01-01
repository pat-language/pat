# The C runtime's layers

| File in `runtime/c` | What it holds | What it uses |
|---|---|---|
| `core.c` (with `internal.h`, `text.h`) | the value model: boxes, reference counts, collections, dispatch, display, panics | the symbols of `freestanding/symbols.txt` |
| `context.c`, `context.h` | contexts (a stack of its own for a coroutine, a generator, a green thread), the switch between two, the boundary of a panic | `core.c`, and the system's two functions on stacks |
| `generator.c` | generators | `core.c`, `context.c` |
| `pool.c`, `tasks.h` | std.sync's locks, atomics and channels, the thread pool and its tasks | `core.c`, `context.c`, threads (`platform.h`) |
| `executor.c` | futures, the event loop they run on, `Event` | `pool.c`, `context.c`, the system's `poll` and clock |
| `green.c`, `green.h` | green threads: pthread's names where one thread runs everything, and the one place where the program waits | `context.c`, `poll` or the `ready` of a platform module |
| `platform.c`, `platform.h` | files, sockets, processes, the clocks, the entry point; the threads' functions by their names | the operating system |
| `win.c`, `win_net.c`, `win_proc.c`, `win_certs.c`, `win.h`, `win_own.h`, `win_jump.h`, `win_refused.c`, `win_math.c`, `tre` | Windows's part of the platform (below) | Win32, Winsock, MinGW-w64's C library and winpthreads |
| `gz_deflate.c`, `gz_inflate.c` | std.gzip in memory | `core.c`, zlib |
| `dataframe.c` | std.dataframe's kernels | threads and files |
| `math.c`, `erfinv.c`, `runtime/vendor/core-math` | correctly rounded float functions | the C library's math |
| `tls.c`, `runtime/vendor/mbedtls` | std.net's TLS | sockets |

`core.c` knows no operating system. It includes `internal.h`, `text.h` and
the standard headers `runtime/c/freestanding` has a version of, and it
reaches the rest through functions declared in `internal.h`: the console,
the end of the process, one lock, and the `pat_ext_*` hooks for the boxes
of `pool.c`, `executor.c` and `generator.c`. Its start is `pat_core_init`,
before the first box; the program's `pat_init` and `pat_main` come after.

## Contexts

`context.c` switches between two stacks (`pat_coro_switch`), makes a stack's
first context, whose first switch enters a function with its argument
(`pat_context_on`), and keeps up to 16 stacks of finished contexts for the
next ones. A stack comes from the system by `pat_stack_map` and goes back by
`pat_stack_unmap`, which `platform.c` defines (a mapping with a guard page),
or `win.c`, or `freestanding/stacks.c`.
The executor's coroutines, `generator.c` and the green threads stand on it.

A build says what its system has by two names (`context.h`):

- `PAT_ONE_THREAD`: one thread runs everything, and the pool's threads are
  green threads on it (`green.c`), each a context;
- `PAT_ASYNCIFY`: Binaryen's asyncify switches the contexts, and a panic
  under a boundary leaves its context, where the others `longjmp`.

wasm with tasks, channels, async or generators defines both; a wasm build
without them has no context. `PAT_FREESTANDING` implies `PAT_ONE_THREAD`, with
the switch of `context.c`.

## One thread

`green.h` gives pthread's names to green threads, so that `pool.c` is one
source for every build. One runs until it waits, and there is one way to
wait, `gt_wait(queue, things, n, until)`: until another thread takes this one
out of a queue (a lock, a condition), until one of n things is there (a file
that can be read or written, a child that ended), or until a time. A lock is
a flag and a queue, handed over to the first that waits; a condition is a
queue; the executor's wait is a `gt_wait` for its descriptors, its first
timer and the end of the tasks its futures wait for.

When no thread can run, `system_ask` asks the system once, for all that they
wait for: `poll` on wasm, the platform module's `ready` on `aarch64-edios`.
With nothing to ask for it is a deadlock, and the main thread's panic. The
threads that wait there are looked at every 64 switches as well, so that
tasks which never wait do not keep them out. A program whose threads only
wait for one another reaches `system_ask` by no name (`gt_ask` is set by the
first wait in the system), and is linked without `ready`.

## Windows

`platform.h` includes `win.h` in the place of the POSIX headers: the same
functions (`open`, `stat`, `opendir`, `fwrite`...) by macros, over those of
`win.c`, so `platform.c` reads the same on every system. Names are UTF-8,
files are bytes, and `errno` is a word of `win.c`'s that holds Windows's
error numbers. `PAT_POSIX` guards the sections of `platform.c` that Windows
and WASI have not. Windows has its own: `win_proc.c` std.process's (child
processes and descriptors), `win_net.c` the sockets, and `win_certs.c` the
roots that `tls.c` trusts. `win_refused.c` has a function for each name that
is left, which panics with the feature it serves.

A descriptor is a number of the C library's, or a socket: its handle plus
2**30 (`PAT_WIN_SOCKET`), which tells the two apart without a table. `poll`
(`pat_win_poll`) makes one wait of both, and of the time: one request to
Winsock's driver for all the sockets (`IOCTL_AFD_POLL`, as libuv, Rust's mio
and wepoll make it; Microsoft does not document it), a thread of the system's
pool for each pipe, in a read of no byte or a flush that ends when the pipe
has data or room, and a high-resolution timer.

A thread's TEB says which stack it runs on, and the system grows that one a
guard page at a time. `pat_coro_switch` saves and restores its three fields
with the registers, `pat_stack_map` commits a stack's top and leaves a guard
page below, and `win_jump.h`'s `longjmp`, which unwinds nothing (compiled
code in memory has no unwind tables), finds the limit of the stack it goes
back to. So an overflow is a stack overflow on every stack.

The C functions whose Windows version differs have another name there
(`src/codegen/win_names.rs`): `write` is `pat_win_write`, `labs` the one of 64 bits.
An executable has no symbols to look up on Windows, so for the code that the
JIT compiles `build.rs` writes a table of the runtime's names and of those
(`pat_win_symbol`); a native build renames them in the program's LIR
(`Module::rename_externs`).

The runtime is compiled twice, over two C libraries: with `pat.exe`, by the
MinGW-w64 gcc that builds it, over msvcrt (`build.rs`); and in each native
build by the clang of pat's folder, over the UCRT (`runtime_sources`,
`src/codegen/mod.rs`). `win_math.c` is the second's alone: `fma` and `fmaf`
rounded once (`fma.h`, the arithmetic of `freestanding/support.c` too) and
`roundeven`; `pat.exe` has them from Rust. `tre/classes.h` holds the classes
of characters of `std.re`, which a test writes from Rust's Unicode tables
(`src/interp/sci.rs`, `tre_tables`).

A program ends by `exit` while the pool's threads run. winpthreads frees its
thread-local index there and aborts in a thread that asks for it after, so
`win.c` gives the program its own `TlsSetValue`, in which that thread waits
for the process to end.

## A target without an operating system

`patc --target aarch64-none` (spec/tooling.md, "A machine without an
operating system"; `src/codegen/freestanding.rs`) archives the program's
object with `core.c`, `math.c`, `erfinv.c`, CORE-MATH and
`freestanding/support.c`, and leaves `platform.c` and `dataframe.c` out.

`support.c` gives the core what `symbols.txt` lists and nobody else
provides there: the C library's functions, the lock, the `pat_ext_*`
hooks (over the table `pat_ext`, an entry for each kind of box, which the
part of the runtime that makes such boxes sets: `generator.c`, `pool.c`,
`executor.c`), and the entry points. Its definitions are
weak, so a program's own take their place. `freestanding/program.txt` lists what is left to the
program's boot code, `freestanding/object.txt` what a program's object
calls outside `core.c` and the float functions.

A program that reaches a function of `platform.c` is refused: the LIR's
call sites are followed from the entry points, and each call that leads
to a function neither the library nor an `extern` block has is reported
at its place in the source.

`aarch64-edios` adds sections of std, each a file of
`freestanding/` with the entry points of `platform.c` it stands for
(`stdin.c`: `pat_stdin_words`; `files.c`: `pat_fs_*`), over the functions that
`freestanding/sections.txt` asks of the system. `streams.c` has what several
share, `pages.c` the stream of a file or of a pipe's end (the sections `files`
and `pipes`). `streams.c` reaches the others through pointers they set when
they are used, so the archive holds the sections its program uses. A new
section is an entry of the target's `sections`, its lines in `sections.txt`,
and its file.

The section `date` (`date.c`) is `pat_time_ns` and `pat_local_utc_offset`, which
is 0. The section `random` (`random.c`) is the C library's `getentropy` that
`runtime/std/crypto.pat` calls, as `pat_random_getentropy`: `name_apart`
(`src/codegen/freestanding.rs`) gives the call that name in the LIR, and the
plain one stays the program's.

The section `stacks` (`stacks.c`: `pat_stack_map`, `pat_stack_unmap`) comes
with `generator.c`, `context.c` and `setjmp.c`, whose `setjmp` and `longjmp`
are in assembly. A panic under a boundary goes back to it through
`pat_panic_caught`, which `core.c` calls before the program's end: `context.c`
defines it, over a weak one of `support.c` that does nothing.

The section `tasks` (`tasks.c`) comes with `pool.c`, `executor.c` and
`green.c`. The other sections ask for a turn through a table, `pat_tasks`,
which the first green thread sets: before a `read`, a `write` or a child's
`wait` they call `wait_for`, which returns at once when no other thread could
run meanwhile. Without a thread the table is empty and the call is made
straight. What the console is given goes the same way (`console_put`,
`pat_console_put` in the program).

`run_process` is `communicate.c`, over the sections `process`, `pipes` and
`tasks`: it waits for its three pipes by `gt_wait`, in a program without tasks
too. It is a file of its own so that a program with pipes and without
`run_process` holds no `green.c`. On the way there, `src/mir_lib.rs`
(`start_plain`) turns a call of `start_process` or `run_process` that leaves
out the directory, the variables, the descriptors and the time limit into one
of a function of `process.pat` that knows none of them: `pat_proc_start` alone
for `pipes = false`, else `pat_proc_open` and `pat_proc_start_piped`, which
`platform.c` has too.

The section `net` (`net.c`) has what `runtime/std/net.pat` calls: the
`pat_sock_*` functions of `platform.c` for TCP, and the C library's own
(`accept`, `recv`, `send`, `close`, `getsockname`, `strerror`) as `pat_net_*`.
`name_apart` gives the calls of `net.pat`, `tls.pat` and `http.pat` (`NET`,
`NET_FILES`) those names, in the LIR, so that the plain ones stay the
program's. The functions answer as a socket that does not block: each
looks at what `ready` says, with no wait, before it moves bytes, and else
fails with error 11. `net.pat` then calls `pat_sock_wait` or
`pat_sock_wait_until`, which wait by `aio_wait_number` (`executor.c`), as a
socket's wait does on the other systems. The texts of the errors that
connections alone have are in `net.c`, the others in `streams.c`.

std.http opens its connections by `tls.pat`, whose `pat_tls_*` functions are
those of `tls.c`, plain TCP included. `http.c` is them without mbedTLS, over
`net.c`: a source that comes with the section `net` and asks nothing more of
the system, a file of its own: a program with TCP alone holds none of it.

What is sealed goes to a client written in pat (`tls13.pat`, over the nine
`tls13_*.pat`, `TLS13_FILES` in `src/codegen/mod.rs`), for the targets whose
`Freestanding::tls_client` names it: those with the section `net`. A program
that has `tls.pat` has these files with it there, and nowhere else
(`library_files_with`). `tls.pat` itself is the same source: while the library
is linked, its calls of `pat_tls_client`, `pat_tls_read` and the others become
calls of `__sealed_client`, `__sealed_read`... (`TlsClient::functions`), which
have the same meaning. Two things are particular to them:

- A handle above 0 is `http.c`'s, for plain TCP, and the functions hand it on
  to `http.c`; one below 0 is the address of a `__Sealed`.
- A write seals its bytes at once, whether or not the socket takes them. So
  `tls.pat` ends each write with `__tls_settle`, which waits here until they
  have left, and does nothing elsewhere.

No other task runs while one of these functions holds a connection: what may
give a turn (`pat_tls_turn`) comes at its end, and the bytes move through
`pat_tls_get` and `pat_tls_put`, which never wait. What the connections share,
the system's authorities, is at an address that `http.c` keeps: the checker
refuses a module's variable that tasks can reach, and there is one thread.

The client's files, and std.crypto's in a program that has the client, are
compiled as a program's (`tls13_file`, `crypto_file`): the library's functions
are always inlined into their callers, and the ciphers inlined into one another
took LLVM minutes. The REPL session, which checks the whole library at once,
leaves them out. The check of what a program reaches refuses `tls_listen` by
its name (`TLS_SERVER`), since std.http leads to the functions under it.

zlib (`runtime/vendor/zlib`: `ZLIB`, `zlib_sources` in
`src/codegen/freestanding.rs`) is no section. A target with files compiles it,
unmodified, for a program whose library code calls one of its functions, which
std.plot and std.gzip do, and the archive takes the objects that the program
needs. It is compiled with its own `Z_PREFIX`, which puts `z_` before its
names, and `name_apart` gives the library's calls those names in the LIR, as
for a socket's: the plain names stay the program's.

- `gzip()` and `gunzip()` are `gz_deflate.c` and `gz_inflate.c`, on every
  system; two files, so that a program that calls one holds half of zlib.
- `gz_open` is zlib's `gzlib.c`, `gzread.c` and `gzwrite.c`. The functions they
  call the system by (`open`, `read`, `write`, `close`, `lseek`) are macros of
  `freestanding/fcntl.h`, for those of `freestanding/gzfile.c`, over the
  section `files`. zlib keeps a file as a C `int`, so `gzfile.c` gives it a
  descriptor of its own for each number of the system. The C library's
  functions that `gz.pat` calls itself (`GZ`: `dup`, `lseek`, `pat_fopen`...)
  are `gzfile.c`'s too, as `pat_gz_dup`...: there `lseek` always fails, which
  has `gz.pat` read every file as it reads a pipe.

`freestanding/sys/types.h` is a header that zlib includes and uses nothing of.
std.plot and std.http write their files with `pat_fs_fopen` and
`pat_stream_write`, as std.fs does.

The system's side is a pat module (spec/tooling.md, "The platform module").
`src/codegen/platform.rs` checks its functions against `sections.txt`,
before the names are linked, and adds to it an `export def pat_sys_NAME`
that calls each. Its object keeps the exports alone; `pat_init` and
`pat_top` are left out, so what they would make is refused: a top-level
statement (`codegen::static_top`), and in the functions the exports reach
every runtime function but `lir::effects::works_early`'s.

An exported function's wrapper runs no initialization on this target: the
boot code does. The top-level statements are a function apart, `pat_top`,
which `pat_ensure_init` calls last; `pat_main` is `main` alone (the
hosted library's split, `BuildCtx::boot_code` beside
`BuildCtx::library`).

An export of a name of `program.txt` or of `support.c`'s weak functions
takes that function's place; `SIGNATURES` (`src/codegen/freestanding.rs`)
holds each C signature, compared with `support.c`'s text. In the LIR an
export's symbol is apart from the C function of its name
(`codegen::own_symbol`): the calls keep C's signature, and the object has
one symbol. Every function carries `"no-builtins"`, so LLVM's loop idioms
make no call of `memset` in the function that defines it.

The LIR module of this target is `natural`: LLVM is told that each access is
at a multiple of its width (hosted IR says `align 1`), and a program's own
`ptr[T]` access is a relaxed atomic (`monotonic`), the same instruction as
a plain one, which LLVM neither narrows, splits nor joins. Library code
that reads words at any byte address (std.table's scanners) is refused.

`tests/freestanding_target.rs` compares the archive's undefined symbols
with `program.txt`, both ways, `support.c`'s functions with the host's C
library, and the float functions compiled with `freestanding`'s headers
with the host's build of them, bit for bit.

## The core alone

```console
$ clang --target=aarch64-none-elf -ffreestanding -nostdlibinc -DPAT_FREESTANDING \
    -O2 -I runtime/c/freestanding -c runtime/c/core.c -o core.o
```

`PAT_FREESTANDING` says that one core runs everything: a thread-local is
then a plain variable. The headers in `runtime/c/freestanding` declare the
C library's functions the core calls. `symbols.txt` lists every symbol
the core needs. Every other build uses the system's headers.

`tests/freestanding_core.rs` compiles the core for `aarch64-none-elf` and
`x86_64-none-elf` and compares the symbols its object leaves undefined with
the list, both ways. A new need of the core goes behind a function of
`platform.c`; it enters the list with a definition in
`support.c`, or a line in `program.txt` when only the kernel can give it.
The test needs a clang (`cc` on macOS, the `clang` package on Linux).
