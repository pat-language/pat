"""Signatures, against published ones: `pat test signatures_test.pat`, here.

Each file of testdata/ says where its cases are from, and what its lines hold.
"""

from std.crypto import b64decode, hexlify, p256_verify_der, sha256, sha512, unhexlify

TESTDATA = "testdata"

class Case:
    """A signature of a file.

    kind: the key's kind.
    way: the way to sign.
    hash: the hash.
    key: RSA's modulus, or the key's bytes.
    exponent: RSA's.
    verdict: what the file says of it, a letter.
    message: what was signed.
    signature: the signature.
    name: where it is from, and its number there.
    """
    kind: int
    way: int
    hash: int
    key: list[uint8]
    exponent: list[uint8]
    verdict: str
    message: list[uint8]
    signature: list[uint8]
    name: str

def bytes_of(text: str) -> list[uint8]:
    """A file's bytes.

    text: them in base64, or `-` for none.
    returns: the bytes.
    """
    if text == "-":
        return []
    try:
        return b64decode(text)
    except ValueError as e:
        panic(f"{text}: {e.message()}")

def raw(text: str) -> list[uint8]:
    """Bytes written in hexadecimal.

    text: two digits a byte.
    returns: the bytes.
    """
    try:
        return unhexlify(text)
    except ValueError as e:
        panic(f"{text}: {e.message()}")

def cases(file: str) -> list[Case]:
    """The signatures of a file.

    file: its name.
    returns: them, in order.
    """
    var out: list[Case] = []
    var head: list[str] = []
    for line in read_file(f"{TESTDATA}/{file}").unwrap().trim().split("\n"):
        if line.starts_with("#"):
            continue
        parts = line.split(" ")
        if parts[0] == "key":
            head = parts.clone()
            continue
        out.append(
            Case(
                int(head[1]),
                int(head[2]),
                int(head[3]),
                bytes_of(head[4]),
                bytes_of(head[5]),
                parts[1],
                bytes_of(parts[2]),
                bytes_of(parts[3]),
                f"{head[6]} {parts[0]}",
            ),
        )
    return out

def key_of(case_: Case) -> Option[__SigPublicKey]:
    """The key of a signature.

    case_: the signature.
    returns: its key, None when it is refused.
    """
    if case_.kind == __SIG_RSA_KEY:
        return __sig_rsa_key(case_.key, case_.exponent)
    if case_.kind == __SIG_P256_KEY:
        return __sig_p256_key(case_.key)
    if case_.kind == __SIG_P384_KEY:
        return __sig_p384_key(case_.key)
    return __sig_ed25519_key(case_.key)

def check_file(file: str) -> dict[str, int]:
    """Check every signature of a file: what is valid passes, and the rest does not, but for
    Ed25519's keys of a mixed order (test_ed25519).

    file: its name.
    returns: how many there were of each verdict.
    """
    var counts: dict[str, int] = {}
    for c in cases(file):
        counts[c.verdict] = counts.get(c.verdict).unwrap_or(0) + 1
        match key_of(c):
            case Some(key):
                assert key.kind == c.kind and c.verdict != "s", c.name
                found = __sig_verify(key, c.way, c.hash, c.message, c.signature)
                assert found == (c.verdict == "v" or c.verdict == "m"), f"{c.name}: {found}"
            case None:
                assert c.verdict == "s", f"{c.name}: the key is refused"
    return counts

def test_pkcs1():
    """RSA PKCS#1 v1.5. The "acceptable" ones have the hash's name without its NULL: refused, as
    the whole encoding is compared and RFC 8017 writes the NULL."""
    counts = check_file("signatures_pkcs1.txt")
    assert counts["v"] > 0 and counts["i"] > 80 and counts["n"] >= 5, str(counts)

def test_pss():
    """RSA-PSS. Salts of another length than the hash's are valid elsewhere, and refused here."""
    counts = check_file("signatures_pss.txt")
    assert counts["v"] > 5 and counts["i"] > 60 and counts["w"] > 2, str(counts)

def test_ecdsa():
    """ECDSA on P-256 and P-384, in DER."""
    counts = check_file("signatures_ecdsa.txt")
    assert counts["v"] > 20 and counts["i"] > 200, str(counts)

def test_ed25519():
    """Ed25519. Its "acceptable" ones have keys outside the group of prime order: one of a small
    order is refused, since anyone signs for it; one of a mixed order is accepted, as RFC 8032's
    equation holds and only who has the secret can sign."""
    counts = check_file("signatures_ed25519.txt")
    assert (
        counts["v"] > 100
        and counts["i"] > 60
        and counts["s"] == 8
        and counts["m"] == 21
    ), str(counts)

def test_own():
    """P-256 with SHA-384, and RSA moduli of 2049 to 2057 bits: PSS's block is one byte shorter
    than the modulus when it has one bit more than whole bytes. Twenty are wrong by their first
    byte or two alone, which Wycheproof does not have."""
    counts = check_file("signatures_own.txt")
    assert counts["v"] == 40 and counts["i"] == 20, str(counts)

def test_rfc8448():
    """RFC 8448's server, whose key of 1024 bits is too short for the public way."""
    c = cases("signatures_rfc8448.txt")[0].name
    for shown in cases("signatures_rfc8448.txt"):
        assert __sig_rsa_key(shown.key, shown.exponent).is_none(), c
        key = __sig_rsa_key_from(shown.key, shown.exponent, 1024).unwrap()
        assert __sig_verify(key, __SIG_PSS, __SIG_SHA256, shown.message, shown.signature), c

def test_changed():
    """A valid signature no longer passes with one bit changed, in it or in the message, nor one
    byte longer or shorter, nor another way or with another hash."""
    for file in ["signatures_own.txt", "signatures_ed25519.txt"]:
        for i, c in enumerate(cases(file)):
            if c.verdict != "v" or i % 3 != 0 or len(c.message) == 0:
                continue
            key = key_of(c).unwrap()
            for at in [0, 1, 7, len(c.signature) // 2, len(c.signature) - 1]:
                var changed = c.signature.clone()
                changed[at] = changed[at] ^ uint8(1 << (i % 8))
                assert not __sig_verify(key, c.way, c.hash, c.message, changed), f"{c.name} byte {at}"
            var other = c.message.clone()
            other[-1] = other[-1] ^ 1
            assert not __sig_verify(key, c.way, c.hash, other, c.signature), c.name
            size = len(c.signature)
            assert not __sig_verify(key, c.way, c.hash, c.message, c.signature[:size - 1]), c.name
            assert not __sig_verify(key, c.way, c.hash, c.message, c.signature[1:]), c.name
            for end in [true, false]:
                var longer: list[uint8] = [] if end else [0]
                longer.extend(c.signature.clone())
                if end:
                    longer.append(0)
                assert not __sig_verify(key, c.way, c.hash, c.message, longer), c.name
            for way in range(-1, 5):
                for hash in range(-1, 4):
                    same = way == c.way and (hash == c.hash or way == __SIG_ED25519)
                    assert (
                        __sig_verify(key, way, hash, c.message, c.signature)
                        == same
                    ), f"{c.name} {way} {hash}"

def test_hostile():
    """Signatures of every length, of zeros and of ones: false, and no panic."""
    for file in ["signatures_own.txt", "signatures_ed25519.txt"]:
        for i, c in enumerate(cases(file)):
            if i % 7 != 0 or c.verdict != "v":
                continue
            key = key_of(c).unwrap()
            for size in range(0, 300, 3):
                for byte in [0, 1, 0x30, 0xff]:
                    bad = [uint8(byte)] * size
                    assert not __sig_verify(key, c.way, c.hash, c.message, bad), f"{c.name} {size} {byte}"

def integer(value: list[uint8]) -> list[uint8]:
    """An INTEGER in DER.

    value: its bytes as they are to be written.
    returns: them with their head.
    """
    var out: list[uint8] = [2, uint8(len(value))]
    out.extend(value.clone())
    return out

def pair(r: list[uint8], s: list[uint8]) -> list[uint8]:
    """ECDSA's two numbers in DER.

    r: the first, as it is to be written.
    s: the second.
    returns: the SEQUENCE.
    """
    a = integer(r)
    b = integer(s)
    var out: list[uint8] = [0x30, uint8(len(a) + len(b))]
    out.extend(a.clone())
    out.extend(b.clone())
    return out

def test_der():
    """A valid signature written otherwise: a zero ahead of r or of s, or a length on two bytes."""
    var short = 0
    for c in cases("signatures_ecdsa.txt"):
        if c.verdict != "v":
            continue
        key = key_of(c).unwrap()
        middle = 4 + int(c.signature[3])
        r = c.signature[4:middle]
        s = c.signature[middle + 2:]
        assert __sig_verify(key, __SIG_ECDSA, c.hash, c.message, pair(r, s)), c.name
        var longer_r: list[uint8] = [0]
        longer_r.extend(r.clone())
        var longer_s: list[uint8] = [0]
        longer_s.extend(s.clone())
        assert not __sig_verify(key, __SIG_ECDSA, c.hash, c.message, pair(longer_r, s)), c.name
        assert not __sig_verify(key, __SIG_ECDSA, c.hash, c.message, pair(r, longer_s)), c.name
        var long: list[uint8] = [0x30, 0x81]
        long.extend(c.signature[1:])
        assert not __sig_verify(key, __SIG_ECDSA, c.hash, c.message, long), c.name
        # with their zero, these are no longer than a number may be
        short += 1 if len(r) < 32 and len(s) < 32 else 0
    assert short > 0

def test_ecdsa_range():
    """Numbers of 0, of the order, or longer than it, and the base point as the key."""
    for kind in [__SIG_P256_KEY, __SIG_P384_KEY]:
        point = base_point(kind)
        key = (__sig_p256_key(point) if kind == __SIG_P256_KEY else __sig_p384_key(point)).unwrap()
        order = order_of(kind)
        var above: list[uint8] = [0]
        above.extend(order.clone())
        var long: list[uint8] = [1]
        long.extend(order.clone())
        var longer = long.clone()
        longer.extend([1, 1, 1, 1])
        bad = [[uint8(0)], above, long, longer, order, [uint8(0xff)], []]
        for hash in [__SIG_SHA256, __SIG_SHA384, __SIG_SHA512]:
            for r in bad:
                assert not __sig_verify(key, __SIG_ECDSA, hash, [1], pair(r, [1])), hexlify(r)
                assert not __sig_verify(key, __SIG_ECDSA, hash, [1], pair([1], r)), hexlify(r)
                for s in bad:
                    assert not __sig_verify(key, __SIG_ECDSA, hash, [1], pair(r, s)), hexlify(r)

def test_same_as_std():
    """P-256 with SHA-256 as std.crypto finds it: Wycheproof's, and signatures whose bytes change."""
    var seen = 0
    for c in cases("signatures_ecdsa.txt"):
        if c.kind != __SIG_P256_KEY or c.hash != __SIG_SHA256:
            continue
        key = __sig_p256_key(c.key).unwrap()
        mine = __sig_verify(key, __SIG_ECDSA, __SIG_SHA256, c.message, c.signature)
        assert mine == p256_verify_der(c.key, c.message, c.signature), c.name
        seen += 1
        if seen % 10 == 0:
            for at in range(0, len(c.signature), 5):
                var changed = c.signature.clone()
                changed[at] = changed[at] ^ uint8(1 << (at % 8))
                theirs = p256_verify_der(c.key, c.message, changed)
                assert (
                    __sig_verify(key, __SIG_ECDSA, __SIG_SHA256, c.message, changed)
                    == theirs
                ), f"{c.name} {at}"
    assert seen > 50, str(seen)

def base_point(kind: int) -> list[uint8]:
    """A curve's base point, as a key.

    kind: the curve.
    returns: 0x04, X and Y.
    """
    if kind == __SIG_P256_KEY:
        return raw(
            "046b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c2964fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5",
        )
    return raw(
        "04aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab73617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f",
    )

def order_of(kind: int) -> list[uint8]:
    """The order of a curve's points.

    kind: the curve.
    returns: its bytes.
    """
    if kind == __SIG_P256_KEY:
        return raw("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551")
    return raw(
        "ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973",
    )

def test_points():
    """Points that are refused: another form, a coordinate of the modulus or more, off the curve."""
    primes = [
        "ffffffff00000001000000000000000000000000ffffffffffffffffffffffff",
        "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff",
    ]
    for kind in [__SIG_P256_KEY, __SIG_P384_KEY]:
        good = base_point(kind)
        size = (len(good) - 1) // 2
        make = __sig_p256_key if kind == __SIG_P256_KEY else __sig_p384_key
        assert make(good).unwrap().kind == kind
        # the other curve's form
        assert (__sig_p384_key if kind == __SIG_P256_KEY else __sig_p256_key)(good).is_none()
        for length in [0, 1, size, 1 + size, 2 * size, 2 * size + 2]:
            var other = good.clone()
            other.append(0)
            assert make(other[:length]).is_none(), str(length)
        for head in [0, 2, 3, 5, 6, 7]:
            var other = good.clone()
            other[0] = uint8(head)
            assert make(other).is_none(), str(head)
        for at in range(1, 2 * size + 1):
            var other = good.clone()
            other[at] = other[at] ^ 1
            assert make(other).is_none(), str(at)
        # (0, 0) is not on the curve; X + p is the same number as X, written otherwise
        var zero: list[uint8] = [4]
        zero.extend([uint8(0)] * (2 * size))
        assert make(zero).is_none()
        for first in [1, 1 + size]:
            var other = good.clone()
            for i, byte in enumerate(raw(primes[0 if kind == __SIG_P256_KEY else 1])):
                other[first + i] = byte
            assert make(other).is_none(), str(first)

def test_point_above():
    """A point whose X is small enough to be written with the modulus added: refused so."""
    # X = 5 on P-256, with its Y; then X = p + 5
    x = "0000000000000000000000000000000000000000000000000000000000000005"
    y = "459243b9aa581806fe913bce99817ade11ca503c64d9a3c533415c083248fbcc"
    above = "ffffffff00000001000000000000000000000001000000000000000000000004"
    assert __sig_p256_key(raw("04" + x + y)).is_some()
    assert __sig_p256_key(raw("04" + above + y)).is_none()

def test_rsa_keys():
    """Moduli and exponents that are refused, and those at the limits."""
    for bits, good in [(2047, false), (2048, true), (2049, true), (8192, true), (8193, false)]:
        var n: list[uint8] = [uint8(1 << ((bits - 1) % 8))]
        n.extend([uint8(0)] * ((bits - 1) // 8))
        n[-1] = n[-1] | 1
        assert __bignum_bit_length(n) == bits
        assert __sig_rsa_key(n, [3]).is_some() == good, str(bits)
        n[-1] = n[-1] & 0xfe
        assert __sig_rsa_key(n, [3]).is_none(), str(bits)
    n = [uint8(0xff)] * 256
    for e, good in [
        ("", false),
        ("00", false),
        ("01", false),
        ("02", false),
        ("03", true),
        ("04", false),
        ("000003", true),
        ("010001", true),
        ("010000", false),
        ("ffffffff", true),
        ("00000000ffffffff", true),
        ("fffffffe", false),
        ("0100000001", false),
    ]:
        assert __sig_rsa_key(n, raw(e)).is_some() == good, e
    assert __sig_rsa_key([], [3]).is_none() and __sig_rsa_key([0], [3]).is_none()

def test_zeros_ahead():
    """A modulus with a zero ahead, as in DER, is the same key."""
    c = cases("signatures_own.txt")
    for shown in c:
        if shown.kind != __SIG_RSA_KEY or shown.verdict != "v":
            continue
        var n: list[uint8] = [0, 0]
        n.extend(shown.key.clone())
        key = __sig_rsa_key(n, shown.exponent).unwrap()
        assert __sig_verify(key, shown.way, shown.hash, shown.message, shown.signature), shown.name

def test_ed25519_keys():
    """Keys of another length, and those of a small order with either sign."""
    for length in [0, 31, 33, 64]:
        assert __sig_ed25519_key([uint8(9)] * length).is_none(), str(length)
    assert __sig_ed25519_key([uint8(9)] * 32).unwrap().kind == __SIG_ED25519_KEY
    for small in [
        "0100000000000000000000000000000000000000000000000000000000000000",
        "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
        "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
    ]:
        var key = raw(small)
        assert __sig_ed25519_key(key).is_none(), small
        key[31] = key[31] | 0x80
        assert __sig_ed25519_key(key).is_none(), small

def test_sha384():
    """SHA-384 of 0 to 300 bytes as shasum gives it, and NIST's messages."""
    var n = 0
    for line in read_file(f"{TESTDATA}/signatures_sha384.txt").unwrap().trim().split("\n"):
        if line.starts_with("#"):
            continue
        message = [uint8((7 * i + n) % 256) for i in range(n)]
        assert hexlify(__sig_digest(__SIG_SHA384, message)) == line, f"{n} bytes"
        n += 1
    assert n == 301, str(n)
    var count = 0
    for line in read_file(f"{TESTDATA}/signatures_sha384_nist.txt").unwrap().trim().split("\n"):
        if line.starts_with("#"):
            continue
        parts = line.split(" ")
        message = raw("" if parts[0] == "-" else parts[0])
        assert hexlify(__sig_digest(__SIG_SHA384, message)) == parts[1], f"{len(message)} bytes"
        count += 1
    assert count == 130, str(count)

def test_sha384_long():
    """FIPS 180-4's longest example: a million times the letter a."""
    wanted = "9d0e1809716474cb086e834e310a4a1ced149e9c00f248527972cec5704c2a5b07b8b3dc38ecc4ebae97ddd87f3d8985"
    assert hexlify(__sig_digest(__SIG_SHA384, [uint8(97)] * 1_000_000)) == wanted

def test_digest():
    """The two other hashes, and a hash that is none."""
    assert __sig_digest(__SIG_SHA256, [1, 2]) == sha256([1, 2])
    assert __sig_digest(__SIG_SHA512, [1, 2]) == sha512([1, 2])
    assert __sig_digest(3, [1, 2]) == [] and __sig_digest(-1, []) == []
