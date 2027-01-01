Mbed TLS 4.1.2, the 4.1 long-term support branch
(https://github.com/Mbed-TLS/mbedtls/releases/download/mbedtls-4.1.2/mbedtls-4.1.2.tar.bz2,
sha256 392215e5e4846df04e2f4c4516079303bd73edde837d8f3e68fb4d4d7ddf0126),
with the TF-PSA-Crypto it bundles: TLS 1.3 and 1.2, X.509. License:
Apache-2.0 OR GPL-2.0-or-later (LICENSE, tf-psa-crypto/LICENSE); pat takes
it under Apache-2.0.

The `.c` and `.h` files of these directories of the release, at their
paths there, unchanged: `include/`, `library/`, and under `tf-psa-crypto/`
`include/`, `core/`, `drivers/builtin/include/`, `drivers/builtin/src/`,
`dispatch/`, `extras/`, `platform/`, `utilities/`. Left out: the build
files, the programs, the tests, the documentation, the `framework/`
submodule, and the optional drivers (Everest's X25519, p256-m), which the
default configuration does not enable. The generated files the build
would make (`tf-psa-crypto/core/psa_crypto_driver_wrappers*`, the
configuration checks) come made in the release.

Configuration: mbedTLS's defaults, then runtime/c/pat_tls_config.h,
read through `MBEDTLS_USER_CONFIG_FILE` and
`TF_PSA_CRYPTO_USER_CONFIG_FILE`: thread-safe crypto (pthreads), no DTLS,
no debug output, and on Windows the trusted roots asked for as a chain needs
them (`MBEDTLS_X509_TRUSTED_CERTIFICATE_CALLBACK`).

Compiled with runtime/c/tls.c (std.net's TLS) into one archive that a
program using std.net's TLS or std.http links (src/codegen/mod.rs,
tls_archive, cached per version, compiler and target), and whole into
`pat` itself for the JIT and the interpreter (build.rs, tls_objects).

To update: replace these directories with the new release's, change
MBEDTLS_VERSION in src/codegen/mod.rs (the cache key) and this file, and
run the TLS tests (tests/pat_cli.rs, https_and_tls_in_every_mode).
