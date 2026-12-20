# Fuzzing pat

Three tools look for crashes and miscompilations:

| Tool | What it fuzzes | Where |
|---|---|---|
| `cargo fuzz` targets | the compiler's front end, in process, under libFuzzer | `fuzz/fuzz_targets/` |
| `tools/fuzz_std.sh` | std's parsers, in the interpreter and two compiled modes, under AddressSanitizer | `fuzz/std/` |
| `tools/fuzz_diff.sh` | the back ends against each other, on random well-typed programs | `fuzz/gen/` |

## The front end: `cargo fuzz`

This directory is a crate of its own, outside the top-level build:
`cargo build` and `cargo test` at the repository's root never compile it.
It needs [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz)
(`cargo install cargo-fuzz`) and the nightly toolchain that
`rust-toolchain.toml` pins.

| Target | Property |
|---|---|
| `lex` | the lexer returns tokens or an error, and never panics |
| `parse` | the lexer, then the parser and the lowering to HIR, return errors and never panic |
| `check` | one module, linted, linked with std and checked: errors are fine, a panic is not |
| `fmt` | `patfmt` never panics; a text it formats still parses; `fmt(fmt(x)) == fmt(x)` |
| `mir` | a checked program lowered to MIR and LIR, then compiled by Cranelift with its IR verifier on: no panic, no IR the verifier rejects |
| `manifest` | a `pat.toml` read as `pat` reads it (the project, its pat version, its native libraries): errors, no panic |
| `lock` | a `pat.lock` read and checked: errors, no panic; a lock read is written back to a text that reads again as the same text |
| `notebook` | a notebook state file split into its metadata and blob, and each saved value located in the blob: no panic |

A target reads at most 64 KB of UTF-8; longer inputs are skipped.

**Seeds:** `fuzz/gather_seeds.sh` fills `fuzz/seeds/` (not committed)
with pat sources copied from `examples/`, `tests/`, `runtime/`, `skill/`
and `tools/`, and from the public companion projects (patdyn, patty,
patui, patapi, patsql, patcli, patedit, patorch, patlearn): checkouts
given as arguments, or else those beside the pat checkout. A file over
64 KB is split at top-level definitions. `fuzz/pat.dict` holds the
keywords, operators and other tokens.

The manifest, lock and notebook targets read files, not pat sources:
their seeds go to `fuzz/file_seeds/<target>/` (pat.toml and pat.lock
files from pat and the checkouts beside it, two notebook state files),
and their runs name that directory: `cargo fuzz run -O lock corpus/lock
file_seeds/lock -- -max_total_time=600`.

**Run a target** from `fuzz/`, after gathering the seeds once (the corpus
grows in `corpus/<target>`, crashes go to `artifacts/<target>/`):

```
fuzz/gather_seeds.sh                 # or: fuzz/gather_seeds.sh ../patty ../patui
cd fuzz
cargo fuzz run -O parse corpus/parse seeds -- -dict=pat.dict -max_len=65536 -timeout=10 -max_total_time=600
```

To keep going after a crash, add `-fork=2 -ignore_crashes=1
-ignore_timeouts=1 -ignore_ooms=1` (two worker processes; every crash is
still saved).

**Reproduce and minimise a crash:**

```
cargo fuzz run -O fmt artifacts/fmt/crash-<hash>
cargo fuzz tmin -O fmt artifacts/fmt/crash-<hash>
```

`tmin` writes `artifacts/fmt/minimized-from-<hash>`.

`check` and `mir` check std with each input, so they run at tens of
inputs a second where `lex`, `parse` and `fmt` run at hundreds.

## std's parsers: `tools/fuzz_std.sh`

```
cargo build --release
tools/fuzz_std.sh                         # 2,000 cases a parser, seed 1
tools/fuzz_std.sh -n 500 -s 7 -p json,yaml
tools/fuzz_std.sh -p re -s 7 --case 123   # one case again
```

- **Harnesses:** `fuzz/std/harness/<parser>.pat`, one a parser: json,
  yaml, toml, csv (`read_csv` and `csv_reader`), gzip, bgzf, tabix, re (pattern
  and text), datetime, codec (base64, hex, UTF-8), numbers (`parse_int`,
  `parse_float`), parquet, npy (`load_npy` and `map_npy` as fifteen
  element types and ranks, and `save_npy`'s round trip), zip (`zip_open`,
  each entry read whole, in chunks and as text), fmt (the format-spec
  parser and formatter, `format(x, spec)`: a spec, a type and a value a
  case) and value (the C runtime's value codec, which notebook state
  files hold: decoded, encoded, and stable from then on). Each prints a
  digest of what it read, or the error the API promises; it panics where
  a round trip or two readers disagree. (`format`'s promised error is a
  `ValueError` panic: for fmt the driver compares that panic's message
  between the modes, as an output.)
- **Seeds:** written by `fuzz/std/make_seeds.pat`, plus the repository's
  test data (`tests/data/yaml`, `tests/data/bgzf`, `tests/data/csv`,
  `tests/data/npy`) and the archives `tests/data/zip/make.py` writes
  (with python3).
- **Mutator:** `fuzz/std/fuzz_std.pat`, a pat program. A case is made from
  the run's seed, the parser and its number alone, so `--case N` makes it
  again. It stacks one to eight byte mutations: bit flips, interesting
  bytes, insertions, deletions, repeats, splices of another seed,
  truncation, tokens of the parser's syntax, extreme integer fields.
- **Modes:** each case runs in
  - the interpreter (`pat run --interp`);
  - patc with the runtime under AddressSanitizer
    (`PAT_CFLAGS="-fsanitize=address -g"`);
  - patc `--release` with the program's own code under AddressSanitizer
    too: `fuzz/std/asan_cc.sh` is the C compiler, which marks every
    function of the LLVM IR `sanitize_address`.
- **Findings:** a crash, an AddressSanitizer report, a run over 5 s,
  memory over 1 GB (2 GB under AddressSanitizer), a panic, an exit on an
  uncaught error, and outputs that differ between modes. The first case
  of each is minimised (byte ranges deleted while the finding stays) and
  saved under `fuzz/std/found/<parser>/`: the input as `.bin`, what each
  mode did as `.txt`, with the command that makes the case again.

Options: `-n` cases a parser, `-s` seed, `-p` parsers, `-j` cases run at
once (the CPU count), `-m` modes, `-w` work directory, `-o` the found
directory.

## The back ends: `tools/fuzz_diff.sh`

```
cargo build --release
tools/fuzz_diff.sh                   # 2,000 programs from seed 1
tools/fuzz_diff.sh -n 200 -s 42
tools/fuzz_diff.sh --one 1234        # program 1234 again, kept in the work directory
```

- **Generator:** `fuzz/gen/gen.pat` writes a small random pat program from
  a seed: ints kept in overflow-free ranges, floats, strings with
  non-ASCII characters, lists, dicts, tuples, classes with methods;
  bounded `for` and `while` loops, `if` and `match`, functions and
  recursion of bounded depth, exceptions raised and caught. The program
  prints every value it makes. Module-level globals are named
  `g_...`.
- **Modes:** the interpreter, the JIT (`pat run`), patc, patc `--release`
  and wasm (patc `--target wasm`, run by wasmtime). Outputs must be
  identical.
- **Findings:** a difference, a mode that does not build, a crash or a
  timeout is minimised by deleting statements (with the blocks under
  them) while it persists, and saved under `fuzz/gen/found/`: the
  program as `.pat`, what each mode did as `.txt`.

Options: `-n` programs, `-s` first seed, `-j` programs run at once, `-m`
modes, `-w` work directory, `-o` the found directory.
