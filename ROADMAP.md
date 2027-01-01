# pat — roadmap

pat: a compiled, efficient language with Python-like syntax and Rust-style
ownership. Source files use the `.pat` extension.

## Locked decisions

- **Name / extension**: `pat`, `.pat`
- **Classes**: the keyword is `class` (not `struct`). A class is a nominal
  product type with owned fields. Classes never inherit. Methods (`def`)
  and trait operators (`operator` with `@trait(Name)`) are declared in the
  class body; enums get the same treatment. There are no free-floating
  `impl` blocks — a trait can only be implemented where the type is
  defined (coherence by construction). One keyword only; no `struct` alias.

- **Blocks**: no one-line blocks (`if x: return` is rejected). A canonical
  formatter, `patfmt`, is the single source of truth for layout (gofmt
  attitude) — style debates end at the formatter.
- **Operators**: `+ - * / % ** ^ & | << >> < > <= >= == !=` are declared with
  the `operator` keyword inside trait impls (`Add`, `Sub`, `Mul`, `Div`, `Mod`,
  `Pow`, `BitXor`, `BitAnd`, `BitOr`, `Shl`, `Shr`, `Eq`, `Ord`, ...). `a + b`
  desugars to a trait lookup; a missing impl is a compile error naming the
  operator and both types. `**` is exponentiation (Python custom); `^` is
  bitwise xor.
- **FFI**: C first — `extern "C"` blocks (unsafe boundary) wrapped in safe
  stdlib APIs; `export` + cdylib/staticlib to expose pat to C. Python
  interop comes later, built on the C FFI layer.
- **async**: zero-cost futures (`async def` / `await`) — state machines
  compiled into the binary, no allocation on the happy path; a small
  executor only for I/O-bound tasks.
- **Memory**: ownership + borrowing, no GC. `Copy` for plain data,
  `.clone()` for copies, `move` for transfer, `Arc`/`Rc` + `Mutex` as
  explicit escape hatches.
- **Docstrings**: mandatory on every module, function (incl. methods and
  `operator` defs), `class`, `enum`, and `trait` — a string literal as the
  first statement of the suite; a missing one is a compile error (the
  lint). The docstring follows a template tied to the signature
  (spec/style.md): a summary line; `name: meaning` lines for the
  parameters (fields of a class, variants of an enum) in signature
  order, never with types (the signature has them); `returns: meaning`
  when there is a result; `throws Type: when` per declared error. Rule
  (b): no parameters, no result, no errors → the summary alone. `patfmt`
  inserts the missing lines with `TODO` and marks stale ones; the lint
  reports those as warnings.
- **Constructors**: generic constructor calls infer their type arguments
  (`list(1, 2, 3)` is a `list[int]`; there is no explicit `T[args](...)`
  form — decided 2026-10-23: the form looked like it pinned a type and
  did not; the checker rejects `T[args](...)` and names the annotation).
  Empty collections are typed, not `Any`: an empty literal/constructor
  (`[]`, `{}`, `list()`, `dict()`, `set()`) gets a fresh type variable
  that later uses pin at compile time (`var xs = []; xs.append(1)` →
  `list[int]`; a mismatched append is a compile error). When no use
  constrains it, an annotation pins it (`var xs: list[float] = []`).
  `Any` is not a source-level type (an unknown type name resolves to an
  error type), so a dynamically-typed collection is not expressible —
  collections are statically typed, full stop. No `__init__` —
  construction is positional (`Vec2(1.0, 2.0)`), with type arguments
  inferred from the fields. Ad-hoc constructors (named/fallible) are a
  possible later addition.
- **Floats**: one float type, `float` = 64-bit IEEE 754 (a C `double`). No
  `double` type, no `d19.9` literal prefix. If 32-bit floats are needed
  later: explicit-width `float32` type + `float32(x)` conversion.
- **Fixed-width numerics** (decided 2026-10-24, extends *Floats*): the
  explicit-width types are spelled out, NumPy/Go style — `int8`,
  `int16`, `int32`, `int64`, `uint8`, `uint16`, `uint32`, `uint64`,
  `float16`, `bfloat16`, `float32`, `float64` — not `i32`/`f32`. One
  spelling only, no short aliases. `int` and `float` stay the defaults
  and are the same types as `int64` and `float64`. No literal suffixes:
  a literal takes the expected type, otherwise an explicit conversion
  (`uint8(3)`, `float32(x)`). No implicit coercion between widths.
  Arithmetic panics on overflow at every width; wrapping arithmetic
  (hashes, k-mer rolling) is explicit (`a.wrapping_add(b)`, ...), never
  an operator flavour.
- **Chars**: a single-quoted literal of exactly one character is a `char`
  (`'a'`, `'\n'`); every other quoted literal is a `str` (lenient — no
  error for `'ab'`, it's a string). `patfmt`'s canonical style: single
  quotes for chars, double quotes for strings. `char + char` → `str`;
  `s[0]` on a `str` → `char`; `char(x)`/`str(c)` convert.
- **Collections**: `list[T]` is a growable array (contiguous, O(1) index,
  amortized O(1) append; capacity doubles internally — the user never
  dimensions it; a fixed-size `array[T, N]` is a possible later type).
  `dict[K, V]` is a true hash map and `set[T]` a hash set; keys/elements
  must be `Hash + Eq` (enforced by the checker). All collections are
  homogeneous (`list[int]` rejects a float element). There is no builtin
  linked list — arrays cover the use cases; a linked list would be a
  user-defined class (generics enforce its element type regardless).
- **Execution modes**: compiled (`patc` → native binary) and interpreted
  (`pat run` / REPL → tree-walking MIR interpreter). Both share the checked
  IR, so type inference and the borrow checker run in both modes — the
  ownership guarantees hold in the interpreter too.
- **Error treatment**: two channels, one rule — *can a correct program reach
  this at runtime?* Yes → declared error (`throws E1, E2` in the signature,
  catchable with `try`/`except`); no → panic (`panic("msg")`, failed
  `assert`, implicit runtime faults — undeclared, uncatchable, but still
  unwinding). The channel is decided by origin (explicit `raise`/`?` vs
  implicit fault), never by whether the type is builtin or user. `Result[T,
  E]` + `?` is the typed value channel; `?` bridges it into the declared
  channel. Lambdas are not error boundaries (their raises roll up to the
  enclosing function; a raising lambda cannot escape it). `patfmt`
  auto-adds missing `throws` types. See spec/types.md §Errors.
- **Python interop** (decided 2026-10-25): limited to what the C FFI
  layer provides (`patc --pymodule`, embedded Python) plus the NumPy
  buffer exchange (done in v0.4.0). No typed Python
  object model in pat.

- **Privacy and construction** (decided 2026-11-10, spec/ownership.md
  §5b): fields are public by default (no `pub`); `private` marks a field
  visible only in its defining module (file), reserved keyword in v1.
  Fields may declare defaults (`name: T = expr`, trailing only); the
  default positional constructor takes the public fields in order and
  fills the rest from defaults; a `private` field must have a default and
  public fields must precede private ones. `@constructor(C)` decorates a
  same-module function returning `C` or `Result[C, E]` — the class's
  named factories, listed in construction errors outside the module.
  No field-level `var` (mutability stays on the binding: `var` place).

## Positioning

pat sits close to Mojo (Python syntax, Rust-style ownership, no GC,
traits instead of inheritance, Python interop both ways). Mojo is now
open source (compiler and toolchain under Apache 2.0, 1.0 released,
Modular bought by Qualcomm) and has dropped the Python-superset goal.

- **Take from Mojo**: compile-time *value* parameters (not only type
  parameters) with compile-time evaluation; explicit-width numerics and
  SIMD vectors as ordinary types.
- **Keep different**: no dunder protocol and no implicit conversions
  (Mojo's `__init__`/`__copyinit__`/`__moveinit__`/`__getitem__`,
  `@implicit`) — operators stay `@trait(Name) operator ...`; a small
  ownership vocabulary (`var`/`own` parameters, `ref` returns, `move`)
  against Mojo's `read`/`mut`/`owned`/`out`/`deinit`/`ref [origin]`/`^`;
  elided lifetimes (named origins only if a real case forces them);
  drops at scope end, not at last use (predictable with `with`, locks,
  files); typed `throws` + a separate panic channel; docstrings checked
  against the signature; no NumPy-style dependency — NumPy stays
  reachable only through a narrow buffer exchange (v0.4.0), as Mojo
  does with its `std.python.numpy` module: a zero-copy borrow of
  C-contiguous fixed-width arrays, a copy in the other direction.
- **Not a GPU-first language**: no competing with Mojo's MLIR kernel
  compilation on vendor peak (CUDA, NVIDIA dense compute). GPU access
  goes through wgpu (Vulkan, Metal, DX12): portable, open, and — with
  `VK_KHR_cooperative_matrix` and AMD backing Mesa's RADV — no longer a
  pure performance compromise.
- **The niche**: standalone scientific code — the hot loops and tools
  written today in Rust or C++ (a genetic-algorithm feature-selection
  program is an example). A scientist
  writes the whole program in pat, parallel with `par_map` (no GIL),
  optionally on the GPU via wgpu. Shipping it as a Python module
  (`patc --pymodule`) is still possible, but no longer the main pitch.
- **The claim to substantiate**: pat is built to be *reviewed* — by
  humans and by AIs (canonical formatter, documented signatures, no
  magic, explicit error channels). Measure it (Plan: the
  reviewability study) rather than assert it.
- **What an outsider needs to see**: one honest benchmark on a real
  workload, the runtime cost of ownership removed (refcount
  elision), a minimal scientific stdlib, module namespaces, a test
  runner. The interpreter as independent reference semantics and the
  four-mode sweep are assets — say so in the docs.


## History

pat was built in phases from October 2026; the last two shipped as
v0.1.0 and v0.3.0:

- *Spec*: grammar, ownership and borrowing, types and operator traits,
  the standard library's surface ([spec/](spec/)).
- *Frontend*: lexer with indentation blocks, parser, HIR, Hindley-Milner
  type inference with trait resolution, the borrow checker.
- *Backends*: the MIR interpreter (the reference semantics), a
  Cranelift JIT behind `pat run`, Cranelift and LLVM ahead-of-time
  backends over a C runtime, and wasm.
- *Standard library*: files, strings, collections, then arrays, data
  frames, statistics, plots, networking and the rest.
- *Lifetimes*: `ref` returns with elided lifetimes in signatures.
- *Tooling*: `patfmt`, the docstring lint, an LSP server and a VS Code
  extension.
- *FFI*: C in every mode, shared libraries, Python modules and embedded
  Python.
- *Concurrency*: an M:N task pool, channels, `par_map`, async.
- *Numeric types*: fixed-width integers and floats, SIMD vectors,
  compile-time value parameters.
- *Performance and interop*: plain reference counts until the thread
  pool starts, BLAS behind matrix products, the test runner (`pat
  test`), a reference benchmark against CPython, PyPy, Nuitka and Rust
  (bench/).
- *GPU*: `@kernel` functions compiled to WGSL and run through wgpu
  (Metal, Vulkan, DX12).
- *Project tooling*: `pat.toml`, the `src/` + `tests/` layout,
  `pat new`, `std.args.getopt` (v0.1.0).
- *A terminal editor without Rust*: patedit rewritten on pat's own
  standard library (v0.3.0).

## Releases

- **v0.1.0** (2026-11-07, tag `v0.1.0`): the project tooling is
  harmonized and the framework pattern is proven end to end —
  projects with `pat.toml` (`[package]`, `[dependencies]` path deps,
  `[pat] commit` pin, `[build]` compile options), the standard
  `src/` + `tests/` layout scaffolded by `pat new`, `std.args.getopt`,
  main's int result as the exit code, the dynamic-call argument guard
  (TypeError panic instead of segfault), PAT_DEBUG_PTR null checks,
  ASan covering the JIT too, and the four-mode sweep green. Companion
  projects: patapi (web), patcli (CLI), patdyn (dynamic bridge); the
  other projects migrated to the layout.

- **v0.2.0** (2026-11-22, tag `v0.2.0`): the standard library grows
  to data work, and the language follows Python where the two differed
  without a reason.
  - *Standard library*: `std.dataframe` (columnar, parallel, within a
    small factor of polars on 10M rows) with `std.parquet`, `std.plot`
    (33 plot types, SVG and PNG), `std.stats` (checked against R),
    `std.crypto` (SHA-256, HMAC, BLAKE2b, Argon2, base64),
    `std.datetime` (Python's dates, times and durations), `std.json`,
    `std.process` (child processes on pipes, `poll`, `env`, `set_env`,
    `unset_env`), `std.fs` directories and metadata, `std.math` on
    arrays, `eigh`, `inv` and matrix power; `list.insert` and `pop(i)`,
    `str * int`, `trim_start` / `trim_end`, `lower` / `upper` /
    `replace`, format specs (`{x:spec}`, `format(x, spec)`).
  - *Language*: generators (`yield`, `Iterator[T]`), tuple assignment,
    type aliases and constrained types (`int[ge=1]`), `@trait(Compare)`
    (comparisons that build a value), generic methods, private fields,
    field defaults and private module-level bindings, `@constructor`
    factories, two-phase borrows for every method call, `spawn_local`.
  - *Tools*: the JIT REPL compiles incrementally (history, `_`,
    interrupt); the notebook kernel (`pat kernel`, for notebook front
    ends);
    a package's native Rust library (`[native]` in pat.toml); a
    dependency on a package's `src/` brings that package's own
    dependencies.
  - *GPU*: batches, mixed buffers, workgroup memory, cooperative
    matrix loads and stores, GPU calls from the JIT.
  - *Performance*: loop versioning and vectorizable loops, scalar
    globals kept in registers; a call holds no box read from a shared
    parameter (the two-phase borrows had made a multi-threaded bowtie2
    port 3x slower on 8 threads; measured back to its v0.1 speed before
    the tag).
  - Companion projects pinned to this release, their tests passing:
    patapi, patcli, patdyn, patsql, patty, patedit, patui, patplay, and
    other projects. Against the previous pat (alternated runs on a Linux
    x86-64 server): a bowtie2 port at its v0.1 speed, its SAM identical
    to bowtie2's; a seqtk port as fast, identical to seqtk on 350 cases;
    a MetaPhlAn port identical to MetaPhlAn on its 28 checks.
  - Checked: macOS sweep 51/51, ASan 51, wasm 35/16, 504 tests; Linux
    sweep 51/51, ASan 51. On that host three tests fail before and after
    this release (the Python module's link, `eigh`'s last digits against
    the C runtime's).

  **Behaviour changes.** A program written for v0.1.0 can compile or
  run differently on these points:
  - Slices take Python's bounds: a negative bound counts from the end,
    bounds are clamped to `[0, len]`, and reversed bounds give an empty
    slice (a negative bound was 0, reversed bounds were swapped). Lists,
    `str`, `slice`, `byte_slice`, ndarray views and slice assignment.
  - Integer `%` is floored, as in Python (`-7 % 2` is 1; it took the
    dividend's sign); the truncated remainder is `a.rem(b)`. Float `%`
    is Python's (it was C's `fmod`). `//` is new: floor division. Integer
    `/` still truncates toward zero.
  - `int` widens to `float` in mixed arithmetic, comparisons, float
    parameters, fields and returns, and mixed collection literals
    (`[0, 1.5]` is `list[float]`; `2 == 2.0`). An integer `/` or `%` whose
    result would be widened is a compile error, since it truncates.
  - `fn` is an ordinary identifier outside type positions and `extern`
    blocks.
  - Keyword arguments are type-checked against their parameters (a
    plain value for an `Option` parameter compiled to `None`).
  - Assigning to a variable inside a `with` body assigns the enclosing
    `var` (it bound a new local, and the value was lost).
  - `main() -> int throws E` exits with its int in the compiled modes.
  - A method without a `self` parameter is a compile error.
  - A module's own definition named like a builtin or a std name stays
    local to that module (it replaced the name in every module).
  - A float prints as Python's `repr` from 1e16 on (`1e+16`).
  - A JSON integer beyond 64 bits reads as a float; JSON nesting is
    limited to 512 levels.

  **Known limits**: a runtime builtin calling a function value that takes
  a `var` parameter does not write the argument back; the
  VS Code extension is not on the Marketplace.

- **v0.3.0** (2026-11-24, tag `v0.3.0`): patedit without Rust
  — the standard library and the build gain what a terminal editor
  needs, and pat builds for another system.
  - *Standard library*: `std.pty` (a program on a pseudo-terminal in
    its own session: reads and writes over the event loop, `resize`,
    `wait`, `poll`, `hangup`, `kill`, `interrupt`; shared by an `Arc`);
    std.fs `read_head`, `realpath`, `getcwd`, `write_bytes`,
    `file_mode`, `chmod`, `is_link`, `stat` / `lstat`; std.net Unix
    domain sockets (`listen_unix`, `connect_unix`) and
    `Conn.read_bytes` / `write_bytes`.
  - *Language*: a parameter without `var` may be rebound (the caller's
    value is unchanged); a lambda bound to a name takes its parameter
    types from its annotation or its later calls; a global holding a
    function is callable in the compiled modes.
  - *Tools*: cross compilation (`--target x86_64-linux` /
    `aarch64-linux`, both backends, a sysroot copied by
    `tools/sysroot.sh`); `[native]` takes C sources (compiled in
    parallel, rebuilt when a header they read changes, cross-compiled
    with the target's clang); manifests take arrays over several lines
    and say why one fails to load; REPL snippets see the session's
    signatures and globals.
  - *Runtime fixes*: a joined task returning none segfaulted; the
    end-of-program drain read tasks freed under it.
  - Companion projects pinned to this release, their tests passing:
    patapi (still 166 of 166 FastAPI tutorial apps, 714 of 714
    requests answered alike), patcli, patdyn, patsql, patty, patedit,
    patui, patplay, and other projects. patedit has no Rust left (its
    terminals are std.pty and patty.vt, a port of alacritty_terminal
    answering 2,445 random and recorded streams as it does; its watcher,
    ignore rules and remote-open channel are pat; its highlighting is C
    over tree-sitter) and is released as patedit 0.2.0 with this pat.
    Against v0.2.0 (alternated runs on a Linux x86-64 server): a bowtie2
    port 2M reads on 8 threads 275–288 s CPU against 281–293 s, its SAM
    identical to bowtie2's; a seqtk port as fast, identical to seqtk on
    350 cases; a MetaPhlAn port identical to MetaPhlAn on its 28 checks.
  - Checked: macOS sweep 51/51, ASan 51, wasm 35/16, 514 tests; Linux
    sweep 51/51, 511 of 514 tests (the three others fail there
    before and after this release, by environment: the Python module's
    link, `eigh`'s last digits).

  **Behaviour changes.** A program written for v0.2.0 can compile
  differently on these points:
  - Match statements must cover every value, as match expressions do
    (`case _: pass` lets the rest through).
  - What spawned work shares must be Sync: a value or a global that
    tasks or `par_map` reach (GzFile, Rc, guards, iterators and `ptr`
    are not), and `Arc[T]` is Send only when T is Sync.
  - Seven std functions that panicked on an unknown name raise their
    ValueError instead (stats `cor`, `cor_test` and the distances; plot
    colormaps, themes and palettes; datetime's timespec).

  **Known limits**: as in v0.2.0.

- **v0.4.0** (2026-11-25, tag `v0.4.0`): NumPy arrays cross the Python
  boundary in both directions.
  - *Python modules* (`patc --pymodule`): an `export def` takes and
    returns `ndarray[T, N]`. An argument is any C-contiguous buffer of
    T's elements and rank N (a NumPy array, `array.array`, a
    `memoryview`), used in place without a copy; a `var` parameter
    writes into the caller's array; a result comes back as a new NumPy
    array. A wrong dtype, rank or layout raises a TypeError naming the
    fix, a read-only buffer passed to a `var` parameter a ValueError.
  - *Embedded Python* (`std.python`): `py_set_array(name, a)` copies a
    pat array into a new NumPy array under a Python name;
    `py_eval_array(expr)` returns a Python array as a read-only
    `ndarray[T, N]` (T and N from the annotation), borrowed by compiled
    programs, copied by the interpreter.
  - *Fixes*: a Python module or shared library now links on x86-64
    Linux (the library runtime is compiled `-fPIC`; the two Python-module
    test failures reported on Linux for v0.2.0 and v0.3.0 were this);
    `a[i] += v` in a `for i in range(...)` loop over an ndarray compiles
    (it failed with "unknown function `__unchecked`"); an `export def`
    named like a std function keeps its C wrapper and its name; the
    macOS 26 SDK no longer warns on every compile.
  - Companion projects pinned to this release, their tests passing:
    patapi (168 of 168 FastAPI tutorial apps, 724 of 724 requests
    answered alike), patcli, patdyn, patsql, patty, patedit, patui,
    patplay, and other projects. Against v0.3.0 (alternated runs on a
    Linux x86-64 server): a bowtie2 port 2M reads on 8 threads 210–272 s
    CPU against 216–275 s, its SAM identical to bowtie2's; a seqtk port
    as fast, identical to seqtk on 350 cases; a MetaPhlAn port identical
    to MetaPhlAn on its 28 checks.
  - Checked: macOS sweep 51/51, ASan 51, wasm 35/16, 517 tests; Linux
    sweep 51/51, all tests but one (`eigh`'s last digits against
    the C runtime's, as before).

  **Behaviour changes.** A program written for v0.3.0 runs the same,
  except that writing to a read-only array now panics with "this
  ndarray is read-only (a mapped file, a broadcast view or a Python
  array)".

  **Known limits**: as in v0.2.0; on wasm, std.python is left out.

- **v0.5.0** (2026-11-26, tag `v0.5.0`): wasm grows to the whole
  language and into the browser.
  - *wasm*: generators, tasks, channels and async run there (Binaryen's
    asyncify over the runtime's contexts; the pool's threads as green
    threads; only programs that need them pay for it), `extern` C
    functions link against WASI's libc, std.gzip links a vendored zlib,
    `par_map` runs in order. 49 of 51 examples run as in the interpreter
    (35 at v0.4.0); std.net, std.python, std.gpu and std.process are
    refused by name.
  - *In a web page*: `runtime/web/pat_wasi.js`, a WASI host in plain
    JavaScript, runs a module in a browser (arguments, standard input,
    an in-memory file system, clocks, sleeps); `runtime/web/index.html`
    runs a picked module in a Worker; `run_node.mjs` runs one in Node.
    All 49 wasm examples print the same through it as under wasmtime.
    patplay gains a wasm mode: the server compiles, the visitor's browser
    runs the program.
  - *The interpreter* runs std.process, imports std.future's `Future`
    and std.task's `Task`, and lets a spawned task serve a socket while
    `main` connects (it hung).
  - *patfmt* wraps a long operator chain or comparison in parentheses,
    one operand per line after its operator, and the headers of `if`,
    `elif`, `while` and `for` (spec/style.md).
  - *Checks*: a function with a `var` parameter given to a runtime
    builtin (a container's `map`, `par_map`) is a compile error (the builtin
    calls it with copies); a variadic `extern` (`...`) is refused with
    the reason and the remedy.
  - Companion projects pinned to this release, their tests passing:
    patapi (166 of 166 FastAPI tutorial apps, 714 of 714 requests
    answered alike), patcli, patdyn, patsql, patty, patedit, patui,
    patplay, and other projects. Against v0.4.0 (alternated runs on a
    Linux x86-64 server): a bowtie2 port 2M reads on 8 threads 218–279 s
    CPU against 213–277 s, its SAM identical to bowtie2's; a seqtk port
    as fast, identical to seqtk on 350 cases; a MetaPhlAn port identical
    to MetaPhlAn on its 28 checks.
  - Checked: macOS sweep 51/51, ASan 51, wasm 49/2 (web host 49), 525
    tests; Linux sweep 51/51, all tests but one (`eigh`'s last
    digits, as before).

  **Behaviour changes.** A program written for v0.4.0 runs the same.
  Two compile-time changes: passing a function that takes a `var`
  parameter to a runtime builtin is now an error (write the loop), and
  `patfmt` lays out long conditions and expressions differently (run it
  once over a project).

  **Known limits**: as in v0.2.0; on wasm, std.net, std.python, std.gpu
  and std.process are left out.

- **v0.6.0** (2026-11-28, tag `v0.6.0`): builds get fast, and sums
  match the references.
  - *Build time*: the compiled C runtime is cached per build (hello's
    dev build 2.09 s → 0.10 s); methods no attribute names are not
    compiled; a release executable keeps only its entry points
    external; a domain module's large functions are not forced inline.
    examples/dataframe.pat's release build 20.9 s → 3.6 s,
    examples/plot.pat 47.5 s → 11.9 s, its wasm build 5.5 min → 18.5 s.
    `PAT_RELEASE_PARTS=k` builds an executable as k modules compiled in
    parallel and cached, linked by ThinLTO: plot.pat in 4.6 s, the
    program slower (a bowtie2 port 12%). `pat test` compiles a file once and
    forks a process a test (24 dataframe tests 3.0 s → 1.1 s).
  - *Run time*: loops over lists of ints and floats are versioned
    (saxpy 1.78 → 0.33 ns an element, an int sum 0.60 → 0.31); `s += t`
    on a local string appends in place (70,000 appends 0.38 s → under
    0.01 s).
  - *Sums as the references do them*: `sum()` of floats is Python's
    compensated sum (`sum([0.1] * 10)` is 1.0), `a.sum()` and `a.mean()`
    of float arrays NumPy's pairwise sum, the same digits in every mode.
  - *Standard library*: std.bgzf (BGZF random access, tabix region
    queries, checked against htslib), std.csv's `csv_reader`; read_df
    reads text beyond ASCII (it lost a byte per multi-byte character);
    std.plot's PNG draws Latin-1 and French punctuation.
  - *patfmt* wraps nested elements, `assert`, `raise` and a one-item
    `with`.
  - Companion projects pinned to this release, their tests passing:
    patapi (166 of 166 FastAPI tutorial apps, 714 of 714 requests
    answered alike), patcli, patdyn, patsql, patty, patedit, patui,
    patplay, and other projects. Against v0.5.0 (alternated runs on a
    Linux x86-64 server): a bowtie2 port 2M reads on 8 threads 211–237 s
    CPU against 212–224 s, its SAM identical to bowtie2's; a seqtk port
    as fast, identical to seqtk on 350 cases; a MetaPhlAn port identical
    to MetaPhlAn on its 28 checks. The same check had found the split
    release builds slower (the bowtie2 port 24%, the seqtk port up to
    30%): a release executable is one module again, the split on request
    (`PAT_RELEASE_PARTS`).
  - Checked: macOS sweep 51/51, ASan 51, wasm 49/2 (web host 49), all
    tests; Linux sweep 51/51, all tests.

  **Behaviour changes.** A float `sum()`, `a.sum()` and `a.mean()` can
  differ from v0.5.0 in the last digits (they are now Python's and
  NumPy's). A release build that dereferences a null pointer without
  `PAT_DEBUG_PTR` may panic instead of crashing (undefined behaviour
  either way). Otherwise a program written for v0.5.0 runs the same.

  **Known limits**: as in v0.5.0 (on wasm, std.net, std.python,
  std.gpu and std.process are left out).

- **v0.7.0** (2026-12-04, tag `v0.7.0`): math correctly rounded, the
  modes agree where they departed, and what a port of a genetic-algorithm
  feature-selection program asked for.
  - *Correctly rounded math*: std.math's log, exp, expm1, log2, log10,
    log1p, sin, cos, tan, asin, acos, atan, atan2, sinh, cosh, tanh,
    cbrt, hypot, erf, erfc and float `**` give the correctly rounded
    result on every system and in every mode (CORE-MATH, vendored);
    float32 elements through cr_*f.
  - *Floats as text*: a float prints as Python's repr in every mode,
    from Ryu's shortest digits (`str(0.1 * float(i))` 1.53 → 0.108 µs);
    a float32, float16 or bfloat16 as the shortest decimal that reads
    back as it rounded once to its type.
  - *Python's semantics where the modes or the checker departed*: a
    comparison chain evaluates each operand once, left to right,
    stopping at the first false comparison; a function reads a
    module-level binding written below it; `xs * n` repeats a list;
    an import list in parentheses over several lines; a call missing
    an argument and a method used as a value (`len(b.shape)`) are the
    checker's errors at their line; a function whose body can reach
    its end without its declared result is an error.
  - *Mode divergences fixed*: drops at a panic and of values behind an
    Arc, an Rc or a Mutex; unknown type names; bool ordering; move
    lambdas; `own` parameters; a guard bound by `with`; `p[i] op= v`
    through a pointer; a local typed by a function's value
    parameters; an int converted to float32 rounds once.
  - *Standard library*: `x.to_bits()` and `float_from_bits`;
    `rotate_left`, `rotate_right`, `mul_high`; `p.parse_float(i, j)`
    on a byte range; `GpuBuffer.read_into` and `write_from`; read_df's
    float fields correctly rounded in the compiled modes (a field of
    more than 19 digits was misread); "-nan" keeps its sign.
  - *Speed*: a simd of any lane count (1 to 64) and its shifts, integer
    division and rotations are vector code (a ChaCha rotation 1,922 →
    3.2 instructions, two simd[float, 4] multiply-adds through a
    pointer 7,249 → 13.5); a list read at a computed index in a loop
    tests its storage once; Cranelift compiles on every core; class
    fields at a fixed offset; release builds on macOS inline the C
    runtime.
  - *Kernels*: atomics, subgroup operations, `f32_bits`, `uint64`,
    scalar parameters, kernel functions and `buf[i] += x` in a
    `@kernel`; a kernel's value is the CPU's or a compile error; a
    buffer a kernel writes is declared `var`; the interpreter loads a
    program naming std.gpu.
  - *Tools*: `pat build` and `patc` write errors as
    `FILE:LINE:COL: error:`; a single file's build takes `CC` and finds
    clang for LLVM IR; patfmt keeps a docstring's whole first paragraph
    as its summary; a project's files leave out git-ignored and
    sub-package directories.
  - Companion projects pinned to this release, their tests passing:
    patapi (724 of 724 conformance requests), patcli, patdyn, patsql,
    patty, patedit, patui, patplay, and other projects. Against v0.6.0
    (alternated runs on a Linux x86-64 server): a bowtie2 port 2M reads
    on 8 threads 191–204 s CPU against 206–209 s, its SAM identical to
    bowtie2's; a seqtk port's `comp` 5.9–6.2 s against
    7.9–8.2 s, identical to seqtk on 350 cases; a MetaPhlAn port
    identical to MetaPhlAn on its 28 checks.
  - Checked: macOS sweep 54/54, ASan 54, wasm 52/2 (web host 52), all
    tests; Linux sweep 54/54 on two machines, all tests; std.gpu on an
    Apple M2 Pro (Metal) and an RTX 3060 (Vulkan).

  **Behaviour changes.** Math results can differ from v0.6.0 in the
  last digit (now correctly rounded). Float text: 116 narrow-type
  values print differently. A comparison chain no longer evaluates
  operands after a false comparison. A task handle must be ended by
  `join()` or `detach()`. A buffer a `@kernel` writes is declared
  `var`. Build errors print in the `FILE:LINE:COL` form.

  **Known limits**: as in v0.6.0; read_df reads `nan` and `inf` fields
  as text; a method passed as a function value runs only in the
  interpreter; `ptr[simd[T, N]]` over a type parameter compiles only in
  the interpreter (all three fixed in v0.7.1).

- **v0.7.1** (2026-12-04, tag `v0.7.1`): the library code the
  feature-selection port carried moves into std, and the defects the port
  and the book showed.
  - *Bindings*: a parameter declared without `var` is immutable, and a
    function binds each name once (a `var`, a loop variable, a
    pattern, an `except` name, a lambda parameter or a comprehension
    variable reusing a parameter's or an enclosing local's name is an
    error); a local named like a definition of its own module is a
    warning; a built-in, std or imported name may be reused. A field
    write through a `ptr` parameter (`q[i].field = v`, `op=`) stores
    through the pointer.
  - *std.random*: ChaCha8, ChaCha12, ChaCha20 and Pcg32 generators
    whose draws are rand 0.8.5's bit for bit (gen_range, Uniform,
    gen_bool, floats, choose, shuffle, index::sample; 2,010 reference
    lines in every mode); ChaCha8 1.70 ns a word (rand: 2.83).
  - *std.hash*: SipHash-1-3 (Rust's `DefaultHasher`), SipHash-2-4,
    FNV-1a 64, streaming and one-shot.
  - *std.yaml*: YAML 1.2 to `Json` (PyYAML's reading with
    `pyyaml=true`), `yaml_dumps`; the yaml-test-suite's 279 cases with
    a JSON answer and its 94 error cases; 10 MB in 0.58 s (PyYAML's C
    loader 3.2 s).
  - *Tables*: read_df reads as pandas' read_csv (any separator, NA
    words, RFC 4180 quotes, typed columns, nan/inf as floats) in
    parallel byte ranges (852 MB in 0.77 s on 8 threads, pandas 1.01
    s); `read_table`; std.table, a line-level reader for wide tables.
  - *Math*: `erfinv`, `erfcinv`, `ndtr`, `ndtri`, `normal_cdf`,
    `normal_quantile`, correctly rounded (2 million inputs per
    function against MPFR, none misrounded); `round_half_away`
    (Rust's `f64::round`), `saturating_int` and family (Rust's `as`);
    `int()` of a float beyond int's range or NaN panics; Rust's float
    texts (`rust_display`, `rust_exp`, `rust_debug`); `qnorm` of a
    subnormal probability.
  - *Fixed*: a method passed as a function value in compiled code;
    `ptr[simd[T, N]]` over a type parameter; a library function's
    `var` parameter of a `@copy` class; `clone` of a dict, set,
    Option, Result or tuple calls an element class's own `clone`;
    files opened and closed from several tasks at once no longer
    hang; `import std.x as m` reaches std's name when the module
    defines the same; std.parquet runs (`patc`, `pat run`); the
    version string.
  - Companion projects pinned to this release, their tests passing:
    patapi (724 of 724 conformance requests), patcli, patdyn, patsql,
    patty, patedit, patui, patplay, and other projects. Against v0.7.0
    (alternated runs on a Linux x86-64 server): a bowtie2 port 2M reads
    on 8 threads 192.0–200.1 s CPU against 196.5–197.9 s, its SAM
    identical to bowtie2's; a seqtk port as fast, identical to seqtk on
    350 cases; a MetaPhlAn port identical to MetaPhlAn on its 28 checks.
  - Checked: macOS sweep 60/60, ASan 60, wasm 58/2 (web host 58), all
    tests; Linux sweep 60/60 on two machines, all tests; std.gpu on an
    Apple M2 Pro (Metal) and an RTX 3060 (Vulkan).

  **Behaviour changes.** A parameter declared without `var` can no
  longer be rebound, and a function binds a name once: programs that
  did either fail to compile (the help names another binding).
  `int()` of a float beyond int's range or NaN panics where it
  wrapped. read_df types columns as pandas does: NA words make an int
  column float, nan/inf fields are floats, quoted fields are
  unquoted. A local named like a definition of its module warns.

  **Known limits**: as in v0.7.0; a tuple of 9 or more elements clones
  an element class field by field; the new inverse error
  functions are correctly rounded wherever their rounding test
  decides, which it did on every input tried, without a proof for
  all inputs; read_df on one thread is about 2 times slower than
  pandas' C engine.

- **After v0.7.11**, for the next release:
  - *Files*: `File.read_bytes(n)` and `File.write_bytes(b)`, the bytes as
    they are, in turn with the lines and the texts: a file of any size is
    copied, served or sent in constant memory. A read of 2 GiB or more at
    once goes well on macOS, which `read_file` and `read_bytes(path)` of a
    file that large need.

- **v0.7.11** (2026-12-30, tag `v0.7.11`): programs without an operating
  system, effects checked by the compiler, files whose every failure is
  said, and stricter HTTP.
  - *Programs without an operating system*: `patc --target aarch64-none`
    and `x86_64-none` give an ELF static library or object, written
    without `ar` or a linker, for a kernel, a boot loader or a device.
    The program's boot code gives a short, listed set of functions
    (runtime/c/freestanding/program.txt) and may replace the allocator,
    the console and the memory functions with `export def`s of its own.
    What needs a system (files, sockets, tasks, clocks) is refused at the
    place that uses it. Module variables of constant value are
    initialised data, constant tables are readable from the first
    instruction, and each `p[i]` of a `ptr[T]` is one access of `T`'s
    width.
  - *`--target aarch64-edios`*: the same core with sections of std over a
    platform module written in pat (`--platform`): arguments, standard
    input, files, std.fs, a clock, the date, random bytes, generators,
    tasks, async, std.sync, std.net's TCP, std.http, and processes with
    `start_process(..., pipes = false)`, files given as a child's streams,
    `wait()` and `poll()`, std.plot's files and std.gzip (spec/tooling.md).
    `https://` URLs, `tls_connect` and `tls_upgrade` go through a TLS 1.3
    client written in pat, **experimental**: nobody who knows the field has
    reviewed it (spec/stdlib.md, "TLS on aarch64-edios").
  - *Effects*: `@no_alloc` and `@no_panic` on a function are checked
    through everything it reaches, overflow and bounds included; the error
    shows the way to what it refuses (spec/effects.md). `-> Never` is the
    type of a function that does not return.
  - *std.ptr*: `p.read_volatile(i)` and `p.write_volatile(i, v)`;
    `@c_layout` classes with the C compiler's layout, read and written in
    place through a `ptr`, with `size_of` and `offset_of`;
    `static_alloc(n, align = N)`; `ptr_of(TABLE)`, the address of constant
    data; `alloc[T](n)`, `ptr_at[T](a)` and `null[T]()`.
  - *Integers and constants*: `x.swap_bytes()` and `uint8.wrapping(x)`;
    module constants fold (`PAGE = 1 << 12`), and a list of them, a
    `list("...")` or an `embed_bytes(...)` is constant data. Fixed-width
    integers and pointers cross `extern "C"` and `export def` in
    registers, without a box.
  - *Language*: `_` is a discard, bound any number of times. A trait's
    `throws` is seen through a bound. An unknown decorator is an error
    that names the known ones.
  - *std.process*: `start_process` takes open files as `stdin`, `stdout`
    and `stderr`, and `pipes = false` gives the child this process's own
    streams. A child starts with SIGPIPE at its default, and its arguments
    and variables reach it whole, whatever their bytes.
  - *Files*: a read that fails is an `IoError` on every system, with what
    was read before kept for the next call. A write that fails is said
    once, by the next write, by `close()` (now a `Result`) or by `with`.
  - *Security*: a NUL in a path, a host, an environment variable's name or
    a child's argument is refused where C would have cut the text there.
    `http_request` refuses a URL or a header that would add lines to the
    request, a header given twice, a `Content-Length` that is not the
    body's and a `Transfer-Encoding`. A redirect to another scheme, host or
    port no longer carries `Authorization`, `Cookie`,
    `Proxy-Authorization` or `Host`; http to https of one host on the
    default ports is no other place.
  - *Tests and formatting*: `@panics("text")` marks a test that must end in
    a panic. `patfmt` keeps a block's comments at their members and each
    escape as it was written.
  - *Speed*: `s += c` of a char appends in place: 200,000 appends take
    9 ms in release, from 2.6 s.
  - *Fixes*: a store through a pointer to a small `@copy` class, a `var`
    argument that is a dict's element (`f(d[k])`), a library's modules
    initialised at its first exported call, `uint64(0) ** n`, a text
    beyond ASCII with a NUL inside, `alloc` with no memory left (a panic,
    where a null was written through), a space in a redirect's address.

  **Behaviour changes.** `x = ...` in a function assigns its module's
  `var x` wherever that `var` is written, and an annotated `x: T = ...`
  is a local (spec/modules.md). `File.close()` and `GzFile.close()`
  return `Result[none, IoError]`, and the end of a `with` on a file raises
  the error of its close. A function that raises is refused where a
  parameter's type says that it raises nothing, `map`, `filter`,
  `sorted(key=)` and the methods of Option and Result included. A call
  through a bound raises what the trait declares. A panic runs no
  `finally`, in the interpreter as in compiled code. An unknown decorator,
  an `export def` without a result type, and an `alloc` or `ptr_at` whose
  element type nothing gives are compile errors. A read that the
  system refuses is an `IoError`, where some were an end of file.
  `http_request` refuses a space in a URL: write `%20`.

- **v0.7.10** (2026-12-23, tag `v0.7.10`): TLS and HTTPS, a FreeBSD
  target, pandas' sorts and joins, facets and PDF figures, and an audit's
  fixes.
  - *TLS and HTTPS*: std.net's `tls_connect(host, port, ca_file)` and
    `tls_listen(host, port, cert_file, key_file)`, `TlsConn` with
    `Conn`'s reads and writes, over the event loop in every mode but
    wasm: Mbed TLS 4.1.2 (LTS, TLS 1.3 and 1.2) vendored in
    runtime/vendor/mbedtls and linked statically into the programs
    that use it. Certificates are verified against the system's CAs
    (macOS's trust store; the bundle file of Debian, RHEL, FreeBSD, or
    `SSL_CERT_FILE`) plus an optional private CA, and the host name
    against the certificate's; there is no switch to turn it off.
  - *Cross builds with TLS*: a program on std.http or std.net's TLS
    cross-builds (`--target x86_64-linux`): mbedTLS's archive is made
    with the target's `llvm-ar` (macOS's `ar` left the ELF objects out,
    and the link missed `pat_tls_client`).
  - *FreeBSD target*: `--target x86_64-freebsd` builds FreeBSD/amd64
    executables (OPNsense, pfSense) in both backends, against a
    sysroot extracted from a release's base system (`tools/sysroot.sh
    --freebsd 14.2`); std.net with TLS, std.http, std.process, std.fs,
    std.crypto, the thread pool and the event loop run there.
  - *Embedded files*: `embed_str("path")` and `embed_bytes("path")`
    give a file's contents read at compile time, the path relative to
    the calling source file: a single executable carries its logo or
    page, in every mode and on wasm.
  - *Downloads to a file*: `http_request(..., to_file = path)` writes
    the response's body to the file as it arrives: a 1 GB download
    peaks at 6 MB instead of 2 GB.
  - *Socket addresses*: `Conn.peer_addr()` and `local_addr() ->
    Result[(str, int), IoError]` (and TlsConn's): the numeric host and
    the port of each end (a Unix domain socket's path and 0).
  - *TLS accept*: `TlsListener.accept()` completes with the connection
    made, its handshake run by its first read or write (within
    `set_timeout`): a client that stays silent no longer holds every
    later accept.
  - *STARTTLS*: `tls_upgrade(conn, host, ca_file)` switches a `Conn`
    to TLS on its own socket after a clear-text exchange (SMTP on port
    587), verified as `tls_connect` is.
  - *std.http*: `http_request(method, url, headers, body, body_bytes,
    timeout, max_redirects, ca_file)` → `HttpResponse` (status,
    headers, body, text()), an HTTP/1.1 client in pat over http and
    https: Content-Length, chunked and to-the-end bodies, bounded
    redirects, a timeout on each wait. `http_get` takes https too and
    follows redirects.
  - *std.fs*: `readlink(path)`, a link's target as stored;
    `glob(pattern, recursive)`, Python's `glob.glob`, sorted. A failed
    operation's IoError carries the system's reason, in every mode:
    `read /etc/shadow: Permission denied (os error 13)`.
    `remove_tree(path)`, Python's `shutil.rmtree`, removing links
    without following them.
  - *std.gzip*: `gzip(b, level)` and `gunzip(b)` on bytes in memory,
    Python's `gzip.compress` bytes, multi-member data read.
  - *std.zip*: `zip_open(path)` → `ZipReader`: the entries
    (`ZipEntry`: name, sizes, method, date_time, CRC), an entry read
    whole (`read`, `read_text`) or streamed in chunks (`open`), stored
    and deflated, ZIP64, the CRC-32 checked; the archive read in place,
    an entry at a time. Pure pat over zlib, in every mode.
  - *std.json*: `json_loads` reads about twice as fast (140 → 270
    MB/s on a 60 MB OSV-like document in `patc --release`), ahead of
    Python's `json.loads` (235 MB/s), with the same values and the
    same error messages.
  - *std.plot*: `Figure.facet(labels, cols, scales)`, ggplot2's
    `facet_wrap`: one panel per label with its strip, shared ranges,
    colors and legend, ticks on the outer panels. `set_xticks`,
    `set_yticks` and `set_xtick_angle`; `text`, `annotate` (with an
    arrow), `segment`, `arrow`, `axvspan`, `axhspan`. `scatter` takes
    a `marker` (seven filled shapes of equal area and five open ones)
    and `shape_by`, shapes by group as `color_by` colors them, in one
    legend when both are the same.
    `savefig("x.pdf")`: a vector page of the same drawing, its text
    selectable, in an embedded subset of the PNG's font. A NaN or
    infinite value leaves a gap in every format (it panicked in the PNG
    and made the SVG unreadable), and a control character in a text no
    longer makes the SVG invalid XML.
  - *std.process*: `run_process(..., timeout)` kills the child and what
    it started when the time runs out, then reaps it;
    `Process.wait_timeout(timeout)`. run_process reads stdout and
    stderr together: a child writing much to stderr no longer waits.

  - *Fixes*: an `own` parameter of an `async def` is dropped once, at
    the end of the call, in every mode (the interpreter never dropped
    it; the compiled modes released it twice, and the await read a
    freed value). The interpreter writes what `eprint` writes at
    once, and stdout line by line on a terminal, as the compiled
    modes do: a program killed has shown its stderr.
    A prelude builtin called with too few arguments (`format(x)`) or
    with a keyword argument (`listen_unix(path, mode = 0o600)`) is a
    checker error naming its parameters.
    A bool converted to a fixed-width number (`uint64(a < b)`) is a
    zero-extension in the compiled modes, no runtime call: a loop of
    such conversions runs 10 times faster; the interpreter's
    `float(flag)` gives 1.0 or 0.0 as the compiled modes do.
    A line read from a `File` or a `GzFile` ends at `\n` or `\r\n`,
    both removed (the `\r` of a CRLF file stayed on every line).
    `s.rstrip()` and Python's other names of str methods pat names
    otherwise (`strip`, `lstrip`, `startswith`, `endswith`) get a
    help naming pat's method (`trim_end`).
    An `own` parameter may be changed by the callee, as `own self`
    may: `def draw(ax: own Axes) -> Axes: ax.bar(...)` is accepted.
    A value `spawn g(C(1))` or `spawn g(move c)` moves into its task is
    dropped once, when the task's call ends (an `own` parameter's at
    the end of `g`), in every mode; it was dropped with the spawner's
    scope, after the join.
    `Figure.subplots`'s docstring and spec/stdlib.md show how a grid's
    cells are drawn in place and attached (`for row in move grid: for a
    in move row: fig.attach(a)`).
  - *std.ptr*: `p.to_bytes(n)` on a `ptr[uint8]`, a new `list[uint8]`
    of its first n bytes copied at once, in every mode and on wasm.
    std.zip's, std.gzip's `gunzip` and TlsConn's byte reads use it:
    reading a 29 MB archive of OSV-like JSON (177 MB inflated) entry by
    entry takes 0.10 s with `patc --release` (0.44 s before; Python's
    zipfile 0.11 s).
  - *std.dataframe*: a NaN cell is missing, as in pandas: `sum`,
    `mean`, `count`, `min` and `max` skip it, grouped or not, and
    `describe` leaves it out. `write_df` writes tabs to a `.tsv` (or
    `.tab`) path and a NaN cell as an empty field.
    `sort` is pandas' stable sort: NaN last in both directions, equal
    keys in their order; `sort_values(by, descending)` takes several
    keys, a direction for each. `join(other, on, how)` does `"inner"`,
    `"left"`, `"right"` and `"outer"`, the rows in the order of pandas'
    `merge`, missing cells stored as read_df stores them. Expressions
    gain `.is_na()`, `.fillna(e)`, the negation `~e`, and the
    aggregations `.median()`, `.sd()` and `.variance()`, grouped or not.
    `df.columns()` gives every column at the frame's rows (`df.cols` is
    the storage behind them). A frame whose columns differ in length, or
    from its height, is a ValueError naming the column. `column("a") >
    lit_i(3)` is a compile error naming `.gt` (likewise `==`, `not`,
    `and`, ...), and a separator quoted as the other kind of literal
    (`read_df(p, sep = '\t')`, `read_csv(p, ",")`) gets a help showing
    the right one. The compiled modes sort negative ints before positive
    ones, group a key of -1 as one group, aggregate a joined or extended
    view at its own rows, and give a filter that keeps nothing an empty
    column; an int `sum` past int64 is an integer overflow in every mode.
    tools/dataframe_refs.py checks it all against pandas 3.
  - *std.process*: raw descriptors, for a loop that waits on several
    pipes and sockets at once: `poll_fds`, `read_fd`, `write_fd` (and
    their `_bytes` forms), `set_blocking`, `socketpair`, Unix sockets
    (`listen_unix_fd`, `connect_unix_fd`, `accept_fd`), files at an
    offset (`open_fd`, `read_at`, `write_at`); `exe_path`, `getpid`,
    `setsid`, `signal_process` and `process_exists`.
  - *std.net*: `Conn.set_timeout(seconds)` bounds each read and write of
    a plain connection, as TlsConn's does; `tls_upgrade` bounds its
    handshake by it and keeps it.
  - *std.pty*: after a hangup, SIGHUP is sent again only to a program
    that has written nothing since the last one, at doubling intervals
    up to 6.4 s: a shell writing from its HUP trap runs it to its end.
  - *Receivers*: `self: var A` is a mutating receiver, as `var self`, and
    `self: own A` consumes it, as `own self`, with the same errors. A
    mutating method on a loop variable, a block's local or a pattern's
    binding is checked as on any binding; for a loop variable the error
    names `for var x in xs`, which changes the elements of `xs`.
  - *Panics*: a panic in a call drops the call's temporary arguments in
    the compiled modes, as in the interpreter.
  - *Embedding the interpreter*: a generator, task or future is resumed
    only by the interpreter that started it, at the place it started: an
    `Interp` moved or dropped since gives a RuntimeError or a failed
    task (it ran against freed memory).
  - *str and char classifications*: `isdigit`, `isalpha`, `isalnum`,
    `isspace`, `isupper`, `islower` (and `isdecimal`, `isnumeric`, as
    `isdigit`) on a `str` and on a `char`, Python's on ASCII text, in
    every mode (`for ch in s: if ch.isdigit(): ...`).
  - *`in`*: `c in s` of a char and a str is true when s holds c, as
    Python's (the interpreter answered false, the compiled modes
    crashed). `x in (a, b)` searches the tuple literal's elements, `x
    in c` calls `c.contains(x)` when c's class or enum has its own
    `contains`, and `x in a` of an Arc or a guard searches its value,
    in every mode (the interpreter answered false, the compiled modes
    panicked). `x in c` evaluates `x`, then `c`, as Python's, in every
    mode (a class's `contains` took `c` first everywhere, the list,
    set, dict and str searches in the compiled modes). In a generic, an
    item of another type than the container's elements is not found (a
    dict is not among `[true]`), an int among floats is, and a tuple
    is searched field by field (the compiled modes panicked), in every
    mode.
  - *Escapes*: string, f-string and char literals read Python's
    escapes: `\a`, `\b`, `\v`, `\f`, octal `\ooo` (one to three digits)
    and `\UXXXXXXXX` join `\n`, `\t`, `\r`, `\\`, `\'`, `\"`, `\xhh`
    and `\uXXXX`; an unknown escape keeps its backslash (spec/grammar.md).
    patfmt writes these characters back as their escapes.

  - *Hostile files and memory safety*: `load_npy` and `map_npy` check
    a file's header before anything is allocated: a malformed shape,
    more than 32 extents, extents whose count, strides or bytes
    overflow, and fewer data bytes than the shape needs are IoErrors,
    with the same message in every mode (a crafted shape made an array
    larger than its memory in the compiled modes, and the interpreter
    panicked). `save_npy` and `py_set_array` build their texts within
    their buffers. A notebook's state file is checked the same way: a
    value whose counts, extents, field names or nesting do not fit its
    bytes makes its cell run again. An array's extents whose strides or
    bytes overflow panic (`ndarray too large`) in every mode. gzip's
    deflate takes inputs over 4 GiB, and a zip entry's whole read
    grows with its bytes instead of taking the size its archive claims
    first. A format spec's width or precision over 2,147,483,647 is a
    ValueError (`width too big`, `precision too big`) in every mode: a
    huge width aborted the interpreter, and a precision over 65,535
    panicked there. `format(n, "c")` is Python's in every mode: the
    character aligned as a number (`05c` pads with zeros), a sign, `#`
    or grouping a ValueError (the compiled modes took it for a string);
    an unknown code beyond ASCII is named whole in the error.
  - *std.ptr's free and resize*: an `own ptr`'s `free()` ends its
    ownership (it was freed again at its drop), and `resize(n)` moves
    the ownership to the new room (the drop freed the old one); a
    resize whose bytes overflow, or that finds no memory, panics. The
    interpreter keeps one address for every copy of a pointer value (a
    free nulls them all, a resize moves them all), checks its address
    arithmetic and a byte range's null pointer, forgets a freed block's
    box elements, and keeps a `text_ptr()`'s string alive; an `extern`
    function's `ptr[T]` result of a scalar T can be indexed there.
  - *Fuzzing*: std's fuzzer gains the npy, zip, fmt (format specs) and
    value (the value codec) harnesses, and cargo-fuzz the manifest,
    lock and notebook state targets.
  - *Compiler errors instead of crashes*: a call of a type without a
    constructor (`Iterable[int](xs)`, `Iterator[int](xs)`) is a checker
    error naming it (the checker panicked). A generic class or enum
    whose field or payload leads back to it at a larger type argument
    (`x: list[Foo[list[T]]]` in `class Foo[T]`), directly or through
    another class, is a checker error at that field, and a generic
    function calling itself at a larger type argument (`f([move x])` in
    `def f[T](x: own T)`) an error naming it, in every mode: each needs
    instances without end (the build looped or overflowed its stack,
    `type_desc` too). The parser, the HIR lowering, the module loader
    and the MIR's library rewrites report their internal invariants as
    errors.
  - *Keyword arguments*: a keyword given twice in a call (`f(a=1,
    a=2)`) is an error, as Python's "keyword argument repeated" (the
    last one was taken).
  - *`@copy` stores*: a `@copy` class value read from a place is a copy
    wherever it is stored, in every mode: an enum variant's payload
    (`Some(q)`, `Ok(q)`, a user variant's) and any argument to a builtin
    type's method (a Channel's `send`, an Option's `unwrap_or`) join the
    bindings, assignments, returns, literals, constructors and the list,
    dict and set methods (a box of the class was shared there).
  - *Embedded files*: `embed_str` and `embed_bytes` read the program's
    own files only: within the directory of the nearest `pat.toml` up
    from the calling source, or without one within the entry file's
    directory, links resolved. Compiling a program reads none of the
    machine's other files, so a service may build a visitor's program.
  - *wasm*: a C function's `int` result (`ssize_t`, `int32_t`, an
    `extern` function's `int` or `intN`) sign-extends to pat's int on
    wasm32: `read`'s -1 and `memcmp`'s order kept their sign
    (`size_t`, `uint32_t`, zlib's `uLong` zero-extend).
  - *Format specs, as Python's*: `0` makes zeros the fill unless a
    fill is written, whatever the alignment (`{42:<05}` is `42000`,
    `{42:x<05}` is `42xxx`); a string padded by `0` stays left
    (`{"ab":05}` is `ab000`). A sign written, `-` included, is a
    ValueError with a string and with `c`, in every mode.
  - *Projects*: a file inside a project whose `pat.toml` does not read
    stops `patc`, `pat run`, `pat check`, `pat test` and the language
    server with the manifest's error, naming it and its line. A `#` or
    a `,` inside a quoted string of the manifest belongs to the string.
    `pat test --jobs N` runs at most N tests at once. `pat update NAME`
    rewrites pat.toml whole or not at all, and a lock's strings escape
    `\` and `"`.
  - *Language server*: positions and ranges are in UTF-16 code units,
    the protocol's: a diagnostic, a definition or a rename after an
    emoji on its line lands on the name. A rename in a file that does
    not lex is an error naming it.
  - *REPL*: the line editor's arrows, insertions and redraws work by
    characters: an accented letter or an emoji keeps the line whole.
  - *pat audit*: a std function called before a local of the same name
    is bound is reported as std's; the C library's `fopen` and `gzopen`
    read or write by their literal mode; the cache check's git index
    lives in a private directory.
  - *Notebook*: a cell's output file is created new and owner-only, and
    stdout and stderr are restored when a run panics.
  - *Pointers in containers*: a list, a dict or a set of `ptr[T]` holds
    bare addresses in the compiled modes, as in the interpreter; it
    counted references in the memory they point to, which changed the
    values there or crashed.
  - *Files in tasks*: a stream is made under the lock that a flush of
    every stream takes; on macOS, a program opening files in several
    tasks at once aborted now and then (3 runs in 232 of a stress test).
  - *Runtime*: an out-of-memory panic keeps its text in a static
    buffer; a frame slot left unregistered for want of memory shows in
    `PAT_MEMSTATS`; the float32 math table names each index and aborts
    on any other.
  - *Tools*: `patfmt -w -` is refused (stdin goes to stdout); `patc
    --tokens` shows a lex error; the build script fails on an
    unreadable C directory and bounds its parallel compiles.
  - *Ranges*: a loop takes a range's values one at a time in every mode
    (`for x in range(10**18): break` allocates nothing), and a step
    past an int's range ends the loop (the compiled modes looped
    forever). A range of up to 2^64 - 1 values (`range(-2**63, 2**63 -
    1)`) indexes and compares by its exact count, and its `len()`
    panics with `RuntimeError: integer overflow`, as Python's raises
    (it gave -1).
  - *Integer powers and shifts*: an exponent or a shift count past 32
    bits is taken whole in every mode: `0 ** 2**32` is 0, `2 ** 2**32`
    an integer overflow, `1 << 2**32` a shift overflow (each read the
    count modulo 2^32).
  - *std.net*: a port outside 0 to 65535 is an IoError (`Invalid
    argument (os error 22)`) for `listen`, `connect` and `tls_connect`
    in every mode, and a socket, TLS or pty read takes at most 16 MiB
    per call: `read(2**62)` returns what has arrived.
  - *Function values*: a keyword argument in a call of a function value
    (a local bound to a function, a nested `def`) is a checker error:
    its type names no parameter (every mode panicked at run time).
  - *Interpreter fixes*: a `finally` that raises, panics or returns
    replaces what the body ended with, as Python's and the compiled
    modes do. A generator let go at a `yield` whose close panics ends
    the program with that panic (the host process exited). A native
    function called with the wrong number of arguments is a TypeError
    naming it; getopt splits a short option's group by characters
    (`-é13`). `write_bytes` and `str.join` refuse an element of another
    type (Python's TypeError), and a C call through a pointer with more
    arguments than the interpreter supports is a TypeError. A
    spawn_local handle awaited on another event loop is a RuntimeError.
    std.re reads the C library's `regex_t` through its own header.
    matmul uses BLAS only for two arrays of one float kind. A detached
    future's failure is written among the program's output in its
    place. Fixed-width ints compare by their own values.
  - *Builds at once in one process*: a build's target, host C compiler,
    overflow-check mode and extra C flags belong to the thread building
    it, so two builds at once (the test suite's threads, a language
    server beside a build) each make their own binary; their temporary
    files never share a name. The cached mimalloc object is keyed by
    its sources, the compiler and the flags, as the runtime's objects
    are, and the compiler's probes run in a private directory.
  - *Backend robustness*: the library functions a backend calls by a
    name of its own are kept by the library's pruning from one table,
    which a test checks against the backend. The wasm target names a
    runtime function whose C prototype it could not read (wasm-ld linked
    a trap in its place), and reads the IR's declarations by their
    parentheses. A failed C compiler run names its exit status. The
    `mir` fuzz target goes on through Cranelift with its verifier on.
    In a REPL, a std.parquet function without the shim loaded is a pat
    panic (the process exited). A generator's panic re-raised in its
    resumer no longer leaks its text.
  - *Continuous integration*: every push and pull request to main is
    built and tested on Linux and macOS, `cargo test` and tools/sweep.sh;
    tools/full_check.sh stops at a failed build, and the tools scripts
    that only set up stop at their first failing step.

  **Behaviour changes.** std.fs's IoError texts changed: `cannot read
  x` is now `read x: <reason> (os error N)`, and likewise for the other
  operations (spec/stdlib.md, std.fs). `open` of a directory is an
  IoError in every mode. A module sees only its own definitions, the
  builtins, std and what it imports itself: a name of another module
  that it does not import (one its import imports, say) is a compile
  error naming the import to add (spec/modules.md). An `in` whose
  operands do not match is a compile error at the operand at fault (`1
  in "abc"`, `"a" in [1, 2]`, `'a' in ["a"]`, `x in 5`): it was false,
  or a panic in the compiled modes; an int is looked for among floats
  as a float (spec/grammar.md). `"\a"`, `"\b"`, `"\v"`, `"\f"` and
  `"\1"` to `"\7"` are control characters: they were a backslash and
  the letter or digit (write `r"\b"` for a regex's word boundary), and
  `"\0"` followed by octal digits reads them into one octal escape
  (`"\012"` is `"\n"`).
  A keyword given twice in a call, a keyword in a call of a function
  value, and a generic class or enum whose field leads back to it at a
  larger type argument are compile errors. `embed_str`/`embed_bytes`
  of a file outside the program's directory (its `pat.toml`'s, else
  its entry's) is a compile error. A `@copy` value stored by an enum
  variant or a builtin type's method is a copy. A format spec's `0`
  fills with zeros under an alignment (`{42:<05}` is `42000`), and a
  written sign is a ValueError with `c` and with strings. A project
  whose `pat.toml` does not parse stops every tool. `len()` of a range
  of more than 2^63 - 1 values panics; a range loop's step overflow
  ends it. A port outside 0..65535 is an IoError; a socket read takes
  at most 16 MiB a call. The interpreter raises TypeErrors where it
  dropped data (`str.join`, `write_bytes`), and a raising `finally`
  replaces the body's error.
  A mutating method on a variable of `for x in xs`, or on a receiver
  spelled `self: var A` through a binding that may not change, is a
  compile error (`for var x in xs` changes the elements).
  std.dataframe's descending `sort` keeps equal keys in their order and
  puts NaN last (it reversed the ties and put NaN first); an ascending
  sort is unchanged but for the compiled modes' negative ints, which come
  before the positive ones. A comparison operator, `not`, `and` or `or`
  on a `DfExpr` is a compile error, and a frame whose columns and height
  disagree a ValueError.

- **v0.7.9** (2026-12-15, tag `v0.7.9`): ECDSA P-256.
  - *std.crypto*: ECDSA verification over P-256 with SHA-256 (ES256,
    the signatures of WebAuthn passkeys): `p256_verify(public, msg,
    sig)` with r || s, `p256_verify_der` with a strictly read DER
    signature, `p256_public_key_from_xy(x, y)`; uncompressed and
    compressed SEC1 keys. RFC 6979's and NIST CAVP's vectors pass in
    every mode, Wycheproof's 746 cases compiled and on wasm; with
    `--release` on an Apple M2 Pro a verification takes 0.2 ms.

- **v0.7.8** (2026-12-14, tag `v0.7.8`): std.toml, Ed25519,
  descriptors passed to a child, Unix socket servers, fixes.
  - *std.toml*: `toml_loads(text)` reads a TOML 1.0.0 document into a
    `Json` value, dates and times kept as written; every invalid
    document is a ValueError with its line and column. toml-test
    v2.2.0: 205/205 valid documents read as expected, 474/474 invalid
    ones refused.
  - *std.crypto*: `sha512`, `sha512_hex` and Ed25519 (RFC 8032):
    `ed25519_keypair()`, `ed25519_keypair_from_seed(seed)`,
    `ed25519_public_key`, `ed25519_sign`, `ed25519_verify`, in pure
    pat. Signing and key derivation take no branch and no memory index
    that depends on the key. RFC 8032's vectors and Wycheproof's 210
    cases pass in every mode; with `--release` on an Apple M2 Pro a
    signature takes 0.14 ms and a verification 0.09 ms.
  - *std.process*: `pipe()`, `pass_fds` on `start_process` and
    `run_process`, `fdopen(fd, mode)`, `close_fd(fd)` and
    `File.fileno()`, after Python's os and subprocess. A child gets
    its three standard streams and `pass_fds`, and no other
    descriptor its parent holds open.
  - *Unix socket servers*: `listen_unix(path, mode)` creates the
    socket with its mode; `getuid()` and `Conn.peer_uid()` tell the
    server which user connected. `Event()` lets a future wait until
    another on its event loop sets it, without polling.
  - *Standard streams*: `open(path)` reads, as `open(path, "r")`;
    `flush()` sends what `print` wrote; `for line in stdin()` reads
    standard input to its end, empty lines kept.
  - *Skill*: the pat skill maps the standard library and the companion
    libraries; `plot.md` and `dataframe.md` teach std.plot and
    std.dataframe. `tools/check_skill.sh` runs the pat blocks of every
    skill page.
  - *Fixed*: a compiled program compares an int column with a float
    literal as floats (`column("id").gt(lit_f(2.5))`); a runtime
    builtin called with too few arguments is a checker error naming
    the count it takes.

- **v0.7.7** (2026-12-12, tag `v0.7.7`): `pat audit`, hardening,
  fuzzing tools, fixes.
  - *`pat audit`* reports the capabilities each package of a project
    uses (process, net, fs-read, fs-write, env-read, env-write, pty,
    gpu, ffi, unsafe, native) at their file:line, with the path of each
    indirect use through another package. `--json` gives it as data,
    `--deny` fails when a dependency uses a listed capability, `--diff
    OLD_LOCK` shows what each package gained or lost. It runs offline
    and builds nothing.
  - *Input checks*: `pat.lock` is checked before anything is fetched,
    and git runs with known transports only. Invalid UTF-8 read from
    outside the program becomes U+FFFD, as Python's `errors="replace"`.
    `read_parquet` checks each record batch against the file's schema.
    json, yaml and tabix raise their promised error on malformed input.
    A regex matches over all its bytes, a NUL included, and checks
    character class names. YAML aliases copy at most 10,000 nodes plus
    100 for each node of the text. `csv_reader` is linear on an
    unclosed quote.
  - *Nesting limit*: code nested deeper than 64 levels is a parse
    error naming the limit, in every tool. The deepest code in the
    examples, std and the companion projects nests 24 levels.
  - *pat-lsp* analyses on a large-stack thread, once edits pause for
    150 ms, reuses the analysis for hover, definition, completion and
    rename, and skips documents above 2 MiB.
  - *Fuzzing*: `fuzz/` holds libFuzzer targets for the lexer, parser,
    checker, formatter and MIR; `tools/fuzz_std.sh` fuzzes std's
    parsers under AddressSanitizer in three modes;
    `tools/fuzz_diff.sh` compares random programs across the
    interpreter, the JIT, patc, patc `--release` and wasm.
  - *Destructors*: only `def drop(own self)` is a destructor. A `drop`
    taking `self` or `var self` alone is a compile error that asks for
    `own self` or another name.
  - *Fixed*: a program's global no longer hides a local of a runtime
    library function; a `match` arm that returns or raises moves nothing
    after the match; `from std.X import n` accepts the module's own
    names only, read from its sources; `par_map` over a comprehension
    written in its call compiles; a `try` body that copies an enclosing
    name captures it; the interpreter's dict literals keep one entry a
    key and its gzip lines keep their NUL bytes; a program importing
    `csv_reader` alone compiles; `yaml_loads("-0")` is
    0; patfmt keeps an f-string whose format spec holds a quote or a
    line break, adds a docstring marker once and describes a repeated
    field once.

- **v0.7.6** (2026-12-09, tag `v0.7.6`): generic code, static
  methods, function types with modes, fixes.
  - *Default type parameters*: `class Graph[V: Clone + Eq = CellVal]`;
    `Graph` alone in an annotation is `Graph[CellVal]`, and a
    construction that fixes nothing about V takes the default.
  - *Explicit type arguments*: `Graph[CellVal](...)` constructs, and a
    generic function or method takes them too (`empty[str]()`,
    `Box.make[int](5)`). A type argument that nothing fixes and that has
    no default is a compile error asking for an annotation or brackets.
  - *Static methods and `Default`*: `@staticmethod` methods are called
    on the type (`C.make(1)`); `Default` is a builtin trait with
    `default() -> Self`, implemented by the builtins, and `V.default()`
    works in generic code with `V: Default`.
  - *Lambdas with `var` parameters*: `lambda var g: g.get(x)` takes a
    mutable borrow, as a def's `g: var T` does.
  - *Function types carry parameter modes*: `fn(var Ctr) -> int`; a
    function fits a function type when each parameter's mode matches,
    and a call through a function value is checked as a direct call.
  - *Type aliases are importable*, as `from m import A` or `m.A`.
  - `int()`, `float()`, `bool()` and `str()` with no argument are 0,
    0.0, false and "", as in Python.
  - *Fixed*: a tuple as a match subject reads borrowed values in place;
    `from std.X import n` with a name of another std module is an error
    that names it; a pool thread the system refuses leaves no lock
    held; concurrent builds of a git dependency's native library no
    longer race (a lock on the build directory); a hung-up pty's
    program gets SIGHUP again until it ends, so `pat test` on ptys no
    longer hangs under load (39 of 128 concurrent runs hung before, 0 of
    128 after); spawns hold a lock until their descriptors are
    close-on-exec.

- **v0.7.5** (2026-12-06, tag `v0.7.5`): browser modules, local
  replacement, fixes.
  - *Browser-callable wasm*: `patc --release --target wasm --web` (or
    `web = "true"` under `[build]`) links a module a page calls: it
    imports the `extern "env":` functions from the host, exports
    `malloc`, `free` and each `export def`, and what an exported
    function prints reaches the host when it returns. spec/tooling.md,
    "A browser-callable module: `--web`".
  - *Local replacement*: a path dependency of the project (or of one of
    its path dependencies) replaces every git dependency of the same
    name in the graph, which is then neither fetched nor locked.
    `pat check` fetches for the nested projects it checks.
  - *An agent skill* for pat in `skill/pat`, its examples checked
    against the release by `tools/check_skill.sh`.
  - *Errors at the import*: `import std.X` of a module that does not
    exist, and `from std.X import n` of a name pat does not define, are
    compile errors at the import line in every mode.
  - *Fixed*: a match expression matches unit variants by their bare
    names (`match d: case Up: ...` in an expression); `patc --check`
    sees the runtime library's pat functions (`sorted`); `m.f(...)`
    calls module m's `f` where a local named `f` is in scope; a tuple of
    9 or more fields clones an element class by its own `clone`; a task
    queued while a temporary worker lingered after a join could wait for
    the next spawn or join (forever for a program polling for it).
  - The VS Code extension is published with each release, with the
    release's version.

- **v0.7.4** (2026-12-05, tag `v0.7.4`): git dependencies.
  - *Git dependencies*: `pat.toml` names a package by git URL
    (`git = "..."`, or `github = "owner/repo"`) and a `tag`, `rev` or
    `branch`, with `dir` for a package inside a repository. pat runs
    the system `git`, picks one version per package by minimal version
    selection (the highest of the tags the graph requires), records the
    commits in `pat.lock`, and keeps the fetched trees in a shared cache
    (`$XDG_CACHE_HOME/pat/git`). `pat fetch`, `pat update [name]`,
    `--offline` (`PAT_OFFLINE=1`); a package states its oldest pat with
    `[pat] version`. The language server reads the cache and never
    fetches. spec/tooling.md, "Git dependencies".
  - *Fixed*: patc links any program on glibc before 2.34 (Debian 11,
    Ubuntu 20.04): libdl is linked on Linux. v0.7.3's Linux patc
    failed there on `dlopen`/`dlsym`.

- **v0.7.3** (2026-12-05, tag `v0.7.3`): prebuilt binaries.
  - *Relocatable installation*: pat, patc, patfmt and pat-lsp find
    their support files in `$PAT_HOME`, then in `<exe>/../lib/pat`
    (symbolic links to the executable followed), then in the source
    tree of a `cargo build`; an installation caches compiled objects
    in `$XDG_CACHE_HOME/pat` (`~/.cache/pat`) and never writes into
    its own directory. Release builds carry no build-machine path.
  - *Release archives*: `pat-<version>-aarch64-apple-darwin.tar.gz`
    (macOS 11 and later) and
    `pat-<version>-x86_64-unknown-linux-gnu.tar.gz` (glibc 2.30 and
    later, built in a Debian 11 container), with `bin/` and
    `lib/pat/` (runtime sources, vendored C, the GPU and Parquet
    shims); `tools/dist.sh`, `tools/dist_docker.sh` and
    `tools/dist_check.sh`, which checks an extracted archive with the
    source tree out of reach (every mode, wasm, std.gpu, std.parquet,
    patfmt, pat-lsp).
  - *Requirements*: none for `pat run`, the interpreter, the REPL,
    `pat test`, patfmt and pat-lsp; `cc` (and zlib's headers on Linux)
    for patc and `pat build`; clang for `--release`; `wasm-ld` and a
    WASI sysroot for `--target wasm`; a Metal or Vulkan driver for
    std.gpu. patc compiles the C runtime on first use and caches it
    (fizzbuzz: 8.9 s the first time, 0.26 s after).
  - *Fixed*: the C runtime compiles against glibc 2.31.

- **v0.7.2** (2026-12-05, tag `v0.7.2`): the first public release,
  licensed MIT OR Apache-2.0; module initialization order, constants,
  and the GPU's kernels, buffers and sort.
  - *Initialization*: std's modules run their top-level statements
    before the program's. A numeric conversion of a literal
    (`uint64(0x8000000000000000)`, `int32(-1)`, `float32(1.5)`) is a
    constant folded into its reads, and a fixed-width global is a
    plain word: 8 tasks drawing 2 million std.random numbers each take
    0.044 s where a top-level `uint64(...)` binding made them take 3.7
    s (contention on the global's count).
  - *Kernels*: a `simd[T, N]` combines with a scalar of its lane type
    (shifts and `& | ^` included), and `==`/`!=` of two vectors give
    one bool; a fixed-size local array `[x] * N` (N a literal or a
    module constant) with reads, writes, `len` and refills; a loop of
    1 to 16 steps over a literal range that indexes one is unrolled;
    `Workgroup[uint64, N]`; a kernel function takes its caller's
    `GpuBuffer`, `var GpuBuffer`, `AtomicBuffer` and `Workgroup` by
    name.
  - *Buffers and batches*: `read_range`, `read_range_into` and
    `write_range_from` move part of a buffer; `GpuBatch.run_indirect`
    dispatches with workgroup counts a kernel wrote.
  - *Sorting on the device*: `gpu_sorter(dev)` gives a stable radix
    sort of key/value pairs, `sort_u32` and `sort_u64(batch, keys,
    values, segment = 0, bits = ...)`, over a whole buffer or segments
    of equal length, on the low `bits` bits of the key;
    `f64_sort_key` and `f64_from_sort_key` order float64 bits. 10,000
    segments of 20,000 uint64 keys with uint32 values: 397 ms on an
    RTX 3060 (2,706 ms for pat's CPU sort on 8 threads), 819 ms on an
    Apple M2 Pro (1,397 ms); on 16 bits, 100 ms and 208 ms.
  - *Fixed*: a list of simd values in compiled code; `pat run
    --interp` of a program that names std.gpu keeps the library's
    kernels.
  - Companion projects pinned to this release, their tests passing:
    patapi (724 of 724 conformance requests), patcli, patdyn, patsql,
    patty, patedit, patui, patplay.
  - Checked: macOS sweep 60/60, ASan 60, wasm 58/2 (web host 58), all
    tests; Linux sweep 60/60 on two machines, all tests; std.gpu on an
    Apple M2 Pro (Metal) and an RTX 3060 (Vulkan), every kernel's
    SPIR-V valid under `spirv-val`.

  **Behaviour changes.** std's top-level statements run before the
  program's, so a program calling `main()` at its top level reaches
  std's globals. Every GPU buffer is created with the INDIRECT usage.

  **Known limits**: as in v0.7.1; a kernel function returns a value
  (a helper that only writes returns one its caller discards); 64-bit
  atomics on Metal are max and min only.

## Plan

What pat intends to do next, and the design questions still open. Each
performance item carries the measurement behind it; measure again before
starting one.

### Language and semantics

- **The interpreter's role.** The MIR interpreter is the reference
  semantics: the only implementation that does not share the C runtime
  with the compiled backends, hence the independent witness the
  four-mode sweep compares them against. Every language change goes into
  it first; it is kept obviously correct, not fast.
- **A `Default` trait** (open question): a generic `T` has no zero, so
  a generic sum takes its start value, `def total[T: Add](xs:
  Iterable[T], start: T) -> T` (Python's `sum(xs, start)`). A `Default`
  trait (`T.default()`: 0, 0.0, `""`, a user impl) would drop the
  parameter; add it if real code keeps asking for it.
- **Mutable iteration** (open question): `for var p in ps`, lending each
  element mutably. The index form (`ps[i].x += ...`) is already as fast
  as a borrow, so this is a question for the language, not for speed.
- **A move of a module-level binding at the top level** (not decided):
  `take1(move C)` outside any function is "undefined variable `C`" in the
  compiled modes and runs in the interpreter; the spec says what a
  function may do with the module's bindings, not the top level.
- **Named origins** (Mojo's `ref [origin]`): not planned; the elided,
  conservative rule stays until a real program cannot be written
  without per-parameter precision.
- **Drop at last use** (Mojo's ASAP destruction): rejected — drops stay
  at scope end, the predictable moment for `with`, locks and files.
- **Ad-hoc constructors** and a fixed-size `array[T, N]`: possible later
  additions (see Locked decisions).

### Known open defects

- `pat kernel` drops an interrupt that arrives while a cell compiles, or
  between two cells of a `run_all`.
- std.python's lazy start is not safe for pool threads.
- The checker's remaining holes for locals: a lambda that returns a
  captured local which is then changed; a nested function changing an
  immutable local of its enclosing function.
- A tuple of 9 or more elements clones an element class field by field.
- Variadic C functions at the FFI boundary are refused (Cranelift has no
  variadic calls). `patfmt` does not wrap a long string inside an
  exploded element, nor a `with` of several items. The LSP's rename
  refuses a member use whose receiver type it does not know when the
  name is ambiguous.

### Performance

- **`pat run`'s start-up: compilation on demand.** What is left of a
  start is the library's code that never runs: of examples/dataframe.pat's
  269 ms, check 83, MIR 82, Cranelift 65; of a hello world's 40 ms, check
  16. Not checking the library's bodies takes 30% off hello's run, 21%
  off dataframe.pat's. The design: check the program's bodies and every
  signature; lower the program; collect what the lowering asks of the
  library; check and lower those bodies, and again until nothing new is
  asked. The checker needs an entry that checks one body, and a library
  function whose return type is inferred needs its body checked when its
  signature is used. The alternative, the checked library cached between
  runs, must replay what the bodies' checks leave in the checker: the
  riskier of the two.
- **Reference counts on several threads.** Counts are plain while the
  pool is idle; what is left is the test of that flag at each count
  operation (6% of pystone). For objects on several running threads: a
  count atomic only for a value that crossed a thread boundary (sent to
  a task, a channel or a shared container), or biased counts (the owner
  thread's plain, the others' atomic). A change to the counts or to
  allocation is measured on a program whose pool is busy as well, at its
  usual thread count.
- **dict layout.** Index slots of 8 bytes (32 bits of hash, the
  position) with keys and values interleaved gain 8–10% on k-mer
  counting and take a pair from about 86 bytes to 57. Programs that read
  the runtime's layouts by offset (patdyn) change with it, so it waits
  for a release.
- **Module-level tables as constant data** (done for a list literal of
  scalars): tuples, lists of strings, elements that are not literals,
  reads inside a lambda, tables above 512 KB; and a large table literal's
  own code makes a release build slow.
- **Lists of lists**: each element read still tests the list's storage
  kind.
- **The remaining runtime costs**: the storage-kind switch per packed
  slot, `box_of_bits`, global reads by index; `list.sort` in the JIT's
  code (2 times slower than in a release build).
- **Release build time on Linux**: inlining the C runtime made
  plot.pat's release build twice as long. Three cold functions kept out
  of line (`pat_str_lit`, the panic, a release's last-holder path) keep
  the run time and take 19% off plot.pat's build, 25% off
  dataframe.pat's: the one to take if release build time matters again.
- **wasm**: replace asyncify (2.5x slower pystone where coroutines are
  linked) with wasm stack switching once wasmtime and the browsers ship
  it. std.net (WASI preview 1 has no sockets to open), std.python,
  std.gpu and std.process stay left out until then.

Measured and not taken, so not to be retried without new evidence:

- `wasm-opt -O3` as a final step, which Binaryen's documentation
  recommends: here it makes pystone 20% slower (the module 15% smaller),
  so plain wasm builds keep clang's output. `-msimd128`: the versioned
  loops no faster, pystone 25% slower.
- mimalloc on macOS and wasm: mixed on macOS (read_csv and std.stats
  faster, joins and groupbys slower), k-mer 2% slower on wasm. It stays
  Linux's allocator only.
- Profile-guided optimization of the C runtime: within ±2% on k-mer and
  pystone, std.stats' clr slower.
- One bounds test for an index that may count from the end: slower
  sorts (the computed index lengthens each access's dependency chain).
- Retain and release inlined into Cranelift's code: pystone under `pat
  run` 27% faster, other programs 4% at most, at 3–4% more start-up time
  for every program and larger dev builds.
- The compiler's own build with `lto = "thin"` and `codegen-units = 1`:
  `pat run` 5% faster, the cargo build twice as long. Worth it for
  distributed binaries only.
- `-march=x86-64-v2`, `-v3` or `native` through PAT_CFLAGS: no change on
  the genomics workloads.

### Tools and distribution

- **Publish the VS Code extension** on the Marketplace.
- **A public playground**: patplay's wasm mode compiles on the server and
  runs the visitor's program in the browser, so no visitor's program
  runs on the server (the compiler, which still reads untrusted input,
  keeps its limits and a container).

### The reviewability study

The claim that pat is built to be reviewed, measured: the same tasks
written by LLMs in pat, Python and Rust (compile and test pass rates),
and planted bugs to find in each. So far, writing: on harder tasks pat
passes first try on 16 of 20 with the guide and examples, 18 with tools
(Python 19, Rust 18). Review: one-line planted bugs in 100–320-line
programs are found in pat 20/20, Python 18/20, Rust 18/19 — saturated in
every language, pat reviewed as reliably as the others from a
12k-token guide. Next: the bug classes pat's design targets (unhandled
error paths, aliasing), or human reviewers.
