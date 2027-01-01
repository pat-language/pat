/* pat's settings over mbedTLS's default configuration
 * (runtime/vendor/mbedtls/VENDORED.md): read by both of its
 * configuration files, through MBEDTLS_USER_CONFIG_FILE and
 * TF_PSA_CRYPTO_USER_CONFIG_FILE, after the defaults.
 *
 * - The crypto layer is thread-safe (pthreads): a program's threads
 *   open connections at once.
 * - TLS 1.2 and 1.3 over TCP: no DTLS.
 * - No debug output (every TLS function would carry its calls).
 * - On Windows, the trusted roots are asked for as a chain needs them.
 *
 * No include guard: each configuration file reads it in turn, and each
 * line holds whatever the other read first. */

#define MBEDTLS_THREADING_C
#define MBEDTLS_THREADING_PTHREAD

#undef MBEDTLS_SSL_PROTO_DTLS
#undef MBEDTLS_SSL_DTLS_ANTI_REPLAY
#undef MBEDTLS_SSL_DTLS_CLIENT_PORT_REUSE
#undef MBEDTLS_SSL_DTLS_CONNECTION_ID
#undef MBEDTLS_SSL_DTLS_HELLO_VERIFY
#undef MBEDTLS_SSL_COOKIE_C
#undef MBEDTLS_DEBUG_C

#ifdef _WIN32
#undef MBEDTLS_X509_TRUSTED_CERTIFICATE_CALLBACK
#define MBEDTLS_X509_TRUSTED_CERTIFICATE_CALLBACK
#endif
