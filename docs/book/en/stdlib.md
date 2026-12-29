# The standard library

## The prelude and the conventions

Part of the library is **imported by default** into every module — the *prelude*: `print`, `len`, `range`, `type`, `list`, `dict`, `set`, `Option`/`Some`/`None`, `Result`/`Ok`/`Err`, `Arc`, `Mutex`, plus Python's usual functions (`abs`, `min`, `max`, `sum`, `round`, `sorted`, `any`, `all`, `enumerate`, `zip`). No `import` is needed for them. Two compile-time readers need none either: `embed_str("path")` and `embed_bytes("path")` carry a file's contents into the program, read when it is compiled — a logo, a page, a default configuration in a single executable. The path is a string literal, and the file must be one of the program's own: inside the nearest directory above the calling source that holds a `pat.toml` — so a dependency's module embeds from that dependency's own project, not from the main one — or, without a `pat.toml`, inside the entry file's directory (the calling source's own when it lies elsewhere), symbolic links resolved before the check, so a link inside the project that points outside it is refused. `embed_str` takes UTF-8 text, `embed_bytes` any bytes. A missing file, a file outside that directory (`"../secret"`, `"/etc/passwd"`), a path that is not a literal, or `embed_str` of bytes that are not UTF-8 is a compile error: compiling a program reads none of the machine's other files, which is how a playground builds a visitor's program.

Three conventions run through the whole library:

- **Declared errors** propagate with `throws` (errors chapter), and `?` unwraps a `Result` — `open(...)?`, `read_csv(path)?` — raising its `Err` on the spot.
- **Lookups that can fail return an `Option`**: `dict.get`, `Regex.find`, a channel's `recv`. You get the value out with `.unwrap()`, `.unwrap_or(default)`, or a `match` (enums chapter). `?` does not apply to an `Option`.
- **Every public function is documented** in the module's source, `runtime/std/<module>.pat`: parameters, result, errors.

## `std.fs` — files and directories

```pat
"""std.fs: files and directories."""

from std.fs import exists, file_size, is_file, list_dir, read_file, remove, write_file

def main() throws IoError:
    """Write, read back, inspect, list, remove.

    throws IoError: a file operation failed.
    """
    write_file("notes.txt", "apple\nbread\n")?
    print(exists("notes.txt"), is_file("notes.txt"))
    print(file_size("notes.txt")?)
    print(read_file("notes.txt")?)
    print(list_dir(".")?.contains("notes.txt"))
    remove("notes.txt")?
    print(exists("notes.txt"))
```

```sh
$ pat run --interp std_fs.pat
true true
12
apple
bread

true
false
```

`write_file` / `read_file` exchange the whole text at once; `open(path, mode)` — `open(path)` reads, as `open(path, "r")` — returns a `File` (a `Result`) that you write line by line and that closes itself at the end of its block (RAII, ownership chapter) — and a `File` is an iterator: `for line in f:` reads a file of any size in constant memory. Around them: `exists`, `is_file`, `is_dir`, `file_size`, `mtime`, `file_mode`, `list_dir` (sorted), `mkdir`/`makedirs`, `rename`, `remove`, `remove_tree` (a directory and all it holds, Python's `shutil.rmtree`), `readlink`, `realpath`, `chmod`, `glob(pattern)` (Python's `glob.glob`), `getcwd`, `read_head` (the first bytes of a large file) and `read_bytes`/`write_bytes`. A failed operation's `IoError` names the operation, the path and the system's reason (`read /etc/shadow: Permission denied (os error 13)`); a line read from a file ends at `\n` or `\r\n`, either removed, and a `File`'s `fileno()` gives the descriptor under it, for a `poll` loop or a child's `pass_fds`.

Text read from outside the program — a `File`'s reads, standard input, a process's output, a socket, `csv_reader`, gzip — is decoded as UTF-8 with each ill-formed sequence replaced by U+FFFD, as Python's `errors="replace"` does; valid text is unchanged, so a string's text is always well-formed UTF-8. `read_file` alone refuses such bytes with an `IoError`; `read_bytes` gives them as they are.

## `std.json` — JSON text

`std.json` reads and writes JSON **with the same text as Python**, in pure pat — same result in the interpreter and the compiled modes. The parsed value is an enum, `Json` (`JsonNull`, `JsonBool`, `JsonInt`, `JsonFloat`, `JsonStr`, `JsonArray`, `JsonObject`); its accessors return copies (`get`, `at`, `as_int`, `as_str`, `as_list`, `as_dict`, each `None` for another variant):

```pat
"""std.json: read and write JSON text, Python's format."""

from std.json import Json, json_dumps, json_loads

def main() throws ValueError:
    """Parse, read, build, print.

    throws ValueError: the JSON text is malformed.
    """
    var doc = json_loads("{\"name\": \"ada\", \"tags\": [\"a\", \"b\"], \"age\": 36}")
    var obj = doc.as_dict().unwrap()
    print(obj["name"].as_str().unwrap(), obj["age"].as_int().unwrap())
    print(obj["tags"].as_list().unwrap().len())
    print(obj.get("missing").is_none())

    var built = JsonObject(
        {"name": JsonStr("ada"), "tags": JsonArray([JsonStr("a"), JsonStr("b")])},
    )
    print(json_dumps(built, sort_keys = true))
    print(json_dumps(built, indent = 2, sort_keys = true))
```

```sh
$ pat run --interp std_json.pat
ada 36
2
true
{"name": "ada", "tags": ["a", "b"]}
{
  "name": "ada",
  "tags": [
    "a",
    "b"
  ]
}
```

`json_loads` raises a `ValueError` in Python's format, with line, column and character position (`Expecting value: line 1 column 1 (char 0)`). `json_dumps(v, indent, ensure_ascii, sort_keys, separators)` writes Python's text, including with `indent` for a pretty-print.

## `std.re` — regular expressions

**POSIX extended regular expressions** (ERE), compiled by the C library: `regex(pattern)` returns a `Result[Regex, ValueError]`, then `matches`, `find` (first occurrence, `Option`), `groups` (the parentheses), `find_all`, `replace`, `split`:

```pat
"""std.re: POSIX extended regular expressions."""

from std.re import regex

def main() throws ValueError:
    """Compile once, search, capture, replace.

    throws ValueError: a pattern failed to compile.
    """
    var re = regex("([0-9]+)x([0-9]+)")?
    var m = re.groups("screen 1920x1080 fullscreen").unwrap()
    print(m)
    print(re.find("a 12x34 and 345"))
    print(regex("a+")?.find_all("a aa b aaa"))
    print(regex("[0-9]+")?.replace("a1b22c333", "#"))
    print(regex(",")?.split("a,b,,c"))
    print(regex("^[0-9]+$")?.matches("42"), regex("^[0-9]+$")?.matches("4x"))
```

```sh
$ pat run --interp std_re.pat
[1920x1080, 1920, 1080]
Some(12x34)
[a, aa, aaa]
a#b#c#
[a, b, , c]
true false
```

NB: this is POSIX ERE, not Python's PCRE syntax — no `\d` (use `[0-9]` or the POSIX class `[[:digit:]]`), no inline modifiers; the unit is the UTF-8 character (`é+` matches `éé`). A pattern matches over every byte of the text, a NUL included (`[a-z]+` finds `abc` and `x` in `"abc\0x"`), and an unknown class name (`[[:foo:]]`) makes `regex()` return a `ValueError` naming it.

## `std.math` and `std.time` — numbers and clocks

`std.math` takes over Python's float functions (`sqrt`, `exp`, `log`, `sin`/`cos`/`tan`, `floor`/`ceil`, `hypot`, `isnan`...) and the constants `pi`, `e`, `tau`, `inf`, `nan` — these are prelude names. `std.time` offers `perf_counter()` (monotonic clock, to measure an elapsed time) and `time_ns()` (wall clock, nanoseconds since the epoch):

```pat
"""std.math and std.time: floats, constants, clocks."""

from std.math import floor, pi, sqrt
from std.time import perf_counter, time_ns

def main():
    """Compute and time, without printing the clock itself."""
    print(sqrt(2.0), floor(pi * 10.0), pi)
    var t0 = perf_counter()
    var s = 0
    for i in range(1000):
        s += i
    var elapsed = perf_counter() - t0
    print(s, elapsed >= 0.0, time_ns() > 0)
```

```sh
$ pat run --interp std_math_time.pat
1.4142135623730951 31.0 3.141592653589793
499500 true true
```

## `std.process` — child processes and environment

`run_process(argv)` launches a program, waits for its end, and returns its exit code, standard output and standard error; `start_process(argv)` launches it with pipes to talk to it (`send`, `read_line`, `poll`, `wait`), or, with `pipes = false`, lets it read and write where the program does, as a shell would; `stdin`, `stdout` and `stderr` give it open files (`stdout = log, stderr = log`), which the program goes on using after it; `env_var(name)` reads an environment variable. `std.process` works in the interpreter as in the compiled modes:

```pat
"""std.process: run a child process, read the environment."""

from std.process import env_var, run_process

def main() throws IoError:
    """Echo through a child; read one variable.

    throws IoError: the child could not start.
    """
    var out = run_process(["echo", "hello from sh"], input = "")?
    print(out.status, out.out.trim_end())
    var home = env_var("HOME")
    print(home.is_some(), home.unwrap_or("").len() > 0)
```

```sh
$ pat run std_process.pat
0 hello from sh
true true
```

`run_process` takes a `timeout` (seconds) that kills the child's whole process group when it runs out; `start_process` and `run_process` take `pass_fds`, the descriptors the child inherits besides its three standard streams, and `pipe()`, `fdopen(fd, mode)` and `close_fd(fd)` hand a child a descriptor that nothing else inherits — a single-use ticket, say.

## `std.net` and `std.http` — networking on the event loop

No dedicated I/O threads: `listen(host, port)` and `connect(host, port)` return sockets whose `accept`, `read`, `write` are **futures** to `await` — all of it on the concurrency chapter's event loop, dozens of waits on a single thread. `listen_unix(path, mode)` and `connect_unix(path)` do the same over a Unix domain socket, where `Conn.peer_uid()` and `getuid()` tell a server which local user connected; `Conn.peer_addr()` and `local_addr()` give each end's address on any socket. `conn.set_timeout(seconds)` bounds each later read and write: one that waits longer raises `IoError("read: timed out")`.

Every mode but wasm also has TLS, over the same sockets and event loop: `tls_connect(host, port, ca_file)` verifies the server's certificate against the system's CAs (verification is always on), `tls_upgrade(conn, host)` switches an existing connection to TLS mid-stream (STARTTLS), and `tls_listen(host, port, cert_file, key_file)` serves TLS with one certificate.

`std.http` is an HTTP/1.1 client written in pat over them: `http_request(method, url, headers, body, timeout, max_redirects, ca_file, to_file)` makes a request and returns its response of any status (a 404 is a response, not an error), follows redirects, and with `to_file` writes the body to a file as it arrives — a download takes a buffer's memory, not the body's. `http_get(url)` returns the body of a 2xx response as text.

## Module reference

Every module is imported the same way — `from std.X import ...` — and every public function is documented in the module's source, `runtime/std/<module>.pat`; the full API of each module is specified in `spec/stdlib.md`. `Result` for what can fail, `Option` for what can be missing. The modules with a chapter of their own (data frames, figures, the GPU, ownership, concurrency) are marked with a cross-reference.

### `std.io` — console I/O

`print(args...)` writes one whole line, space-separated and newline-terminated (Python's `end=` and `sep=` are compile errors: build the text first); `eprint` writes to stderr, stdout flushed first; `flush()` sends what `print` wrote to standard output now (line-buffered on a terminal, buffered in blocks to a pipe or a file); `read_line() -> Result[str, IoError]` reads one line of stdin; `stdin()` gives standard input as a `File`, so `for line in stdin()` reads to the end, empty lines kept; `exit(code)` ends the program at once with that status, flushing stdout, stderr and open files. Most of these are prelude names.

### `std.collections` — `list[T]`, `dict[K, V]`, `set[T]`

The methods of the three container types. `list`: `append`, `extend`, `get` (an `Option`), `pop`, `insert`, `reserve`, `clear`, `swap`, `sort`, `contains`, `iter`, `map`, `filter`, `fold`, indexing `a[i]` and slicing `a[i:j]`. `dict`: `set`, `get` (an `Option`), `contains`, `keys`, `values`, `items`, `remove`, `clear`, reading `d[k]` (panics with `KeyError` when missing); a key type must be `Hash + Eq`. `set`: `{1, 2}` literal, `add`, `contains`, `remove`, `len`.

### `std.str` and `std.char` — text

`str`: `len`, `+` and `==`, `s * n`, slicing `s[i:j]` (in code points), `s[i]` yields a `char`, `split`, `join`, `contains`, `starts_with`/`ends_with`, `trim`/`trim_start`/`trim_end`, `lower`/`upper`, `replace`, `isdigit`/`isalpha`/`isalnum`/`isspace`/`isupper`/`islower` (ASCII), `parse_float` (an `Option[float]`), `reversed`, `format(x, spec)` — plus Rust's float texts `rust_display`, `rust_exp`, `rust_debug` (module `std.floatfmt`). `char`: the `'a'` literal (exactly one character), the `char(x)` constructor, `str(c)`, `c + d -> str`, `c in s`, and the same classifications (`c.isdigit()`).

### `std.option` and `std.result` — `Option[T]` and `Result[T, E]`

`Option`: `is_some`/`is_none`, `unwrap` (panics on `None`), `expect`, `unwrap_or`, `take`, `map`, `and_then`, `or_else`. `Result`: `is_ok`/`is_err`, `unwrap`, `unwrap_or`, `map`, `map_err`, `and_then`, and `?` — early return on `Err`, converting the error through `From`. See the enums and errors chapters.

### Iterators — `Iterator[T]`

A function declared `-> Iterator[T]` that `yield`s returns a generator. `next(var self) -> Option[T]` runs the body to its next `yield` (so `for x in gen` works), plus `throw` (raise at the `yield`) and `close`. See the generators chapter.

### `std.args` — the command line

`argv() -> list[str]` — the process arguments, without the program name. `getopt(args, valued)` splits a command line as glibc's getopt does: options anywhere, short letters grouped (`-2s13`), a valued option's argument joined (`-s13`) or the next one, `--name` a long flag, `--name=v` its value, `--` ends the options. It returns the flags met, the valued options' arguments and the remaining arguments, in order; a valued option without an argument raises `ValueError`.

### `std.sync`, `std.task` and `std.future` — shared state, tasks, futures

`Arc[T]`/`Rc[T]` (reference-counted sharing), `Mutex[T]`/`RwLock[T]` (the guard unlocks when dropped; poisoning on panic), `Channel[T]` (a queue between tasks: `send`, `recv`, `close`; `Channel(0)` is unbounded), `Atomic`. `spawn(f) -> Task[T]` runs `f` on the thread pool (no GIL); `join()` blocks and re-raises a failed task's exception; `await task` waits without blocking a thread. `async def f(...) -> T` returns a `Future[T]`; `block_on(fut)` runs one future on the event loop; `gather(futs)` runs many concurrently. `Event()` is a flag futures wait on without polling: `set()` wakes every future awaiting its `wait()`, `clear()` clears it, `is_set()` tests it (Python's `asyncio.Event`). See the ownership and concurrency chapters.

### `std.csv` — delimited text files

`read_csv(path, sep) -> Result[list[list[str]], IoError]` reads every record (a quoted field may span lines, blank lines are skipped, CRLF accepted); `write_csv(path, rows, sep)` writes one `csv_join` line per row; `csv_split`/`csv_join` handle one record. For a file of any size in constant memory, the streaming `csv_reader` (module `std.csvreader`) gives `for rec in r` — linear in its input, even when a quote is never closed (it runs to the end of the file in one pass).

### `std.gzip` and `std.bgzf` — compressed files

`gz_open(path, mode) -> Result[GzFile, IoError]`: `"r"` reads gzip, BGZF (the blocked gzip of `.vcf.gz`, BAM's container) or plain text, from a file or a pipe; `"w"` writes gzip, `"bgzf"` writes BGZF. A `GzFile` is an iterator of lines (`read_line`, `next`, `read`, `write`, `close`) with in-place access to the line being read (`line_text`, `line_slice`, `line_byte`, `skip_line`) for a parser that keeps a few lines of many. `std.bgzf` adds random access: `bgzf_open` → `BgzfReader` with `tell`/`seek` on htslib's virtual offsets, and `tabix_open` → `Tabix.fetch(chrom, beg, end)` for region queries over the `.tbi` index. `gzip(b)` and `gunzip(b)` compress and decompress bytes in memory, with no file involved.

### `std.yaml` — YAML text

`yaml_loads(text)` and `yaml_loads_all(text)` read YAML 1.2 into `std.json`'s `Json` (so YAML and JSON share their accessors), `pyyaml = true` reads like PyYAML's `safe_load`; `yaml_dumps(v)` writes block YAML. Aliases expand to at most 10,000 nodes plus 100 for each node of the document's own text — beyond that, `yaml_loads` raises its `ValueError` (a "billion laughs" text fails at once).

### `std.toml` — TOML text

`toml_loads(text)` reads a TOML 1.0.0 document into `std.json`'s `Json`, so TOML, YAML and JSON share their accessors; an invalid document raises its `ValueError`, naming the line and column. The whole of TOML 1.0.0 is checked against toml-test's set — tables, arrays of tables, inline tables, dates and times read as their text.

### `std.zip` — zip archives

`zip_open(path)` reads a zip archive in place, Python's `zipfile` for reading: `entries()`/`names()` list its entries, `read(name)` gives an entry's bytes, `read_text(name)` its text, `open(name)` streams it. Stored and deflated entries, ZIP64 sizes, each entry's size and CRC-32 checked when its last byte is read; an archive larger than memory is read one entry at a time. In every mode, wasm too.

### `std.array` — native arrays

The functions over `ndarray[T, N]`: `matmul`, `inv`, `eigh`, the matrix power `a ** n`, and NumPy files `save_npy` / `load_npy` / `map_npy`.

### `std.pty` — a program on a pseudo-terminal

Compiled modes, macOS and Linux: `start_pty(argv, cols = 80, rows = 24, cwd = "")` → a `Pty` with its `pid`, to read and write what a terminal emulator does with a shell — the program leads its own session, gets SIGWINCH on a resize and SIGINT on ^C.

### `std.python` — embedding Python

`py_run(code) -> Result[none, ValueError]` runs statements in Python's `__main__` (state persists across calls); `py_eval(expr) -> Result[str, ValueError]` evaluates an expression and returns `str()` of its value; `py_set_array(name, a)` copies an `ndarray` into a new NumPy array bound to `name`. Compiled modes, with CPython linked.

### `std.ptr` — raw pointers and FFI

`ptr[T]` is raw and non-owning (`null()`, `is_null`, address comparison); `own ptr[T]` is owning, freed on drop, and handed to a C function's `own ptr` parameter without a double free. Indexing `p[i]` / `p[i] = v`; `p.read_volatile(i)` / `p.write_volatile(i, v)` make exactly one access of the element's width, for a device's registers; `p.to_bytes(n)` copies the first `n` bytes of a `ptr[uint8]` into a new `list[uint8]` at once; with `PAT_DEBUG_PTR=1`, compiled programs check for a null pointer first. Memory comes from `alloc(n)` while the program runs, or from `static_alloc(n, align = N)`, the value of a module-level binding: zeroed memory that is part of the program, at the alignment asked for; `ptr_of(TABLE)` is the address of a module's constant list or string, in place. A `@c_layout` class is a C structure in memory, whose fields are read and written in place through a `ptr[C]` (`p[0].esr`, `p[0].x[3] = v`); `size_of(C)` and `offset_of(C, "field")` give its numbers. See the ownership chapter.

### `std.dataframe`, `std.table` and `std.parquet`

Columnar data frames, parallel reading of large delimited files, parquet I/O. A NaN cell is missing, as in pandas: the aggregations skip it and `write_df` writes it as an empty field, tab-separated for a `.tsv`/`.tab` path. `sort`, `sort_values` (several keys) and `join` (`inner`, `left`, `right`, `outer`) give pandas' rows in pandas' order. See the [data tables page](/book/dataframe).

### `std.plot`

Scientific figures, SVG, PNG and PDF. See the [figures page](/book/plot).

### `std.stats` — statistics

Descriptive: `mean`, `variance`/`sd`, `median`, `quantile`, `iqr`, `mad`, `rank`, `cor` (pearson, spearman, kendall). Distributions with R's names and tails: `dnorm pnorm qnorm`, `pt qt`, `pchisq qchisq`, `pf qf`, `pbeta qbeta pgamma`, `dbinom pbinom`, `dpois ppois`, `dhyper phyper`. Tests return a `TestResult` (`statistic`, `p`, `df`, `estimate`, `lo`, `hi`, `method`, `alternative`): `t_test` (Welch by default), `wilcoxon_test`, `kruskal_test`, `anova_oneway`, `fisher_test`, `chisq_test`, `chisq_gof`, `binom_test`, `cor_test`, `ks_test`, `permanova`. Plus `p_adjust` (`"BH"`, `"BY"`, `"bonferroni"`, `"holm"`, ...), compositional transforms and distances. Each function matches its reference (R 4.6, vegan, scipy) on recorded cases.

### `std.datetime` — dates, times and durations

Python's `datetime` module with Python's semantics and text, in pure pat: `Date`, `Time`, `DateTime`, `TimeDelta`, constructed by fields (by position or by name); `make_date`, `make_time`, `make_datetime`, `make_timedelta` check the ranges with Python's `ValueError` messages.

### `std.crypto` — hashes, MACs, passwords, base64, randomness

Bytes are `list[uint8]` (Python's `bytes`); `encode_utf8` / `decode_utf8` convert text. Hashes: `sha256`, `sha256_hex`, `sha512`, `sha512_hex` (FIPS 180-4), `blake2b` (keyed, so a MAC). `hmac_sha256` (RFC 2104, JWT's HS256); `compare_digest` for constant-time comparison. Signatures: Ed25519 (RFC 8032) — `ed25519_keypair()`, `ed25519_keypair_from_seed(seed)`, `ed25519_sign(secret, msg)`, `ed25519_verify(public, msg, sig)` — and ECDSA over NIST P-256 with SHA-256 (ES256, WebAuthn's passkeys), verification only: `p256_verify(public, msg, sig)`, `p256_verify_der` for the ASN.1 DER form, `p256_public_key_from_xy(x, y)`. Argon2 (RFC 9106): `argon2` (raw tag), `argon2id_hash` (the PHC string), `argon2_verify`. Base64 (RFC 4648): `b64encode`/`b64decode`; `hexlify`/`unhexlify`. `random_bytes(n)` from the operating system (seeded draws are in `std.random`). The same bytes in the interpreter and every compiled mode.

### `std.random` — seedable generators

A generator is an `Rng` whose draws are Rust's rand 0.8 bit for bit, in every mode: `chacha8(seed)`, `chacha12(seed)`, `chacha20(seed)`, `chacha_from_key(key)`, `pcg32(seed)`, `os_seed()` from the OS. Draws: `next_u32`/`next_u64`, `random() -> float`, `uniform(a, b)`, `randrange(a, b)`, `gen_bool(p)`, `choose(xs)`, `shuffle(xs)`, `sample(n, k)`.

### `std.hash` — SipHash and FNV-1a

`Hasher`s giving Rust's `Hasher` 64-bit hashes: `siphasher13(k0, k1)` (Rust's `DefaultHasher`), `siphasher24(k0, k1)`, `fnv1a64_hasher()`. `write(data)`, `write_u8` to `write_u64`, `write_str`, `finish() -> uint64`, `clone()`.

### `std.gpu`

GPU compute through wgpu. See the [GPU page](/book/gpu).

### Built-in error types

Not a module: the error types the whole library shares. Any type implementing `trait Error` (a `message()` method) can be `raise`d. Two kinds — the **declared errors** `IoError` and `ValueError`, listed in a function's `throws`, propagated with `?` and caught by `try`; and the **faults** (`RuntimeError`, `IndexError`, `KeyError`, `AssertError`, `TypeError`, `NameError`, `AttributeError`, `PoisonError`, `ImportError`), which are panics only and caught by no `try`. Every `Result[..., IoError]` or `throws ValueError` in the modules above uses these types. See the errors chapter.
