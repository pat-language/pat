# Benchmarks

pat against CPython, Nuitka, Rust and Mojo on two bioinformatics
workloads and on pystone. `run.py` builds every implementation, checks
that each one prints what CPython prints (and writes the same file),
times them, and writes `RESULTS.md`.

```
cargo build --release
python3 bench/run.py              # --reads 200000 --budget 10 --work /tmp/pat_bench
```

It needs `rustc`, `mojo`, and a Python with Nuitka; the tools of
`~/.venv/bin` are used when present.

## Workloads

- **k-mer counting** (`kmer/`): every 21-mer of every read, 2-bit
  encoded into an integer (a k-mer containing an N is skipped), counted
  in the language's hash map; then the five most frequent. This is a
  hash-map and inner-loop workload: millions of updates. Every language
  runs the same algorithm — the rolling 2-bit integer, no string per
  k-mer, a hash map created without a size hint — so the rows differ by
  the language alone.
- **FASTQ quality filter** (`fastq/`): keep the reads whose mean Phred
  quality is at least 30 and which contain at most one N, and write them
  out. A streaming I/O and string workload. The mean is compared in
  integers (sum ≥ 30 × length), so no float rounding can make the
  languages disagree.
- **pystone** (`pystone/pystone3.py`, Nuitka's copy of pystone 1.2, and
  pat's port `examples/pystone.pat`): the classic interpreter benchmark,
  in pystones per second. Not ported to Rust or Mojo: it measures a
  dynamic language's object model.

The data (`gen_fastq.py`) is synthetic and deterministic: reads of 150
bases sampled from a random 1 Mb reference, so k-mers repeat as in real
data, with 1% substitutions, the odd N, and a low-quality tail in a
quarter of the reads.

## Rules

- Each implementation is the straightforward program in its language,
  written the same way: no parallelism, no hand-made hash function, no
  SIMD.
- Every implementation's output must equal CPython's, byte for byte
  (and the filtered file too); `run.py` stops otherwise.
- Times are wall clock, the best of as many runs as fill about ten
  seconds (at least 3, at most 100), compilation excluded: a 50 ms
  pystone run is repeated 100 times, a 13 s k-mer run 3 times; the
  `runs` column says how many. The pat JIT row includes its in-memory
  compilation (it is part of `pat run`).

## Notes on the implementations

- **Python**: CPython runs the scripts as they are; Nuitka compiles the
  same scripts with its default options.
- **Rust**: `rustc -O`, the standard library only. Its `HashMap` uses
  SipHash, which is slower than the hashers a Rust programmer would
  usually pick for integer keys (`FxHashMap`, `ahash`): the k-mer row is
  the std-only figure.
- **Mojo**: built with `mojo build`. It reads the whole file and splits
  it into lines (the others stream line by line); the k-mer table is
  `Dict[Int, Int]`.
- **pat**: compiled with `patc --release` (LLVM, LTO), and run with
  `pat run` (Cranelift, in memory). The programs stream with
  `File.read_line`.

## The runtime's size

core.c is to shrink (ROADMAP, Phase 9: an optimization is local to
an existing helper, or waits for typed MIR). Every report gives, next
to the timings, the line count of `runtime/c` (core.c, dataframe.c,
platform.c, pool.c, executor.c, green.c, context.c, generator.c, gz_deflate.c and gz_inflate.c) and the number of its exported `pat_*` functions
(non-`static` definitions in the source, all build configurations
together).

Baseline, 2026-10-26 (after a second round of small optimizations): **8,377 lines, 241
exported functions.**

## What the first runs changed in pat

Writing these programs found two slow paths, fixed with them:

- iterating or indexing a string walked it from its start at every
  character (quadratic in its length): a str box now records its length
  in bytes and in code points, so an ASCII string is indexed and
  iterated in O(1) a character (the FASTQ filter: 12.1 s → 1.3 s);
- `File.write` flushed the stream after every write (a system call a
  record): writes are now buffered, and every file operation first
  flushes all streams, so a program still sees its own writes
  (1.3 s → 0.83 s).
