# Third-party code and data

pat itself is licensed under MIT OR Apache-2.0 (LICENSE-MIT,
LICENSE-APACHE). The files below come from other projects and keep their
own licences; each directory holds its licence text where the licence
asks for it.

## Vendored code (compiled into pat's runtime)

| Path | Project | Licence |
| --- | --- | --- |
| `runtime/vendor/core-math/` | CORE-MATH, correctly rounded math functions (<https://core-math.gitlabpages.inria.fr/>) | MIT (`LICENSE`) |
| `runtime/vendor/mimalloc/` | mimalloc 2.1.7 (<https://github.com/microsoft/mimalloc>) | MIT (`LICENSE`) |
| `runtime/vendor/ryu/` | Ryu, shortest float-to-decimal (<https://github.com/ulfjack/ryu>) | Apache-2.0 or BSL-1.0, at your option (`LICENSE-Apache2`, `LICENSE-Boost`) |
| `runtime/vendor/zlib/` | zlib 1.3.1 (<https://zlib.net/>), wasm target only | zlib licence (`LICENSE`) |

Each directory's `VENDORED.md` names the exact version and any local
patch.

## Embedded font

`runtime/std/plot.pat` embeds glyph outlines of Arimo (Regular, Bold;
<https://github.com/googlefonts/arimo>), Copyright 2026 The Arimo Project
Authors, under the SIL Open Font License 1.1
(`runtime/std/plot_font.OFL.txt`). `tools/plot_font.py` regenerates them.

## Test data

| Path | Origin | Licence |
| --- | --- | --- |
| `tests/data/yaml/suite/` | yaml-test-suite, data-2022-01-17 (<https://github.com/yaml/yaml-test-suite>) | MIT (`tests/data/yaml/suite/LICENSE`) |
| `tests/data/log/log.wc.gz` | CORE-MATH's worst cases for `log` (`src/binary64/log/log.wc`) | MIT (see `runtime/vendor/core-math/LICENSE`) |
| `tests/data/ed25519/wycheproof.pat` | Wycheproof's Ed25519 cases (`testvectors_v1/ed25519_test.json`, <https://github.com/C2SP/wycheproof>), converted to a pat list | Apache-2.0 (`LICENSE-APACHE`) |
| `tests/data/ed25519/rfc8032.pat` | RFC 8032's Ed25519 test vectors (section 7.1) | IETF Trust; code components under the Revised BSD License |

## Benchmarks

| Path | Origin | Licence |
| --- | --- | --- |
| `bench/pystone/pystone3.py` | Pystone for Python 3, Copyright 2026 Kay Hayen | Apache-2.0 (licence text at the end of the file) |
| `examples/pystone.pat` | a port to pat of Python's `pystone.py` (Dhrystone 1.1, Reinhold Weicker; Python version by Guido van Rossum) | distributed with Python under the PSF licence |

## Build and tool dependencies

The Rust crates pat builds with (`Cargo.lock`, `runtime/*/Cargo.lock`) and
the npm packages of the VS Code extension (`editors/vscode/package-lock.json`)
are fetched at build time and keep their own licences; none of them is
copied into this repository.
