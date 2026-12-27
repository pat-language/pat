# The C runtime's layers

| File in `runtime/c` | What it holds | What it uses |
|---|---|---|
| `core.c` (with `internal.h`, `text.h`) | the value model: boxes, reference counts, collections, dispatch, display, panics | the symbols of `freestanding/symbols.txt` |
| `platform.c`, `platform.h` | threads, tasks, the async executor, generators, channels, locks, files, sockets, processes, the entry point | the operating system |
| `dataframe.c` | std.dataframe's kernels | threads and files |
| `math.c`, `erfinv.c`, `runtime/vendor/core-math` | correctly rounded float functions | the C library's math |
| `tls.c`, `runtime/vendor/mbedtls` | std.net's TLS | sockets |

`core.c` knows no operating system. It includes `internal.h`, `text.h` and
the standard headers `runtime/c/freestanding` has a version of, and it
reaches the rest through functions declared in `internal.h`: the console,
the end of the process, one lock, and the `pat_ext_*` hooks for the boxes
`platform.c` owns. Its start is `pat_core_init`, before the first box; the
program's `pat_init` and `pat_main` come after.

## The core on a target without an operating system

```console
$ clang --target=aarch64-none-elf -ffreestanding -nostdlibinc -DPAT_FREESTANDING \
    -O2 -I runtime/c/freestanding -c runtime/c/core.c -o core.o
```

`PAT_FREESTANDING` says that one core runs everything: a thread-local is
then a plain variable. The headers in `runtime/c/freestanding` declare the
C library's functions the core calls; the target provides them, and every
other symbol of `runtime/c/freestanding/symbols.txt`. Every other build uses the
system's headers.

`tests/freestanding_core.rs` compiles the core for `aarch64-none-elf` and
`x86_64-none-elf` and compares the symbols its object leaves undefined with
the list, both ways. A new need of the core goes behind a function of
`platform.c`; it enters the list when every such target is to provide it.
The test needs a clang (`cc` on macOS, the `clang` package on Linux).
