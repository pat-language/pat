# The standard library

## The prelude and the conventions

Part of the library is **imported by default** into every module — the *prelude*: `print`, `len`, `range`, `type`, `list`, `dict`, `set`, `Option`/`Some`/`None`, `Result`/`Ok`/`Err`, `Arc`, `Mutex`, plus Python's usual functions (`abs`, `min`, `max`, `sum`, `round`, `sorted`, `any`, `all`, `enumerate`, `zip`). No `import` is needed for them.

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

`write_file` / `read_file` exchange the whole text at once; `open(path, mode)` returns a `File` (a `Result`) that you write line by line and that closes itself at the end of its block (RAII, ownership chapter) — and a `File` is an iterator: `for line in f:` reads a file of any size in constant memory. Around them: `exists`, `is_file`, `is_dir`, `file_size`, `mtime`, `list_dir` (sorted), `mkdir`/`makedirs`, `rename`, `remove`, `getcwd`.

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

NB: this is POSIX ERE, not Python's PCRE syntax — no `\d` (use `[0-9]` or the POSIX class `[[:digit:]]`), no inline modifiers; the unit is the UTF-8 character (`é+` matches `éé`).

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

`run_process(argv)` launches a program, waits for its end, and returns its exit code, standard output and standard error; `start_process(argv)` launches it with pipes to talk to it (`send`, `read_line`, `poll`, `wait`); `env_var(name)` reads an environment variable. `std.process` works in the interpreter as in the compiled modes:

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

## `std.net` and `std.http` — networking on the event loop

No dedicated I/O threads: `listen(host, port)` and `connect(host, port)` return sockets whose `accept`, `read`, `write` are **futures** to `await`, and `http_get(url)` returns the body of a 2xx response — all of it on the concurrency chapter's event loop, dozens of waits on a single thread.

## The rest of the library

| module | contents |
| --- | --- |
| `std.args` | `argv()`, `getopt` (command-line options) |
| `std.io` | `print`, `eprint`, `read_line` (stdin), `exit(code)` |
| `std.collections` | `list`, `dict`, `set` methods (`append`, `get`, `insert`, `pop`, ...) |
| `std.str`, `std.char` | `str` and `char` methods (`split`, `trim_end`, `upper`, ...), and Rust's float texts (`rust_display`, `rust_exp`, `rust_debug`) |
| `std.option`, `std.result` | `Option` and `Result` (`unwrap`, `unwrap_or`, `is_some`, `map`, ...) |
| `std.sync` | `Arc`, `Rc`, `Mutex`, `RwLock`, `Channel`, `Atomic` (ownership and concurrency chapters) |
| `std.gzip` | gzip/BGZF files (zlib) |
| `std.array` | native typed arrays |
| `std.task`, `std.future` | thread pool and event loop (concurrency chapter) |
| `std.ptr` | raw pointers, FFI (ownership chapter) |
| `std.dataframe`, `std.parquet` | column tables, in memory; CSV and parquet reading |
| `std.plot` | scientific figures, SVG and PNG |
| `std.stats` | statistics, composed transforms, distances |
| `std.datetime` | dates, times and durations (Python's `datetime`) |
| `std.random` | seedable ChaCha8/12/20 and Pcg32 generators, rand 0.8's draws bit for bit |
| `std.hash` | SipHash-1-3, SipHash-2-4, FNV-1a 64 |
| `std.yaml` | YAML 1.2 to `Json` (`pyyaml = true` for PyYAML reading), `yaml_dumps` |
| `std.crypto` | hashes, MACs, passwords, base64, randomness (entropy — seeded draws are in `std.random`) |
| `std.python` | embed Python (`py_run`, `py_eval`) |
| `std.gpu` | GPU compute via wgpu (Vulkan, Metal, DX12) |

Every module is read like the others: `from std.X import ...`, documented functions, `Result` for what can fail, `Option` for what can be missing.
