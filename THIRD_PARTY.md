# Third-party code and data

pat itself is licensed under MIT OR Apache-2.0 (LICENSE-MIT,
LICENSE-APACHE). The files below come from other projects and keep their
own licences; each directory holds its licence text where the licence
asks for it.

## Vendored code (compiled into pat's runtime)

| Path | Project | Licence |
| --- | --- | --- |
| `runtime/vendor/core-math/` | CORE-MATH, correctly rounded math functions (<https://core-math.gitlabpages.inria.fr/>) | MIT (`LICENSE`) |
| `runtime/vendor/mbedtls/` | Mbed TLS 4.1.2 with TF-PSA-Crypto, TLS and X.509 (<https://www.trustedfirmware.org/projects/mbed-tls/>), for std.net's TLS and std.http | Apache-2.0 OR GPL-2.0-or-later, used under Apache-2.0 (`LICENSE`, `tf-psa-crypto/LICENSE`) |
| `runtime/vendor/mimalloc/` | mimalloc 2.1.7 (<https://github.com/microsoft/mimalloc>) | MIT (`LICENSE`) |
| `runtime/vendor/ryu/` | Ryu, shortest float-to-decimal (<https://github.com/ulfjack/ryu>) | Apache-2.0 or BSL-1.0, at your option (`LICENSE-Apache2`, `LICENSE-Boost`) |
| `runtime/vendor/tre/` | TRE, the POSIX regular expressions of musl 1.2.5 (<https://musl.libc.org/>), Windows only | BSD-2-Clause (in its files), musl's changes MIT (`COPYRIGHT`) |
| `runtime/vendor/zlib/` | zlib 1.3.1 (<https://zlib.net/>), for the wasm target, Windows and `aarch64-edios` | zlib licence (`LICENSE`) |

Each directory's `VENDORED.md` names the exact version and any local
patch.

`runtime/std/tls13_aes.pat` is written in pat after two parts of BearSSL
(<https://bearssl.org/>), its `aes_ct64` and `ghash_ctmul64`, Copyright (c)
2016 Thomas Pornin, MIT (`runtime/std/LICENSE-BearSSL.txt`). It is in the
programs of `aarch64-edios` that use TLS or std.http.

## The C compiler of the Windows archive

The Windows release archive has in `lib/llvm-mingw` a part of llvm-mingw
20261215 (<https://github.com/mstorsjo/llvm-mingw>): files that
`tools/llvm_mingw.sh` chooses, unmodified (`clang-23.exe` is named
`clang.exe`); the repository holds none of them. A program that pat builds
on Windows links compiler-rt, the MinGW-w64 start files and libraries, and
winpthreads from it, which keep these licences.

| Path | Project | Licence |
| --- | --- | --- |
| `bin/`, `lib/clang/` | clang, lld, llvm-ar, libc++, libunwind and compiler-rt of LLVM (<https://llvm.org/>) | Apache-2.0 WITH LLVM-exception (`LICENSE.TXT`) |
| `include/`, `x86_64-w64-mingw32/` | the MinGW-w64 headers, start files and import libraries (<https://www.mingw-w64.org/>) | public domain and Zope Public License 2.1 (`x86_64-w64-mingw32/share/mingw32/COPYING`, `COPYING.MinGW-w64-runtime.txt`) |
| `x86_64-w64-mingw32/lib/libwinpthread.a`, `libpthread.a` | winpthreads | MIT and BSD-3-Clause (`x86_64-w64-mingw32/share/mingw32/COPYING.winpthreads.txt`) |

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
| `tests/data/p256/wycheproof_der.pat`, `tests/data/p256/wycheproof_p1363.pat` | Wycheproof's ECDSA P-256 SHA-256 cases (`testvectors_v1/ecdsa_secp256r1_sha256_test.json` and `ecdsa_secp256r1_sha256_p1363_test.json`, <https://github.com/C2SP/wycheproof> at commit `cb2308fa39a7451e03405ef4796d62dc9924d82d`), converted to pat lists | Apache-2.0 (`LICENSE-APACHE`) |
| `tests/data/tls/` | a test CA and certificates made for pat's TLS tests with OpenSSL (valid until 2126; their private keys are test data, not secrets) | as pat |
| `tests/data/tls13/testdata/` `chacha_wycheproof.txt`, `aes_wycheproof.txt`, `x25519_wycheproof.txt`, `signatures_pkcs1.txt`, `signatures_pss.txt`, `signatures_ecdsa.txt`, `signatures_ed25519.txt` | a part of Wycheproof's cases (`testvectors_v1`, <https://github.com/C2SP/wycheproof>), converted; each file's first line says which | Apache-2.0 (`LICENSE-APACHE`) |
| `tests/data/tls13/testdata/certificates_limbo.txt` | 85 cases of x509-limbo (`limbo.json`, <https://github.com/C2SP/x509-limbo>), converted | Apache-2.0 (`LICENSE-APACHE`) |
| `tests/data/tls13/testdata/` `chacha_rfc8439.txt`, `rfc8448.txt`, `signatures_rfc8448.txt`, `aes_gcm_cases.txt`, `signatures_sha384_nist.txt` | the vectors of RFC 8439 and RFC 8448; test cases 1 to 4 of the GCM specification; NIST CAVP's SHA-384 messages | RFCs: IETF Trust, code components under the Revised BSD License; CAVP: a work of the US government, public domain |
| `tests/data/tls13/`, the other files | made for these tests with OpenSSL, mbedTLS, Python and `shasum` (their private keys are test data, not secrets) | as pat |
| `tests/data/p256/vectors.pat` | RFC 6979's ECDSA P-256 vectors (appendix A.2.5, SHA-256), and NIST CAVP's FIPS 186-4 ECDSA SigVer cases for P-256 with SHA-256 (`186-4ecdsatestvectors.zip`, `SigVer.rsp`) | RFC: IETF Trust, code components under the Revised BSD License; CAVP: a work of the US government, public domain |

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
