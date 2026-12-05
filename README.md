# pat

pat is a compiled, efficient programming language with Python-like syntax
and Rust-style ownership. Source files use the `.pat` extension. The
language is statically typed with inference, has no garbage collector, and
treats memory as part of the type system: values are moved, borrowed, or
copied explicitly.

```console
$ git clone https://github.com/pat-language/pat.git
$ cd pat && cargo build --release
$ ./target/release/pat run examples/fizzbuzz.pat
1
2
Fizz
4
Buzz
...
```

## Features

- **Python-like syntax**: significant indentation, `def`/`class`/`for`/
  `while`, f-strings, comprehensions, `match`/`case`. One canonical
  formatter, `patfmt`, settles layout questions.
- **Rust-style memory**: ownership and borrowing, `move`, `.clone()`,
  `Copy` for plain data; `Arc`/`Rc`/`Mutex` as explicit escape hatches.
  No GC. A borrow checker rejects use-after-move at compile time.
- **Static types with inference**: `var x = 1` infers `int`; annotations
  pin generics (`var xs: list[float] = []`). Fixed-width ints (`int8` …
  `uint64`), one float type (`float` = 64-bit), `simd[T, N]` vectors.
- **Classes and enums, no inheritance**: a `class` is a nominal product
  type with owned fields; `enum` for sum types. Methods and operator
  overloads (`@trait(Add) def __add__` …) are declared in the type's body,
  so trait coherence holds by construction.
- **Errors**: declared errors (`throws`/`raise`/`except`) for expected
  failures, `panic` for faults, and the value channel (`Option`/`Result`)
  for lookups and fallible operations.
- **Concurrency**: `spawn` starts a task on a thread pool (`par_map`,
  `spawn_blocking`, `@send` values cross threads), `async`/`await` are
  zero-cost futures for I/O-bound work, channels and `std.sync`
  primitives for coordination.
- **Systems features**: `unsafe` blocks with raw `ptr[T]`, `extern "C"`
  FFI, and `export` + cdylib/staticlib to expose pat code to C. A `std.gpu`
  module compiles `@kernel` functions to WGSL (via wgpu) for GPU compute.
- **Mandatory docstrings**: every module, function, class, enum and trait
  documents itself with a template-checked docstring; the lint reports
  missing or stale ones.
- **Tooling**: interpreter (the reference semantics), an in-memory JIT
  REPL, `patc` compiler (Cranelift, with LLVM and wasm backends), `patfmt`
  formatter, `pat-lsp` language server, editor extensions in `editors/`.

## Quick start

Build the toolchain from source (Rust stable):

```console
$ cargo build --release     # produces pat, patc, patfmt, pat-lsp
```

Run a program, or start the REPL (history persists in `~/.pat_history`,
the last value is bound to `_`):

```console
$ pat run examples/fizzbuzz.pat        # compiled
$ pat run --interp examples/fizzbuzz.pat   # interpreted (the reference)
$ pat                               # REPL
```

A small program:

```pat
"""Greetings: a class, a declared error, and a loop."""

class Greeter:
    """Greets by name.

    name: who to greet.
    """
    name: str

def greet(g: Greeter) -> str throws ValueError:
    """Build the greeting.

    g: the greeter.
    returns: the greeting.
    throws ValueError: the name is empty.
    """
    if g.name == "":
        raise ValueError("empty name")
    return "hello, " + g.name + "!"

def main():
    """Greet a few names, skipping the bad one."""
    var names = ["ada", "grace", ""]
    for n in names:
        try:
            print(greet(Greeter(n)))
        except ValueError as e:
            print("skipped: " + e.message())
```

More in [`examples/`](examples) (40+ programs: concurrency, FFI, GPU,
numerics, pystone…).

## Commands

| Command | What it does |
| --- | --- |
| `pat run [--interp] <file.pat> [args]` | run a program (JIT-compiled by default, `--interp` interprets) |
| `pat` / `pat repl [--interp]` | interactive REPL |
| `pat new <name>` | scaffold a project (`pat.toml`, `src/`, `tests/`) |
| `pat build [--release] [--target x86_64-linux]` | compile the current project to `target/` (a cross target: `target/<triple>/`, spec/tooling.md) |
| `pat check` | type-check without running |
| `pat test [--interp] [files]` | run the `test_*` functions |
| `pat fmt` | format with `patfmt` |
| `patc <file.pat> -o <out> [--release] [--lib] [--pymodule] [--link <name>] [--target wasm\|x86_64-linux\|aarch64-linux]` | compile a single file |

## Projects

A pat project is a directory with a `pat.toml` manifest:

```toml
[package]
name = "myapp"
entry = "src/main.pat"
description = "What it does."

[pat]
commit = "4af8888"        # the pat commit this project pins (pat warns on mismatch)

[dependencies]
patcli = { path = "../patcli/src" }

[build]
release = "true"
no_overflow_checks = "false"
link = ["m"]              # extern C libraries
```

The package lives in `src/`, tests in `tests/` (its own mini-project
depending on `../src`). `pat run`/`build`/`check`/`test` operate on the
project found from the current directory.

## Standard library

The prelude (`list`, `dict`, `set`, `str`, `Option`, `Result`, …) plus
`std.*` modules: `args`, `array` (ndarray-style, `inv`, matrix power),
`crypto`, `csv`, `dataframe`, `datetime`, `fmt`, `fs`, `future`, `gpu`,
`gz`, `json`, `net`, `parquet`, `plot`, `process`, `re`, `stats`, `sync`,
`task`.
See [`spec/stdlib.md`](spec/stdlib.md).

`std.dataframe` is a columnar DataFrame (CSV read, filter, group-by-agg,
join, sort/head) with the hot kernels in C in the runtime, parallel over
the task pool. On the 10M-row benchmark in [`bench/dataframe/`](bench/dataframe)
it runs within a small factor of polars (`patc --release`: 2.4–5× per
op; see `bench/RESULTS.md` and `docs/design/dataframe.md`).

## Repository layout

```
├── src/        the compiler: lexer, parser, HIR, checker, MIR, LIR, backends
├── runtime/    the C runtime and the pat standard library (runtime/std, runtime/core)
├── spec/       the language specification (grammar, types, ownership, stdlib, style, tooling)
├── examples/   runnable example programs
├── tests/      the compiler's test suite (Rust) and CLI tests
├── docs/       book (docs/book/fr), design notes, logo
├── bench/      benchmarks (pystone, kmer, fastq, dataframe engines vs polars…)
└── tools/      sweep.sh (run every example in every mode), full_check.sh, gpu_check.sh
```

## Development

```console
$ cargo test --release        # 500+ unit + CLI tests
$ tools/sweep.sh              # run all examples: interpreter vs JIT vs compiled
$ ASAN=1 tools/sweep.sh       # same, with the runtime under AddressSanitizer
```

The interpreter (`pat run --interp`, `pat repl --interp`) is the reference
semantics; the sweep checks the compiled backends against it.

## Documentation

- [`spec/`](spec) — grammar, type system, ownership, stdlib, style guide, tooling
- [`ROADMAP.md`](ROADMAP.md) — locked design decisions and what's next
- [`docs/book/fr/`](docs/book/fr) — the book (French for now)
- [`THIRD_PARTY.md`](THIRD_PARTY.md) — vendored code and data under their own licences

## Status

v0.7.1 — early release: the core language, ownership model, concurrency,
FFI and tooling are in place and tested; the stdlib covers data frames,
plots, statistics, JSON, dates, cryptography and processes; NumPy arrays
cross the Python boundary both ways; programs compile to wasm and run in
a browser; GPU support is growing. See the [roadmap](ROADMAP.md) (its Releases section lists
what changed in each version).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or
  <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or
  <http://opensource.org/licenses/MIT>)

at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the work by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.
