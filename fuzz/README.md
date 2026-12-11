# Fuzzing pat

Tools that look for crashes and miscompilations:

| Tool | What it fuzzes | Where |
|---|---|---|
| `cargo fuzz` targets | the compiler's front end, in process, under libFuzzer | `fuzz/fuzz_targets/` |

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
| `mir` | a checked program lowered to MIR and LIR, with no code generated: no panic |

A target reads at most 64 KB of UTF-8; longer inputs are skipped.

**Seeds:** `fuzz/gather_seeds.sh` fills `fuzz/seeds/` (not committed)
with pat sources copied from `examples/`, `tests/`, `runtime/`, `skill/`
and `tools/`, and from the public companion projects (patdyn, patty,
patui, patapi, patsql, patcli, patedit, patorch, patlearn): checkouts
given as arguments, or else those beside the pat checkout. A file over
64 KB is split at top-level definitions. `fuzz/pat.dict` holds the
keywords, operators and other tokens.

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
