# pat tooling — projects, the build tool, the formatter, the editor

## Projects

A project is a directory with a `pat.toml` manifest, in the standard
layout `pat new` scaffolds:

```
demo/
  pat.toml            # the manifest
  src/                # the package: src/main.pat is the entry, the modules
  tests/              # a mini-project of its own, depending on ../src
  .gitignore          # target/, build/
```

```toml
[package]
name = "demo"
entry = "src/main.pat"      # default: main.pat, relative to the manifest
description = "..."

[pat]
commit = "ffdacff..."       # the pat commit the project is built with

[dependencies]
geo = { path = "../geo/src" }   # a directory (a project or a bare directory of modules)
patty = { github = "pat-language/patty", tag = "v0.3.0" }   # a git repository
```

- `import geo.vectors` in the project resolves to `<geo>/vectors.pat`;
  deeper paths map to directories (`geo.shapes.circle` →
  `<geo>/shapes/circle.pat`). Inside `<geo>`, the modules import each
  other from `<geo>` (`import vectors`), and `geo.vectors` and the bare
  `vectors` are one module. A dependency's own `pat.toml` brings its
  dependencies along (transitively): the manifest in its directory, or
  the one above it whose entry file is inside it (`geo = { path =
  "../geo/src" }`, the standard layout); one name bound to two different
  directories is an error.
- The manifest is a subset of TOML: `[section]` headers, `key = value`
  with a value a quoted string, an array of strings (over several lines
  too) or an inline table of strings, and `#` comments. A `#` or a `,`
  inside a quoted string belongs to the string (`description = "a #
  b"`, `{ path = "a,b" }`).
- Path dependencies and git dependencies ("Git dependencies" below): no
  registry; a git dependency's tag is its version, `pat.lock` records
  what was fetched.
- The tools find the project from the file they are given: the nearest
  `pat.toml` in the file's directory or above (so `patc file.pat` and
  `pat run file.pat` resolve dependency imports inside a project too,
  and the language server as well). A `pat.toml` found there that does
  not read is an error naming it and its line, in every tool: the file
  is not built without its project. `tests/` holds its own `pat.toml`
  (`<name>_tests` depending on `<name> = { path = "../src" }`), so test
  files import the package as `from <name>.<module> import ...` — the
  same import a downstream program writes.
- `[pat] commit` records the pat commit the project was last built and
  checked with (the old `PAT_COMMIT` file, now built into the manifest).
  Every project command warns when the running `pat` was built from a
  different commit (the pin may be a short hash).
- A `[build]` section carries the project's compile options, so a plain
  `pat build` (or `patc <file>` inside the project) builds it right;
  CLI flags override the manifest:

  ```toml
  [build]
  release = "true"              # the default profile is release
  no_overflow_checks = "true"   # int arithmetic wraps at 64 bits
  link = ["m", "z"]             # extern C libraries (patc --link / pat run --link)
  target = "wasm"               # wasm32-wasip1 (default: the host)
  lib = "true"                  # a cdylib/staticlib (patc --lib)
  pymodule = "true"             # a CPython extension module
  web = "true"                  # with target = "wasm": a browser-callable module (--web)
  cflags = "-g -O1"             # extra C compiler/linker flags (like PAT_CFLAGS)
  ```

  `pat run` honors the `no_overflow_checks` and `link` entries too (the
  overflow flag is read while the MIR is lowered; the libraries are
  loaded before the program runs).
- A `[native]` section gives a package a library of its own in Rust,
  whose C functions the package's `extern "C"` blocks declare (patui's
  egui shim):

  ```toml
  [native]
  crate = "native"              # the crate's directory (its Cargo.toml)
  lib = "geo_native"            # its [lib] name
  frameworks = ["AppKit"]       # macOS frameworks its static library needs
  libs = ["objc"]               # system libraries it needs
  ```

  The crate sets `crate-type = ["staticlib", "cdylib"]`. Every program
  of a project that has the package among its dependencies (or is the
  package) builds the crate with `cargo build --release` first (cargo's
  own check: quick when nothing changed); `patc` and `pat build` link
  the static library with its frameworks and libraries, `pat run` and
  `pat test` load the shared one (`pat test` builds it once, before its
  test processes start, which load it). `pat test` forks a file's tests
  from the process that compiled it, and a forked process may not be
  able to use what a library set up outside its own memory (Metal's
  ports and threads, a window system's connection, a driver's state),
  which the manifest does not tell. A package's native is forked from
  only when its `[native]` says `fork_safe = "true"`, the author's word
  that its library works in a forked process, whatever frameworks or
  system libraries it names; without the key (or with any other value)
  each test of a file that loads it starts a fresh process instead (one
  compile a test).

  The library can also be C files, compiled by pat itself (no cargo),
  alone or beside a crate:

  ```toml
  [native]
  lib = "geo"                   # the C library: libgeo_c.a / libgeo_c.dylib
  c = ["c/*.c", "vendor/x.c"]   # the C files (a `*` in a file name;
                                # an array may span lines)
  include = ["c/include"]       # their header directories
  cflags = "-DNDEBUG"           # their compile flags (after -O2 -fPIC)
  ```

  Without `crate`, a section with `c` has no crate (with neither, the
  crate is `native`). The objects go to `target/native-c/host/` (a cross
  target's to `target/native-c/<triple>/`, compiled by its clang against
  its sysroot); a C file is compiled again when it or a header it reads
  changed (the compiler's dependency files), every one when the flags
  changed, several at once. `patc` and `pat build` link
  `libgeo_c.a`, `pat run` and `pat test` load `libgeo_c.dylib` (`.so`).

### Git dependencies

A dependency can come from a git repository. The project names it, pat
fetches it, and `pat.lock` records exactly what was fetched:

```toml
[dependencies]
patty = { git = "https://github.com/pat-language/patty", tag = "v0.3.0" }
geo   = { github = "someone/geo", tag = "v1.2.0", dir = "lib" }
tools = { git = "git@gitlab.example.com:team/tools.git", rev = "4f1c2ab" }
local = { path = "../local/src" }
```

- **Source.** `git` takes any URL `git clone` accepts (https, ssh,
  `git@host:path`, a local path). `github = "owner/repo"` is short for
  `git = "https://github.com/owner/repo"`. pat runs the system `git`, so
  private repositories work with the user's own credentials (SSH keys,
  credential helpers).
- **Version.** Exactly one of:
  - `tag = "vX.Y.Z"`: a release, a git tag of the form `v` + semantic
    version. It is a *minimum* (see Version selection).
  - `rev = "<commit>"`: an exact commit (at least 7 hex digits, a
    commit reachable from one of the repository's branches or tags).
  - `branch = "<name>"`: the branch's tip when the lock was made.
- **Package root.** The dependency's directory is the repository's root,
  or `dir` inside it. Its `pat.toml` names its entry and its own
  dependencies; `import <name>.<module>` resolves inside the package
  directory exactly as for a path dependency (the directory holding the
  entry file, `src/` in the standard layout).
- **Identity.** A package is identified by its normalized URL: scheme,
  `.git` suffix and trailing slash removed, host lowercased
  (`github.com/pat-language/patty`). The key in `[dependencies]` is the
  name the importing project uses; two names for one URL, or one name for
  two URLs, is an error.
- **Transitive dependencies.** A fetched package's own git dependencies
  are fetched too. Its path dependencies must stay inside its repository;
  one that leaves it is an error. The project's own path dependencies
  belong to its graph: their git dependencies are resolved and locked
  with the project's (the `tests/` mini-project, a project of its own,
  has its own `pat.lock`).
- **Local replacement.** A path dependency of the project's own graph
  (the project's, or one of its path dependencies') replaces every git
  dependency of the same name, wherever in the graph it is required: the
  replaced package is neither fetched nor locked, and its requirements
  drop out with it. This is how a library is worked on locally inside an
  application that also receives it through a fetched package:

  ```toml
  [dependencies]
  patapi = { github = "pat-language/patapi", tag = "v0.1.0" }  # requires patdyn by tag
  patdyn = { path = "../patdyn/src" }                          # this copy is used
  ```

  Two path dependencies of one name that name different directories
  remain an error.

#### Version selection

pat picks one version of each package, by minimal version selection:

- Every `tag` requirement in the graph (the project's and every fetched
  package's) is a minimum. The selected version of a package is the
  highest of its minimums. Nothing newer than a stated minimum is chosen
  unless a manifest asks for it.
- Versions compare by semantic version (`v0.10.0` > `v0.9.3`); a
  pre-release (`v1.0.0-rc1`) is below its release.
- A package required both by `tag` and by `rev`/`branch`, or by two
  different `rev`s, resolves only if the top-level project names it with
  `rev` or `branch`: the top-level choice wins. Otherwise it is an error
  naming both requirements.
- A different major version (`v1` and `v2` of one URL) is an error; a
  project that needs both names two packages.

#### The lock file

`pat.lock`, beside `pat.toml`, records the resolved graph and is
committed with the project. It holds the git requirements it was
resolved from (those of the project's own manifests: its `pat.toml` and
its path dependencies'), then one entry a package of the graph:

```toml
# written by pat; edit pat.toml instead

[[requirement]]
name = "patty"
url = "github.com/pat-language/patty"
tag = "v0.3.0"
dir = ""

[[package]]
name = "patty"
url = "github.com/pat-language/patty"         # the identity
git = "https://github.com/pat-language/patty"  # where it is fetched from
version = "v0.3.0"          # or rev = "..." / branch = "..."
commit = "1700b0d4c2e5f0a9b8d7e6f5a4b3c2d1e0f9a8b7"
dir = ""
```

- While the project's own manifests name the requirements the lock
  records, builds use the locked commits and never re-resolve: the
  cache gets what it lacks, nothing else is looked up.
- pat checks a lock before using it, and refuses it (the error says to
  delete it and run `pat fetch`) unless each package's `commit` is a
  full hash, its `url` and `dir` are paths that stay inside the cache
  and the checkout, its `git` is the repository of its `url`, and each
  requirement has its package. A lock edited by hand, or by a hostile
  change to a repository, is refused before anything is fetched.
- pat runs git with the transports `file`, `git`, `http`, `https` and
  `ssh` only (`GIT_ALLOW_PROTOCOL`); a URL or a branch starting with `-`,
  or a URL naming a remote helper (`ext::...`), is an error in
  `pat.toml` and in `pat.lock`.
- A locked tag that now names another commit (the tag was moved) is an
  error naming the tag and both commits. It shows when the tag is
  fetched again: the cache lacks the package, or the lock is being
  remade.
- pat rewrites the lock when those requirements change (an entry added,
  removed, or its tag, rev, branch or dir changed): the graph is
  resolved again, every tag and every unchanged branch keeping its
  locked commit, so only the changed entries move.
- `pat update` re-resolves every `branch` entry; `pat update <name>`
  raises `<name>`'s tag in `pat.toml` to its newest release (pre-releases
  aside) of the same major version, then relocks.

#### The cache

Fetched repositories live in `$XDG_CACHE_HOME/pat/git` (else
`~/.cache/pat/git`, on Windows `%LOCALAPPDATA%\pat\git`), shared by
every project:

- `git/db/<url>.git`: a bare clone, fetched again only when a needed tag
  or commit is missing from it.
- `git/src/<url>@<commit>/`: the checked-out tree of one commit, written
  whole then renamed (parallel builds never see a partial tree), and
  never modified after.
- `git/build/<url>@<commit>/`: the native build of a package that has a
  `[native]` section (cargo's target directory, the C objects), kept out
  of its tree.

#### Commands

- `pat build`, `pat run`, `pat test`, `pat check` and `patc` fetch what
  the lock names and the cache lacks (relocking first when the
  requirements changed), printing one line per package version fetched
  (`fetching patty v0.3.0 (github.com/pat-language/patty)`). Resolving
  fetches every version a requirement names, the ones not selected
  included: their manifests carry requirements too.
- The language server reads the cache and never fetches: a dependency
  missing from the cache is one diagnostic on the import, saying to run
  `pat fetch`.
- `pat fetch` resolves, locks and fetches everything without building.
- A project whose graph has no git dependency is untouched: no lock, no
  cache.
- `--offline` (or `PAT_OFFLINE=1`) makes any needed fetch an error; the
  cache and the lock are used as they are.

#### The pat version

A project's `[pat] commit` pins the pat it is built with; the top-level
project's pin is the one checked. A package states the oldest pat it
supports with `[pat] version = "0.7.3"`; building it with an older pat is
an error naming both versions (every package of the graph is checked,
the project's own and its path dependencies' included).

#### Native code in a dependency

A fetched package with a `[native]` section builds its Rust crate or C
sources on the user's machine, as the package's own build does, into
the cache's `git/build/`; building a dependency runs code its author
wrote. pat prints one line when it first builds a dependency's native
code, its libraries missing (`building native code of patty (Rust
crate native/)`); a later build, cargo's quick check, prints nothing.

## The `pat` command

```
pat new <name>          scaffold <name>/ (pat.toml, src/main.pat, tests/, .gitignore)
pat run [args]          run the project's entry (compiled in memory)
pat run file.pat [args] run a file (compiled in memory)
pat run --interp ...    interpret instead (the reference semantics)
pat run --link <lib> ... load a shared library for `extern "C"` functions
pat build [--release] [--target T]   compile the project to target/debug/<name> (or target/release/; a cross target: target/<triple>/...)
pat check               load, lint, link and check the entry's program, then
                        every other file of the project (tests/, scripts, a
                        module the entry does not import), each as its own
                        program, as `pat test` and `pat run file.pat` load it
pat fmt                 format every .pat file of the project in place
                        (the project's files, for check, fmt and test: every
                        .pat under its root but in target/, hidden
                        directories, directories git ignores, and a
                        subdirectory whose pat.toml makes it a program of its
                        own: one that does not depend on the project's
                        source, as the tests' package does)
pat test [--interp] [--jobs N] [files]  run the test functions of the
                        project's files (or of the given files), each in a
                        process of its own (forked from the file's one compile,
                        or a fresh process where a fork-unsafe library is
                        loaded), N at once (the cores by default)
pat fetch               resolve, lock and fetch the git dependencies (no build)
pat update [name]       the git dependencies' branches at their tips again; with
                        a name, its tag raised to the newest release of its
                        major version (pat.toml edited), then the lock remade
pat audit [--json] [--deny caps] [--diff OLD_LOCK]  what the project and each
                        dependency can do: the capabilities their code uses,
                        what runs at their build ("Auditing dependencies")
pat <command> --offline any fetch the command needs is an error (PAT_OFFLINE=1)
pat [repl]              the REPL: each snippet compiled in memory and run
                        against the session (globals, functions, classes
                        persist; a redefinition replaces; a panic is
                        reported and the session goes on). The first
                        snippet compiles the runtime library (about 2 s);
                        each later one compiles only its own code and
                        what a redefinition changes, and imports the rest
                        (milliseconds). Ctrl-C while a snippet runs
                        stops it (a panic, `interrupted`): its functions
                        check for an interrupt at their entry and on each
                        loop's back edge. PAT_TIME=1 prints each snippet's
                        phase times, PAT_TIME=funcs the functions compiled
pat repl --interp       the REPL on the interpreter
pat --version           pat's version and the commit it was built from, on
                        one line: `pat 0.8.0 (1a2b3c4)`; patc, patfmt and
                        pat-lsp have it too
```

`pat run` checks the program, compiles it in memory with the
Cranelift backend and runs it in the `pat` process, against the C
runtime linked into `pat` at build time: no object files, no C
compiler at run time. `pat run --interp` interprets the program's MIR
instead: the reference semantics, the one implementation that does
not share the C runtime with the compiled modes (the four-mode sweep
compares them against it).

`pat test` runs every module-level function whose name starts with
`test_` in each file it is given, or in every file of the project when
none is named. A test function takes no parameters (value and type
parameters included) and is not `async`; it may declare `throws`. Each
test runs in a process of its own, its file and imports loaded as for
`pat run`. A file's tests share one compile: the file gets a generated
`main` that calls the test a process is told to run, and each test runs
in a process forked from the compiled one. A file with a `main` of its
own, or with a test that returns a value, runs a compile a test, the
test function as the program's entry (the file's `main` set aside), as
every test does under `--interp`. So does a file whose program loads a
foreign library into the compiling process (the project's `[build] link`
libraries, std.gpu's shim, the packages' native libraries): a forked
child keeps the library's memory but not what the library set up outside
it (Metal's ports and threads, a driver's state), and its first call
into the library can fail at random. Each of its tests starts from a
fresh process that compiles and loads the file itself, the tests running
in parallel as before; the report is the same. A package's native that
says `fork_safe = "true"` is the exception: a file whose program loads
no other foreign library is forked from. A test passes
when it returns; a failed `assert`, a panic, an error escaping it, or a
crash fails it, and the runner then shows what the test printed. A test
under `@panics("part of the message")` passes when a panic ends it whose
message contains the text, upper and lower case told apart; any other end
fails it: its return, an `exit`, an error escaping it, a panic whose
message, which the runner shows, does not contain the text. The message is
what follows `panic: ` on the standard error (`@panics("")` takes any). The
tests run in parallel, one process per core; the report lists them in
file and source order (`file.pat::test_name ... ok`), then the output of
each failure, then the count, and the exit status is non-zero when any
test failed. A file that does not load or check, or that defines a
`test_` function the runner cannot call bare, is reported once as
`ERROR` and counts as a failure. `--interp` runs the tests in the
interpreter.

`patc file.pat [-o out] [--release] [--no-overflow-checks] [--lib] [--pymodule] [--link name]
[--target wasm|x86_64-linux|aarch64-linux|x86_64-freebsd|aarch64-none|x86_64-none|aarch64-edios]
[--platform]` compiles one entry (spec/ownership.md §9 for the
library and Python outputs, "The platform module" for `--platform`); `patfmt` formats files (spec/style.md); `pat-lsp` is the
language server (used by the VS Code extension in `editors/vscode/`):
diagnostics as the code is edited (edits arrive incrementally), hover,
go-to-definition, completion (after a dot, the members of the
receiver's type; otherwise the names in scope, keywords and the
prelude) and rename: a local in its function, a program item in every
module, a field or a method by its owner's type (its definition, the
uses whose receiver has that type, the constructor's keywords; a use of
unknown receiver type makes the rename refuse when another type has a
member of the same name). The program is analyzed with the runtime
library appended (as `pat check` does), so a `from std.plot import
Figure` resolves: hover and go-to-definition reach the library's
source on disk (the runtime dir found from `$PAT_RUNTIME`, an
ancestor of the `pat-lsp` executable — a build in the repo — or the
support files, "Installation and support files"; else the sources are
materialized under `~/.cache/pat-lsp/`, on Windows
`%LOCALAPPDATA%\pat-lsp\`), and a std file
opened in the editor resolves its own names. Rename refuses a
standard-library name. An edited document is analyzed once its edits
stop for 150 ms, and hover, go-to-definition, completion and rename
reuse the analysis of the documents as they are. Each analysis runs on
a thread with a 64 MiB stack; a panic in it becomes one diagnostic on
the file and the server goes on. A document above 2 MiB is not
analyzed: one diagnostic says so (`pat check` checks it).
`PAT_LSP_LOG=1` writes a line to stderr for each analysis.

## Auditing dependencies

`pat audit` reports, for the project and for every package it depends
on, what that code is able to do: before trusting a dependency, or a
new version of one. It runs offline: it reads `pat.toml`, `pat.lock`
and the cache as they are, fetches nothing, builds nothing and runs no
code of any package (no native build either). A git dependency missing
from the cache is an error saying to run `pat fetch`, which fetches
without building.

```
pat audit                       the report, one section per package: the project first,
                                then the dependencies by name
pat audit --json                the same as data (below)
pat audit --deny process,net    exit 1 when a dependency uses one of these
pat audit --diff OLD_LOCK       only the capabilities each package gained or lost
                                since OLD_LOCK (`git show HEAD~1:pat.lock > /tmp/old.lock`)
```

### What is analysed

The program `pat audit` reads is the project's entry together with every
module of the project (the `.pat` files under the entry's directory) and
every module of every dependency (the files under its import root),
those the entry does not import included: a directory with a `pat.toml`
of its own, `target/` and hidden directories are left out. It is
loaded, linked and checked as `pat check` does, the runtime library
appended, so every call is the one the linker and the checker resolve:
an alias (`import std.process as p`, `from std.fs import open as o`), a
module-qualified call, and a method call whose receiver's type the
checker knows (`conn.read(n)` on a `Conn`, `self.child.kill()` on a
`Process`, through `Arc`, `Rc`, `Mutex` and `RwLock`). A std function
needs no import to be called, so imports are not what is counted:
calls are. A module that does not load or check is left out and named
(`not analysed: src/x.pat (...)`); when the program does not check
otherwise, it is analysed without the receivers' types, methods not
followed, and a warning says so.

Each function, method and module top level is a node of a call graph.
A use is reported where it is written, with its `file:line:col`
relative to the package's root:

- a call of a std function or method the table below gives a
  capability;
- an `unsafe` block (`unsafe`), an `extern "C"` declaration (`ffi`, one
  use per function declared), a `@kernel` function (`gpu`);
- a direct call of an internal of the runtime library (a `__` name such
  as `__fs_write_file`): the capabilities of the C functions the
  internal reaches, followed through the library, at the call
  (`__fs_write_file (std internal, reaching fopen (C))`).

A call into another package's function is an **indirect** use of each
capability that function reaches, its own or through further calls:
the report gives the path, each call's site and callee, to the use
(`main.pat:10:11 calls listing -> mid: src/mid.pat:9:12 calls shell ->
spawner: src/spawner.pat:10:11  run_process`). A function named without
being called (passed as a value) counts as called where it is named.
Not followed: an operator method called by its operator (`a + b`), and
a method called on a receiver whose type is a type parameter.

`[native]` is the capability `native` of the package that declares it.

### The capabilities of std

| capability | meaning |
|---|---|
| `process` | starts, waits for, signals another program |
| `net` | sockets: TCP, Unix domain, HTTP |
| `fs-read` | reads files, directories or their metadata |
| `fs-write` | creates, writes, renames or deletes files and directories, changes permissions |
| `env-read` | reads an environment variable |
| `env-write` | sets or removes an environment variable |
| `pty` | runs a program on a pseudo-terminal |
| `gpu` | uses the GPU |
| `ffi` | calls C code the package declares, or loads and runs foreign code (Python) |
| `unsafe` | an `unsafe` block: raw pointers, C calls |
| `native` | a `[native]` section: code compiled and linked at build time |

Every std module, decided:

| module | uses | the rest |
|---|---|---|
| std.process | `start_process`, `run_process`, `interrupt_process`, `signal_process`, `setsid` and every method of `Process`: process. `env_var`: env-read. `set_env`, `unset_env`: env-write. `open_fd`: fs-read, or fs-write by its mode (as `open`). `listen_unix_fd`, `connect_unix_fd`, `accept_fd`: net | `ProcessOutput`, `getuid`, `getpid`, `exe_path`, `process_exists`, `pipe`, `fdopen`, `close_fd`, `poll_fds`, `read_fd`, `read_fd_bytes`, `write_fd`, `write_fd_bytes`, `set_blocking`, `socketpair`, `read_at`, `write_at`: none (descriptors this process holds; passing one to a child is `start_process`'s) |
| std.pty | `start_pty`: pty and process; every method of `Pty`: pty | |
| std.net | `connect`, `listen`, `connect_unix`, `listen_unix`, `tls_connect`, every method of `Conn`, `Listener`, `TlsConn` and `TlsListener`: net. `tls_listen`: net and fs-read (its certificate and key) | the CA files a TLS client reads to verify a server: part of net |
| std.http | `http_get`, `http_request`: net | `HttpResponse`'s methods: none |
| std.fs | `open` with no mode or a mode that only reads (`"r"`, `"rb"`), `read_file`, `read_bytes`, `read_head`, `exists`, `list_dir`, `is_dir`, `is_file`, `is_link`, `stat`, `lstat`, `file_size`, `mtime`, `realpath`, `getcwd`, `file_mode`: fs-read. `open` with a mode holding `w`, `a`, `x` or `+`, or a mode that is not a literal; `write_file`, `write_bytes`, `remove`, `mkdir`, `makedirs`, `rename`, `chmod`: fs-write | `File`'s methods: none (`open` had it; a `Process`'s pipes are `File`s too) |
| std.csv | `read_csv`, `csv_reader`: fs-read. `write_csv`: fs-write | `csv_split`, `csv_join`: none |
| std.gzip (std.gz) | `gz_open`: by its mode, as `open` | `GzFile`'s methods: none |
| std.bgzf | `bgzf_open`, `tabix_open`: fs-read | the readers' methods: none |
| std.array | `load_npy`, `map_npy`: fs-read. `save_npy`: fs-write | none |
| std.table | `line_reader`, `byte_reader`, `index_lines`: fs-read | `scan_floats`, `scan_values` (memory) and the readers' methods: none |
| std.dataframe | `read_df`, `read_table`, `read_parquet`: fs-read. `write_df`, `write_parquet`: fs-write | none |
| std.parquet | `read_parquet`: fs-read. `write_parquet`: fs-write | |
| std.plot | `Figure.savefig`: fs-write | `Figure.svg` (text) and the rest: none |
| std.gpu | `gpu`, `gpu_buffer`, `kernel`, `dispatch`, `gpu_sorter`, every method of `Device`, `GpuBuffer`, `GpuBatch`, `AtomicBuffer`, `Kernel`, `GpuSorter`; a `@kernel` function: gpu | `f32_bits`, `f32_from_bits`, `f64_sort_key`, `f64_from_sort_key`: none; the kernel intrinsics (`workgroup_barrier`, `subgroup_*`, `coop_*`) run only in a `@kernel` function, which is the use |
| std.python | `py_run`, `py_eval`, `py_eval_array`, `py_set_array`: ffi (libpython loaded at run time, Python code run) | |
| std.ptr | none of its own: `alloc`, `ptr_at` and every access through a pointer are in an `unsafe` block, the use | |
| std.io | none: `print`, `eprint`, `read_line` and `exit` are the process's own streams and status | |
| std.args | none: the process's arguments | |
| std.time, std.datetime | none: clocks (`time_ns`, `datetime_now`, `date_today`, `local_utc_offset`) and `sleep` | |
| std.crypto, std.random | none: `random_bytes` and `os_seed` read the system's random source, nothing outside changes | |
| std.task, std.future, std.sync | none: the process's threads, tasks, channels and locks (`set_threads` too) | |
| std.json, std.yaml, std.toml, std.re, std.hash, std.math, std.stats, std.str, std.char, std.collections, std.option, std.result | none: computation | |

A direct call of a runtime-library internal is followed down to the C
functions the library declares: the process, pty, socket, GPU and
environment functions of the C runtime, `fopen` and `gzopen` (counted
as fs-write: their mode is not followed), `remove`, `rename`, the
directory and permission changes (fs-write), and the opens, stats and
listings (fs-read).

### Each package's section

- **source**: the project's directory; a path dependency's directory,
  and whether it replaces a git dependency of the same name required
  somewhere in the graph (a local replacement); a git dependency's URL,
  its version (tag, commit, or branch at commit) and locked commit, and
  whether the cached tree matches the commit: git compares the
  checkout with the commit in the cache's clone, offline, and names
  each file changed (`M`), missing (`D`) or added (`A`).
- **modules**: how many were analysed; each one left out, with why.
- **native**: the `[native]` section: the Rust crate (built with `cargo
  build --release`, which runs the crate's build scripts and its
  dependencies'), the C files and the compile command (`cc -O2 -fPIC
  -I<include> <cflags> -c <file>.c`), the frameworks and libraries
  linked, and whether it has been built already (a fetched package's
  build for its locked commit, in the cache's `git/build/`).
- **[build]**: the `cflags` and `link` of the package's manifest; only
  the project's apply, a dependency's are shown as not applied.
- **capabilities**: their names, then each capability's direct uses and
  its indirect ones, at most eight each (`--json` has all).

### `--deny`

`--deny` takes a comma-separated list of the capabilities above. The
report is printed as without it; then each use of a denied capability by
a dependency, direct or indirect (`native`: its `[native]` section), is
a line on stderr, `denied: <package> uses <capability>: <where>  <what>`,
and the status is 1. The project's own uses are not checked: the
project is what the user wrote. An unknown capability is an error.

### `--diff OLD_LOCK`

The report is made twice: with the project's `pat.lock`, and with the
git dependencies `OLD_LOCK` names (path dependencies are the same
directories in both). Only the packages whose capabilities differ are
shown: the version before and after, each capability gained (`+`, with
its uses) and lost (`-`); a package that appeared or went away is shown
as `(absent)` on that side. Nothing changed prints `no capability gained
or lost`. The packages `OLD_LOCK` names must be in the cache: after
`pat update` the previous versions still are. Read it before accepting
an update; `--deny` applies to the new report.

### `--json`

```json
{
  "version": 1,
  "warnings": ["..."],
  "packages": [
    {
      "name": "app",
      "top": true,
      "root": "/abs/path/to/app",
      "source": {"kind": "project", "path": "/abs/path/to/app"},
      "modules": 3,
      "not_analysed": [{"file": "src/x.pat", "error": "..."}],
      "native": null,
      "build": {"cflags": [], "link": ["sqlite3"], "applies": true},
      "capabilities": [
        {
          "capability": "process",
          "direct": [{"file": "main.pat", "line": 7, "col": 13, "what": "run_process"}],
          "indirect": [
            {
              "file": "src/spawner.pat", "line": 10, "col": 11, "what": "run_process",
              "package": "spawner",
              "via": [{"package": "app", "function": "main", "file": "main.pat", "line": 9,
                       "col": 11, "calls": "shell"}]
            }
          ]
        }
      ]
    }
  ]
}
```

- `source.kind` is `project`, `path` (`path`, `replaces`: the git
  dependencies it replaces, `inside`: the fetched package it is a path
  dependency of, when it is one) or `git` (`url`, `version`, `commit`,
  `checkout`, `cache`: `matches`, `differs` or `unverified`,
  `cache_detail`: the files, or why it was not verified).
- `native` is null or `{"crate", "lib", "c", "include", "cflags",
  "frameworks", "libs", "commands", "built"}` (paths relative to the
  package's root; `crate` null without a crate).
- A use's `file` is relative to the root of the package it is in; an
  indirect use's `package` is that package, and `via` lists the calls
  from this package's code to it, in order (each in `package`, inside
  `function`, at `file:line:col`, calling `calls`).
- `capabilities` lists only those used, in the order of the table above;
  `native` appears there with empty `direct` and `indirect` lists when the
  package has a `[native]` section.

With `--diff`:

```json
{"version": 1, "diff": [{"name": "lib", "old": "v0.1.0", "new": "v0.2.0",
  "gained": [{"capability": "process", "uses": ["src/lib.pat:9:12  run_process"]}],
  "lost": []}]}
```

## The notebook kernel

`pat kernel` serves a notebook (a notebook front end's engine) over JSON lines: one
request a line on stdin, one answer a line on stdout (the first,
`{"ready": true}`, once the runtime library is compiled). A notebook is
a list of cells, each a transformation of the state: the names the
cells bind or define. The cells run on the REPL's JIT session; what a
cell prints goes to its `output`, not to the protocol.

The engine takes each cell's effects from the checker (the borrow
module's `cell_effects`): the names it **reads** (through the functions
and the methods of the types it names too), the names it **binds**
(bindings, assignments, definitions, imports) and the names it
**mutates** (in place or consumed: `x.append(...)`, `x.f = ...`,
`x[i] = ...`, a `var self` or `own self` method, a `var` or `own`
argument, `move x`, a function body assigning a global). A local named
like a global counts for the global: the analysis errs toward running
more, never less.

- Running a cell: each value it mutates is cloned first (the values kept
  for the earlier cells stay as they were), the cell runs, and the
  values it bound or mutated are kept.
- Editing cell k (or inserting, deleting): the session goes back to the
  state after cell k-1 (the session after the runtime library, then
  cells 0..k-1 checked again, their values put back), runs cell k, then
  each later cell runs when it reads or mutates a name changed so far,
  else is checked again and its values put back (its output kept). A
  cell that does not check reads every name. The state after an edit is
  the state of the edited notebook run from the start.

| request | answer |
|---|---|
| `{"op": "append", "source": s}` | `{"cell": c}` |
| `{"op": "run_all", "cells": [s, ...]}` | the notebook replaced, run: `{"cells": [c, ...]}` |
| `{"op": "edit", "index": k, "source": s}` | `{"ran": [k, ...], "cells": [...]}` |
| `{"op": "insert", "index": k, "source": s}` | a cell before k: as `edit` |
| `{"op": "delete", "index": k}` | as `edit` |
| `{"op": "save_state", "path": p}` | the state written to p: `{"saved": p}` |
| `{"op": "open_state", "path": p, "cells": [s, ...]}` | the notebook opened from a saved state: `{"ran": [...], "cells": [...]}` |
| `{"op": "cells"}` | `{"cells": [...]}` |
| `{"op": "state", "width": n}` | `{"state": [{"name", "type", "value", "bound_by", "changed_by"}, ...]}` (the value as `print` shows it, cut at n characters; null for a function or a type) |

`save_state` writes each cell's source, effects, error and output, the
values it bound or mutated (the runtime's value codec: numbers,
strings, lists, tuples, sets, dicts, class instances, enums, ndarrays),
and what the functions the cells defined read and mutate. A cell holding
a value the codec cannot write (a function, a lock, a channel, a file,
a generator) is marked. `open_state` puts back each cell whose source is
the saved one at its place and whose reads no cell run before it
changed: its values decoded, its output kept, nothing run; the other
cells run as after an edit. The 50-cell notebook opens in 0.15 s,
running none of them (a whole run: 0.7 s).

A cell `c` is `{"index", "source", "error", "output", "ms", "ran",
"reads", "binds", "mutates"}`: `error` is null, a check error, or
`"panic"` (the panic's message is in `output`); `ran` says whether the
request ran it.

SIGINT stops the cell the kernel runs: its code checks for an interrupt
at each function's entry and each loop's back edge, and the cell ends
in a panic (`output` has `panic: interrupted`); the session goes on with
its state (the earlier cells' values; what the stopped cell had already
changed in place stays changed, as after any panic). A cell stops at the
next check: compiled pat code is checked (the cells, their functions,
the standard library's pat functions); a call into the C runtime (a
long sort, a blocking read) finishes first. SIGINT between requests is ignored. The kernel exits when its parent
process ends (its client gone while a cell runs). The checks cost
about 3% in a tight loop. `tools/notebook_bench.py` times the engine on a 50-cell
notebook: after the warm-up (about 2.5 s), a cell runs in about 14 ms.

## The wasm target

`patc file.pat -o file.wasm --target wasm` builds a WebAssembly module
for WASI preview 1 (wasm32-wasip1) through the LLVM backend;
`wasmtime run --dir=. file.wasm` runs it (`--dir` grants the files the
program opens). The build needs a WASI sysroot (`brew install
wasi-libc`, or `PAT_WASI_SYSROOT`) and `wasm-ld` (`brew install lld`).

The target leaves out what WASI preview 1 cannot carry: `std.net` (no
sockets to open), `std.python`, `std.gpu` and `std.process`. A program
that uses one is refused at build time with the module named.
Everything else — the values, ownership, errors, files, printing,
generators, tasks and async (see Build flags), `extern` C functions
from WASI's libc — behaves as in the other modes:
`MODES=wasm tools/sweep.sh` runs the examples under wasmtime and
compares them with the interpreter.

### In a web page

`runtime/web/pat_wasi.js` runs such a module in a browser, without a
WASI runtime: an ES module with no dependencies that supplies the WASI
calls pat's runtime makes. The program's current directory is an
in-memory file system (files given before the run, files the program
writes read back after); standard output and error go to callbacks,
standard input is given up front.

```js
import { runPat } from "./pat_wasi.js";
const wasm = await (await fetch("prog.wasm")).arrayBuffer();
const { code, fs } = await runPat(wasm, {
  args: ["prog", "--n", "3"], stdin: "", files: { "in.csv": "a,b\n1,2\n" },
  stdout: text => console.log(text), stderr: text => console.error(text),
});
fs.readText("out.svg"); // a file the program wrote
```

A sleep busy-waits, so a page runs the program in a Worker
(`runtime/web/worker.js`). `runtime/web/index.html` is a page that does
so: pick a module, its arguments, standard input and input files, run
it, download the files it wrote (`?wasm=URL&args=...&run` loads and
starts one). Serve the directory over HTTP (`python3 -m http.server`):
browsers do not load modules or workers from `file://`.

`node runtime/web/run_node.mjs prog.wasm [args...]` runs a module
through the same host in Node (a file the program opens for reading is
taken from the current directory; its writes stay in memory). The wasm
sweep runs every example this way too when `node` is installed
(`web=same`).

Values keep 64 bits on the 32-bit target: an `int` is an `i64`, and
the runtime's element and argument arrays hold 64-bit slots whatever
the pointer width.

### A browser-callable module: `--web`

`patc file.pat -o app.wasm --target wasm --web` (`pat build --target
wasm --web`, or `web = "true"` with `target = "wasm"` under `[build]`)
links a module the page calls into after it started, as a UI does:

- the program's `export def`s are exported under their names, with
  `malloc` and `free`, which the host uses to pass strings in;
- the functions declared under `extern "env":` are imports from the
  module `env`, the host's to supply (DOM calls and the like); any
  other undefined function is still a link error. Without `--web` such
  a function is refused, and the error points at `--web`.

```pat
extern "env":
    fn dom_set_text(handle: int, text: str)

export def on_event(msg_id: int, payload: str) -> none:
    """Called by the page for each event."""
    ...
```

`_start` runs `main` once (the setup); the instance stays alive and the
host calls the exports afterwards. Across the boundary an exported
function's `int`, `str` and `ptr` parameters and results are `i64` (a
`BigInt` in JavaScript; a `str` is the address of NUL-terminated UTF-8
bytes in the module's memory, which the host writes with `malloc`), a
`float` an `f64`, a `bool` an `i32`. An extern's `int` parameter is the
C `long` of wasm32, an `i32`, and its `str` a 32-bit address. What an
exported function prints is flushed to the host when the function
returns. `--web` applies to the wasm target only: with another target
it is an error.

## Cross compilation

`patc file.pat --target x86_64-linux` and `pat build --target
x86_64-linux` build an executable for another system: Linux on x86-64
(`x86_64-linux`, or the triple `x86_64-unknown-linux-gnu`) or on ARM64
(`aarch64-linux`), from macOS or from the other Linux, or FreeBSD on
x86-64 (`x86_64-freebsd`, the triple `x86_64-unknown-freebsd`; OPNsense
and pfSense run it). Both backends
cross-compile (Cranelift for a dev build, LLVM for `--release`, with
link-time optimization). `pat build` puts the executable in
`target/<triple>/release/` (or `debug/`), beside the host's.

The build compiles the runtime and links with a clang that knows the
target and lld (`-fuse-ld=lld`): `$PAT_CROSS_CC`, else Homebrew's LLVM
clang (`brew install llvm lld`), else `clang`. It links against a
**sysroot**, a copy of the target system's C library, kernel headers,
zlib and GCC runtime: `$PAT_SYSROOT`, else
`~/.pat/sysroots/<triple>`. `tools/sysroot.sh <ssh host>` makes one
from a Debian or Ubuntu machine of the target's kind (about 50 MB,
through `dpkg -L`). The executable runs on that machine and on systems
with a glibc at least as recent.

FreeBSD's sysroot is a release's base system: `tools/sysroot.sh
--freebsd 14.2` extracts `usr/include`, `usr/lib` and `lib` from that
release's `base.txz` (download.freebsd.org) into
`~/.pat/sysroots/x86_64-unknown-freebsd`, no FreeBSD machine needed.
clang compiles for the sysroot's release (`x86_64-unknown-freebsd14.2`,
read from its `sys/param.h`): the executable says it is for that
release, and runs on it and on every later one, so build against the
oldest release the program must run on. The C library's allocator is
kept (jemalloc; mimalloc replaces glibc's only). A TLS client finds
the system's CAs at `/etc/ssl/cert.pem`, else
`/usr/local/share/certs/ca-root-nss.crt`, else
`/usr/local/etc/ssl/cert.pem` (OPNsense's).

A package's native library (pat.toml `[native]`) is built with `cargo
build --target`, linked by the same clang against the same sysroot (and
its crates' C code compiled by it); Rust's standard library for the
target comes from `rustup target add <triple>`. Its C files are compiled
by that clang for the target. std.net's TLS (mbedTLS, for a program
on std.http or `tls_connect`) is compiled by that clang too and archived
by the `llvm-ar` beside it, once per target, in pat's cache.

A cross build makes a program: `--lib` and `--pymodule` do not apply,
and a program on `std.gpu` or `std.parquet` is refused (their shims
are built for the host). `tools/cross_sweep.sh <ssh host>` compiles
every example for the target in both modes, runs them on that machine
and compares their outputs with the interpreter's here (`TARGET=x86_64-freebsd`
for FreeBSD; `SSH="ssh -F <config>"` for a machine reached through a
jump host; the loop there runs under `sh`, whatever root's shell).

## A machine without an operating system

`patc prog.pat --target aarch64-none -o prog.a` compiles a program for a
bare processor: a kernel, a boot loader, a board. `x86_64-none` is the
same for x86-64. The output's extension says what is written:

- `-o prog.a`: a static library with the program's object, the runtime's
  core, the float functions (`math.c`, CORE-MATH) and the C library
  functions they call;
- `-o prog.o`: the program's object alone.

Both are ELF, compiled by LLVM as a release build is, with or without
`--release`, by `$PAT_CROSS_CC` or the release builds' clang. patc runs no
linker and needs none, nor a sysroot: the boot code, the linker script
and the link are the kernel's. `pat build --target aarch64-none` writes
`target/aarch64-none-elf/release/<name>.a`.

```console
$ patc prog.pat --target aarch64-none -o prog.a
$ ld.lld --gc-sections -T kernel.ld boot.o kernel.o prog.a -o kernel.elf
```

### What the kernel gives

The library leaves these functions undefined, and no other
(`runtime/c/freestanding/program.txt`):

| Function | What it does |
|---|---|
| `malloc`, `calloc`, `realloc`, `free` | C's; blocks aligned to 16 bytes, `NULL` when there is no room |
| `void pat_console_write(int64_t which, const char *bytes, int64_t n)` | writes to standard output (`which` 1) or standard error (3); 2 is standard error after what standard output holds, with `n` possibly 0 |
| `_Noreturn void pat_exit_now(int64_t code)` | ends the program (`exit`) |
| `_Noreturn void pat_panic_end(char *text)` | ends the program after a panic, `text` its message; the drops of the values in use have run |

A function the program declares in an `extern "C"` block is the kernel's
too, one of the C library's that the library does not bring (`labs`)
among them.

Every other function the library brings from outside pat is a default, a
weak definition: one of the same name in the kernel takes its place
everywhere, in the runtime and in the program, whichever comes first on
the linker's line. They are the C library's functions on bytes and text
(`memcpy`, `strlen`, `snprintf`, `strtod`...) and on floats (`floor`,
`fma`, `sqrt`...), and the runtime's hooks (`runtime/c/internal.h`):

| Default | What it does |
|---|---|
| `pat_usable_size` | 0: the room of a block is not known |
| `pat_core_lock`, `pat_core_unlock` | nothing, for one core; the lock over the class and variant tables |
| `pat_ext_drop`, `pat_ext_display`, `pat_ext_method`, `pat_ext_is_iterator`, `pat_ext_next` | nothing: the boxes of tasks, channels and locks, which this target does not make |
| `pat_ptr_debug_flag` | 0: a null pointer is not checked (`PAT_DEBUG_PTR` elsewhere) |

The object alone (`-o prog.o`) needs more: the runtime's core, compiled
from `runtime/c/core.c`, with what `runtime/c/freestanding/symbols.txt`
lists; `math.c`, `erfinv.c` and CORE-MATH for `**` and std.math; and,
called by the program itself, functions of
`runtime/c/freestanding/object.txt`. A float's `sqrt` is an instruction on
both processors; `floor`, `fma` and the other roundings are on aarch64,
and calls on x86-64.

### A runtime function written in pat

An `export def` of one of these names, the kernel's or a default, is the
function the runtime and the compiled program call: the boot code gives the
others.

```pat
export def memset(p: ptr[uint8], c: int32, n: uint64) -> ptr[uint8]:
    """Fill."""
    unsafe:
        for i in range(int(n)):
            p[i] = uint8(int(c) & 255)
        return p
```

Its signature is C's, or patc refuses the program: a `ptr[T]` of any `T`
for a pointer, `int` or `uint64` for `size_t` and `int64_t`, `int32` or
`uint32` for `int`, `float` for `double`, `float32` for `float`, `-> none`
for `void`. A variadic function (`snprintf`) and those of 128-bit integers
are C's to define, and every other function of the runtime (`pat_retain`,
`pat_main`) keeps its name to itself: an export that takes it is refused.

- **The body of `malloc`, `calloc`, `realloc` or `free` allocates
  nothing**, or it calls itself without end: `@no_alloc` above its
  `export def` makes patc check it (spec/effects.md). The
  code that is safe is that of a function called before the initialization
  ("Start and end"), and `malloc` is one: `pat_ensure_init` calls it before
  the top-level statements run. The allocator keeps its state in module
  variables that are initialised data (`var heap_next = HEAP`, `var
  heap_free: ptr[int] = null()`): they have their declared value at the
  first call, and what the calls store stays.
- **The body of `memcpy`, `memset` and the others on bytes** copies and
  fills with loops over `p[i]`, of scalars or of `simd` values: the
  compiler makes no call of `memset` or `memcpy` out of a loop on this
  target. A string or a list used there calls them.
- **`pat_exit_now` and `pat_panic_end` do not return.** One written in pat
  that reaches its end stops the processor on a trap (`brk`, `ud2`), an
  exception for the kernel's handler. `pat_panic_end` gets the text as a
  `ptr[uint8]`, NUL-terminated, and may be called when memory is out: it
  allocates nothing. The text is in a buffer of the library's, whole up to
  1,023 bytes and cut there: a panic allocates nothing for it, and
  `malloc` may panic, before the initialization too. A message that is
  computed (`panic(f"no block {n}")`) is a text like another, and takes
  memory.
- `pat_console_write` is called while a value is being printed: a `print`
  in it starts the same call again.

Another target gives these names no such meaning: there the function takes
the C library's place in the whole process, or the link fails.

### Start and end

The runtime calls nothing by itself: the boot code starts the program.

| Call | Who calls it | What it does | What is ready before |
|---|---|---|---|
| `pat_ensure_init()` | the boot code, or `pat_start` | the initialization: the runtime's tables, the program's classes and string literals, then the top-level statements of its modules, in a program's order (spec/modules.md) | a stack; `.data` in place and `.bss` zeroed; the floating-point registers on; `malloc` and the other three; what the top-level statements reach: `pat_console_write`, memory and devices, mapped |
| `pat_main()` | `pat_start`, or the boot code | runs `main`, alone; its result is a value of the program's | the initialization done |
| an `export def`'s name | anyone | runs the function's body, alone | the initialization done, but for the functions below |

`pat_start()` is the first two in order, as an executable runs them: it
also reports an error that leaves `main`, and returns the exit code. A boot
code that runs no `main` calls `pat_ensure_init()`, then the program's
exported functions. `pat_ensure_init` does its work at its first call and
nothing after, so `pat_start` after it runs `main` alone. Its parts, for a
kernel that links the object without the library's start
(`runtime/c/freestanding/support.c`), are `pat_core_init()`, `pat_init()`
and `pat_top()`, the top-level statements; `pat_top`'s result and
`pat_main`'s are given back with `pat_release`.

```pat
LIMIT = 4096
var count = 7

export def kmain() -> none:
    """Called by the boot code after pat_ensure_init()."""
    print(LIMIT, count)
```

**An exported function called before the initialization** (the allocator
that `malloc` calls, an early console) may use its arguments, local
variables of the scalar types, the fixed-width ones and `ptr[T]`,
arithmetic and comparisons on them, `p[i]` and the other accesses, loops
over `range`, `extern "C"` functions, functions of the program's that do
the same, and the module's constants, variables and tables that are data:

- **A constant** of a scalar type bound to a constant expression
  (spec/style.md, "Globals") is its value.
- **A variable** (`var`) of type `int`, `float`, `bool`, `char`, a
  fixed-width type but `float16` and `bfloat16`, or `ptr[T]` is initialised
  data, read and written in place, when the first binding of its name is a
  statement of the module's top level itself, to a constant expression, a
  constant or, for a `ptr[T]`, `null()` or `static_alloc(…)`. It is in
  `.data`, or in `.bss` when the value is zero. The declaration is that
  data and stores nothing when `pat_top` reaches it: what an earlier call
  stored stays. Every other assignment runs as written, one that repeats
  the declaration included.
- **A table** (a constant list of constant scalars, or a constant text's
  bytes or characters: `BANNER = encode_utf8("booting\n")`; spec/style.md)
  gives `TABLE[i]`, `len(TABLE)` and `for x in TABLE` from its data, and
  `ptr_of(TABLE)` (spec/stdlib.md, std.ptr) the address of that data. Its value
  as a list (an argument of a function, `sum(TABLE)`, `x in TABLE`,
  `print(TABLE)`) is made by its statement.
- **A region** of `static_alloc` (spec/stdlib.md, std.ptr) is in `.bss`, at
  its alignment, and the name bound to it holds its address, which the link
  fixes: page tables, stacks, a DMA buffer, an allocator's first room.

  ```
  PAGE = 1 << 12
  KERNEL_L1: ptr[uint64] = static_alloc(512, align = PAGE)
  STACK: ptr[uint8] = static_alloc(PAGE * 4, align = 16)
  ```

  Each region is an input section of its own, `.bss.pat_static_<number>`:
  a linker script that places `.bss*` holds them, at an alignment of up to
  2 MB. The boot code zeroes them with the rest of `.bss`.
- **A `@c_layout` class's fields** (spec/stdlib.md, std.ptr), through a
  `ptr[C]`; `size_of` and `offset_of` are numbers.

On these targets a read of such a constant, variable or table ahead of its
statement gives the declared value; on the others it is the `NameError` of
spec/modules.md. The rest waits for the initialization: a variable declared
under an `if` or with a value that is computed panics there with that
`NameError`; strings, lists, classes, closures and `print` need the
runtime's tables and `malloc`.

An exported function that a top-level statement reaches through C runs at
once, with the variables set so far, and so does a call of
`pat_ensure_init` there: it returns, the initialization still under way.
An error cannot leave a top-level statement (the compiler refuses the
program); a panic in one runs the drops of the values in use, then
`pat_panic_end`, as anywhere else. A panic can come at any point:
`pat_exit_now` and `pat_panic_end` answer from the first call on.

The generated code uses the floating-point registers: an interrupt handler
saves those too. One core runs pat code at a time, and an interrupt
handler that calls pat runs while no other pat code is halfway, but for a
function that is `@no_alloc` and `@no_panic` (spec/effects.md): it uses
nothing of the runtime's, and may run at any point, if the module variables
and the memory that it shares with the interrupted code are written for it.

### Memory and device registers

`p[i]`, `p[i] = v` and `p.take(i)` of a `ptr[T]` are one load or one store
of T's width (spec/stdlib.md, std.ptr: 1, 2 or 4 bytes for the
fixed-width types of that size, 8 for the others), and `p[i] += v` one
load then one store, also at an address known only when the program runs.
The access is whole when the program uses a part of the value (`p[0] &
255` of a `ptr[uint32]` reads 4 bytes) and is not joined with its
neighbour's. A device's register of 1, 2, 4 or 8 bytes is read and written
at its width. Elsewhere the compiler chooses the accesses: a
`ptr[simd[T, N]]`'s element, `p.meta(i)`, `p.data(i)`, `p.set_data(i, x)`,
the methods that copy a run of values.

A field of a `@c_layout` class (`p[i].esr`, `p[i].x[k]`) is accessed in the
same way, at the field's width: an exception's frame, a descriptor. In a
packed class, a field whose place is no multiple of its width is read and
written byte by byte on aarch64, which holds before the MMU is on, and by one
instruction on x86-64; the whole is then not one access. `q[j] = p[i]` is a
call of `memmove`. A register among the fields is read with `read_volatile`,
on the `ptr_at` of its address (`offset_of`, spec/stdlib.md).

**The address is a multiple of T's width** (of the lane's, for a `simd`):
the program sees to it, for the pointers it makes with `ptr_at` or gets
from C; `alloc` and `static_alloc` give such addresses. Any other is
undefined behaviour: on aarch64 it faults before the MMU is on. A hosted
build takes any address.

What is promised of `p[i]` is the width, not that each access happens: the
compiler may leave out an access whose value it knows or nobody uses, make
one of two equal ones, and move one past accesses of other addresses.

**A device's register is read and written with `p.read_volatile(i)` and
`p.write_volatile(i, v)`** (spec/stdlib.md, std.ptr): each is one
instruction of T's width, made exactly once where it is written, in order
with the other volatile accesses and the calls of `extern "C"` functions.

```
unsafe:
    var uart: ptr[uint32] = ptr_at(0x09000000)
    while uart.read_volatile(6) & uint32(32) != uint32(0):
        pass
    uart.write_volatile(0, uint32(65))
```

They order the compiler's instructions, not the processor's: a barrier the
device asks for (`dsb`, `dmb`, `isb`) is an `extern "C"` function of the
kernel's, called between the accesses.

A word shared with an interrupt handler is in memory a `ptr[T]` leads to
(from `static_alloc`, `alloc`, or an address of the kernel's), read and
written with these two methods on the program's side and as `volatile` on a
C handler's. A module's variable is the compiler's to keep in a register,
and has no address a program can take: the variable holds the pointer.

The accesses of the runtime and of the program's own values are aligned
too, so the program runs before the MMU is on, when all memory is of the
device kind.

### What is refused

A program that reaches something the target does not have is refused, one
error for each line that uses it:

```
prog.pat:8:13: error: the aarch64-none target does not support std.fs (`read_file`): it has no operating system
```

That is: files and standard input, sockets, processes and the
environment, program arguments, clocks, tasks and async, generators,
std.sync (channels, locks, `Arc`), std.gzip, std.re, std.table,
std.dataframe, std.python, random seeds from the system. Code the program
does not reach is not looked at. The language, the prelude's collections,
f-strings, errors, std.math, std.json and std.array's elementwise
functions are there. `--lib`, `--pymodule`, `--link` and a package's native library do
not apply.

`tests/freestanding_target.rs` compares the library's undefined symbols
with `program.txt`, both ways, holds objects to `object.txt`, checks the
refusals, links a kernel with its own definitions, and compares the C
library functions and the float functions with the host's.

## A program of edios

`--target aarch64-edios` compiles a program of edios, a small operating
system whose programs pat compiles. It is `aarch64-none`, the outputs, the
code generated and the functions the program is linked with included, and
the sections of std that the system has. `pat build --target aarch64-edios`
writes `target/aarch64-edios/release/<name>.a`. The kernel keeps
`aarch64-none`.

The library leaves undefined the functions of "What the kernel gives" and
those of the sections the program uses, and no other
(`runtime/c/freestanding/sections.txt`). The system's **platform module**
defines the second:

| Section | What it gives a program | Functions |
|---|---|---|
| args | `argv()` | `args` |
| stdin | `stdin()`, `read_line()` | `read` |
| files | `open` and the `File`'s methods but `fileno()`, `read_file`, `write_file`, `exists`, `remove`; of std.fs `read_bytes`, `write_bytes`, `read_head`, `list_dir`, `is_dir`, `is_file`, `file_size`, `mtime`, `stat`, `mkdir`, `makedirs`, `rename`; `gz_open` and the `GzFile`'s methods | `open`, `read`, `write`, `close`, `about`, `mkdir`, `remove`, `rename` |
| clock | `perf_counter()` | `clock` |
| date | `time_ns()`, `local_utc_offset(t)`, and with them all of std.datetime | `date` |
| random | `random_bytes(n)` of std.crypto and what draws from it (`ed25519_keypair`, the salt of `argon2id_hash`), `os_seed()` of std.random | `random` |
| stacks | generators (`yield`) | `stack`, `unstack` |
| tasks | `spawn`, `join()`, `par_map`, `async def`, `await`, `block_on`, `gather`, `sleep`, std.sync, std.future | `ready`, `clock`, `stack`, `unstack`, `write` |
| process | `start_process(argv, pipes = false)`, with `stdin`, `stdout` and `stderr` or not, the `Process`'s `wait()`, `poll()` and `pid` | `start`, `wait`, `poll`, `back` |
| net | `connect`, `listen`, the `Listener`, the `Conn` but for `peer_uid()` | `connect`, `listen`, `accept`, `addresses`, `read`, `close`, and those of `tasks` |
| net, files, date and random | `tls_connect`, `tls_upgrade` and the `TlsConn`; std.http | those of the four |
| pipes | `start_process(argv)`, with files for some of the streams or not, the `Process`'s `stdin`, `stdout`, `stderr` and `send()`, `pipe`, `fdopen`, `close_fd`; `run_process(argv, input)`, which uses the functions of `tasks` too | `pipe`, `read`, `write`, `close`, and those of `process` |

### The platform module

It is a pat module that defines these functions, all of them, by these
names:

```
def args(to: ptr[uint8], n: int) -> int
def read(file: int, to: ptr[uint8], n: int) -> int
def open(name: ptr[uint8], n: int, mode: int) -> int
def write(file: int, bytes: ptr[uint8], n: int) -> int
def close(file: int) -> int
def back(file: int, n: int) -> int
def about(name: ptr[uint8], n: int, out: ptr[int]) -> int
def mkdir(name: ptr[uint8], n: int) -> int
def remove(name: ptr[uint8], n: int) -> int
def rename(name: ptr[uint8], n: int, to: ptr[uint8], m: int) -> int
def clock() -> int
def date() -> int
def random(to: ptr[uint8], n: int) -> int
def stack(bytes: int) -> int
def unstack(address: int) -> int
def ready(things: ptr[int], n: int, until: int) -> int
def start(texts: ptr[uint8], n: int, input: int, output: int, errors: int) -> int
def wait(child: int) -> int
def poll(child: int) -> int
def pipe(ends: ptr[int]) -> int
def connect(host: ptr[uint8], n: int, port: int) -> int
def listen(host: ptr[uint8], n: int, port: int) -> int
def accept(file: int) -> int
def addresses(file: int, out: ptr[int]) -> int
```

A parameter may have another name and a default value, for the module's own
calls. A function of any other name is private to the module.

`--platform` says that the file is the platform module of the target's
system:

```
patc platform.pat --target aarch64-edios --platform -o platform.o
patc prog.pat --target aarch64-edios -o prog.a
ld.lld -T program.ld start.o platform.o prog.a -o prog.elf
```

patc checks each signature, says at once every function that is missing (a
version of pat may ask for more than the one before), and writes one object
(`-o` ends in `.o`). It defines `pat_sys_args`, `pat_sys_read` and the
others, each the function of that name, and the module's own `export def`s;
nothing else in it is seen outside. The system compiles the module once, and
links the object with the library of each program, ahead of it: the module
uses the runtime there. An object compiled before one of the functions was
asked for still links, with `--gc-sections`, with the programs that do not
reach that function. `start.o` and `program.ld`, the first instructions and
the memory's layout, are the system's.

The functions work before the program's own initialization, with what "An
exported function called before the initialization" (above) has: numbers,
pointers, constant tables, `extern "C"` functions, `panic` with a constant
text. A line they reach that makes a string, a list or an object, prints,
or uses a section, which stands on the module, is refused. So is a
statement that would run at the top level of the module, or of one it
imports: that holds definitions and constant values alone. The module may
define `program.txt`'s functions too, by `export def` with their own names.

What each function does:

- **An error is a negative result**, Linux's errno negated: -5 reaches the
  program as `IoError("read stdin: Input/output error (os error 5)")`. The
  texts are the library's (`strerror`, a weak definition; the table is
  below), and a number it has no text for shows as `Unknown error (os error
  777)`.
- **A name** is `n` bytes of UTF-8 without a zero among them; nothing is
  said of the byte after them. It is the one the program wrote:
  `"/dev/stdin"` reaches `open` as it is.
- `args` copies up to `n` bytes of the arguments, each a text ended by a
  zero, the program's own name first; it gives how many bytes there are in
  all.
- `open` gives the file's number, 0 or more. `mode` is 0 to read, 1 to
  write from nothing, 2 to add at the end, and 3 for a directory whose names
  are read. A directory in modes 0 to 2 is error 21, a file in mode 3 error
  20.
- `read` gives the next bytes, `n` at most, 1 to 4096: how many, fewer as it
  likes, and 0 at the end alone. File -4096 is standard input, which it
  waits for, one line at most when it is typed. Of a directory it gives
  whole names, each ended by a zero, in any order, `.` and `..` or not; `n`
  is then 4096. Of a pipe it gives what is there, waits while there is
  nothing, and gives 0 once nobody has the end to write.
- `write` takes the next bytes, 1 to 4096: it gives how many it took, 1 at
  least. The library calls again for the rest. A pipe takes what fits, and
  is waited for while nothing fits; once nobody has the end to read it is
  error 32, and the program goes on.
- `close` is called once for each number that `open` or `pipe` gave, after a
  failed read or write too, whatever children had it, and the number is free
  again even when it gives an error. The last program to close a file is
  told the error of its last writes. For a number that is not open, which a
  program can give `close_fd` or `fdopen`, it is error 9, as for a `read` and
  a `write`.
- `about` writes three words at `out`: 1 for a file, 2 for a directory or 3
  for anything else; the size; the time of the last change, in nanoseconds
  since 1970. It gives 0, as do `mkdir`, `remove` (a file or an empty
  directory) and `rename`, which takes the place of a file that is there.
- `clock` gives nanoseconds since some start; it never goes back.
- `date` gives nanoseconds since 1970, in UTC. It has no error: a machine
  without a clock gives its best guess, 0 at worst, never a negative number.
  It may go back, when the clock is set; `clock` is what measures durations.
- `random` writes `n` random bytes at `to`, `n` from 1 to 256. It gives 0 when
  all of them are there, else an error, and the program panics
  (`RuntimeError: getentropy failed`). The library calls it again for more
  bytes.
- `stack` gives the lowest address of a stack of `bytes` bytes, whose pages
  come when they are touched, zeroed or not. It is above a range that is
  never mapped, so that an overflow is a fault. The library takes the
  highest multiple of 16 in the stack for its top.
- `unstack` takes back a stack, given the address that `stack` gave, which
  the program uses no more. It gives 0; after an error the program goes on.
- `ready` waits until one of `n` things is there, or until a time. At
  `things` there are three ints for each: what is waited for, 0 for a file
  that can be read, 1 for a file that can be written, 2 for a child that has
  ended; its number, the one that `read`, `write` or `wait` is then called
  with; and a word that the function writes, 1 when it is there and 0 when it
  is not. `n` is 0 to 128. `until` is a time of `clock`, or -1 for no limit;
  one that is past asks for a look, without a wait. It gives how many are
  there, 0 when the time came first, or an error for the call as a whole; the
  library calls again after error 4. It takes nothing: a file can be read
  when a `read` would not wait, whether it gives bytes, the end or an error,
  and written when a `write` of one byte would not wait, or would give an
  error; a file on a disk always can. A number that stands for nothing is
  there: the call that follows says the error. With `n` 0 and a time it is a
  sleep; it is never called with `n` 0 and -1. It may come back some
  milliseconds after the time, or before it: the library looks at `clock`.
- **The numbers of this program's own streams** in `ready` are -4096 for
  standard input, as in `read`, -4095 for standard output and -4094 for
  standard error: 0, 1 and 2 are files that `open` gave. `write` takes the
  last two as well, for what is printed while other tasks run: it takes what
  there is room for. After an error there, `pat_console_write` is given the
  rest.
- `start` starts a program: `n` bytes of texts each ended by a zero, the
  program first, then its arguments. `input`, `output` and `errors` are the
  numbers of the files it reads and writes, that `open` or `pipe` gave, or
  -4096 for this program's own standard stream; `output` and `errors` may be
  the same number. It gives the child's number, 0 or more. The child shares
  these three files, the place in them included, and has nothing else that
  this program has open. This program keeps its numbers, and closes each of
  them itself, whether the child started or not.
- `wait` waits for the child's end; it gives its status, 0 to 255, or 256
  when the system ended it.
- `poll` says without waiting whether the child ended: its status as `wait`
  gives it, or -4096 while it runs. After any other answer, and after
  `wait`, the library asks about that child no more.
- `back` moves a file that is read, or standard input (file -4096), back by
  `n` bytes, that were read from it and that the program has not used, for
  the child that reads them next. It is called before `start`. It gives 0,
  or error 29 for one that cannot, a console or a pipe: what was read ahead
  stays with this program, as it does when standard input gives any error.
  Another error of a file is that of the start (`start_process: stdin:
  Invalid argument (os error 22)`).
- `pipe` makes a pipe, and writes two numbers at `ends`: the end to read,
  then the end to write. `read`, `write`, `close`, `ready` and `start` take
  them as those of `open`. It gives 0; after an error there is no pipe, and
  what is at `ends` is not read.
- `connect` starts a connection to a port, 0 to 65535, of a host: `n` bytes,
  a name or an address. It gives a number at once, or an error; the system
  looks the name up and makes the connection meanwhile. `ready` says that the
  number can be written once that is over, well or not, and `addresses` then
  gives 0 or the error.
- `listen` takes the connections to a port of this machine's address `host`;
  port 0 is a free one, which `addresses` tells. It gives a number at once, or
  an error. `ready` says that the number can be read when a connection waits.
- `accept` gives the number of the next connection that waits on a listener.
  It never waits: it is error 11 when there is none, which happens after
  `ready` too, when two tasks or two programs wait on one listener. The
  library then waits again.
- `addresses` writes four ints at `out`: this end's address, its port, the
  other end's address, its port; the last two are 0 for a listener. An address
  is IPv4's in one int, the first byte highest: 10.0.2.15 is 0x0A00020F. It
  gives 0, or an error: for a connection that was not made, the reason. The
  library calls it for a number of `connect` after `ready` alone.
- **A connection's number** is 0 to 2,147,483,647, and `read`, `write`, `close`
  and `ready` take it as a pipe's. `read` gives 0 at the end of what the other
  end sent, and error 104 after a reset; `write` takes what fits, and is error
  32 or 104 once the other end is gone. The library calls either one after
  `ready` has said that it would not wait. `close` is right at any time, on a
  connection that is being made too, and returns at once: the system sends
  what is left.

### Dates and random bytes

- **Local time is UTC**: the system has no time zones, and
  `local_utc_offset(t)` is 0, as on wasm. `datetime_now()` and `date_today()`
  are UTC's; an offset given to `datetime_now(offset)` or `astimezone(offset)`
  counts as everywhere.
- **What needs neither the date nor random bytes** asks for neither: dates
  made, parsed and computed, hashes, signatures, a generator with a seed of the
  program's. Local time (`timestamp()` of a value without an offset) is of the
  section date.
- `getentropy` may be the name of a program's own function.

### Files

They answer as on the other systems, their errors' texts included.

- **A write** goes to a page of 4096 bytes that the file, or the end of a
  pipe, has. The page is sent when it is full, at `close()`, before the
  next operation on files or the start of a program, and when the program
  ends: at the end of `main`, `exit()`, an error that leaves `main`, a
  panic, no memory left. A page that fails is an error of its own file,
  said once: by the write that sent it, or else by the file's next `write`
  or its `close()`. The operation that caused the sending goes on.
- **A read** fills a buffer of 4096 bytes, which grows with the longest
  line. A file opened to be read has no page. `read_bytes(n)` asks again
  until it has the `n` bytes or the end; from 4096 bytes on they go straight
  to its list.
- **A name that holds a NUL** is refused before the system is asked, as
  everywhere (spec/stdlib.md, "std.fs").
- `File.fileno()`, and of std.fs `chmod`, `file_mode`, `is_link`, `lstat`,
  `realpath` and `getcwd`, are refused.

### Figures

`Figure.savefig` of std.plot writes an svg, a png or a pdf, the bytes of the
other systems, with the same errors. zlib compresses the last two ("Gzip"
below). `savefig` uses the section files, and drawing the section tasks, as
`svg()` does.

### Gzip

std.gzip is that of the other systems (spec/stdlib.md, "std.gzip"), from the
same source (`runtime/std/gz.pat`, `runtime/std/gzmem.pat`): the bytes, the
results, the errors' texts.

- **`gzip()` and `gunzip()`** work in memory and use no section.
- **`gz_open`** uses the section files: `"r"` for gzip, BGZF or plain text,
  `"w"`, `"bgzf"`. A file is read from its first byte to its last, 4096 bytes
  a call at most, so what the system gives for a name may be a pipe. The name
  goes to `open` as it is: `gz_open("/dev/stdin", "r")` reads standard input
  on a system that has a file of that name, and is `cannot open /dev/stdin` on
  another.
- **What is written** with `"w"` goes to the system as zlib gives it, 4096
  bytes a call at most; with `"bgzf"` it goes through a page, as a `File`'s
  ("Files" above). `close()`, or the end of a `with`, writes the end of the
  file and says the errors that no `write` said.
- **In a task**, a read or a write that has to wait leaves the others run.
- **zlib** (`runtime/vendor/zlib`) is in the library of a program that calls
  std.gzip or `savefig`, the parts it uses alone: about 40 KB of code and
  tables for `gzip()` or for `gunzip()`, 110 KB for `gz_open`, which reads and
  writes, 70 KB for `savefig`. It takes its memory from the program's `malloc`:
  about 270 KB to compress, 40 KB to decompress, besides a file's buffers.
  Its functions have names of their own there (`z_inflate`), so `inflate`,
  `crc32` or `gzread` may be a program's.
- std.bgzf (`bgzf_open`, `tabix_open`), which reads at any place of a file, is
  refused.

### Generators

They are those of the other systems (spec/types.md, "Generators"): the
items, `throw()`, `close()`, the errors, the drops, a panic inside.

- **A stack** is of 2 MB (2,097,152 bytes), asked for at a generator's first
  `next()`. At the generator's end it is kept for the next one, as it is, up
  to 16 of them; past those, `unstack` takes it back. A `for` straight over a
  generator's call that compiles to a loop has none.
- **No stack** (`stack` gives an error, whichever it is) ends the program as
  on the other systems: `panic: out of memory (coroutine stack)`, status 1,
  after the open files' pages are sent.
- **The platform module runs on the generator's stack** when the body reads,
  writes or panics: `pat_panic_end` too is called there.

### Tasks

They are those of the other systems (spec/stdlib.md, "std.task",
"std.sync", "std.future"), on the program's one thread: a task runs until it
waits, then the next one that can runs. The tasks take the turns that one
processor would give them; the results are the same.

- **The program waits in one place.** A task that would wait in the system
  (a `read`, a `write`, a child's `wait`, `sleep`) is put down with what it
  waits for, and the others run. When none can, `ready` is called once, for
  everything that the tasks and the event loops wait for and the first of
  their times. `read`, `write` and `wait` are then called for what is there.
  So a task that reads a pipe and one that fills it, whichever programs are
  between them, both go on.
- **More than 128 things** are asked about in slices of 128: a look at each,
  then a wait of 10 ms at most on one of them, in turn, until something is
  there. While tasks always can run, those that wait are looked at every 64
  turns.
- **A program that runs one task alone calls straight.** `ready` is not
  asked when nothing else could run meanwhile, but for a time (`sleep`), an
  event loop and `run_process`. A program that uses locks, channels,
  generators or pipes and has neither a task, a future, `sleep` nor
  `run_process` is linked with a platform module that lacks `ready`.
- **`print` in a task** waits for room as a write does, the bytes of one call
  together. Before an operation on files, the pages of the others are sent as
  far as there is room for them; the rest goes with the next operation, the
  file's `close()`, or the end.
- **A loop that waits for another task's effect gives it a turn**: `recv()`,
  `lock()`, `sleep` and `yield_now()` do. One that only reads an `Atomic`
  or calls `try_recv()` runs for ever, as in the interpreter.
- **A deadlock is said**: when every task waits for another one, `main`
  panics (`deadlock: every task is waiting and nothing can wake one`). An
  error of `ready` is its panic too (`RuntimeError: waiting failed: Invalid
  argument (os error 22)`).
- **A stack** of a task's thread is of 8 MB (8,388,608 bytes), that of a
  future which `gather`, `block_on` or `spawn_local` starts of 2 MB, kept and
  given back as a generator's. Two of 8 MB are kept for the next tasks. There
  is one thread for the tasks that are queued, or `set_threads(n)`, and one
  more for each task that waits; when `stack` gives an error for one of
  these, the tasks queued wait for their turn; a future's stack that cannot
  be had is a panic (`out of memory (coroutine stack)`).
- **A panic's text** in a task is cut to 1023 bytes, as everywhere on this
  target.
- **The end** (`exit()` in any task, a panic of `main`, an error that leaves
  it) does not wait for the tasks: the open files' pages are sent and the
  program ends. While a file has no room for its page the tasks have their
  turn, since one of them may be its reader. At the end of `main`, every
  task ends first.

### Connections

`connect` and `listen` of std.net, the `Conn` and the `Listener` are those of
the other systems (spec/stdlib.md, "std.net"), from the same source
(`runtime/std/net.pat`).

- **No call stops the other futures and tasks**: a `connect`, an `accept`, a
  `read` or a `write` that has to wait is put down as a `sleep` is, and `ready`
  is asked for all of them at once. A task that always has bytes to move gives
  the others a turn at each call.
- **A `read(n)`** gives 4096 bytes at most; the next one gives what follows.
  As everywhere, the end alone is `""`, or `[]`.
- **The limits of `set_timeout`** are the library's, through the time that
  `ready` is given: `read: timed out`, `write: timed out`. `connect` has the
  system's.
- **Before the system is asked**, a port out of 0 to 65535 is `Invalid argument
  (os error 22)`, and a host that holds a NUL is refused.
- **An address** is IPv4's, `"10.0.2.15"`.
- **A number is closed once**: by `close()`, or when the last holder drops it,
  and by `connect` when the connection is not made.
- **A future left running** when its `block_on` returns stops there, as on the
  other systems (spec/stdlib.md, `spawn_local`): what it holds is not dropped,
  and its connections stay open until the program ends.
- **The errors** have Linux's texts and numbers (`connect 10.0.2.2:80:
  Connection refused (os error 111)`): those of the table below, and

  | errno | text | errno | text |
  |---|---|---|---|
  | 98 | Address already in use | 107 | Transport endpoint is not connected |
  | 99 | Cannot assign requested address | 110 | Connection timed out |
  | 101 | Network is unreachable | 111 | Connection refused |
  | 104 | Connection reset by peer | 113 | No route to host |

  A name that does not exist is error 2.
- **A program without TCP** has nothing of it, and its own functions may have
  the names `accept`, `close`, `recv` and `send`; so may those of a program
  with TCP.
- `connect_unix`, `listen_unix`, `Conn.peer_uid()` and `tls_listen` are
  refused.

### TLS

**Experimental: no cryptographer has reviewed this client.** `tls_connect`,
`tls_upgrade` and `https://` URLs go through a TLS 1.3 client written in pat
(`runtime/std/tls13.pat`), on this target alone; the others have mbedTLS. What
was checked, what was not, and what it does not do are in spec/stdlib.md
("TLS on aarch64-edios").

- **The server's certificate is always checked**, its chain, its dates, its
  name and its signature, as on the other systems. What is refused is an
  IoError with the reason: `tls example.org:443: certificate refused: the
  certificate is for another name`.
- **The authorities** are those of `/etc/ssl/cert.pem`, certificates in PEM,
  which the system provides. The program's first TLS connection reads it, and
  the program keeps them. Without the file, `tls example.org:443: cannot read
  the CA file /etc/ssl/cert.pem: No such file or directory (os error 2)`.
- **`ca_file`** names authorities believed besides those; each connection that
  gives one reads it. A program that gives one does without
  `/etc/ssl/cert.pem` where there is no such file.
- **The date** is that of `date`: a machine without a clock, which gives 0,
  finds every certificate `not yet of its date`.
- **The secrets** of a connection come from `random`, 96 bytes for each: they
  are worth what the system's random bytes are.
- **Limits of time** are those of TCP: `tls example.org:443: handshake timed
  out`, `read: timed out`, `write: timed out`. The calculations of a handshake
  or of a record (16 KB) are made in one go, and the other tasks run before
  and after.
- **Every program with std.http has the client**, since a URL is known when the
  program runs and a server may redirect to `https://`: 500 to 600 KB of code
  and constants in the linked program, as the clang goes, and the functions of
  `date`, `random` and `files`. A program that uses `connect` alone has none of
  it.

### HTTP

`http_request` and `http_get` are those of the other systems (spec/stdlib.md,
"std.http"), from the same source (`runtime/std/http.pat`): the methods, the
headers, redirects, the ways a body ends, `to_file`.

- **An `https://` URL**, the program's own or a redirect's, goes through the
  TLS client above. A body that only the connection's end ends has to come with
  TLS's own end: without it, `read: the connection was cut`.
- **`timeout`** limits each wait, that of the connection too, the search for
  its host included: `connect example.org:80: Connection timed out (os error
  110)`. The connection's number is closed then.
- **`to_file`** writes as a `File` does, 4096 bytes a call, and the file is
  whole and closed when the response comes. A program with std.http has the
  functions of `files` for it, whether it gives `to_file` or not.

### Arguments, standard input, programs

- `argv()` leaves the program's name out, as everywhere (spec/stdlib.md).
- A `File` reads standard input into a buffer of its own: a read may end
  anywhere, in the middle of a line or of a character. The lines are those
  of the other systems.
- A read that fails is the `Err` of `read_line()`, `lines()`, `read()` and
  `read_bytes(n)`, and a panic in `for line in stdin()`, which has no other
  way to say it (`RuntimeError: Input/output error (os error 5)`), as on the
  other systems. The next call reads again.
- `flush()` has nothing to do: `print` hands its text over at once.
- **`start_process` and `run_process`** are those of the other systems
  (spec/stdlib.md, "std.process"), but for `cwd`, `env`, `pass_fds` and
  `run_process`'s `timeout`, which are refused. A child has its three
  streams and nothing else that this program has open. With `pipes = false`,
  the word `false` itself, the program needs no `pipe`.
- **A start on pipes** closes this program's copies of the child's ends once
  the child has started, and every end when a pipe or the start is refused:
  `start x: Too many open files (os error 24)`. What this program's files
  hold is sent before it.
- **`run_process`** waits for its three pipes in one call of `ready`, then
  for the child, and the other tasks run meanwhile. A read that fails is its
  error (`run x: Input/output error (os error 5)`): the pipes are closed and
  the child is left to itself, where another system ends it.
- **`send`** returns once the pipe has taken the whole text. A plain `write`
  stays in the file's page, which is smaller than on the other systems: the
  error of a child that is gone comes sooner.
- **A file given as `stdin`, `stdout` or `stderr`** stays this program's too:
  its next write comes after the child's, its next read where the child
  stopped, and it closes the file. When this program is the last to close
  it, the error of the last writes, the child's among them, is told here:
  wait for the child, then look at what `close()` gives (`close: No space
  left on device (os error 28)`), once. A `with` raises it. A file that goes
  at the end of its scope says nothing, as on the other systems.
- **`pipe()`** gives the system's numbers, for `fdopen` and `close_fd`.
  `fdopen` takes any number from 0 up: nothing says before it is used
  whether it is open. Where the other systems have `fdopen 5: Bad file
  descriptor (os error 9)`, the error is here that of the file's first read,
  of the sending of its page or of its `close()`; so it is for an end opened
  the wrong way. `pass_fds` is refused, so an end goes to a child as a file:

  ```
  var r, w = pipe()?
  var to = fdopen(w, "w")?
  var a = start_process(["a"], pipes = false, stdout = to)?
  to.close()?
  var from_a = fdopen(r)?
  var b = start_process(["b"], pipes = false, stdin = from_a)?
  from_a.close()?
  print(a.wait(), b.wait())
  ```
- **What does not start is an `IoError`**, of one of two kinds. Before the
  system is asked: `start_process: no program` for an empty list,
  `start_process: the program's name holds a NUL` and `start_process:
  argument 2 holds a NUL`. From the system, whatever negative number
  `start` gives: `start x: <text> (os error <n>)`, with the text of
  the errno below, and `Unknown error` for a number that is not there
  (`start x: Unknown error (os error 777)`). Which numbers come is the
  system's choice; 2 for a program that is not there, 7 for arguments
  longer than it takes and 12 for no memory read as on Linux.

  | errno | text | errno | text |
  |---|---|---|---|
  | 1 | Operation not permitted | 19 | No such device |
  | 2 | No such file or directory | 20 | Not a directory |
  | 3 | No such process | 21 | Is a directory |
  | 4 | Interrupted system call | 22 | Invalid argument |
  | 5 | Input/output error | 23 | Too many open files in system |
  | 7 | Argument list too long | 24 | Too many open files |
  | 8 | Exec format error | 26 | Text file busy |
  | 9 | Bad file descriptor | 27 | File too large |
  | 10 | No child processes | 28 | No space left on device |
  | 11 | Resource temporarily unavailable | 30 | Read-only file system |
  | 12 | Cannot allocate memory | 32 | Broken pipe |
  | 13 | Permission denied | 36 | File name too long |
  | 14 | Bad address | 38 | Function not implemented |
  | 16 | Device or resource busy | 39 | Directory not empty |
  | 17 | File exists | 95 | Operation not supported |
  | 18 | Invalid cross-device link | 29 | Illegal seek |

- `wait()` gives the system's status as it is, 256 for a child that the
  system ended, where another system gives 128 + the signal; -1 is an error
  of the module's `wait` or `poll`. `poll()` gives the same in `Some`, and
  `None` while the child runs. `kill`, `interrupt` and `wait_timeout` are
  refused, as are the other functions of std.process (`env_var`, `getpid`,
  `read_fd`, `poll_fds`...).

What the system does not have is refused at its place, as above; the
message names it:

```
prog.pat:8:11: error: the aarch64-edios target does not support std.process (`getpid`)
```

`tests/freestanding_target.rs` compares each section's functions with what
its programs leave undefined, both ways, and runs programs on the host over
a platform module of its own (`tests/data/freestanding_platform.pat`), whose
reads and writes are cut short, fail, or find the disk full.

## Build flags

`patc` compiles the runtime with `-O2`, plus `-g` for a dev (Cranelift)
build, once per (runtime sources, compiler and its version, flags): the
objects are cached in the cargo target directory (`target/rt-cache`;
an installation's in `~/.cache/pat/rt-cache`, "Installation and
support files") and copied next to each build's output, so a build
compiles the C runtime only after it changed (a small program's dev
build: 2.1 s the first time, 0.1 s after; `cargo clean` empties the
cache). `patc --release` compiles the program's LLVM module with `-O3`
and adds `-flto` to it, to the runtime and to the link when the
toolchain supports it (clang with a linker that reads LLVM bitcode,
checked once): the runtime's small helpers then inline into the
program. For that, the program's functions carry the target attributes
clang gives the runtime's (`"target-cpu"`, `"target-features"`,
`"tune-cpu"`; asked of the build's compiler once, with the build's
flags; none when it is not clang, and none for wasm): LLVM inlines a
callee only into a caller with the callee's features, and on macOS a
function without them gets a CPU below clang's apple-m1 (with them:
pystone 15.8M → 21.0M pystones/s, an object loop 2.45 → 1.12 s). The
runtime inlines wherever LLVM's own heuristics choose, as on Linux, at
twice the build time and size of a large program (examples/plot.pat
12.8 → 24.8 s, 1.2 → 2.5 MB); selective inlining at equal speed made
that build at most a fifth faster. A native executable is one module whose functions are all
internal but `pat_main`, `pat_init` and the program's `export def`s (a
linked C library may call those). With `PAT_RELEASE_PARTS=k` (up to 64)
it is split into k modules instead (a function's module chosen by a
hash of its name), compiled on every core with `-O3 -flto=thin`, the
runtime with `-flto=thin` too, and linked by ThinLTO when the toolchain
supports it (checked once); each module's object is cached in
`target/rt-cache` by its text, so a rebuild compiles only the modules
whose functions changed, and the runtime library's small operations
are copied into every module, so their callers inline them before the
link. The split build is the faster build and the slower program:
functions do not inline across modules as they do within one
(examples/plot.pat builds in 4.6 s split in 7 against 12 s; a genomics
aligner runs 12% slower split in 16, a FASTQ toolkit 17%). A
library (`--lib`, `--pymodule`) gets no `-flto`, since its objects go
to another linker. The functions of the runtime library's domain
modules (std.plot, std.dataframe, std.stats, std.datetime, std.json,
std.parquet, std.process, std.pty, std.net, std.gpu) are inlined into
their callers only when they have at most 100 instructions; the core
operations (lists, dicts, sets, strings, files, formatting, arrays)
are always inlined. `--target wasm` tries `-flto` with wasm-ld
and builds without it when wasm-ld cannot read the compiler's bitcode.
The LLVM module states the target triple clang uses.

On the wasm target, a program that uses generators, tasks, channels or
async is built a second way (the first link names them missing): the
runtime with its contexts (`PAT_ONE_THREAD`, `PAT_ASYNCIFY`), the linked
module then rewritten by Binaryen's `wasm-opt --asyncify`, which lets a
context switch unwind the wasm stack and rewind another's. The pool's
threads are green threads on WASI's one thread (one runs until it waits),
spawned work and `par_map` give the same results, and a panic in a task
is caught at its join as natively. Such a build needs `wasm-opt`
(`brew install binaryen`) and is larger and slower than the plain one,
which the other programs keep. A program's `extern` C functions link
against WASI's libc: an `int` there is C's `long`, 32 bits on wasm32
(values outside it are truncated), `int64` / `uint64` stay 64 bits.
Left out on wasm: std.net, std.python, std.gpu, std.process.

On Linux, a native executable (dev or release, cross-compiled too) is linked with mimalloc
(runtime/vendor/mimalloc, vendored, MIT): it replaces the C library's
`malloc`, `free`, `calloc` and `realloc` for the whole program, C code
called through `extern` included, so memory still passes freely between
the two. glibc's allocator takes locks and atomics once a program has
threads; a threaded program allocating per item gains most (a genomics aligner: 13%
fewer cycles on 8 threads). It is compiled once into the cargo target
directory. A library (`--lib`, `--pymodule`) keeps its host's allocator,
and so does a build under a sanitizer (`PAT_CFLAGS=-fsanitize=...`),
which intercepts `malloc` itself. Other systems keep their own.

## Installation and support files

The binaries read a few files at run time, the **support files**: the C
runtime's sources (`runtime/c`, and `runtime/vendor`: CORE-MATH, Ryu,
mimalloc, zlib), which `patc` and `pat build` compile and link into each
program; the std.gpu and std.parquet shims (static archives a compiled
program links, shared libraries `pat run` loads); the standard library's
`.pat` sources, which `pat-lsp` opens for go-to-definition; the wasm
target's browser host (`runtime/web`). The standard library itself is
compiled into the binaries, as is the C runtime of `pat run`'s JIT.

The support files are found in this order:

1. `$PAT_HOME`, a directory holding `runtime/` (and, for an
   installation, `lib/`);
2. `<exe>/../lib/pat`, beside the running executable's `bin/` (symbolic
   links to the executable followed): an installation from a release
   archive;
3. the source tree the binary was built from, for a `cargo build` in the
   repository (there the shims are built on demand from
   `runtime/gpu-shim` and `runtime/parquet-shim`). A release archive's
   binaries are built without it (`PAT_DIST`).

A release archive (`tools/dist.sh`) is laid out as

```
pat-<version>-<triple>/
  bin/pat bin/patc bin/patfmt bin/pat-lsp
  lib/pat/runtime/{c,vendor,core,std,web}
  lib/pat/lib/libpat_gpu_shim.{a,dylib|so} lib/pat/lib/libpat_parquet_shim.{a,dylib|so}
  lib/llvm-mingw                                  (Windows: the C compiler)
  README.md LICENSE-MIT LICENSE-APACHE THIRD_PARTY.md VERSION
```

(on Windows a `.zip`, its binaries `.exe`, without the shims) and works
from any directory. What a build compiles once (the runtime's
objects, mimalloc, zlib for wasm and `aarch64-edios`, a split release build's modules) is
cached in the source tree's `target/` for a build in the repository,
else in `$XDG_CACHE_HOME/pat` (default `~/.cache/pat`, on Windows
`%LOCALAPPDATA%\pat`): an installation's own directory stays read-only.

External tools: `pat run`, `pat run --interp`, the REPL, `pat test`,
`patfmt` and `pat-lsp` need none. `patc` and `pat build` compile the C
runtime and link with `cc` (`$CC`), and link `-lz` (on Linux the zlib
development files; on Windows the archive has all of this, "Windows"
below); `--release` and `--target wasm` compile LLVM IR with
clang; `--target wasm` also needs `wasm-ld` and a WASI sysroot;
`--pymodule` needs `python3-config`. The C runtime is compiled on the
user's machine rather than shipped precompiled: the linker is the C
compiler anyway, and a release build's LTO needs the runtime as bitcode
of the user's own clang.

`tools/dist.sh` builds the archive for the host (macOS: for macOS 11 and
later); `tools/dist_docker.sh` builds the Linux one in a Debian 11
container, so it needs glibc 2.31 or later whatever the build machine's
glibc; `sh tools/dist.sh` builds the Windows one on Windows;
`tools/dist_check.sh <archive> --hide <tree>` extracts an archive
into a fresh directory, hides the source tree, and runs every mode
(`pat run`, `--interp`, `patc`, `--release`, wasm, `pat test`, the REPL,
`pat build`, std.parquet, std.gpu, `patfmt`, `pat-lsp`) against the
interpreter's output.

## Windows

On Windows 10 and 11 (x86-64), pat serves writing, checking, running,
testing and building programs:

- `pat-lsp`, `patfmt`, `pat check`, `pat fmt`, `pat new`, `pat fetch`,
  `pat update`, `pat audit`, `patc --check` work as on the other systems
  (git dependencies need `git` on the `PATH`);
- `pat run`, `pat test`, `pat repl` and `pat kernel` compile in memory, and
  take `--interp` for the interpreter, as on the other systems. The
  console edits the REPL's lines;
- `patc -o` and `pat build`, dev and `--release`, write an `.exe` that runs
  alone on another PC: it needs no DLL but Windows's own. An output name
  without an extension gets `.exe` (`-o hello` writes `hello.exe`).
  `--lib` writes a static library (`-o libx.a`) or a DLL (`-o x.dll`), and
  the C files of a package's `[native]` library are built and linked;
- the language and the std modules, those below aside: child processes,
  pipes, TCP and Unix domain sockets, TLS and `std.http`, blocking and async.
  spec/stdlib.md says what differs, in "On Windows" under `std.net` and
  `std.process`. `std.re` is TRE, the engine of musl (runtime/vendor/tre),
  over UTF-8 text; `matmul` is pat's own loops.

`pat test` compiles each test in a process of its own: Windows has no
`fork` to share a file's compile.

Everything else ends with one error naming it, `... is not supported on
Windows yet`:

- `--pymodule`, and the Rust crate of a package's `[native]` library;
- an import of `std.pty`, `std.python`, and in a compiled program `std.gpu`
  and `std.parquet`;
- where a program uses it, a panic: `getuid`;
- in their `Result`, an `IoError`: a file's permission bits (`file_mode`,
  `chmod`).

The event loop waits on sockets, pipes and the time in one system call
(`WaitForMultipleObjects`): every socket by one request to Winsock's driver,
the request that `WSAPoll` and `select` make and libuv and Rust's mio make
directly; a pipe by a thread of the system's pool; the time by a
high-resolution timer. An idle program uses no processor time. Measured on
a virtual PC with Windows 11, a byte sent and sent back takes 0.42 to 0.45 ms
with 1, 100 or 1,000 open connections (by `WSAPoll`: 0.44, 0.44 and 1.1 ms),
and a wait of 1 ms takes 1.6 to 3.3 ms (by `WSAPoll`'s own clock, 15 ms).

An error of the system has Windows's number and text (`The system cannot
find the file specified. (os error 2)`). Ctrl-C ends a program, and in the
REPL the snippet that runs, or the session at its prompt. A stack overflow
ends the process with `thread ... has overflowed its stack`.

A path takes `\` or `/`; `std.fs`'s paths join with `/`, which Windows
reads. `glob`'s pattern separates directories with `/`: there `\` is no
separator. A text file is read and written byte for byte: a line that ends
with `\r\n` keeps its `\r`. `patfmt` and `pat fmt` keep a file's line ends
(`\r\n` when its first line has them). A source file, `pat.toml` or
`pat.lock` may start with a byte order mark, as Windows PowerShell and some
editors write one. `--link name` looks for `name.dll`,
then `libname.dll`; a build takes `libname.a` or `name.dll` too. `m` and `z` name what every
program has there.

### The C compiler

pat comes with the C compiler that `patc` and `pat build` call: clang and
lld of [llvm-mingw](https://github.com/mstorsjo/llvm-mingw), with the
MinGW-w64 headers and libraries for Windows's own C library, the UCRT. It is
in `lib/llvm-mingw`, beside `lib/pat`; for a pat built in the repository, in
`target/llvm-mingw`, where `tools/llvm_mingw.sh` puts it (a fixed version,
its checksum checked, trimmed to what pat calls). It serves whatever the
`PATH` has; `CC` names another one, which has to be a clang for
`x86_64-w64-windows-gnu`.

A compiled program has the C runtime of the other systems, with zlib and
TRE in it: a C program that links a static library of `patc --lib` gives
`-pthread -lbcrypt -lws2_32 -lcrypt32` in the place of `-lm -lz`. `fma`, `round` and the conversions of
floats give the same bits and the same text as on Linux and macOS. The main
thread's stack has 8 MB. A stack overflow ends the program with `the program
has overflowed its stack`.

`--target aarch64-none` and `x86_64-none` need nothing else; `--target wasm`
needs `wasm-ld` and a WASI sysroot, as on the other systems, which pat's
folder has not.

### Building pat

Building pat takes a C compiler on the `PATH` as `cc` with `ar` (a
MinGW-w64 gcc) and Rust's `x86_64-pc-windows-gnu` toolchain. `sh
tools/dist.sh` makes the release archive, under a POSIX shell with its
tools (w64devkit's).

## Environment

| Variable | Effect |
|---|---|
| `CC` | the C compiler of `patc` and `pat build` (default: `cc`; on Windows the one in pat's folder) |
| `PAT_HOME` | the support files' directory (the C runtime's sources, the shims), in place of `<exe>/../lib/pat` or the source tree ("Installation and support files") |
| `PAT_OFFLINE` | when set (not `0`), a fetch of a git dependency is an error, as with `--offline`; the cache and `pat.lock` are used as they are |
| `XDG_CACHE_HOME` | the cache's parent directory: git dependencies go under `$XDG_CACHE_HOME/pat/git` (default `~/.cache/pat/git`, on Windows `%LOCALAPPDATA%\pat\git`) |
| `PAT_THREADS` | the task pool's worker count (default: the CPU count) |
| `PAT_CFLAGS` | extra flags for the C compiler and linker when `patc` builds the runtime and links a program, added after the default flags (the last `-O` wins), e.g. `-fsanitize=address -g` |
| `PAT_MEMSTATS` | when set, a compiled program prints its live value counts per kind at exit |
| `PAT_WASI_SYSROOT` | the WASI sysroot for `--target wasm` (default: Homebrew's wasi-libc) |
| `PAT_SYSROOT` | the sysroot of a cross target (default: `~/.pat/sysroots/<triple>`, made by `tools/sysroot.sh`, `--freebsd <release>` for FreeBSD) |
| `PAT_CROSS_CC` | the clang of a cross build (default: Homebrew's LLVM clang, else `clang`; for a target without an operating system, the release builds') |
| `PAT_DEBUG_PTR` | when set, every `ptr[T]` dereference in a compiled program checks for a null pointer and panics (`RuntimeError: access through a null pointer`, as the interpreter always does) instead of faulting; off by default, cost when off is one predictable branch per deref |
| `PAT_TIME` | when set, `pat run`, `patc` (dev builds) and the REPL print each compiler phase's time on stderr, `[time] <phase> <duration>`: load and parse, link and library (the runtime library appended), check, MIR (its statements, types, library instances and library rewrite), prune, LIR, Cranelift (IR building, inlining, compiling, finalizing; an object's emission), the runtime and link of a dev build. `PAT_TIME=funcs` also lists the functions compiled |
| `PAT_CLIF_VERIFY` | when set, the compiler keeps Cranelift's IR verifier on in a release build (it is on in debug builds and off in release ones: the check costs `pat run` 20% on dataframe.pat); a Cranelift lowering bug shows up as a verifier error here |

`tools/sweep.sh` runs every example in the four modes (interpreter,
in-process JIT, Cranelift, LLVM) and reports whether the outputs are
byte-identical against the interpreter's;
`ASAN=1 tools/sweep.sh` does it with the runtime under
AddressSanitizer (spec/ownership.md §11); `MODES=wasm tools/sweep.sh`
runs them as wasm modules under wasmtime and, with `node` installed,
under the browser host (an example the target refuses reports
`wasm=unsupported`).

## Not in v1

A registry or package index, a mirror or proxy of the repositories,
`pat vendor`, downloads declared with a hash in a manifest,
`pat build --lib` / `--pymodule` passthrough (use `patc`), build scripts.
