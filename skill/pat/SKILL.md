---
name: pat
description: Write, build, test and fix programs in the pat language (.pat files, pat.toml projects, patc/pat/patfmt commands). Use whenever the task involves pat code.
---

# Writing pat

pat reads like Python and checks like Rust. Read `guide.md` (next to this
file) before writing pat: it lists what a Python or Rust programmer needs
and would get wrong. `examples/*.pat` are idiomatic programs, each with an
input (`.in`) and its output (`.out`). The topic files (`plot.md`,
`dataframe.md`) cover one library each. Checked against pat main at
commit 34c5286.

## Workflow

1. Read `guide.md`, then the example closest to the task, and the
   topic file of each library the task uses (see the map below).
2. Write the program in one `.pat` file (or, for a project, `pat new
   name` and edit `src/main.pat`).
3. Build: `patc prog.pat -o prog --release` (`patc prog.pat --check`
   only type-checks). Read every error: the checker names the line and,
   often, the fix. Fix and rebuild until it builds without warnings.
   `pat run prog.pat < input` builds and runs in one step.
4. Run it on every example the task gives, and compare byte for byte:
   `./prog < ex1.in > out1.txt; diff out1.txt ex1.out; echo "exit $?"`.
   Check the exit code too.
5. Write a few inputs of your own for the edge cases the statement names
   (empty input, errors, limits) and check the outputs by reasoning, or
   write `def test_...()` functions with `assert` and run `pat test`.
6. Format with `patfmt -w prog.pat`. In a project (`pat.toml`),
   `pat build`, `pat test`, `pat check` and `pat fmt` work on the whole
   package.

## The rules that cost the most rounds

- Every function, class, method and module needs a docstring.
- `'x'` is a `char`; strings use double quotes: `" ".join(xs)`.
- Integer `/` truncates and stays an `int`; `//` and `%` are Python's
  (floored). A float quotient is `float(a) / b`.
- A plain binding is immutable: `var x = ...` to rebind or mutate; a
  name is bound once per function.
- `d.get(k)`, `s.parse_int()`, `xs.pop()` return `Option`.
- Storing a list, dict, tuple or object moves it: `move x` or `x.clone()`.
- A float accumulator starts at `0.0`.
- Exit with a status: `exit(code)`.

## The standard library

Every std name is available with no import (`from std.plot import
Figure` is accepted too). `spec/stdlib.md` in the pat repository has
each module's API; each `runtime/std/<module>.pat` has a docstring on
every public function.

| Module | For | Python equivalent |
|---|---|---|
| std.args | `argv()`, `getopt` (glibc-style options) | `sys.argv`, `getopt` |
| std.fs | `open`, `read_file`, `write_file`, `list_dir`, `exists`, `mkdir`, `rename`, `remove`, `remove_tree` | `open`, `os`, `pathlib` |
| std.csv, std.csvreader | `read_csv`, `write_csv`, `csv_reader` (streaming): records as `list[str]` | `csv` |
| std.json, std.yaml, std.toml | a `Json` value from and to text (`json_loads`, `yaml_loads`, `toml_loads`) | `json`, PyYAML, `tomllib` |
| std.re | `regex(pattern)`: POSIX extended regular expressions | `re` |
| std.math | the normal distribution, Rust's float rounding and casts (plus `sqrt`, `log`, ... in the prelude) | `math` |
| std.random | seedable generators (ChaCha, PCG) with Rust's `rand` draws | `random`, `numpy.random` |
| std.datetime | `Date`, `Time`, `DateTime`, `TimeDelta` | `datetime` |
| std.array | `ndarray[T, N]`, `matmul`, `inv`, `eigh`, `.npy` files | `numpy` |
| std.stats | descriptive statistics, tests, distributions, distances, ordination (R's results) | `scipy.stats`, R `stats` |
| std.dataframe | `read_df`, `DataFrame`, filter / select / agg / sort / join: read `dataframe.md` | `pandas`, `polars` |
| std.parquet | `read_parquet`, `write_parquet` for data frames: read `dataframe.md` | `pyarrow.parquet` |
| std.table | a large delimited file's lines read in parallel byte ranges | — |
| std.plot | `Figure`, `Axes`: line, scatter, hist, bar, box, heatmap, facets, annotations... to SVG, PNG or PDF: read `plot.md` | `matplotlib`, `seaborn`, ggplot2 |
| std.gzip, std.bgzf | `gz_open`: gzip read and written; BGZF and tabix region queries | `gzip`, `pysam` |
| std.zip | `zip_open`: zip archives read entry by entry, streamed | `zipfile` |
| std.process | child processes on pipes, or on this program's own streams (`start_process(argv, pipes = false)`), or on open files (`stdout = f, stderr = f`), the environment | `subprocess`, `os.environ` |
| std.pty | a program on a pseudo-terminal | `pty`, `pexpect` |
| std.net | TCP and Unix sockets; TLS clients and servers (`tls_connect`, `tls_listen`) | `socket`, `ssl` |
| std.http | HTTP/1.1 client over http and https: `http_request` (any method, headers, body, redirects, timeout), `http_get` | `urllib`, `requests` |
| std.sync, std.task | `Arc`, `Mutex`, `RwLock`, `Channel`, `Atomic`; the thread pool: `spawn`, `par_map` | `threading`, `queue`, `concurrent.futures` |
| std.future | `async def`, `await`, `block_on`, `gather`, `Event` | `asyncio` |
| std.crypto | SHA-2, BLAKE2b, HMAC, Ed25519, ECDSA P-256 verification, Argon2, base64, OS randomness | `hashlib`, `hmac`, `base64`, `secrets` |
| std.hash | SipHash and FNV-1a, Rust's hashers | — |
| std.gpu | GPU compute through wgpu, kernels written in pat | CUDA, `numba.cuda` |

## Companion libraries

Public pat packages, each a `pat.toml` dependency (the guide's
*Projects, tests and tools* section):

| Package | For | `[dependencies]` line |
|---|---|---|
| patapi | web APIs with typed handlers and OpenAPI, after FastAPI | `patapi = { github = "pat-language/patapi", tag = "v0.1.0" }` |
| patcli | command lines from typed handlers, after typer | `patcli = { github = "pat-language/patcli", tag = "v0.1.0" }` |
| patdyn | types as values, values to and from JSON by type (under patapi and patcli) | `patdyn = { github = "pat-language/patdyn", tag = "v0.1.0" }` |
| patsql | SQL: query builder, SQLite driver, tables and sessions after SQLModel | `patsql = { github = "pat-language/patsql", tag = "v0.1.0" }` |
| patty | terminal user interfaces: cells, widgets, keyboard and mouse | `patty = { github = "pat-language/patty", tag = "v0.1.1" }` |
| patui | desktop windows and widgets (egui on wgpu) | `patui = { github = "pat-language/patui", tag = "v0.1.0" }` |
| patedit | a terminal code editor built on patty | `patedit = { github = "pat-language/patedit", tag = "v0.3.1" }` |
| patlearn | machine learning after scikit-learn (same estimators and defaults) | `patlearn = { github = "pat-language/patlearn", branch = "main" }` |
| patorch | neural networks after PyTorch: tensors, autograd, CPU or GPU | `patorch = { github = "pat-language/patorch", branch = "main" }` |
