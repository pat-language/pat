# names: __SIG_SHA256 __SIG_SHA384 __SIG_SHA512 __SIG_PKCS1 __SIG_PSS __SIG_ECDSA __SIG_ED25519 __SIG_P256_KEY __SIG_P384_KEY __SigPublicKey __sig_rsa_key __sig_p256_key __sig_p384_key __sig_ed25519_key __sig_verify
# calls: tls13_numbers crypto builtins fmt
"""Signatures verified: RSA, ECDSA on P-256 and P-384, Ed25519.

Keys, messages and signatures are public, and come from strangers: each length and each
value is checked before it is used, and what is wrong gives false or None, never an error.

RSA is RFC 8017's, in its two ways, PKCS#1 v1.5 and PSS; ECDSA is FIPS 186-5's, on the
curves of SP 800-186; Ed25519 (RFC 8032) is std.crypto's.

Experimental, and for `--target aarch64-edios` alone: see runtime/std/tls13.pat.
"""

# the hashes
__SIG_SHA256 = 0
__SIG_SHA384 = 1
__SIG_SHA512 = 2

# the ways to sign
__SIG_PKCS1 = 0
__SIG_PSS = 1
__SIG_ECDSA = 2
__SIG_ED25519 = 3

# the kinds of keys
__SIG_RSA_KEY = 0
__SIG_P256_KEY = 1
__SIG_P384_KEY = 2
__SIG_ED25519_KEY = 3

# the fewest bits of an RSA modulus (tls13_numbers.pat has the most), and the most of an exponent
__SIG_LEAST_RSA_BITS = 2048
__SIG_MOST_EXPONENT_BITS = 32

# what PKCS#1 v1.5 signs before a hash: its name and its length, in DER (RFC 8017, 9.2, note 1),
# for __SIG_SHA256, __SIG_SHA384 and __SIG_SHA512
__SIG_PKCS1_PREFIXES = [
    "3031300d060960864801650304020105000420",
    "3041300d060960864801650304020205000430",
    "3051300d060960864801650304020305000440",
]

# what SHA-384 starts from, and the constants of its rounds, which are SHA-512's (FIPS 180-4)
__SIG_SHA384_START: list[uint64] = [
    0xcbbb9d5dc1059ed8,
    0x629a292a367cd507,
    0x9159015a3070dd17,
    0x152fecd8f70e5939,
    0x67332667ffc00b31,
    0x8eb44a8768581511,
    0xdb0c2e0d64f98fa7,
    0x47b5481dbefa4fa4,
]
__SIG_SHA512_ROUNDS: list[uint64] = [
    0x428a2f98d728ae22,
    0x7137449123ef65cd,
    0xb5c0fbcfec4d3b2f,
    0xe9b5dba58189dbbc,
    0x3956c25bf348b538,
    0x59f111f1b605d019,
    0x923f82a4af194f9b,
    0xab1c5ed5da6d8118,
    0xd807aa98a3030242,
    0x12835b0145706fbe,
    0x243185be4ee4b28c,
    0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f,
    0x80deb1fe3b1696b1,
    0x9bdc06a725c71235,
    0xc19bf174cf692694,
    0xe49b69c19ef14ad2,
    0xefbe4786384f25e3,
    0x0fc19dc68b8cd5b5,
    0x240ca1cc77ac9c65,
    0x2de92c6f592b0275,
    0x4a7484aa6ea6e483,
    0x5cb0a9dcbd41fbd4,
    0x76f988da831153b5,
    0x983e5152ee66dfab,
    0xa831c66d2db43210,
    0xb00327c898fb213f,
    0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2,
    0xd5a79147930aa725,
    0x06ca6351e003826f,
    0x142929670a0e6e70,
    0x27b70a8546d22ffc,
    0x2e1b21385c26c926,
    0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df,
    0x650a73548baf63de,
    0x766a0abb3c77b2a8,
    0x81c2c92e47edaee6,
    0x92722c851482353b,
    0xa2bfe8a14cf10364,
    0xa81a664bbc423001,
    0xc24b8b70d0f89791,
    0xc76c51a30654be30,
    0xd192e819d6ef5218,
    0xd69906245565a910,
    0xf40e35855771202a,
    0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8,
    0x1e376c085141ab53,
    0x2748774cdf8eeb99,
    0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63,
    0x4ed8aa4ae3418acb,
    0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc,
    0x78a5636f43172f60,
    0x84c87814a1f0ab72,
    0x8cc702081a6439ec,
    0x90befffa23631e28,
    0xa4506cebde82bde9,
    0xbef9a3f7b2c67915,
    0xc67178f2e372532b,
    0xca273eceea26619c,
    0xd186b8c721c0c207,
    0xeada7dd6cde0eb1e,
    0xf57d4f7fee6ed178,
    0x06f067aa72176fba,
    0x0a637dc5a2c898a6,
    0x113f9804bef90dae,
    0x1b710b35131c471b,
    0x28db77f523047d84,
    0x32caab7b40c72493,
    0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6,
    0x597f299cfc657e2a,
    0x5fcb6fab3ad6faec,
    0x6c44198c4a475817,
]

# the Y of Ed25519's points of order 1, 2, 4 and 8, as they are in a key
__SIG_SMALL_ORDERS = [
    "0100000000000000000000000000000000000000000000000000000000000000",
    "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
    "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
]

@clone
class __SigPublicKey:
    """A public key that was found sound; only the functions below make one.

    kind: __SIG_RSA_KEY, __SIG_P256_KEY, __SIG_P384_KEY or __SIG_ED25519_KEY.
    bytes: RSA's modulus without zeros ahead, or the point, or Ed25519's 32 bytes.
    exponent: RSA's, without zeros ahead.
    """
    kind: int
    private bytes: list[uint8] = []
    private exponent: list[uint8] = []

class __SigCurve:
    """A curve y^2 = x^3 - 3x + b modulo p; each number has its highest byte first.

    size: the bytes of a number.
    p: the modulus of the coordinates.
    b: the curve's constant.
    x: the base point's X.
    y: its Y.
    n: the base point's order.
    """
    size: int
    p: list[uint8]
    b: list[uint8]
    x: list[uint8]
    y: list[uint8]
    n: list[uint8]

# ---------------------------------------------------------------- hashes

def __sig_digest(hash: int, message: list[uint8]) -> list[uint8]:
    """The hash of a message.

    hash: __SIG_SHA256, __SIG_SHA384 or __SIG_SHA512.
    message: its bytes.
    returns: 32, 48 or 64 bytes; none for another hash.
    """
    if hash == __SIG_SHA256:
        return sha256(message)
    if hash == __SIG_SHA384:
        return __sig_sha384(message)
    if hash == __SIG_SHA512:
        return sha512(message)
    return []

def __sig_sha384(message: list[uint8]) -> list[uint8]:
    """SHA-384 (FIPS 180-4, 6.5): SHA-512 with another start, and shorter.

    message: the bytes.
    returns: the 48 bytes of the digest.
    """
    var state = __SIG_SHA384_START.clone()
    whole = len(message) // 128
    for i in range(whole):
        __sig_sha512_block(state, message, 128 * i)
    # the end: what is left, 0x80, zeros, and the message's bits as a number of 16 bytes
    var last = message[128 * whole:]
    last.append(0x80)
    while len(last) % 128 != 112:
        last.append(0)
    last.extend([0] * 8)
    for shift in range(56, -1, -8):
        last.append(uint8((8 * len(message) >> shift) & 255))
    for i in range(len(last) // 128):
        __sig_sha512_block(state, last, 128 * i)
    var out: list[uint8] = []
    for word in state[:6]:
        for shift in range(56, -1, -8):
            out.append(uint8((word >> uint64(shift)) & 255))
    return out

def __sig_sha512_block(state: var list[uint64], bytes: list[uint8], at: int):
    """One block of SHA-384 and SHA-512 (FIPS 180-4, 6.4.2).

    state: the 8 words, changed.
    bytes: what holds the block.
    at: where its 128 bytes start.
    """
    var w: list[uint64] = []
    for i in range(16):
        var word: uint64 = 0
        for j in range(8):
            word = (word << 8) | uint64(bytes[at + 8 * i + j])
        w.append(word)
    for i in range(16, 80):
        x = w[i - 15]
        y = w[i - 2]
        s0 = x.rotate_right(1) ^ x.rotate_right(8) ^ (x >> 7)
        s1 = y.rotate_right(19) ^ y.rotate_right(61) ^ (y >> 6)
        w.append(w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1))
    var a = state[0]
    var b = state[1]
    var c = state[2]
    var d = state[3]
    var e = state[4]
    var f = state[5]
    var g = state[6]
    var h = state[7]
    for i in range(80):
        s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41)
        choice = (e & f) ^ (~e & g)
        t1 = h.wrapping_add(s1).wrapping_add(choice).wrapping_add(__SIG_SHA512_ROUNDS[i]).wrapping_add(
            w[i],
        )
        s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39)
        majority = (a & b) ^ (a & c) ^ (b & c)
        h = g
        g = f
        f = e
        e = d.wrapping_add(t1)
        d = c
        c = b
        b = a
        a = t1.wrapping_add(s0).wrapping_add(majority)
    for i, word in enumerate([a, b, c, d, e, f, g, h]):
        state[i] = state[i].wrapping_add(word)

# ---------------------------------------------------------------- keys

@constructor(__SigPublicKey)
def __sig_make_key(kind: int, bytes: list[uint8], exponent: list[uint8]) -> __SigPublicKey:
    """A key whose parts were checked.

    kind: its kind.
    bytes: its bytes.
    exponent: RSA's exponent.
    returns: the key.
    """
    var key = __SigPublicKey(kind)
    key.bytes = bytes.clone()
    key.exponent = exponent.clone()
    return key

def __sig_rsa_key(n: list[uint8], e: list[uint8]) -> Option[__SigPublicKey]:
    """An RSA key.

    n: the modulus, its highest byte first; zeros ahead of it are allowed.
    e: the exponent, the same.
    returns: the key; None unless n is odd, of 2048 to 8192 bits, and e odd, 3 to 2^32 - 1.
    """
    return __sig_rsa_key_from(n, e, __SIG_LEAST_RSA_BITS)

def __sig_rsa_key_from(n: list[uint8], e: list[uint8], least: int) -> Option[__SigPublicKey]:
    """An RSA key, with another limit: for the tests, as RFC 8448's key has 1024 bits.

    n: the modulus.
    e: the exponent.
    least: the fewest bits of n.
    returns: the key, or None.
    """
    bits = __bignum_bit_length(n)
    if bits < least or bits > __BIGNUM_MOST_BITS or n[-1] & 1 == 0:
        return None
    exponent_bits = __bignum_bit_length(e)
    if exponent_bits < 2 or exponent_bits > __SIG_MOST_EXPONENT_BITS or e[-1] & 1 == 0:
        return None
    return Some(
        __sig_make_key(__SIG_RSA_KEY, n[__bignum_leading_zeros(n):], e[__bignum_leading_zeros(e):]),
    )

def __sig_p256_key(point: list[uint8]) -> Option[__SigPublicKey]:
    """An ECDSA key on P-256.

    point: 65 bytes, 0x04 then X and Y.
    returns: the key; None when it is not a point of the curve.
    """
    return __sig_curve_key(__SIG_P256_KEY, point)

def __sig_p384_key(point: list[uint8]) -> Option[__SigPublicKey]:
    """An ECDSA key on P-384.

    point: 97 bytes, 0x04 then X and Y.
    returns: the key; None when it is not a point of the curve.
    """
    return __sig_curve_key(__SIG_P384_KEY, point)

def __sig_curve_key(kind: int, point: list[uint8]) -> Option[__SigPublicKey]:
    """An ECDSA key. The order of both curves is prime: each of their points is sound.

    kind: __SIG_P256_KEY or __SIG_P384_KEY.
    point: 0x04 then X and Y.
    returns: the key; None when it is not a point of the curve.
    """
    curve = __sig_curve_of(kind)
    match __bignum_new_field(curve.p, __SIG_PLACES):
        case Some(field):
            var coordinates = move field
            if not __sig_load_point(coordinates, curve, point):
                return None
        case None:
            return None
    return Some(__sig_make_key(kind, point, []))

def __sig_ed25519_key(key: list[uint8]) -> Option[__SigPublicKey]:
    """An Ed25519 key.

    key: its 32 bytes.
    returns: the key; None for another length, and for a point of a small order, whose
        signatures anyone can make. A key that is no point at all verifies nothing.
    """
    if len(key) != 32:
        return None
    # the highest bit is the sign of X, and both signs are of the same order
    var y = key.clone()
    y[31] = y[31] & 0x7f
    for small in __SIG_SMALL_ORDERS:
        if y == __sig_from_hex(small):
            return None
    return Some(__sig_make_key(__SIG_ED25519_KEY, key, []))

def __sig_from_hex(text: str) -> list[uint8]:
    """The bytes of a constant of this module.

    text: two digits a byte.
    returns: the bytes.
    """
    return try unhexlify(text) except []

# ---------------------------------------------------------------- signatures

def __sig_verify(
    key: __SigPublicKey,
    way: int,
    hash: int,
    message: list[uint8],
    signature: list[uint8],
) -> bool:
    """Is it the key's signature of the message?

    key: the signer's.
    way: __SIG_PKCS1, __SIG_PSS, __SIG_ECDSA or __SIG_ED25519.
    hash: __SIG_SHA256, __SIG_SHA384 or __SIG_SHA512; __SIG_ED25519 has its own and
        does not read it.
    message: what was signed, whole.
    signature: the signature; ECDSA's is in DER.
    returns: false too for a way that is not of the key's kind.
    """
    if way == __SIG_ED25519:
        return key.kind == __SIG_ED25519_KEY and ed25519_verify(key.bytes, message, signature)
    summary = __sig_digest(hash, message)
    if len(summary) == 0:
        return false
    if way == __SIG_ECDSA and (key.kind == __SIG_P256_KEY or key.kind == __SIG_P384_KEY):
        return __sig_ecdsa_verify(key, summary, signature)
    if way == __SIG_PKCS1 and key.kind == __SIG_RSA_KEY:
        return __sig_pkcs1_verify(key, hash, summary, signature)
    if way == __SIG_PSS and key.kind == __SIG_RSA_KEY:
        return __sig_pss_verify(key, hash, summary, signature)
    return false

def __sig_rsa_open(key: __SigPublicKey, signature: list[uint8]) -> Option[list[uint8]]:
    """What was signed, as RSA gives it back (RFC 8017, 5.2.2).

    key: an RSA key.
    signature: the signature.
    returns: as many bytes as the modulus has; None when the signature has not as many, or
        is not below the modulus.
    """
    if len(signature) != len(key.bytes):
        return None
    match __bignum_new_field(key.bytes, 2):
        case Some(made):
            var field = move made
            base = __BIGNUM_FIRST
            result = __BIGNUM_FIRST + 1
            if not field.load(base, signature):
                return None
            field.enter(base)
            field.power(result, base, key.exponent)
            field.leave(result)
            return Some(field.store(result))
        case None:
            return None

def __sig_pkcs1_verify(
    key: __SigPublicKey,
    hash: int,
    summary: list[uint8],
    signature: list[uint8],
) -> bool:
    """RSASSA-PKCS1-v1_5 (RFC 8017, 8.2.2): what should have been signed is made, and compared
    whole. To read what was signed instead is how forged signatures pass (Bleichenbacher, 2006).

    key: an RSA key.
    hash: the message's hash function.
    summary: the message's hash.
    signature: the signature.
    returns: whether it verifies.
    """
    prefix = __sig_from_hex(__SIG_PKCS1_PREFIXES[hash])
    padding = len(key.bytes) - 3 - len(prefix) - len(summary)
    if padding < 8:
        return false
    var expected: list[uint8] = [0, 1]
    for _ in range(padding):
        expected.append(0xff)
    expected.append(0)
    expected.extend(prefix.clone())
    expected.extend(summary.clone())
    return match __sig_rsa_open(key, signature):
        case Some(signed): signed == expected
        case None: false

def __sig_pss_verify(
    key: __SigPublicKey,
    hash: int,
    summary: list[uint8],
    signature: list[uint8],
) -> bool:
    """RSASSA-PSS (RFC 8017, 8.1.2 and 9.1.2), its mask made with the message's hash, and its
    salt as long as that hash, as TLS 1.3 has them (RFC 8446, 4.2.3).

    key: an RSA key.
    hash: the message's hash function.
    summary: the message's hash.
    signature: the signature.
    returns: whether it verifies.
    """
    var block: list[uint8] = []
    match __sig_rsa_open(key, signature):
        case Some(signed):
            block = move signed
        case None:
            return false
    # the block has one bit less than the modulus: a byte less when that bit is alone in it
    bits = __bignum_bit_length(key.bytes) - 1
    if bits % 8 == 0:
        if block[0] != 0:
            return false
        block = block[1:]
    length = len(summary)
    masked = len(block) - length - 1
    salt_at = masked - length
    if salt_at < 1 or block[-1] != 0xbc:
        return false
    # the bits over the block's are 0 before the mask, and left out after it
    spare = uint8((0xff << (bits % 8)) & 255 if bits % 8 != 0 else 0)
    if block[0] & spare != 0:
        return false
    check = block[masked:masked + length]
    mask = __sig_pss_mask(hash, check, masked)
    var data: list[uint8] = []
    for i in range(masked):
        data.append(block[i] ^ mask[i])
    data[0] = data[0] & ~spare
    for i in range(salt_at - 1):
        if data[i] != 0:
            return false
    if data[salt_at - 1] != 1:
        return false
    var signed: list[uint8] = [0] * 8
    signed.extend(summary.clone())
    signed.extend(data[salt_at:])
    return __sig_digest(hash, signed) == check

def __sig_pss_mask(hash: int, seed: list[uint8], length: int) -> list[uint8]:
    """MGF1 (RFC 8017, B.2.1): the hashes of the seed and a count.

    hash: the hash function.
    seed: what it is made from.
    length: how many bytes.
    returns: the mask, or some bytes more.
    """
    var mask: list[uint8] = []
    var count = 0
    while len(mask) < length:
        var block = seed.clone()
        # a mask for 8192 bits takes 32 hashes at most: the count is in its lowest byte
        block.extend([0, 0, 0, uint8(count)])
        mask.extend(__sig_digest(hash, block))
        count += 1
    return mask

# ---------------------------------------------------------------- ECDSA

# The places of a field of coordinates: the curve's b, what the formulas calculate in, the
# sum, and the multiples 0 to 15 of the base point and of the key. A point takes three: X, Y
# and Z, for the point X / Z^2, Y / Z^3 of the curve; Z = 0 is the point at infinity. All of
# them have Montgomery's R.
__SIG_B = __BIGNUM_FIRST
__SIG_ROOM = __SIG_B + 1
__SIG_SUM = __SIG_ROOM + 10
__SIG_BASES = __SIG_SUM + 3
__SIG_KEYS = __SIG_BASES + 48
__SIG_PLACES = __SIG_KEYS + 48 - __BIGNUM_FIRST

def __sig_curve_of(kind: int) -> __SigCurve:
    """A curve of SP 800-186 (3.2.1).

    kind: __SIG_P256_KEY or __SIG_P384_KEY.
    returns: the curve.
    """
    if kind == __SIG_P256_KEY:
        return __SigCurve(
            32,
            __sig_from_hex("ffffffff00000001000000000000000000000000ffffffffffffffffffffffff"),
            __sig_from_hex("5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b"),
            __sig_from_hex("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296"),
            __sig_from_hex("4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5"),
            __sig_from_hex("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551"),
        )
    return __SigCurve(
        48,
        __sig_from_hex(
            "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff",
        ),
        __sig_from_hex(
            "b3312fa7e23ee7e4988e056be3f82d19181d9c6efe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aef",
        ),
        __sig_from_hex(
            "aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7",
        ),
        __sig_from_hex(
            "3617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f",
        ),
        __sig_from_hex(
            "ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973",
        ),
    )

def __sig_load_point(field: var __BignumField, curve: __SigCurve, point: list[uint8]) -> bool:
    """Read a key's point: it becomes the multiple 1 of __SIG_KEYS, and the curve's b is read too.

    field: the field of the curve's coordinates, with __SIG_PLACES.
    curve: the curve.
    point: 0x04 then X and Y.
    returns: false for another length or start, a coordinate that is not below the modulus, or
        a point that is not on the curve.
    """
    size = curve.size
    if len(point) != 1 + 2 * size or point[0] != 4:
        return false
    x = __SIG_KEYS + 3
    y = x + 1
    if not field.load(x, point[1:1 + size]) or not field.load(y, point[1 + size:]):
        return false
    field.load(__SIG_B, curve.b)
    for place in [x, y, __SIG_B]:
        field.enter(place)
    field.copy(y + 1, __BIGNUM_ONE)
    # y^2 = x^3 - 3x + b
    left = __SIG_ROOM
    right = __SIG_ROOM + 1
    field.multiply(left, y, y)
    field.multiply(right, x, x)
    field.multiply(right, right, x)
    for _ in range(3):
        field.subtract(right, right, x)
    field.add(right, right, __SIG_B)
    return field.compare(left, right) == 0

def __sig_double(field: var __BignumField, to: int, p: int):
    """Twice a point ("dbl-2001-b" of the Explicit-Formulas Database, for curves with -3x).

    field: the field.
    to: where the result goes; it may be the point.
    p: the point. Infinity gives infinity.
    """
    delta = __SIG_ROOM
    gamma = __SIG_ROOM + 1
    beta = __SIG_ROOM + 2
    alpha = __SIG_ROOM + 3
    t = __SIG_ROOM + 4
    field.multiply(delta, p + 2, p + 2)
    field.multiply(gamma, p + 1, p + 1)
    field.multiply(beta, p, gamma)
    # alpha = 3 (X - delta) (X + delta)
    field.subtract(alpha, p, delta)
    field.add(t, p, delta)
    field.multiply(alpha, alpha, t)
    field.add(t, alpha, alpha)
    field.add(alpha, alpha, t)
    # Z = (Y + Z)^2 - gamma - delta
    field.add(t, p + 1, p + 2)
    field.multiply(t, t, t)
    field.subtract(t, t, gamma)
    field.subtract(to + 2, t, delta)
    # X = alpha^2 - 8 beta
    field.add(beta, beta, beta)
    field.add(beta, beta, beta)
    field.multiply(to, alpha, alpha)
    field.subtract(to, to, beta)
    field.subtract(to, to, beta)
    # Y = alpha (4 beta - X) - 8 gamma^2
    field.subtract(t, beta, to)
    field.multiply(t, alpha, t)
    field.multiply(gamma, gamma, gamma)
    for _ in range(3):
        field.add(gamma, gamma, gamma)
    field.subtract(to + 1, t, gamma)

def __sig_add(field: var __BignumField, to: int, p: int, q: int):
    """The sum of two points ("add-1998-cmo-2" of the Explicit-Formulas Database). Its formulas
    fail for infinity and for two points with the same X: these are told apart.

    field: the field.
    to: where the sum goes; it may be one of the points.
    p: the first point.
    q: the second.
    """
    if field.is_zero(p + 2):
        __sig_copy_point(field, to, q)
        return
    if field.is_zero(q + 2):
        __sig_copy_point(field, to, p)
        return
    u1 = __SIG_ROOM
    u2 = __SIG_ROOM + 1
    s1 = __SIG_ROOM + 2
    s2 = __SIG_ROOM + 3
    t = __SIG_ROOM + 4
    # the X and the Y of each over the same Z
    field.multiply(t, q + 2, q + 2)
    field.multiply(u1, p, t)
    field.multiply(t, t, q + 2)
    field.multiply(s1, p + 1, t)
    field.multiply(t, p + 2, p + 2)
    field.multiply(u2, q, t)
    field.multiply(t, t, p + 2)
    field.multiply(s2, q + 1, t)
    if field.compare(u1, u2) == 0:
        if field.compare(s1, s2) == 0:
            __sig_double(field, to, p)
        else:
            # a point and its opposite
            field.clear(to + 2)
        return
    h = __SIG_ROOM + 1
    r = __SIG_ROOM + 3
    hh = __SIG_ROOM + 5
    hhh = __SIG_ROOM + 6
    v = __SIG_ROOM + 7
    field.subtract(h, u2, u1)
    field.subtract(r, s2, s1)
    field.multiply(hh, h, h)
    field.multiply(hhh, h, hh)
    field.multiply(v, u1, hh)
    # Z = Z1 Z2 h
    field.multiply(t, p + 2, q + 2)
    field.multiply(to + 2, t, h)
    # X = r^2 - h^3 - 2 v
    field.multiply(t, r, r)
    field.subtract(t, t, hhh)
    field.subtract(t, t, v)
    field.subtract(to, t, v)
    # Y = r (v - X) - s1 h^3
    field.subtract(v, v, to)
    field.multiply(t, r, v)
    field.multiply(s1, s1, hhh)
    field.subtract(to + 1, t, s1)

def __sig_copy_point(field: var __BignumField, to: int, p: int):
    """Copy a point.

    field: the field.
    to: where the copy goes.
    p: the point.
    """
    for i in range(3):
        field.copy(to + i, p + i)

def __sig_fill_multiples(field: var __BignumField, table: int):
    """The multiples 0 to 15 of a point.

    field: the field.
    table: where they go, three places each; the multiple 1 is there.
    """
    field.clear(table + 2)
    for i in range(2, 16):
        __sig_add(field, table + 3 * i, table + 3 * (i - 1), table + 3)

def __sig_ecdsa_verify(key: __SigPublicKey, summary: list[uint8], signature: list[uint8]) -> bool:
    """ECDSA (FIPS 186-5, 6.4.2).

    key: a key of a curve.
    summary: the message's hash.
    signature: r and s in DER.
    returns: whether it verifies.
    """
    curve = __sig_curve_of(key.kind)
    var r: list[uint8] = []
    var s: list[uint8] = []
    if not __sig_read_pair(signature, curve.size, r, s):
        return false
    var made_order = __bignum_new_field(curve.n, 5)
    var made_field = __bignum_new_field(curve.p, __SIG_PLACES)
    if made_order.is_none() or made_field.is_none():
        return false
    var order = made_order.unwrap()
    var field = made_field.unwrap()
    wanted = __BIGNUM_FIRST
    other = __BIGNUM_FIRST + 1
    inverse = __BIGNUM_FIRST + 2
    u = __BIGNUM_FIRST + 3
    v = __BIGNUM_FIRST + 4
    if not order.load(wanted, r) or not order.load(other, s):
        return false
    if order.is_zero(wanted) or order.is_zero(other):
        return false
    # the hash as a number: its first bits, as many as the order has
    if not order.load_near(u, summary[:min(len(summary), curve.size)]):
        return false
    # u = hash / s, v = r / s: the R of the inverse goes in these two products
    order.enter(other)
    order.power(inverse, other, __sig_less_two(curve.n))
    order.multiply(u, u, inverse)
    order.multiply(v, wanted, inverse)
    if not __sig_load_point(field, curve, key.bytes):
        return false
    field.load(__SIG_BASES + 3, curve.x)
    field.load(__SIG_BASES + 4, curve.y)
    field.enter(__SIG_BASES + 3)
    field.enter(__SIG_BASES + 4)
    field.copy(__SIG_BASES + 5, __BIGNUM_ONE)
    __sig_fill_multiples(field, __SIG_BASES)
    __sig_fill_multiples(field, __SIG_KEYS)
    # u times the base point and v times the key, four bits of each at a time
    bases = order.store(u)
    keys = order.store(v)
    field.clear(__SIG_SUM + 2)
    for i in range(curve.size):
        for shift in [4, 0]:
            for _ in range(4):
                __sig_double(field, __SIG_SUM, __SIG_SUM)
            __sig_add(field, __SIG_SUM, __SIG_SUM, __SIG_BASES + 3 * (int(bases[i]) >> shift & 15))
            __sig_add(field, __SIG_SUM, __SIG_SUM, __SIG_KEYS + 3 * (int(keys[i]) >> shift & 15))
    if field.is_zero(__SIG_SUM + 2):
        return false
    # the sum's x is X / Z^2, and r is that modulo the order
    t = __SIG_ROOM
    field.power(t, __SIG_SUM + 2, __sig_less_two(curve.p))
    field.multiply(t, t, t)
    field.multiply(t, t, __SIG_SUM)
    field.leave(t)
    return order.load_near(u, field.store(t)) and order.compare(u, wanted) == 0

def __sig_less_two(prime: list[uint8]) -> list[uint8]:
    """A prime less two: the exponent that gives an inverse (Fermat).

    prime: its bytes, the last one 2 at least.
    returns: the bytes of the number.
    """
    var exponent = prime.clone()
    exponent[-1] -= 2
    return exponent

def __sig_read_pair(
    signature: list[uint8],
    size: int,
    r: var list[uint8],
    s: var list[uint8],
) -> bool:
    """Read ECDSA's two numbers, in DER: a SEQUENCE of two INTEGERs, and nothing more.

    signature: the bytes.
    size: the most bytes of a number, 63 or fewer: the SEQUENCE's length is one byte.
    r: gets the first number, its highest byte first.
    s: gets the second.
    returns: false when it is not written so, in the only way that DER has.
    """
    if len(signature) < 2 or signature[0] != 0x30:
        return false
    if signature[1] >= 0x80 or int(signature[1]) != len(signature) - 2:
        return false
    middle = __sig_read_integer(signature, 2, size, r)
    return middle > 0 and __sig_read_integer(signature, middle, size, s) == len(signature)

def __sig_read_integer(bytes: list[uint8], at: int, size: int, number: var list[uint8]) -> int:
    """Read an INTEGER that is not negative.

    bytes: what holds it.
    at: where it starts.
    size: the most bytes of the number.
    number: gets its bytes, the highest first.
    returns: where it ends; -1 when it is not there, too long, negative, or has a zero too many.
    """
    if at + 3 > len(bytes) or bytes[at] != 0x02:
        return -1
    length = int(bytes[at + 1])
    first = at + 2
    if length < 1 or length > size + 1 or first + length > len(bytes):
        return -1
    if bytes[first] >= 0x80:
        return -1
    if length > 1 and bytes[first] == 0 and bytes[first + 1] < 0x80:
        return -1
    number.extend(bytes[first:first + length])
    return first + length
