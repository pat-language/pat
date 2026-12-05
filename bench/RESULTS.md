# Benchmarks

Written by `bench/run.py` (method: bench/README.md).

- machine: Apple M2 Pro, Darwin 27.2.0
- pat: 4b7c081; Python 3.15.2; PyPy Python 3.11.13 (413c9b7f57f5, Jul 03 2025, 18:04:06); Nuitka 4.3.1; rustc 1.101.0-nightly (b6eeb93c9 2026-10-18); Mojo 1.2.0 (2016d0cd)
- runtime: 6,727 lines in runtime/c (runtime.c + platform.c), 191 exported `pat_*` functions (in the source, all build configurations)
- data: 200,000 reads of 150 bases (63 MB), `gen_fastq.py`
- times: wall clock, best of the runs that fill about 5 s (3 to 100; the `runs` column), build excluded

### k-mer counting (k = 21)

| implementation | time (s) | vs CPython | runs |
|---|---:|---:|---:|
| CPython | 12.271 | 1.0× | 3 |
| PyPy | 12.891 | 1.0× | 3 |
| Nuitka | 12.213 | 1.0× | 3 |
| pat (compiled, --release) | 1.067 | 11.5× | 3 |
| pat run (JIT) | 2.106 | 5.8× | 3 |
| Rust (rustc -O, std) | 1.047 | 11.7× | 3 |
| Mojo | 1.165 | 10.5× | 3 |

Output (identical for all): `25725042 4665957` …

### FASTQ quality filter

| implementation | time (s) | vs CPython | runs |
|---|---:|---:|---:|
| CPython | 0.859 | 1.0× | 5 |
| PyPy | 0.430 | 2.0× | 8 |
| Nuitka | 0.671 | 1.3× | 5 |
| pat (compiled, --release) | 0.109 | 7.9× | 16 |
| pat run (JIT) | 0.196 | 4.4× | 19 |
| Rust (rustc -O, std) | 0.081 | 10.7× | 10 |
| Mojo | 0.354 | 2.4× | 7 |

Output (identical for all): `200000 149312 22396800` …

### pystone (50,000 passes)

| implementation | pystones/s | vs CPython | runs |
|---|---:|---:|---:|
| CPython | 950k | 1.0× | 66 |
| PyPy | 26165k | 27.6× | 38 |
| Nuitka | 1043k | 1.1× | 29 |
| pat (compiled, --release) | 15020k | 15.8× | 79 |
| pat run (JIT) | 6955k | 7.3× | 52 |

Rust and Mojo: not ported (pystone measures an interpreter's object model).

### std.dataframe vs polars (manual addendum — not written by run.py)

pat's own `std.dataframe` (C kernels in `runtime/c`, driven by
`runtime/std/dataframe.pat`) against polars 1.36.1 on the 10M-row
dataset of `bench/dataframe/` (340 MB CSV, Apple M2 Pro 12 cores, warm
file cache; pat is `patc --release`, best of 8, polars best of 3).
Seconds; "lazy" scans the CSV, "lazy-mem" scans the in-memory frame,
"eager" is polars' eager API; the ratio column is pat / polars lazy:

| op | pat | polars lazy | polars lazy-mem | polars eager | ratio |
| --- | ---: | ---: | ---: | ---: | ---: |
| read_csv | 0.417 | 0.116 | 0.119 | 0.109 | 3.6× |
| filter | 0.016 | 0.015 | 0.004 | 0.010 | 1.1× |
| groupby-agg | 0.031 | 0.025 | 0.015 | 0.016 | 1.2× |
| join (10-row) | 0.043 | 0.074 | 0.071 | 0.320 | 0.58× |
| sort + head100 | 0.062 | 0.191 | 0.214 | 0.255 | 0.32× |
| expr+filter+gb | 0.058 | 0.031 | 0.021 | 0.027 | 1.9× |
| read_parquet | 0.084 | 0.032 | 0.026 | 0.029 | 2.6× |
| write_parquet | 0.058 | 0.031 | 0.022 | 0.027 | 1.9× |

Raw JSON in `bench/dataframe/results/pat.json`, `polars.json`,
`polars_lazy_mem.json`, `polars_eager.json`. The gap started at
~110–250× per op (phase 3); join and sort+head are now faster than
polars lazy, the rest is within 1.1–3.6×; the phase history is in
`docs/design/dataframe.md` (Status). read_csv is accepted as is: the
CSV is read once per pipeline while the compute ops repeat, and
parquet is the repeatable I/O path — pat reads parquet via std.parquet
(an arrow-rs shim patc links on demand; read_parquet 0.084 s on the
144 MB file vs polars 0.032, decode alone 0.07 s; write_parquet works
too (the expr_groupby result in 0.058 s vs polars 0.031).
