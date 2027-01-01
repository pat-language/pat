# names: __CertificateError __CertAuthority __cert_check_server
# calls: tls13_der tls13_signatures builtins fmt
"""Certificates: one read, and a server's chain checked up to an authority (RFC 5280, RFC 9525).

`__cert_check_server` looks for a path: the server's certificate, signed by an intermediate,
signed by another..., signed by an authority of the list. The intermediates come in any
order, and some may lead nowhere; each path is tried, within limits that keep a hostile
chain cheap. All that a path says is checked: dates, who may sign, what for, for which
names, and every signature but the authority's own.

**What is refused is refused for a reason**, one of the constants below. When several paths
fail, it is the reason of the one that came furthest.

**Stricter than RFC 5280**, where the certificates of the web need no more:

- a critical extension that is not read here refuses the certificate, and so do critical
  policies;
- a server's key usage, when it is there, has to allow signatures: TLS 1.3 needs it;
- an intermediate's extended key usage counts for what it signs;
- two names of authorities are the same when their bytes are;
- an authority's constraints on other names than DNS names and addresses refuse what they
  apply to.

**Not looked at:** whether a certificate was withdrawn, and the identifiers of keys.

Experimental, and for `--target aarch64-edios` alone: see runtime/std/tls13.pat.
"""

# ---- the reasons to refuse

__CERT_ANOTHER_NAME = "the certificate is for another name"
__CERT_PAST = "a certificate is past its date"
__CERT_NOT_YET = "a certificate is not yet of its date"
__CERT_UNKNOWN_AUTHORITY = "the certificate is from an unknown authority"
__CERT_NOT_AUTHORITY = "a certificate is signed by one that is not an authority, or not for so long a path"
__CERT_FALSE_SIGNATURE = "a certificate has a false signature"
__CERT_NOT_ACCEPTED = "a certificate has an algorithm or a key that is not accepted"
__CERT_MALFORMED = "a certificate is malformed"
__CERT_UNKNOWN_EXTENSION = "a certificate has a critical extension that is not known"
__CERT_NOT_FOR_SERVERS = "a certificate is not for a server"
__CERT_OUTSIDE = "a certificate has a name outside an authority's constraints"
__CERT_TOO_COSTLY = "the certificates make too long a path, or too many"
__CERT_BAD_NAME = "the name that is asked for is not a host's"

# ---- the limits

# a path has this many certificates at most, the server's and the authority's included
__CERT_MOST_PATH = 8
# how many of the certificates sent are looked at, the first ones: servers send 2 to 5
__CERT_MOST_SENT = 64
# for one server: signatures verified, and names compared with constraints
__CERT_MOST_SIGNATURES = 32
__CERT_MOST_COMPARED = 100000
# of one certificate
__CERT_MOST_BYTES = 65536
__CERT_MOST_EXTENSIONS = 64
__CERT_MOST_SERIAL = 20
# the bits of an RSA key
__CERT_LEAST_RSA = 2048

# ---- object identifiers

__CERT_RSA: list[uint8] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01]
__CERT_MGF1: list[uint8] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x08]
__CERT_RSA_PSS: list[uint8] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0a]
__CERT_RSA_SHA256: list[uint8] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b]
__CERT_RSA_SHA384: list[uint8] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c]
__CERT_RSA_SHA512: list[uint8] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0d]
__CERT_CURVE_KEY: list[uint8] = [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01]
__CERT_P256: list[uint8] = [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07]
__CERT_P384: list[uint8] = [0x2b, 0x81, 0x04, 0x00, 0x22]
__CERT_ECDSA_SHA256: list[uint8] = [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02]
__CERT_ECDSA_SHA384: list[uint8] = [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03]
__CERT_ECDSA_SHA512: list[uint8] = [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x04]
# both the key and the signature
__CERT_EDWARDS: list[uint8] = [0x2b, 0x65, 0x70]
__CERT_IS_SHA256: list[uint8] = [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01]
__CERT_IS_SHA384: list[uint8] = [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02]
__CERT_IS_SHA512: list[uint8] = [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03]
__CERT_KEY_USAGE: list[uint8] = [0x55, 0x1d, 0x0f]
__CERT_OTHER_NAMES: list[uint8] = [0x55, 0x1d, 0x11]
__CERT_BASIC_CONSTRAINTS: list[uint8] = [0x55, 0x1d, 0x13]
__CERT_NAME_CONSTRAINTS: list[uint8] = [0x55, 0x1d, 0x1e]
__CERT_EXTENDED_USAGE: list[uint8] = [0x55, 0x1d, 0x25]
__CERT_FOR_ANYTHING: list[uint8] = [0x55, 0x1d, 0x25, 0x00]
__CERT_FOR_SERVERS: list[uint8] = [0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01]

# ---- tags that depend on where they are

__CERT_VERSION = 0xa0
__CERT_ISSUER_NUMBER = 0x81
__CERT_SUBJECT_NUMBER = 0x82
__CERT_EXTENSIONS = 0xa3
# in the parameters of PSS
__CERT_PSS_HASH = 0xa0
__CERT_PSS_MASK = 0xa1
__CERT_PSS_SALT = 0xa2
__CERT_PSS_TRAILER = 0xa3
# in name constraints
__CERT_PERMITTED = 0xa0
__CERT_EXCLUDED = 0xa1
# the kinds of names
__CERT_OTHER_NAME = 0xa0
__CERT_MAIL = 0x81
__CERT_DNS = 0x82
__CERT_X400 = 0xa3
__CERT_DIRECTORY = 0xa4
__CERT_PARTY = 0xa5
__CERT_URI = 0x86
__CERT_ADDRESS = 0x87
__CERT_REGISTERED = 0x88

# the flags of a key usage
__CERT_MAY_SIGN = 0x8000
__CERT_MAY_SIGN_CERTIFICATES = 0x0400
# no key usage: everything is allowed
__CERT_NO_USAGE = -1
# a path that may have any length
__CERT_NO_LIMIT = -1
# a way to sign, or a hash, that is not accepted
__CERT_UNKNOWN = -1

__CERT_LONGEST_NAME = 253
__CERT_LONGEST_LABEL = 63
__CERT_DOT: uint8 = 0x2e
__CERT_STAR: uint8 = 0x2a
__CERT_HYPHEN: uint8 = 0x2d
__CERT_UNDERSCORE: uint8 = 0x5f
__CERT_HIGH: uint8 = 0x80

__CERT_PEM_START = "-----BEGIN CERTIFICATE-----"
__CERT_PEM_END = "-----END CERTIFICATE-----"

# how far a path came: the last thing found wrong about the one that could sign next
__CERT_STAGES = 16
__CERT_DATE_STAGE = 1
__CERT_RIGHT_STAGE = 2
__CERT_PURPOSE_STAGE = 3
__CERT_LENGTH_STAGE = 4
__CERT_ALGORITHM_STAGE = 5
__CERT_SIGNATURE_STAGE = 6
__CERT_NAMES_STAGE = 7

class __CertificateError:
    """A certificate, or a server, that is refused.

    reason: why, one of the constants above.
    detail: more about it, for who looks into it; often nothing.
    """
    reason: str
    detail: str = ""

    @trait(Error)
    def message(self) -> str:
        """Why.

        returns: the reason, and the detail.
        """
        return self.reason if self.detail == "" else f"{self.reason}: {self.detail}"

@copy
class __CertAlgorithm:
    """How a certificate is signed.

    way: __SIG_PKCS1, __SIG_PSS, __SIG_ECDSA or __SIG_ED25519; __CERT_UNKNOWN for what
        is not accepted.
    hash: __SIG_SHA256, __SIG_SHA384 or __SIG_SHA512.
    """
    way: int
    hash: int

@clone
class __CertConstraints:
    """The names that an authority may sign for. Each list is a part of the certificate, in
    DER: GeneralSubtrees that were checked.

    critical: constraints that are not understood refuse what they apply to.
    permitted: where a name has to be, when one of them is of its kind.
    excluded: where it must not be.
    """
    critical: bool = false
    permitted: list[uint8] = []
    excluded: list[uint8] = []

@clone
class __Certificate:
    """A certificate, as it says it is: nothing of it is proved.

    serial: its number, in the bytes of its INTEGER.
    signed: the bytes that its signature is made on.
    algorithm: how it is signed.
    signature: the signature.
    issuer: the name of who signed it, in DER.
    subject: the name of whose key it has, in DER.
    not_before: its first second, since 1970.
    not_after: its last second, since 1970.
    key: the key.
    is_authority: it may sign certificates.
    path_length: how many intermediates may stand between it and a server's certificate, or
        __CERT_NO_LIMIT.
    usage: the flags of its key usage, or __CERT_NO_USAGE.
    serves: its extended key usage allows a server, or is not there.
    names: its other names, in DER: GeneralNames that were checked.
    constraints: the names that it may sign for.
    """
    serial: list[uint8]
    signed: list[uint8]
    algorithm: __CertAlgorithm
    signature: list[uint8]
    issuer: list[uint8]
    subject: list[uint8]
    not_before: int
    not_after: int
    key: __SigPublicKey
    is_authority: bool
    path_length: int
    usage: int
    serves: bool
    names: list[uint8]
    constraints: __CertConstraints

class __CertAuthority:
    """One that is trusted to sign.

    subject: its name, in DER.
    key: its key.
    not_before: its first second, since 1970.
    not_after: its last second, since 1970.
    path_length: how many intermediates may stand between it and a server's certificate, or
        __CERT_NO_LIMIT.
    constraints: the names that it may sign for.
    """
    subject: list[uint8]
    key: __SigPublicKey
    not_before: int
    not_after: int
    path_length: int
    constraints: __CertConstraints

class __CertExtensions:
    """What the extensions of a certificate say; what it means that one is not there.

    is_authority, path_length, usage, serves, names, constraints: as in __Certificate.
    """
    is_authority: bool = false
    path_length: int = __CERT_NO_LIMIT
    usage: int = __CERT_NO_USAGE
    serves: bool = true
    names: list[uint8] = []
    constraints: __CertConstraints = __CertConstraints()

class __CertBroken:
    """A certificate that was sent and cannot be used.

    subject: its name, in DER.
    reason: why.
    """
    subject: list[uint8]
    reason: str

class __CertSearch:
    """The search for a path.

    sent: the certificates that the server sent and that can be used, its own first.
    broken: the others, when their name can be read.
    now: the date, in seconds since 1970.
    path: the path so far: which ones of `sent`, the server's first.
    signatures: how many more signatures may be verified.
    compared: how many more names may be compared with constraints.
    score: how far the best path came.
    reason: why it failed.
    """
    sent: list[__Certificate]
    broken: list[__CertBroken]
    now: int
    path: list[int] = [0]
    signatures: int = __CERT_MOST_SIGNATURES
    compared: int = __CERT_MOST_COMPARED
    score: int = 0
    reason: str = __CERT_UNKNOWN_AUTHORITY

    def fail(var self, stage: int, reason: str):
        """Note that the path so far does not go further, if no other came further.

        stage: what was found wrong.
        reason: the reason to give.
        """
        score = len(self.path) * __CERT_STAGES + stage
        if score > self.score:
            self.score = score
            self.reason = reason

# ---- a certificate read

def __cert_read_certificate(der: list[uint8]) -> __Certificate throws __CertificateError:
    """Read a certificate.

    der: its bytes, and nothing else.
    returns: it. A way to sign that is not accepted is left to who verifies it: an authority
        of the list may have signed itself with SHA-1.
    throws __CertificateError: it is not well made, it has a key that is not accepted, or
        a critical extension that is not known.
    """
    if len(der) > __CERT_MOST_BYTES:
        raise __CertificateError(__CERT_MALFORMED, "more than 64 KB")
    try:
        return __cert_parse(der)
    except __DerError as e:
        raise __CertificateError(__CERT_MALFORMED, e.what)

def __cert_parse(der: list[uint8]) -> __Certificate throws __CertificateError, __DerError:
    """Read a certificate.

    der: its bytes.
    returns: it.
    throws __CertificateError: it is refused for what it says.
    throws __DerError: it is not well made.
    """
    var parts = __der_inside(__der_whole(der, __DER_SEQUENCE))
    signed = parts.take(der, __DER_SEQUENCE)
    outside = parts.take(der, __DER_SEQUENCE)
    signature = __der_read_bits(der, parts.take(der, __DER_BIT_STRING))
    parts.finish()

    var fields = __der_inside(signed)
    if not __cert_has_version_3(der, fields):
        raise __DerError("another version than 3")
    _ = fields.next(der)
    serial = fields.take(der, __DER_INTEGER)
    __der_check_integer(der, serial)
    # a byte more for the sign
    if serial.end - serial.at > __CERT_MOST_SERIAL + 1:
        raise __DerError("too long a serial number")
    within = fields.take(der, __DER_SEQUENCE)
    if not __der_same(der, within, outside):
        raise __DerError("two algorithms for one signature")
    algorithm = __cert_read_algorithm(der, within)
    issuer = fields.take(der, __DER_SEQUENCE)
    __cert_check_name(der, issuer)
    if issuer.at == issuer.end:
        raise __DerError("no issuer")
    var dates = __der_inside(fields.take(der, __DER_SEQUENCE))
    not_before = __der_read_time(der, dates.next(der))
    not_after = __der_read_time(der, dates.next(der))
    dates.finish()
    subject = fields.take(der, __DER_SEQUENCE)
    __cert_check_name(der, subject)
    key = __cert_read_key(der, fields.take(der, __DER_SEQUENCE))
    # numbers that tell apart two authorities of one name: nobody uses them
    _ = fields.take_if(der, __CERT_ISSUER_NUMBER)
    _ = fields.take_if(der, __CERT_SUBJECT_NUMBER)
    var extensions = __CertExtensions()
    match fields.take_if(der, __CERT_EXTENSIONS):
        case Some(value):
            extensions = __cert_read_extensions(der, value)
        case None:
            pass
    fields.finish()
    if extensions.is_authority and subject.at == subject.end:
        raise __DerError("an authority without a name")
    constraints = extensions.constraints.clone()
    if (
        not extensions.is_authority
        and (len(constraints.permitted) > 0 or len(constraints.excluded) > 0)
    ):
        raise __DerError("name constraints on what is not an authority")

    return __Certificate(
        serial = __der_contents_of(der, serial),
        signed = __der_copy_of(der, signed),
        algorithm = algorithm,
        signature = signature,
        issuer = __der_copy_of(der, issuer),
        subject = __der_copy_of(der, subject),
        not_before = not_before,
        not_after = not_after,
        key = key,
        is_authority = extensions.is_authority,
        path_length = extensions.path_length,
        usage = extensions.usage,
        serves = extensions.serves,
        names = extensions.names.clone(),
        constraints = constraints,
    )

def __cert_has_version_3(der: list[uint8], fields: __DerReader) -> bool throws __DerError:
    """Is this the version that has extensions?

    der: the certificate.
    fields: its fields, from the first one.
    returns: whether it is.
    throws __DerError: the version is not well made.
    """
    var start = fields
    match start.take_if(der, __CERT_VERSION):
        case Some(value):
            var version = __der_inside(value)
            number = __der_read_small(der, version.take(der, __DER_INTEGER), 3)
            version.finish()
            return number == 2
        case None:
            return false

def __cert_find_subject(der: list[uint8]) -> list[uint8] throws __DerError:
    """The name of a certificate that may be refused for the rest.

    der: its bytes.
    returns: the name, in DER.
    throws __DerError: it cannot be read up to there.
    """
    var parts = __der_inside(__der_whole(der, __DER_SEQUENCE))
    var fields = __der_inside(parts.take(der, __DER_SEQUENCE))
    _ = fields.take_if(der, __CERT_VERSION)
    _ = fields.take(der, __DER_INTEGER)
    # the algorithm, the issuer, the dates
    for _ in range(3):
        _ = fields.take(der, __DER_SEQUENCE)
    return __der_copy_of(der, fields.take(der, __DER_SEQUENCE))

def __cert_check_name(der: list[uint8], name: __DerValue) throws __DerError:
    """Check the form of an authority's or a server's name: sets of a kind and a text.

    der: the certificate.
    name: the name.
    throws __DerError: it has another form.
    """
    var sets = __der_inside(name)
    while sets.more():
        var pairs = __der_inside(sets.take(der, __DER_SET))
        if not pairs.more():
            raise __DerError("an empty part in a name")
        while pairs.more():
            var pair = __der_inside(pairs.take(der, __DER_SEQUENCE))
            __der_check_oid(der, pair.take(der, __DER_OID))
            _ = pair.next(der)
            pair.finish()

def __cert_read_algorithm(der: list[uint8], value: __DerValue) -> __CertAlgorithm throws __DerError:
    """How a certificate is signed.

    der: the certificate.
    value: the AlgorithmIdentifier.
    returns: it.
    throws __DerError: it is not well made.
    """
    var parts = __der_inside(value)
    oid = parts.take(der, __DER_OID)
    __der_check_oid(der, oid)
    if __der_holds(der, oid, __CERT_RSA_PSS):
        return __cert_read_pss(der, parts)
    with_rsa = __cert_which_hash(der, oid, __CERT_RSA_SHA256, __CERT_RSA_SHA384, __CERT_RSA_SHA512)
    if with_rsa != __CERT_UNKNOWN:
        # RFC 4055: nothing, or NULL
        __cert_check_null(der, parts, true)
        return __CertAlgorithm(__SIG_PKCS1, with_rsa)
    with_curve = __cert_which_hash(
        der,
        oid,
        __CERT_ECDSA_SHA256,
        __CERT_ECDSA_SHA384,
        __CERT_ECDSA_SHA512,
    )
    if with_curve != __CERT_UNKNOWN:
        parts.finish()
        return __CertAlgorithm(__SIG_ECDSA, with_curve)
    if __der_holds(der, oid, __CERT_EDWARDS):
        parts.finish()
        return __CertAlgorithm(__SIG_ED25519, __SIG_SHA512)
    return __CertAlgorithm(__CERT_UNKNOWN, __CERT_UNKNOWN)

def __cert_check_null(der: list[uint8], parameters: __DerReader, may_miss: bool) throws __DerError:
    """Check the parameters of an algorithm that has none.

    der: the certificate.
    parameters: what follows the algorithm's OID.
    may_miss: nothing is as good as NULL.
    throws __DerError: there is something else.
    """
    var rest = parameters
    if may_miss and not rest.more():
        return
    value = rest.take(der, __DER_NULL)
    if value.at != value.end:
        raise __DerError("a NULL with contents")
    rest.finish()

def __cert_read_hash(der: list[uint8], value: __DerValue) -> int throws __DerError:
    """Which hash an AlgorithmIdentifier is.

    der: the certificate.
    value: the AlgorithmIdentifier.
    returns: __SIG_SHA256, __SIG_SHA384 or __SIG_SHA512, or __CERT_UNKNOWN.
    throws __DerError: it is not well made.
    """
    var parts = __der_inside(value)
    oid = parts.take(der, __DER_OID)
    hash = __cert_which_hash(der, oid, __CERT_IS_SHA256, __CERT_IS_SHA384, __CERT_IS_SHA512)
    if hash != __CERT_UNKNOWN:
        __cert_check_null(der, parts, true)
    return hash

def __cert_which_hash(
    der: list[uint8],
    oid: __DerValue,
    sha256: list[uint8],
    sha384: list[uint8],
    sha512: list[uint8],
) -> int:
    """Which of three algorithms, that differ by their hash, is this?

    der: the certificate.
    oid: the algorithm.
    sha256: the one with SHA-256.
    sha384: the one with SHA-384.
    sha512: the one with SHA-512.
    returns: __SIG_SHA256, __SIG_SHA384 or __SIG_SHA512, or __CERT_UNKNOWN.
    """
    if __der_holds(der, oid, sha256):
        return __SIG_SHA256
    if __der_holds(der, oid, sha384):
        return __SIG_SHA384
    return __SIG_SHA512 if __der_holds(der, oid, sha512) else __CERT_UNKNOWN

def __cert_read_pss(der: list[uint8], parameters: __DerReader) -> __CertAlgorithm throws __DerError:
    """The parameters of PSS. One form is accepted for each hash, that of TLS: the mask made
    with the same hash, and a salt of its length.

    der: the certificate.
    parameters: what follows the algorithm's OID.
    returns: the algorithm.
    throws __DerError: they are not well made.
    """
    var rest = parameters
    refused = __CertAlgorithm(__CERT_UNKNOWN, __CERT_UNKNOWN)
    if not rest.more():
        return refused
    var fields = __der_inside(rest.take(der, __DER_SEQUENCE))
    rest.finish()
    var hash = __CERT_UNKNOWN
    var mask = __CERT_UNKNOWN
    var salt = 20
    var trailer = 1
    # what is not there is SHA-1, which is refused
    match fields.take_if(der, __CERT_PSS_HASH):
        case Some(value):
            var inner = __der_inside(value)
            hash = __cert_read_hash(der, inner.take(der, __DER_SEQUENCE))
            inner.finish()
        case None:
            pass
    match fields.take_if(der, __CERT_PSS_MASK):
        case Some(value):
            var inner = __der_inside(value)
            var maker = __der_inside(inner.take(der, __DER_SEQUENCE))
            inner.finish()
            is_known = __der_holds(der, maker.take(der, __DER_OID), __CERT_MGF1)
            if is_known:
                mask = __cert_read_hash(der, maker.take(der, __DER_SEQUENCE))
                maker.finish()
        case None:
            pass
    match fields.take_if(der, __CERT_PSS_SALT):
        case Some(value):
            var inner = __der_inside(value)
            salt = __der_read_small(der, inner.take(der, __DER_INTEGER), 1000)
            inner.finish()
        case None:
            pass
    match fields.take_if(der, __CERT_PSS_TRAILER):
        case Some(value):
            var inner = __der_inside(value)
            trailer = __der_read_small(der, inner.take(der, __DER_INTEGER), 1000)
            inner.finish()
        case None:
            pass
    fields.finish()
    length = 32 if hash == __SIG_SHA256 else (48 if hash == __SIG_SHA384 else 64)
    if hash == __CERT_UNKNOWN or mask != hash or salt != length or trailer != 1:
        return refused
    return __CertAlgorithm(__SIG_PSS, hash)

def __cert_read_key(
    der: list[uint8],
    value: __DerValue,
) -> __SigPublicKey throws __CertificateError, __DerError:
    """A certificate's key.

    der: the certificate.
    value: the SubjectPublicKeyInfo.
    returns: the key.
    throws __CertificateError: it is of a kind that is not accepted, or too weak.
    throws __DerError: it is not well made, or cannot be a key.
    """
    var parts = __der_inside(value)
    var kind = __der_inside(parts.take(der, __DER_SEQUENCE))
    bits = parts.take(der, __DER_BIT_STRING)
    parts.finish()
    oid = kind.take(der, __DER_OID)
    __der_check_oid(der, oid)
    if __der_holds(der, oid, __CERT_RSA):
        __cert_check_null(der, kind, false)
        return __cert_read_rsa(__der_read_bits(der, bits))
    if __der_holds(der, oid, __CERT_CURVE_KEY):
        # a curve that is described and not named is a SEQUENCE
        curve = kind.next(der)
        kind.finish()
        if curve.tag == __DER_OID and __der_holds(der, curve, __CERT_P256):
            return __cert_sound(__sig_p256_key(__der_read_bits(der, bits)))
        if curve.tag == __DER_OID and __der_holds(der, curve, __CERT_P384):
            return __cert_sound(__sig_p384_key(__der_read_bits(der, bits)))
        raise __CertificateError(__CERT_NOT_ACCEPTED, "a key on another curve")
    if __der_holds(der, oid, __CERT_EDWARDS):
        kind.finish()
        return __cert_sound(__sig_ed25519_key(__der_read_bits(der, bits)))
    raise __CertificateError(__CERT_NOT_ACCEPTED, "a key of another kind")

def __cert_read_rsa(bytes: list[uint8]) -> __SigPublicKey throws __CertificateError, __DerError:
    """An RSA key.

    bytes: the RSAPublicKey.
    returns: the key.
    throws __CertificateError: it is too short, or not one that is accepted.
    throws __DerError: it is not well made.
    """
    var numbers = __der_inside(__der_whole(bytes, __DER_SEQUENCE))
    modulus = __der_read_positive(bytes, numbers.take(bytes, __DER_INTEGER))
    exponent = __der_read_positive(bytes, numbers.take(bytes, __DER_INTEGER))
    numbers.finish()
    var bits = len(modulus) * 8
    var top = int(modulus[0])
    while top < 0x80:
        top = top << 1
        bits -= 1
    if bits < __CERT_LEAST_RSA:
        raise __CertificateError(__CERT_NOT_ACCEPTED, f"an RSA key of {bits} bits")
    match __sig_rsa_key(modulus, exponent):
        case Some(key):
            return key.clone()
        case None:
            raise __CertificateError(__CERT_NOT_ACCEPTED, "an RSA key that is not accepted")

def __cert_sound(key: Option[__SigPublicKey]) -> __SigPublicKey throws __DerError:
    """A key that was checked.

    key: what the check gave.
    returns: the key.
    throws __DerError: it is not one.
    """
    match key:
        case Some(good):
            return good.clone()
        case None:
            raise __DerError("a key that cannot be")

# ---- its extensions

def __cert_read_extensions(
    der: list[uint8],
    value: __DerValue,
) -> __CertExtensions throws __CertificateError, __DerError:
    """Read the extensions.

    der: the certificate.
    value: the field that has them.
    returns: what they say.
    throws __CertificateError: a critical one is not known.
    throws __DerError: one is not well made, or is there twice.
    """
    var outer = __der_inside(value)
    var items = __der_inside(outer.take(der, __DER_SEQUENCE))
    outer.finish()
    if not items.more():
        raise __DerError("an empty list of extensions")
    var all = __CertExtensions()
    var seen: list[__DerValue] = []
    while items.more():
        var item = __der_inside(items.take(der, __DER_SEQUENCE))
        oid = item.take(der, __DER_OID)
        __der_check_oid(der, oid)
        for other in seen:
            if __der_same(der, oid, other):
                raise __DerError("an extension that is there twice")
        if len(seen) == __CERT_MOST_EXTENSIONS:
            raise __DerError("too many extensions")
        seen.append(oid)
        # false should not be written, but old authorities did
        critical = match item.take_if(der, __DER_BOOLEAN):
            case Some(truth): __der_read_boolean(der, truth)
            case None: false
        contents = item.take(der, __DER_OCTET_STRING)
        item.finish()
        if not __cert_read_extension(der, oid, contents, critical, all) and critical:
            raise __CertificateError(__CERT_UNKNOWN_EXTENSION)
    return move all

def __cert_read_extension(
    der: list[uint8],
    oid: __DerValue,
    contents: __DerValue,
    critical: bool,
    all: var __CertExtensions,
) -> bool throws __DerError:
    """Read one extension.

    der: the certificate.
    oid: which one.
    contents: the OCTET STRING that holds its value.
    critical: it is marked so.
    all: gets what it says.
    returns: false when it is not one that is read here.
    throws __DerError: it is not well made.
    """
    var outer = __der_inside(contents)
    if __der_holds(der, oid, __CERT_BASIC_CONSTRAINTS):
        var fields = __der_inside(outer.take(der, __DER_SEQUENCE))
        match fields.take_if(der, __DER_BOOLEAN):
            case Some(truth):
                all.is_authority = __der_read_boolean(der, truth)
            case None:
                pass
        match fields.take_if(der, __DER_INTEGER):
            case Some(number):
                all.path_length = __der_read_small(der, number, __CERT_MOST_PATH)
            case None:
                pass
        fields.finish()
    elif __der_holds(der, oid, __CERT_KEY_USAGE):
        all.usage = __der_read_flags(der, outer.take(der, __DER_BIT_STRING))
    elif __der_holds(der, oid, __CERT_EXTENDED_USAGE):
        var usages = __der_inside(outer.take(der, __DER_SEQUENCE))
        if not usages.more():
            raise __DerError("an empty extended key usage")
        all.serves = false
        while usages.more():
            usage = usages.take(der, __DER_OID)
            __der_check_oid(der, usage)
            if (
                __der_holds(der, usage, __CERT_FOR_SERVERS)
                or __der_holds(der, usage, __CERT_FOR_ANYTHING)
            ):
                all.serves = true
    elif __der_holds(der, oid, __CERT_OTHER_NAMES):
        list_of_names = outer.take(der, __DER_SEQUENCE)
        __cert_check_names(der, list_of_names)
        all.names = __der_contents_of(der, list_of_names)
    elif __der_holds(der, oid, __CERT_NAME_CONSTRAINTS):
        var fields = __der_inside(outer.take(der, __DER_SEQUENCE))
        if not fields.more():
            raise __DerError("empty name constraints")
        all.constraints.critical = critical
        match fields.take_if(der, __CERT_PERMITTED):
            case Some(trees):
                __cert_check_subtrees(der, trees)
                all.constraints.permitted = __der_contents_of(der, trees)
            case None:
                pass
        match fields.take_if(der, __CERT_EXCLUDED):
            case Some(trees):
                __cert_check_subtrees(der, trees)
                all.constraints.excluded = __der_contents_of(der, trees)
            case None:
                pass
        fields.finish()
    else:
        return false
    outer.finish()
    return true

def __cert_check_names(der: list[uint8], value: __DerValue) throws __DerError:
    """Check a certificate's other names. A DNS name that no host can have is let through: it
    matches nothing.

    der: the certificate.
    value: the GeneralNames.
    throws __DerError: there is none, or one is not well made.
    """
    var names = __der_inside(value)
    if not names.more():
        raise __DerError("an empty list of names")
    while names.more():
        name = names.next(der)
        __cert_check_kind(der, name)
        length = name.end - name.at
        if name.tag == __CERT_ADDRESS and length != 4 and length != 16:
            raise __DerError("an address that is not of 4 or 16 bytes")

def __cert_check_kind(der: list[uint8], name: __DerValue) throws __DerError:
    """Check that a name is of a kind that exists, and that its text is in ASCII.

    der: the certificate.
    name: the name.
    throws __DerError: it is not.
    """
    if name.tag == __CERT_DNS or name.tag == __CERT_MAIL or name.tag == __CERT_URI:
        for i in range(name.at, name.end):
            if der[i] >= __CERT_HIGH:
                raise __DerError("a name that is not in ASCII")
    elif (
        name.tag != __CERT_ADDRESS
        and name.tag != __CERT_DIRECTORY
        and name.tag != __CERT_OTHER_NAME
        and name.tag != __CERT_REGISTERED
        and name.tag != __CERT_X400
        and name.tag != __CERT_PARTY
    ):
        raise __DerError("a name of a kind that does not exist")

def __cert_check_subtrees(der: list[uint8], value: __DerValue) throws __DerError:
    """Check the permitted names, or the excluded ones, of an authority.

    der: the certificate.
    value: the GeneralSubtrees.
    throws __DerError: there is none, or one is not well made.
    """
    var trees = __der_inside(value)
    if not trees.more():
        raise __DerError("empty name constraints")
    while trees.more():
        var tree = __der_inside(trees.take(der, __DER_SEQUENCE))
        base = tree.next(der)
        __cert_check_kind(der, base)
        # RFC 5280: no least and no most depth
        tree.finish()
        if (
            base.tag == __CERT_DNS
            and base.at != base.end
            and not __cert_is_host(der, __cert_after_dot(der, base), base.end)
        ):
            raise __DerError("a constraint that is not a DNS name")
        if base.tag == __CERT_ADDRESS:
            __cert_check_network(der, base)

def __cert_after_dot(der: list[uint8], base: __DerValue) -> int:
    """Where the name starts in a constraint on DNS names. RFC 5280 has no dot ahead of it, but
    authorities in use have one (the Hellenic Academic one, for `.gr`).

    der: the certificate, or the trees.
    base: the constraint.
    returns: the place after the dot, or the first one when there is none.
    """
    return base.at + 1 if base.at < base.end and der[base.at] == __CERT_DOT else base.at

def __cert_check_network(der: list[uint8], base: __DerValue) throws __DerError:
    """Check the addresses that a constraint is about.

    der: the certificate.
    base: an address, then a mask of the same length.
    throws __DerError: it has another length, or a mask with a hole.
    """
    size = base.end - base.at
    if size != 8 and size != 32:
        raise __DerError("a constraint that is not on addresses")
    var ended = false
    for i in range(base.at + size / 2, base.end):
        for bit in range(7, -1, -1):
            is_set = int(der[i]) >> bit & 1 == 1
            if is_set and ended:
                raise __DerError("a mask with a hole")
            ended = not is_set

# ---- names

def __cert_is_host(bytes: list[uint8], start: int, end: int) -> bool:
    """Can a host have this name? Labels of letters, digits, hyphens and, since some hosts do,
    underscores; the last one is not a number.

    bytes: where the name is.
    start: its first byte.
    end: the first place past it.
    returns: whether it can.
    """
    if end == start or end - start > __CERT_LONGEST_NAME:
        return false
    var label = start
    var digits = true
    for i in range(start, end + 1):
        if i == end or bytes[i] == __CERT_DOT:
            if i == label or i - label > __CERT_LONGEST_LABEL:
                return false
            if bytes[label] == __CERT_HYPHEN or bytes[i - 1] == __CERT_HYPHEN:
                return false
            if i == end:
                return not digits
            label = i + 1
            digits = true
        elif not __cert_is_digit(bytes[i]):
            if (
                not __cert_is_letter(bytes[i])
                and bytes[i] != __CERT_HYPHEN
                and bytes[i] != __CERT_UNDERSCORE
            ):
                return false
            digits = false
    return false

def __cert_is_digit(byte: uint8) -> bool:
    """Is it a digit?

    byte: a character.
    returns: whether it is.
    """
    return byte >= 0x30 and byte <= 0x39

def __cert_is_letter(byte: uint8) -> bool:
    """Is it a letter of ASCII?

    byte: a character.
    returns: whether it is.
    """
    return (byte >= 0x41 and byte <= 0x5a) or (byte >= 0x61 and byte <= 0x7a)

def __cert_lower(byte: uint8) -> uint8:
    """A letter without its case.

    byte: a character.
    returns: the small letter for a capital, else the character itself.
    """
    is_capital = byte >= 0x41 and byte <= 0x5a
    return uint8(int(byte) + 0x20) if is_capital else byte

def __cert_read_address(name: list[uint8]) -> Option[list[uint8]]:
    """An IPv4 address, in its usual form alone: four numbers without zeros ahead.

    name: its text.
    returns: its 4 bytes.
    """
    var address: list[uint8] = []
    var number = 0
    var digits = 0
    for i in range(len(name) + 1):
        if i == len(name) or name[i] == __CERT_DOT:
            if digits == 0 or len(address) == 4:
                return None
            address.append(uint8(number))
            number = 0
            digits = 0
        else:
            if not __cert_is_digit(name[i]) or (digits > 0 and number == 0):
                return None
            number = number * 10 + int(name[i]) - 0x30
            digits += 1
            if number > 255:
                return None
    if len(address) != 4:
        return None
    return Some(move address)

def __cert_ends_with(
    one: list[uint8],
    start: int,
    end: int,
    other: list[uint8],
    at: int,
    past: int,
) -> bool:
    """Is a name the same as another, or inside it? Case does not count.

    one: where the name is.
    start: its first byte.
    end: the first place past it.
    other: where the other is.
    at: its first byte.
    past: the first place past it. Everything is inside an empty name.
    returns: whether it is the other, with zero or more labels before.
    """
    size = past - at
    if size == 0:
        return true
    extra = end - start - size
    if extra < 0 or (extra > 0 and one[end - size - 1] != __CERT_DOT):
        return false
    for i in range(size):
        if __cert_lower(one[end - size + i]) != __cert_lower(other[at + i]):
            return false
    return true

def __cert_is_star(bytes: list[uint8], name: __DerValue) -> bool:
    """Does a DNS name start with a label that stands for any one?

    bytes: where the name is.
    name: which one.
    returns: whether it starts with `*.`.
    """
    return (
        name.end - name.at > 2
        and bytes[name.at] == __CERT_STAR
        and bytes[name.at + 1] == __CERT_DOT
    )

def __cert_is_named(certificate: __Certificate, name: list[uint8]) -> bool throws __DerError:
    """Is a certificate for a host?

    certificate: the certificate.
    name: the host's name, which `__cert_is_host` accepts.
    returns: whether one of its DNS names is the host's.
    throws __DerError: never: the names were checked.
    """
    # what follows the first label, its dot included
    var rest = 0
    while rest < len(name) and name[rest] != __CERT_DOT:
        rest += 1
    var has_two_more = false
    for i in range(rest + 1, len(name)):
        if name[i] == __CERT_DOT:
            has_two_more = true
    names = certificate.names
    var reader = __DerReader(0, len(names))
    while reader.more():
        given = reader.next(names)
        if given.tag != __CERT_DNS:
            continue
        # `*.com` would be too much
        if __cert_is_star(names, given) and has_two_more:
            if (
                given.end - given.at - 1 == len(name) - rest
                and __cert_ends_with(names, given.at + 2, given.end, name, rest + 1, len(name))
            ):
                return true
        elif (
            given.end - given.at == len(name)
            and __cert_ends_with(names, given.at, given.end, name, 0, len(name))
        ):
            return true
    return false

def __cert_has_address(certificate: __Certificate, address: list[uint8]) -> bool throws __DerError:
    """Is a certificate for an address?

    certificate: the certificate.
    address: its bytes.
    returns: whether one of its addresses is this one.
    throws __DerError: never: the names were checked.
    """
    var reader = __DerReader(0, len(certificate.names))
    while reader.more():
        given = reader.next(certificate.names)
        if given.tag == __CERT_ADDRESS and __der_holds(certificate.names, given, address):
            return true
    return false

# ---- constraints on names

def __cert_respects(
    search: var __CertSearch,
    certificate: __Certificate,
    constraints: __CertConstraints,
) -> bool throws __CertificateError, __DerError:
    """Are all the names of a certificate where an authority above it may sign?

    search: counts the comparisons.
    certificate: the certificate.
    constraints: the authority's.
    returns: whether they are.
    throws __CertificateError: there are too many names and constraints.
    throws __DerError: never: both were checked.
    """
    if len(constraints.permitted) == 0 and len(constraints.excluded) == 0:
        return true
    # a subject that is not empty is a name too
    if len(certificate.subject) > 2:
        everything = __DerValue(__CERT_DIRECTORY, 0, 0, len(certificate.subject))
        if not __cert_may_have(search, certificate.subject, everything, constraints):
            return false
    var reader = __DerReader(0, len(certificate.names))
    while reader.more():
        name = reader.next(certificate.names)
        if not __cert_may_have(search, certificate.names, name, constraints):
            return false
    return true

def __cert_may_have(
    search: var __CertSearch,
    bytes: list[uint8],
    name: __DerValue,
    constraints: __CertConstraints,
) -> bool throws __CertificateError, __DerError:
    """Is one name where an authority may sign?

    search: counts the comparisons.
    bytes: where the name is.
    name: which one.
    constraints: the authority's.
    returns: whether it is in none of the excluded trees, and in a permitted one when there are
        some of its kind.
    throws __CertificateError: there are too many names and constraints.
    throws __DerError: never: both were checked.
    """
    var is_constrained = false
    var is_permitted = false
    var permitted = __DerReader(0, len(constraints.permitted))
    while permitted.more():
        match __cert_compare(search, bytes, name, constraints.permitted, permitted, false):
            case Some(matches):
                is_constrained = true
                is_permitted = is_permitted or matches
            case None:
                pass
        _ = permitted.next(constraints.permitted)
    if is_constrained and not is_permitted and (__cert_is_compared(name) or constraints.critical):
        return false
    var excluded = __DerReader(0, len(constraints.excluded))
    while excluded.more():
        match __cert_compare(search, bytes, name, constraints.excluded, excluded, true):
            case Some(matches):
                if matches and (__cert_is_compared(name) or constraints.critical):
                    return false
            case None:
                pass
        _ = excluded.next(constraints.excluded)
    return true

def __cert_is_compared(name: __DerValue) -> bool:
    """Is a name of a kind whose constraints are understood?

    name: the name.
    returns: whether it is a DNS name or an address.
    """
    return name.tag == __CERT_DNS or name.tag == __CERT_ADDRESS

def __cert_compare(
    search: var __CertSearch,
    bytes: list[uint8],
    name: __DerValue,
    trees: list[uint8],
    place: __DerReader,
    excluded: bool,
) -> Option[bool] throws __CertificateError, __DerError:
    """Is a name in a tree of names?

    search: counts the comparisons.
    bytes: where the name is.
    name: which one.
    trees: an authority's permitted or excluded trees.
    place: where the tree is there.
    excluded: what is not understood has to refuse: it is in an excluded tree, and not in a
        permitted one.
    returns: whether it is; None when the tree is of names of another kind.
    throws __CertificateError: too many were compared.
    throws __DerError: never: both were checked.
    """
    if search.compared == 0:
        raise __CertificateError(__CERT_TOO_COSTLY)
    search.compared -= 1
    var walk = place
    var tree = __der_inside(walk.next(trees))
    base = tree.next(trees)
    if base.tag != name.tag:
        return None
    if name.tag == __CERT_DNS:
        star = __cert_is_star(bytes, name)
        start = name.at + 2 if star else name.at
        if not __cert_is_host(bytes, start, name.end):
            return Some(excluded)
        at = __cert_after_dot(trees, base)
        if __cert_ends_with(bytes, start, name.end, trees, at, base.end):
            # `.a.b` permits what is below `a.b` and not itself; it excludes both
            is_itself = not star and name.end - start == base.end - at
            return Some(excluded or at == base.at or not is_itself)
        # `*.a.b` is also `c.a.b`, which may be excluded by itself
        return Some(
            excluded and star and __cert_ends_with(trees, at, base.end, bytes, start, name.end),
        )
    if name.tag == __CERT_ADDRESS:
        size = name.end - name.at
        if base.end - base.at != size * 2:
            return Some(false)
        for i in range(size):
            mask = trees[base.at + size + i]
            if bytes[name.at + i] & mask != trees[base.at + i] & mask:
                return Some(false)
        return Some(true)
    return Some(excluded)

# ---- the authorities

def __cert_read_authorities(pem: list[uint8]) -> list[__CertAuthority]:
    """Read a list of authorities, such as /etc/ssl/cert.pem.

    pem: certificates in PEM. What is between them counts for nothing.
    returns: those that can be used, in order. Left out are those that are malformed, have a
        key that is not accepted or a critical extension that is not known, may not sign
        certificates, or are for something else than servers. Their own signature is not looked
        at: they are trusted because they are in the list.
    """
    start = encode_utf8(__CERT_PEM_START)
    end = encode_utf8(__CERT_PEM_END)
    var all: list[__CertAuthority] = []
    var at = 0
    while at < len(pem):
        if not __cert_is_at(pem, at, start):
            at += 1
            continue
        at += len(start)
        from_here = at
        while at < len(pem) and pem[at] != __CERT_HYPHEN:
            at += 1
        if not __cert_is_at(pem, at, end):
            # cut short: another may start here
            continue
        match __cert_decode(pem, from_here, at):
            case Some(der):
                match __cert_read_authority(der):
                    case Some(authority):
                        all.append(move authority)
                    case None:
                        pass
            case None:
                pass
        at += len(end)
    return all

def __cert_read_authority(der: list[uint8]) -> Option[__CertAuthority]:
    """One authority of the list.

    der: its certificate.
    returns: it; None when it cannot be used.
    """
    try:
        c = __cert_read_certificate(der)
        if not __cert_may_sign(c) or not c.serves:
            return None
        return Some(
            __CertAuthority(
                subject = c.subject.clone(),
                key = c.key.clone(),
                not_before = c.not_before,
                not_after = c.not_after,
                path_length = c.path_length,
                constraints = c.constraints.clone(),
            ),
        )
    except __CertificateError:
        return None

def __cert_may_sign(certificate: __Certificate) -> bool:
    """May it sign certificates?

    certificate: an intermediate's or an authority's.
    returns: whether it says that it is an authority, and its key usage allows it.
    """
    return (
        certificate.is_authority
        and (certificate.usage == __CERT_NO_USAGE or certificate.usage & __CERT_MAY_SIGN_CERTIFICATES != 0)
    )

def __cert_is_at(bytes: list[uint8], at: int, text: list[uint8]) -> bool:
    """Is a text at a place?

    bytes: where to look.
    at: the place.
    text: the text.
    returns: whether it is there.
    """
    if len(text) > len(bytes) - at:
        return false
    for i, byte in enumerate(text):
        if bytes[at + i] != byte:
            return false
    return true

def __cert_decode(text: list[uint8], start: int, end: int) -> Option[list[uint8]]:
    """Decode base64, with its padding. Blanks and ends of lines count for nothing.

    text: where it is.
    start: its first character.
    end: the first place past it.
    returns: the bytes; None when it is not base64.
    """
    var bytes: list[uint8] = []
    var bits = 0
    var count = 0
    var padding = 0
    for i in range(start, end):
        byte = text[i]
        if byte == 0x20 or (byte >= 0x09 and byte <= 0x0d):
            continue
        if byte == 0x3d:
            padding += 1
            continue
        digit = __cert_digit_of(byte)
        if digit < 0 or padding > 0:
            return None
        bits = bits << 6 | digit
        count += 1
        if count % 4 == 0:
            bytes.append(uint8(bits >> 16))
            bytes.append(uint8(bits >> 8 & 0xff))
            bytes.append(uint8(bits & 0xff))
            bits = 0
    left = count % 4
    if left == 1 or (left > 0 and padding != 4 - left) or (left == 0 and padding > 0):
        return None
    if left == 2:
        bytes.append(uint8(bits >> 4))
    elif left == 3:
        bytes.append(uint8(bits >> 10))
        bytes.append(uint8(bits >> 2 & 0xff))
    return Some(move bytes)

def __cert_digit_of(byte: uint8) -> int:
    """A digit of base64.

    byte: its character.
    returns: 0 to 63, or -1.
    """
    if byte >= 0x41 and byte <= 0x5a:
        return int(byte) - 0x41
    if byte >= 0x61 and byte <= 0x7a:
        return int(byte) - 0x61 + 26
    if __cert_is_digit(byte):
        return int(byte) - 0x30 + 52
    if byte == 0x2b:
        return 62
    return 63 if byte == 0x2f else -1

# ---- the check of a server

def __cert_check_server(
    chain: list[list[uint8]],
    name: str,
    now: int,
    authorities: list[__CertAuthority],
) -> __SigPublicKey throws __CertificateError:
    """Check that a server is the one that is asked for.

    chain: the certificates that it sent, its own first, the others in any order.
    name: a host's name, or an IPv4 address.
    now: the date, in seconds since 1970.
    authorities: those that are trusted.
    returns: the server's key. The server still has to prove that it has the other half.
    throws __CertificateError: it is refused.
    """
    host = encode_utf8(name)
    address = __cert_read_address(host)
    if address.is_none() and not __cert_is_host(host, 0, len(host)):
        raise __CertificateError(__CERT_BAD_NAME)
    if len(chain) == 0:
        raise __CertificateError(__CERT_MALFORMED, "no certificate")
    server = __cert_read_certificate(chain[0])
    __cert_check_dates(server, now)
    if (
        not server.serves
        or (server.usage != __CERT_NO_USAGE and server.usage & __CERT_MAY_SIGN == 0)
    ):
        raise __CertificateError(__CERT_NOT_FOR_SERVERS)
    try:
        is_right = match address:
            case Some(bytes): __cert_has_address(server, bytes)
            case None: __cert_is_named(server, host)
        if not is_right:
            raise __CertificateError(__CERT_ANOTHER_NAME)
        key = server.key.clone()
        var search = __cert_gather(chain, move server, now)
        if __cert_climb(search, authorities):
            return key
        raise __CertificateError(search.reason)
    except __DerError as e:
        raise __CertificateError(__CERT_MALFORMED, e.what)

def __cert_check_dates(certificate: __Certificate, now: int) throws __CertificateError:
    """Check the dates of a certificate.

    certificate: it.
    now: the date.
    throws __CertificateError: it is not one of its days.
    """
    if now < certificate.not_before:
        raise __CertificateError(__CERT_NOT_YET)
    if now > certificate.not_after:
        raise __CertificateError(__CERT_PAST)

def __cert_gather(chain: list[list[uint8]], server: own __Certificate, now: int) -> __CertSearch:
    """Read what a server sent, and start a search.

    chain: the certificates.
    server: the first one.
    now: the date.
    returns: the search.
    """
    var sent: list[__Certificate] = [move server]
    var broken: list[__CertBroken] = []
    for i in range(1, min(len(chain), __CERT_MOST_SENT)):
        # one that is there twice would be tried twice
        if any([chain[j] == chain[i] for j in range(i)]):
            continue
        try:
            sent.append(__cert_read_certificate(chain[i]))
        except __CertificateError as e:
            try:
                broken.append(__CertBroken(__cert_find_subject(chain[i]), e.reason))
            except __DerError:
                # not even a name: nothing leads to it
                pass
    return __CertSearch(move sent, move broken, now)

def __cert_climb(
    search: var __CertSearch,
    authorities: list[__CertAuthority],
) -> bool throws __CertificateError, __DerError:
    """Look for who signed the last certificate of the path, and for who signed them.

    search: the path so far. It is as it was after a failure, which is noted.
    authorities: those that are trusted.
    returns: whether the path leads to an authority.
    throws __CertificateError: the search takes too long.
    throws __DerError: never: all was checked.
    """
    if len(search.path) >= __CERT_MOST_PATH:
        search.fail(0, __CERT_TOO_COSTLY)
        return false
    search.fail(0, __CERT_UNKNOWN_AUTHORITY)
    last = search.sent[search.path[-1]].clone()
    for authority in authorities:
        if authority.subject == last.issuer and __cert_ends_at(search, last, authority):
            return true
    for i in range(len(search.broken)):
        if search.broken[i].subject == last.issuer:
            reason = search.broken[i].reason
            search.fail(__CERT_DATE_STAGE, reason)
    for i in range(1, len(search.sent)):
        if i in search.path or not __cert_goes_to(search, last, i):
            continue
        search.path.append(i)
        if __cert_climb(search, authorities):
            return true
        _ = search.path.pop()
    return false

def __cert_ends_at(
    search: var __CertSearch,
    last: __Certificate,
    authority: __CertAuthority,
) -> bool throws __CertificateError, __DerError:
    """Does the path end at this authority?

    search: the path, and why it does not.
    last: the last certificate of the path, which names the authority.
    authority: it.
    returns: whether it does, all checked.
    throws __CertificateError: the search takes too long.
    throws __DerError: never: all was checked.
    """
    if not __cert_is_of_its_date(search, authority.not_before, authority.not_after):
        return false
    if not __cert_may_be_so_long(search, authority.path_length):
        return false
    if not __cert_is_signed_by(search, last, authority.key):
        return false
    # now that nothing in the path is a stranger's own making
    if not __cert_all_respect(search, len(search.path), authority.constraints):
        return false
    for k in range(1, len(search.path)):
        constraints = search.sent[search.path[k]].constraints.clone()
        if not __cert_all_respect(search, k, constraints):
            return false
    return true

def __cert_goes_to(
    search: var __CertSearch,
    last: __Certificate,
    i: int,
) -> bool throws __CertificateError:
    """Does the path go on to this intermediate?

    search: the path, and why it does not.
    last: the last certificate of the path.
    i: which one of those sent.
    returns: whether it may have signed the last one, and did.
    throws __CertificateError: the search takes too long.
    """
    if search.sent[i].subject != last.issuer:
        return false
    signer = search.sent[i].clone()
    if not __cert_is_of_its_date(search, signer.not_before, signer.not_after):
        return false
    if not __cert_may_sign(signer):
        search.fail(__CERT_RIGHT_STAGE, __CERT_NOT_AUTHORITY)
        return false
    if not signer.serves:
        search.fail(__CERT_PURPOSE_STAGE, __CERT_NOT_FOR_SERVERS)
        return false
    return (
        __cert_may_be_so_long(search, signer.path_length)
        and __cert_is_signed_by(search, last, signer.key)
    )

def __cert_is_of_its_date(search: var __CertSearch, not_before: int, not_after: int) -> bool:
    """Is the one who would sign next of its date?

    search: the path, and why it does not go on.
    not_before: its first second.
    not_after: its last second.
    returns: whether it is.
    """
    if search.now < not_before or search.now > not_after:
        search.fail(__CERT_DATE_STAGE, __CERT_NOT_YET if search.now < not_before else __CERT_PAST)
        return false
    return true

def __cert_may_be_so_long(search: var __CertSearch, limit: int) -> bool:
    """May the one who would sign next have this path below it?

    search: the path, and why it does not go on.
    limit: how many intermediates it may have, or __CERT_NO_LIMIT.
    returns: whether it may. One that signed itself, to change its key, does not count.
    """
    if limit == __CERT_NO_LIMIT:
        return true
    var count = 0
    for k in range(1, len(search.path)):
        if not __cert_is_self_issued(search.sent[search.path[k]]):
            count += 1
    if count > limit:
        search.fail(__CERT_LENGTH_STAGE, __CERT_NOT_AUTHORITY)
        return false
    return true

def __cert_is_self_issued(certificate: __Certificate) -> bool:
    """Has it the same name as who signed it?

    certificate: it.
    returns: whether it has.
    """
    return certificate.subject == certificate.issuer

def __cert_is_signed_by(
    search: var __CertSearch,
    last: __Certificate,
    key: __SigPublicKey,
) -> bool throws __CertificateError:
    """Did this key sign the last certificate of the path?

    search: the path, and why it does not go on.
    last: the certificate.
    key: the key.
    returns: whether it did.
    throws __CertificateError: too many signatures were verified.
    """
    if last.algorithm.way == __CERT_UNKNOWN:
        search.fail(__CERT_ALGORITHM_STAGE, __CERT_NOT_ACCEPTED)
        return false
    if search.signatures == 0:
        raise __CertificateError(__CERT_TOO_COSTLY)
    search.signatures -= 1
    if not __sig_verify(key, last.algorithm.way, last.algorithm.hash, last.signed, last.signature):
        search.fail(__CERT_SIGNATURE_STAGE, __CERT_FALSE_SIGNATURE)
        return false
    return true

def __cert_all_respect(
    search: var __CertSearch,
    below: int,
    constraints: __CertConstraints,
) -> bool throws __CertificateError, __DerError:
    """Are all the names below an authority where it may sign?

    search: the path, and why it is refused.
    below: how many certificates of the path are below the authority.
    constraints: the authority's.
    returns: whether they are.
    throws __CertificateError: there are too many names and constraints.
    throws __DerError: never: all was checked.
    """
    for k in range(below):
        certificate = search.sent[search.path[k]].clone()
        # an authority that changes its key signs its own name
        if k > 0 and __cert_is_self_issued(certificate):
            continue
        if not __cert_respects(search, certificate, constraints):
            search.fail(__CERT_NAMES_STAGE, __CERT_OUTSIDE)
            return false
    return true
