/* pat runtime on Windows: the roots std.net's TLS trusts (tls.c), which are
 * Windows's own. Windows has some of them in its store and fetches the rest
 * of its list when a chain needs one, so a root is asked for by the
 * certificate under it, and not read from the store beforehand. */
#include "win_own.h"
#include <wincrypt.h>

/* Whether Windows finds fault with a certificate of a chain. A certificate
 * out of its own dates is not one here: mbedTLS reads them too, and says it. */
static int refused(const CERT_CHAIN_ELEMENT *e) {
    DWORD why = e->TrustStatus.dwErrorStatus;
    if (CertVerifyTimeValidity(NULL, e->pCertContext->pCertInfo)) why &= ~(DWORD)CERT_TRUST_IS_NOT_TIME_VALID;
    return why != 0;
}

/* The root that Windows trusts for a server above the certificate der[0], of
 * which der[1] to der[n - 1] came with it: its bytes (malloc'd) and their
 * count, or NULL for none. Windows may fetch a root, and nothing else. */
uint8_t *pat_win_root(const uint8_t *const *der, const size_t *sizes, int n, size_t *count) {
    uint8_t *root = NULL;
    PCCERT_CONTEXT child = CertCreateCertificateContext(X509_ASN_ENCODING, der[0], (DWORD)sizes[0]);
    HCERTSTORE others = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
    if (child && others) {
        for (int i = 1; i < n; i++) CertAddEncodedCertificateToStore(others, X509_ASN_ENCODING, der[i], (DWORD)sizes[i], CERT_STORE_ADD_ALWAYS, NULL);
        CERT_CHAIN_PARA want;
        memset(&want, 0, sizeof want);
        want.cbSize = sizeof want;
        LPSTR server = (LPSTR)szOID_PKIX_KP_SERVER_AUTH;
        want.RequestedUsage.dwType = USAGE_MATCH_TYPE_AND;
        want.RequestedUsage.Usage.cUsageIdentifier = 1;
        want.RequestedUsage.Usage.rgpszUsageIdentifier = &server;
        PCCERT_CHAIN_CONTEXT chain = NULL;
        if (CertGetCertificateChain(NULL, child, NULL, others, &want, CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL, NULL, &chain)) {
            const CERT_SIMPLE_CHAIN *c = chain->cChain ? chain->rgpChain[0] : NULL;
            int good = c && c->cElement && !(chain->TrustStatus.dwErrorStatus & ~(DWORD)CERT_TRUST_IS_NOT_TIME_VALID);
            for (DWORD i = 0; good && i < c->cElement; i++) good = !refused(c->rgpElement[i]);
            if (good) {
                PCCERT_CONTEXT last = c->rgpElement[c->cElement - 1]->pCertContext;
                *count = last->cbCertEncoded;
                root = (uint8_t *)malloc(*count);
                if (!root) pat_panic_msg("out of memory");
                memcpy(root, last->pbCertEncoded, *count);
            }
            CertFreeCertificateChain(chain);
        }
    }
    if (others) CertCloseStore(others, 0);
    if (child) CertFreeCertificateContext(child);
    return root;
}
