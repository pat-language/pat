/* std.net's TLS and std.http's connections: mbedTLS
 * (runtime/vendor/mbedtls) over a non-blocking socket the program
 * opened (runtime/std/tls.pat has the rest). Not one of the runtime's
 * sources: it is compiled with mbedTLS into one archive
 * (src/codegen/mod.rs, tls_archive), linked into a program that uses
 * std.net's TLS or std.http, and whole into `pat` itself for the JIT
 * and the interpreter (build.rs), which call these same functions.
 *
 * A connection is a handle (PatTls *, as an int64): TLS, or plain TCP
 * for std.http's http:// URLs, behind the same calls. Each call does
 * what it can without blocking and says what it waits for: the pat side
 * waits on the socket in its event loop (`__sock_wait_for`), then calls
 * again. The functions return:
 *   - pat_tls_handshake: 0 done, 1 wants to read, 2 wants to write,
 *     -1 failed;
 *   - pat_tls_read, pat_tls_write: the bytes moved (0: the end of the
 *     stream, for a read), -1 wants to read, -2 wants to write, -3
 *     failed.
 * A failure's message is pat_tls_error(h); a handle that could not be
 * made returns 0, its message pat_tls_last_error() (per thread).
 *
 * Certificates: a client verifies the server's chain against the
 * system's CA bundle (SSL_CERT_FILE, else the first of the usual paths
 * that exists), plus the PEM file a program names, and the server's
 * name against the certificate's (mbedtls_ssl_set_hostname, which also
 * sends it as SNI). On Windows the system's roots are asked for one by
 * one (win_certs.c). The configuration of each (bundle, extra file) is
 * made once and shared by the connections (read-only once made). */

#ifndef _WIN32
#include <errno.h>
#endif
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#ifndef _WIN32
#include <sys/socket.h>
#include <unistd.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <arpa/inet.h>
#endif

#include <mbedtls/error.h>
#include <mbedtls/net_sockets.h>
#include <mbedtls/pk.h>
#include <mbedtls/ssl.h>
#include <mbedtls/x509_crt.h>
#include <psa/crypto.h>

#ifdef _WIN32
#include <mbedtls/platform.h>
#include <mbedtls/platform_util.h>
#include "win.h" /* (after mbedTLS's, whose names it would change) */
#define send pat_win_send
#define recv pat_win_recv
#endif

typedef struct ServerCfg {
    mbedtls_ssl_config conf;
    mbedtls_x509_crt crt;
    mbedtls_pk_context key;
    int refs; /* the listener, and each connection it made */
} ServerCfg;

typedef struct PatTls {
    int fd;
    int plain;     /* plain TCP: no TLS */
    int send_flags;
    int sys_errno; /* the socket's errno when a send or recv failed */
    int closed_notify;
    mbedtls_ssl_context ssl;
    ServerCfg *server; /* a server connection's configuration */
    char err[512];
} PatTls;

static __thread char t_last_error[512];

/* ----- the crypto layer, once per process ----- */
static pthread_once_t g_psa_once = PTHREAD_ONCE_INIT;
static int g_psa_status = 0;

static void psa_init_once(void) { g_psa_status = (int)psa_crypto_init(); }

static int psa_ready(void) {
    pthread_once(&g_psa_once, psa_init_once);
    if (g_psa_status != PSA_SUCCESS) {
        snprintf(t_last_error, sizeof t_last_error, "cannot start the crypto library (PSA error %d)", g_psa_status);
        return 0;
    }
    return 1;
}

/* mbedTLS's text of an error code (its number alone for a code its
 * table lacks: the crypto layer's) */
static void error_text(int code, char *buf, size_t size) {
    char m[256];
    mbedtls_strerror(code, m, sizeof m);
    if (strncmp(m, "UNKNOWN ERROR CODE", 18) == 0) snprintf(buf, size, "mbedTLS error -0x%04X", (unsigned)-code);
    else snprintf(buf, size, "%s (-0x%04X)", m, (unsigned)-code);
}

/* platform.c: a stream made and closed under the runtime's lock */
void *pat_fopen(const char *path, const char *mode);
int32_t pat_fclose(void *f);

/* why a file did not read: the system's error when it cannot be opened,
 * else mbedTLS's */
static void file_error(const char *path, int code, char *buf, size_t size) {
    FILE *f = pat_fopen(path, "rb");
    if (!f) {
        int e = errno;
        snprintf(buf, size, "%s (os error %d)", strerror(e), e);
        return;
    }
    pat_fclose(f);
    error_text(code, buf, size);
}

#ifdef _WIN32
static void wipe(unsigned char *p, size_t n) {
    mbedtls_platform_zeroize(p, n);
    mbedtls_free(p);
}

/* a file's bytes, which mbedTLS would open by a name that is not UTF-8:
 * mbedtls_pk_load_file's part, a PEM file's ended by a NUL it counts */
static int load_file(const char *path, unsigned char **buf, size_t *n) {
    FILE *f = pat_fopen(path, "rb");
    if (!f) return MBEDTLS_ERR_X509_FILE_IO_ERROR;
    setvbuf(f, NULL, _IONBF, 0); /* (a key stays in no other place) */
    size_t room = 1 << 16;
    *n = 0;
    *buf = (unsigned char *)mbedtls_calloc(1, room);
    while (*buf) {
        size_t got = fread(*buf + *n, 1, room - 1 - *n, f);
        *n += got;
        if (*n < room - 1) break;
        unsigned char *more = (unsigned char *)mbedtls_calloc(1, room *= 2);
        if (more) memcpy(more, *buf, *n);
        wipe(*buf, *n);
        *buf = more;
    }
    int failed = *buf && ferror(f);
    pat_fclose(f);
    if (!*buf) return MBEDTLS_ERR_X509_ALLOC_FAILED;
    if (failed) {
        wipe(*buf, *n);
        return MBEDTLS_ERR_X509_FILE_IO_ERROR;
    }
    if (strstr((char *)*buf, "-----BEGIN ")) ++*n;
    return 0;
}

static int parse_certificates(mbedtls_x509_crt *chain, const char *path) {
    unsigned char *buf;
    size_t n;
    int r = load_file(path, &buf, &n);
    if (r != 0) return r;
    r = mbedtls_x509_crt_parse(chain, buf, n);
    wipe(buf, n);
    return r;
}

static int parse_key(mbedtls_pk_context *key, const char *path) {
    unsigned char *buf;
    size_t n;
    int r = load_file(path, &buf, &n);
    if (r != 0) return r;
    r = mbedtls_pk_parse_key(key, buf, n, NULL, 0);
    wipe(buf, n);
    return r;
}
#else
static int parse_certificates(mbedtls_x509_crt *chain, const char *path) { return mbedtls_x509_crt_parse_file(chain, path); }
static int parse_key(mbedtls_pk_context *key, const char *path) { return mbedtls_pk_parse_keyfile(key, path, NULL); }
#endif

/* ----- the socket under a connection ----- */
static int bio_send(void *ctx, const unsigned char *buf, size_t len) {
    PatTls *t = (PatTls *)ctx;
    ssize_t r = send(t->fd, buf, len, t->send_flags);
    if (r >= 0) return (int)r;
    if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) return MBEDTLS_ERR_SSL_WANT_WRITE;
    t->sys_errno = errno;
    return MBEDTLS_ERR_NET_SEND_FAILED;
}

static int bio_recv(void *ctx, unsigned char *buf, size_t len) {
    PatTls *t = (PatTls *)ctx;
    ssize_t r = recv(t->fd, buf, len, 0);
    if (r >= 0) return (int)r;
    if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) return MBEDTLS_ERR_SSL_WANT_READ;
    t->sys_errno = errno;
    return MBEDTLS_ERR_NET_RECV_FAILED;
}

/* a failed call's message: the socket's error, a certificate's, or
 * mbedTLS's (the caller says what failed) */
static void set_error(PatTls *t, int code) {
    if (t->sys_errno) {
        snprintf(t->err, sizeof t->err, "%s (os error %d)", strerror(t->sys_errno), t->sys_errno);
        return;
    }
    if (code == MBEDTLS_ERR_X509_CERT_VERIFY_FAILED && !t->plain) {
        uint32_t flags = mbedtls_ssl_get_verify_result(&t->ssl);
        char info[400];
        info[0] = 0;
        mbedtls_x509_crt_verify_info(info, sizeof info, "", flags);
        /* one line per reason: joined by "; " */
        size_t n = strlen(info);
        while (n > 0 && (info[n - 1] == '\n' || info[n - 1] == ' ')) info[--n] = 0;
        for (size_t i = 0; i < n; i++)
            if (info[i] == '\n') info[i] = ';';
        snprintf(t->err, sizeof t->err, "certificate verify failed: %s", info);
        return;
    }
    error_text(code, t->err, sizeof t->err);
}

static int send_flags(void) {
#ifdef MSG_NOSIGNAL
    return MSG_NOSIGNAL;
#else
    return 0; /* SO_NOSIGPIPE, set on the socket (pat_sock_prepare) */
#endif
}

/* ----- the client configurations, one per (bundle, extra CA file) ----- */
typedef struct ClientCfg {
    char *bundle; /* the system bundle's path ("" none) */
    char *extra;  /* the program's CA file ("" none) */
    mbedtls_ssl_config conf;
    mbedtls_x509_crt chain;
    struct ClientCfg *next;
} ClientCfg;

static pthread_mutex_t g_cfg_mu = PTHREAD_MUTEX_INITIALIZER;
static ClientCfg *g_client_cfgs = NULL;

/* the system's CA bundle: SSL_CERT_FILE, else (macOS, Windows) the
 * system's trust store, else the first that exists of Debian's and Ubuntu's,
 * RHEL's and AlmaLinux's, then the one FreeBSD, OpenBSD and macOS keep
 * at /etc/ssl/cert.pem, FreeBSD's port, and openSUSE's (on FreeBSD,
 * then the ports' OpenSSL's, OPNsense's); NULL when none does. macOS's
 * /etc/ssl/cert.pem is a snapshot that lags behind its trust store (it
 * lacks roots that public sites use): there it is the fallback, when
 * the trust store cannot be read. */
static const char KEYCHAIN[] = "<the system trust store>";
static const char *system_bundle(void) {
    const char *env = getenv("SSL_CERT_FILE");
    if (env && *env) return env;
#if defined(__APPLE__) || defined(_WIN32)
    return KEYCHAIN;
#else
    static const char *const paths[] = {
        "/etc/ssl/certs/ca-certificates.crt",
        "/etc/pki/tls/certs/ca-bundle.crt",
        "/etc/ssl/cert.pem",
        "/usr/local/share/certs/ca-root-nss.crt",
        "/etc/ssl/ca-bundle.pem",
#ifdef __FreeBSD__
        /* the bundle of the ports' OpenSSL, the one OPNsense keeps (its
         * base system has no /etc/ssl/cert.pem) */
        "/usr/local/etc/ssl/cert.pem",
#endif
    };
    for (size_t i = 0; i < sizeof paths / sizeof paths[0]; i++)
        if (access(paths[i], R_OK) == 0) return paths[i];
    return NULL;
#endif
}

#ifdef __APPLE__
#include <Security/Security.h>

/* the macOS trust store's anchors (the roots Apple ships, kept up to
 * date with the system) added to a chain: 0, or -1 when none could be
 * read */
static int add_keychain(mbedtls_x509_crt *chain) {
    CFArrayRef anchors = NULL;
    if (SecTrustCopyAnchorCertificates(&anchors) != errSecSuccess || !anchors) return -1;
    int added = 0;
    for (CFIndex i = 0; i < CFArrayGetCount(anchors); i++) {
        SecCertificateRef c = (SecCertificateRef)CFArrayGetValueAtIndex(anchors, i);
        CFDataRef der = SecCertificateCopyData(c);
        if (!der) continue;
        if (mbedtls_x509_crt_parse_der(chain, CFDataGetBytePtr(der), (size_t)CFDataGetLength(der)) == 0) added++;
        CFRelease(der);
    }
    CFRelease(anchors);
    return added > 0 ? 0 : -1;
}
#endif

#ifdef _WIN32
/* Windows's own trust (win_certs.c), asked about each certificate of a
 * server's chain from its own up. */
uint8_t *pat_win_root(const uint8_t *const *der, const size_t *sizes, int n, size_t *count);

/* mbedTLS's callback: the trusted certificates that may have issued
 * `child`, of the program's CA file (`with`), else Windows's root above it. */
static int trusted_above(void *with, const mbedtls_x509_crt *child, mbedtls_x509_crt **out) {
    mbedtls_x509_crt *list = (mbedtls_x509_crt *)mbedtls_calloc(1, sizeof *list);
    *out = NULL;
    if (!list) return MBEDTLS_ERR_X509_ALLOC_FAILED;
    mbedtls_x509_crt_init(list);
    for (const mbedtls_x509_crt *c = (const mbedtls_x509_crt *)with; c && c->raw.len; c = c->next)
        if (c->subject_raw.len == child->issuer_raw.len && memcmp(c->subject_raw.p, child->issuer_raw.p, c->subject_raw.len) == 0) mbedtls_x509_crt_parse_der(list, c->raw.p, c->raw.len);
    if (!list->raw.len) {
        enum { MOST = 16 };
        const uint8_t *der[MOST];
        size_t sizes[MOST], count;
        int n = 0;
        for (const mbedtls_x509_crt *c = child; c && n < MOST; c = c->next, n++) der[n] = c->raw.p, sizes[n] = c->raw.len;
        uint8_t *root = pat_win_root(der, sizes, n, &count);
        if (root) mbedtls_x509_crt_parse_der(list, root, count);
        free(root);
    }
    if (list->raw.len) {
        *out = list;
    } else {
        mbedtls_x509_crt_free(list);
        mbedtls_free(list);
    }
    return 0;
}

/* A server's own certificate that is trusted as it is, self-signed: mbedTLS
 * looks for it in a list only, and this is asked after it. */
static int trusted_itself(void *with, mbedtls_x509_crt *crt, int depth, uint32_t *flags) {
    if (depth != 0 || !(*flags & MBEDTLS_X509_BADCERT_NOT_TRUSTED)) return 0;
    if (crt->subject_raw.len != crt->issuer_raw.len || memcmp(crt->subject_raw.p, crt->issuer_raw.p, crt->subject_raw.len) != 0) return 0;
    int trusted = 0;
    for (const mbedtls_x509_crt *c = (const mbedtls_x509_crt *)with; c && c->raw.len && !trusted; c = c->next) trusted = c->raw.len == crt->raw.len && memcmp(c->raw.p, crt->raw.p, c->raw.len) == 0;
    if (!trusted) {
        const uint8_t *der = crt->raw.p;
        size_t count, size = crt->raw.len;
        uint8_t *root = pat_win_root(&der, &size, 1, &count);
        trusted = root && count == size && memcmp(root, der, size) == 0;
        free(root);
    }
    if (trusted) *flags &= ~(uint32_t)MBEDTLS_X509_BADCERT_NOT_TRUSTED;
    return 0;
}
#endif

/* add a PEM file's certificates to a chain: 0, or -1 with the message
 * set (a file of which some certificates parse is taken: a bundle may
 * hold one mbedTLS does not read) */
static int add_ca_file(mbedtls_x509_crt *chain, const char *path) {
    int before = chain->raw.len != 0;
    int r = parse_certificates(chain, path);
    if (r < 0 || (r > 0 && !before && chain->raw.len == 0)) {
        char m[300];
        file_error(path, r < 0 ? r : MBEDTLS_ERR_X509_INVALID_FORMAT, m, sizeof m);
        snprintf(t_last_error, sizeof t_last_error, "cannot read the CA file %s: %s", path, m);
        return -1;
    }
    return 0;
}

static mbedtls_ssl_config *client_config(const char *extra) {
    const char *bundle = system_bundle();
    const char *b = bundle ? bundle : "";
    pthread_mutex_lock(&g_cfg_mu);
    for (ClientCfg *c = g_client_cfgs; c; c = c->next) {
        if (strcmp(c->bundle, b) == 0 && strcmp(c->extra, extra) == 0) {
            pthread_mutex_unlock(&g_cfg_mu);
            return &c->conf;
        }
    }
    ClientCfg *c = (ClientCfg *)calloc(1, sizeof(ClientCfg));
    if (!c) {
        pthread_mutex_unlock(&g_cfg_mu);
        snprintf(t_last_error, sizeof t_last_error, "out of memory");
        return NULL;
    }
    mbedtls_x509_crt_init(&c->chain);
    mbedtls_ssl_config_init(&c->conf);
    int ok = 1;
    if (!bundle && !*extra) {
        snprintf(t_last_error, sizeof t_last_error, "no CA bundle found: set SSL_CERT_FILE to one");
        ok = 0;
    }
    if (ok && bundle && strcmp(bundle, KEYCHAIN) == 0) {
#ifdef __APPLE__
        if (add_keychain(&c->chain) != 0 && add_ca_file(&c->chain, "/etc/ssl/cert.pem") != 0) ok = 0;
#endif
    } else if (ok && bundle && add_ca_file(&c->chain, bundle) != 0) {
        ok = 0;
    }
    if (ok && *extra && add_ca_file(&c->chain, extra) != 0) ok = 0;
    if (ok) {
        int r = mbedtls_ssl_config_defaults(&c->conf, MBEDTLS_SSL_IS_CLIENT, MBEDTLS_SSL_TRANSPORT_STREAM, MBEDTLS_SSL_PRESET_DEFAULT);
        if (r != 0) {
            char m[300];
            error_text(r, m, sizeof m);
            snprintf(t_last_error, sizeof t_last_error, "cannot configure TLS: %s", m);
            ok = 0;
        }
    }
    if (!ok) {
        mbedtls_ssl_config_free(&c->conf);
        mbedtls_x509_crt_free(&c->chain);
        free(c);
        pthread_mutex_unlock(&g_cfg_mu);
        return NULL;
    }
    mbedtls_ssl_conf_authmode(&c->conf, MBEDTLS_SSL_VERIFY_REQUIRED);
    mbedtls_ssl_conf_ca_chain(&c->conf, &c->chain, NULL);
#ifdef _WIN32
    if (bundle && strcmp(bundle, KEYCHAIN) == 0) {
        mbedtls_ssl_conf_ca_cb(&c->conf, trusted_above, &c->chain);
        mbedtls_ssl_conf_verify(&c->conf, trusted_itself, &c->chain);
    }
#endif
    c->bundle = strdup(b);
    c->extra = strdup(extra);
    c->next = g_client_cfgs;
    g_client_cfgs = c;
    pthread_mutex_unlock(&g_cfg_mu);
    return &c->conf;
}

static PatTls *tls_new(int64_t fd) {
    PatTls *t = (PatTls *)calloc(1, sizeof(PatTls));
    if (!t) {
        snprintf(t_last_error, sizeof t_last_error, "out of memory");
        return NULL;
    }
    t->fd = (int)fd;
    t->send_flags = send_flags();
    /* no Nagle: TLS writes a handshake flight, and std.http a request's
     * head then its body, as small writes; with Nagle each waits for the
     * peer's delayed ACK (40 ms on Linux) */
#ifdef _WIN32
    pat_win_no_delay(t->fd);
#else
    int one = 1;
    setsockopt(t->fd, IPPROTO_TCP, TCP_NODELAY, &one, sizeof one);
#endif
    mbedtls_ssl_init(&t->ssl);
    return t;
}

/* a client connection over a connected socket: `host` is the name the
 * certificate must carry (and the SNI sent), `ca_file` a PEM file of
 * CAs trusted besides the system's ("" none). The handle, or 0. */
int64_t pat_tls_client(int64_t fd, const char *host, const char *ca_file) {
    if (!psa_ready()) return 0;
    mbedtls_ssl_config *conf = client_config(ca_file ? ca_file : "");
    if (!conf) return 0;
    PatTls *t = tls_new(fd);
    if (!t) return 0;
    int r = mbedtls_ssl_setup(&t->ssl, conf);
    if (r == 0) r = mbedtls_ssl_set_hostname(&t->ssl, host);
    if (r != 0) {
        char m[300];
        error_text(r, m, sizeof m);
        snprintf(t_last_error, sizeof t_last_error, "cannot start TLS: %s", m);
        mbedtls_ssl_free(&t->ssl);
        free(t);
        return 0;
    }
    mbedtls_ssl_set_bio(&t->ssl, t, bio_send, bio_recv, NULL);
    return (int64_t)(intptr_t)t;
}

/* a plain TCP connection behind the same calls (std.http's http://) */
int64_t pat_tls_plain(int64_t fd) {
    PatTls *t = tls_new(fd);
    if (!t) return 0;
    t->plain = 1;
    return (int64_t)(intptr_t)t;
}

/* a server's certificate chain and key (PEM files): its configuration's
 * handle, or 0 */
int64_t pat_tls_server_config(const char *cert_file, const char *key_file) {
    if (!psa_ready()) return 0;
    ServerCfg *s = (ServerCfg *)calloc(1, sizeof(ServerCfg));
    if (!s) {
        snprintf(t_last_error, sizeof t_last_error, "out of memory");
        return 0;
    }
    mbedtls_ssl_config_init(&s->conf);
    mbedtls_x509_crt_init(&s->crt);
    mbedtls_pk_init(&s->key);
    char m[300];
    int r = parse_certificates(&s->crt, cert_file);
    if (r != 0) {
        file_error(cert_file, r < 0 ? r : MBEDTLS_ERR_X509_INVALID_FORMAT, m, sizeof m);
        snprintf(t_last_error, sizeof t_last_error, "cannot read the certificate %s: %s", cert_file, m);
    } else if ((r = parse_key(&s->key, key_file)) != 0) {
        file_error(key_file, r, m, sizeof m);
        snprintf(t_last_error, sizeof t_last_error, "cannot read the key %s: %s", key_file, m);
    } else if ((r = mbedtls_pk_check_pair(&s->crt.pk, &s->key)) != 0) {
        snprintf(t_last_error, sizeof t_last_error, "the key %s is not the certificate's (%s)", key_file, cert_file);
    } else if ((r = mbedtls_ssl_config_defaults(&s->conf, MBEDTLS_SSL_IS_SERVER, MBEDTLS_SSL_TRANSPORT_STREAM, MBEDTLS_SSL_PRESET_DEFAULT)) != 0 ||
               (r = mbedtls_ssl_conf_own_cert(&s->conf, &s->crt, &s->key)) != 0) {
        error_text(r, m, sizeof m);
        snprintf(t_last_error, sizeof t_last_error, "cannot configure TLS: %s", m);
    }
    if (r != 0) {
        mbedtls_ssl_config_free(&s->conf);
        mbedtls_x509_crt_free(&s->crt);
        mbedtls_pk_free(&s->key);
        free(s);
        return 0;
    }
    mbedtls_ssl_conf_authmode(&s->conf, MBEDTLS_SSL_VERIFY_NONE);
    s->refs = 1;
    return (int64_t)(intptr_t)s;
}

static void server_cfg_release(ServerCfg *s) {
    if (__atomic_sub_fetch(&s->refs, 1, __ATOMIC_ACQ_REL) != 0) return;
    mbedtls_ssl_config_free(&s->conf);
    mbedtls_x509_crt_free(&s->crt);
    mbedtls_pk_free(&s->key);
    free(s);
}

/* the listener lets its configuration go (its connections keep it) */
void pat_tls_server_config_free(int64_t cfg) {
    if (cfg) server_cfg_release((ServerCfg *)(intptr_t)cfg);
}

/* a server connection over an accepted socket: the handle, or 0 */
int64_t pat_tls_server(int64_t cfg, int64_t fd) {
    ServerCfg *s = (ServerCfg *)(intptr_t)cfg;
    PatTls *t = tls_new(fd);
    if (!t) return 0;
    int r = mbedtls_ssl_setup(&t->ssl, &s->conf);
    if (r != 0) {
        char m[300];
        error_text(r, m, sizeof m);
        snprintf(t_last_error, sizeof t_last_error, "cannot start TLS: %s", m);
        mbedtls_ssl_free(&t->ssl);
        free(t);
        return 0;
    }
    __atomic_add_fetch(&s->refs, 1, __ATOMIC_ACQ_REL);
    t->server = s;
    mbedtls_ssl_set_bio(&t->ssl, t, bio_send, bio_recv, NULL);
    return (int64_t)(intptr_t)t;
}

int64_t pat_tls_handshake(int64_t h) {
    PatTls *t = (PatTls *)(intptr_t)h;
    if (t->plain) return 0;
    int r = mbedtls_ssl_handshake(&t->ssl);
    if (r == 0) return 0;
    if (r == MBEDTLS_ERR_SSL_WANT_READ) return 1;
    if (r == MBEDTLS_ERR_SSL_WANT_WRITE) return 2;
    set_error(t, r);
    return -1;
}

int64_t pat_tls_read(int64_t h, uint8_t *buf, int64_t n) {
    PatTls *t = (PatTls *)(intptr_t)h;
    if (n <= 0) return 0;
    if (t->plain) {
        ssize_t r = recv(t->fd, buf, (size_t)n, 0);
        if (r >= 0) return r;
        if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) return -1;
        t->sys_errno = errno;
        set_error(t, 0);
        return -3;
    }
    for (;;) {
        int r = mbedtls_ssl_read(&t->ssl, buf, (size_t)(n > 1 << 30 ? 1 << 30 : n));
        if (r >= 0) return r;
        /* a record that was not data (a TLS 1.3 session ticket) asks for
         * more while a whole record may wait in the buffer already: the
         * socket would not wake for it */
        if (r == MBEDTLS_ERR_SSL_WANT_READ && mbedtls_ssl_check_pending(&t->ssl)) continue;
        if (r == MBEDTLS_ERR_SSL_WANT_READ) return -1;
        if (r == MBEDTLS_ERR_SSL_WANT_WRITE) return -2;
        /* the end of the stream, with or without the peer's close_notify
         * (many servers close without one: the protocol above knows
         * where its data ends) */
        if (r == MBEDTLS_ERR_SSL_PEER_CLOSE_NOTIFY || r == MBEDTLS_ERR_SSL_CONN_EOF) return 0;
        if (r == MBEDTLS_ERR_SSL_RECEIVED_NEW_SESSION_TICKET) continue;
        set_error(t, r);
        return -3;
    }
}

int64_t pat_tls_write(int64_t h, const uint8_t *buf, int64_t n) {
    PatTls *t = (PatTls *)(intptr_t)h;
    if (n <= 0) return 0;
    if (t->plain) {
        ssize_t r = send(t->fd, buf, (size_t)n, t->send_flags);
        if (r >= 0) return r;
        if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) return -2;
        t->sys_errno = errno;
        set_error(t, 0);
        return -3;
    }
    for (;;) {
        int r = mbedtls_ssl_write(&t->ssl, buf, (size_t)(n > 1 << 30 ? 1 << 30 : n));
        if (r >= 0) return r;
        if (r == MBEDTLS_ERR_SSL_WANT_READ) return -1;
        if (r == MBEDTLS_ERR_SSL_WANT_WRITE) return -2;
        if (r == MBEDTLS_ERR_SSL_RECEIVED_NEW_SESSION_TICKET) continue;
        set_error(t, r);
        return -3;
    }
}

#ifndef _WIN32 /* (win_net.c has Windows's) */
/* a listening socket's next connection, made non-blocking: its
 * descriptor; -1 when none is waiting; -(1000 + errno) when accept
 * failed */
int64_t pat_sock_accept(int64_t fd) {
    int c = accept((int)fd, NULL, NULL);
    if (c >= 0) {
        int fl = fcntl(c, F_GETFL, 0);
        fcntl(c, F_SETFL, fl | O_NONBLOCK);
#ifdef SO_NOSIGPIPE
        int one = 1;
        setsockopt(c, SOL_SOCKET, SO_NOSIGPIPE, &one, sizeof one);
#endif
        return c;
    }
    if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR || errno == ECONNABORTED) return -1;
    return -(1000 + errno);
}

/* the port a socket is bound to */
int64_t pat_sock_port(int64_t fd) {
    struct sockaddr_storage a;
    socklen_t len = sizeof a;
    if (getsockname((int)fd, (struct sockaddr *)&a, &len) != 0) return 0;
    if (a.ss_family == AF_INET) return ntohs(((struct sockaddr_in *)&a)->sin_port);
    if (a.ss_family == AF_INET6) return ntohs(((struct sockaddr_in6 *)&a)->sin6_port);
    return 0;
}
#endif

/* the descriptor under a connection */
int64_t pat_tls_fd(int64_t h) { return ((PatTls *)(intptr_t)h)->fd; }

/* the message of a connection's last failure */
const char *pat_tls_error(int64_t h) { return ((PatTls *)(intptr_t)h)->err; }

/* the message of the last handle this thread could not make */
const char *pat_tls_last_error(void) { return t_last_error; }

/* close a connection: the close_notify alert, as far as the socket
 * takes it without waiting, then the socket; the handle is freed */
void pat_tls_close(int64_t h) {
    PatTls *t = (PatTls *)(intptr_t)h;
    if (!t) return;
    if (!t->plain) {
        mbedtls_ssl_close_notify(&t->ssl);
        mbedtls_ssl_free(&t->ssl);
    }
    if (t->fd >= 0) close(t->fd);
    if (t->server) server_cfg_release(t->server);
    free(t);
}
