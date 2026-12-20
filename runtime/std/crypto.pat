# names: sha256 sha256_hex sha512 sha512_hex hmac_sha256 blake2b argon2 argon2id_hash argon2_verify b64encode b64decode urlsafe_b64encode urlsafe_b64decode b64encode_nopad b64decode_nopad urlsafe_b64encode_nopad urlsafe_b64decode_nopad hexlify unhexlify random_bytes compare_digest encode_utf8 decode_utf8 decode_utf8_lossy ed25519_public_key ed25519_keypair ed25519_keypair_from_seed ed25519_sign ed25519_verify p256_verify p256_verify_der p256_public_key_from_xy
# calls: fmt
"""std.crypto: hashes, MACs, Ed25519 signatures, ECDSA P-256
verification, password hashing, base64, OS randomness.

Bytes are `list[uint8]` (Python's `bytes`); text is `str`, its UTF-8
bytes through `encode_utf8` and back through `decode_utf8`. Each
function gives the bytes its reference gives: hashlib (`sha256`,
`sha512`, `blake2b`), hmac, base64 and binascii, argon2-cffi / pwdlib
(Argon2, RFC 9106 version 0x13), cryptography (Ed25519, RFC 8032;
ECDSA over P-256 with SHA-256). Pure pat: the hot loops (Argon2's
compression, the hashes' rounds, the curves' field arithmetic) run over
`ptr` memory inside `unsafe`, the same in the interpreter and every
compiled mode.
"""

extern "C":
    fn __c_getentropy(buf: ptr[uint8], n: int) -> int32

# ---------------------------------------------------------------- bytes

def encode_utf8(s: str) -> list[uint8]:
    """A string's UTF-8 bytes (Python's `s.encode()`).

    s: the text.
    returns: its bytes.
    """
    var out: list[uint8] = []
    for i in range(s.byte_len()):
        out.append(s.byte(i))
    return out

def __utf8_ok(b: list[uint8]) -> bool:
    """Are the bytes well-formed UTF-8 (no overlong form, no surrogate,
    nothing past U+10FFFF)?

    b: the bytes.
    returns: true when they are.
    """
    var n = len(b)
    var i = 0
    while i < n:
        var c = int(b[i])
        if c < 0x80:
            i += 1
            continue
        var k = 0
        var lo = 0x80
        var hi = 0xBF
        if c >= 0xC2 and c <= 0xDF:
            k = 1
        elif c >= 0xE0 and c <= 0xEF:
            k = 2
            if c == 0xE0:
                lo = 0xA0
            if c == 0xED:
                hi = 0x9F
        elif c >= 0xF0 and c <= 0xF4:
            k = 3
            if c == 0xF0:
                lo = 0x90
            if c == 0xF4:
                hi = 0x8F
        else:
            return false
        if i + k >= n:
            return false
        for j in range(1, k + 1):
            var d = int(b[i + j])
            if j == 1:
                if d < lo or d > hi:
                    return false
            elif d < 0x80 or d > 0xBF:
                return false
        i += k + 1
    return true

def __bytes_str(b: list[uint8]) -> str:
    """The string of well-formed UTF-8 bytes.

    b: the bytes (checked by the caller).
    returns: the string.
    """
    var n = len(b)
    unsafe:
        var p: ptr[uint8] = alloc(n + 1)
        for i in range(n):
            p[i] = b[i]
        var s = p.to_str(n)
        p.free()
        return s

def decode_utf8(b: list[uint8]) -> str throws ValueError:
    """The text of UTF-8 bytes (Python's `b.decode()`).

    b: the bytes.
    returns: the text.
    throws ValueError: bytes that are not UTF-8.
    """
    if not __utf8_ok(b):
        raise ValueError("'utf-8' codec can't decode the bytes: invalid UTF-8")
    return __bytes_str(b)

def decode_utf8_lossy(b: list[uint8]) -> str:
    """The text of bytes that should be UTF-8, each ill-formed sequence
    replaced by U+FFFD (Python's `b.decode(errors="replace")`: one
    U+FFFD for each maximal part of a well-formed sequence), as a file's
    lines are read.

    b: the bytes.
    returns: the text.
    """
    if __utf8_ok(b):
        return __bytes_str(b)
    var out: list[uint8] = []
    var n = len(b)
    var i = 0
    while i < n:
        var c = b[i]
        var k = 0
        var lo = 0x80
        var hi = 0xBF
        if int(c) < 0x80:
            out.append(c)
            i += 1
            continue
        if int(c) >= 0xC2 and int(c) <= 0xDF:
            k = 1
        elif int(c) >= 0xE0 and int(c) <= 0xEF:
            k = 2
            if int(c) == 0xE0:
                lo = 0xA0
            if int(c) == 0xED:
                hi = 0x9F
        elif int(c) >= 0xF0 and int(c) <= 0xF4:
            k = 3
            if int(c) == 0xF0:
                lo = 0x90
            if int(c) == 0xF4:
                hi = 0x8F
        # the bytes that continue the sequence, as far as it is well-formed
        var j = 1
        while j <= k and i + j < n:
            var d = int(b[i + j])
            if j == 1:
                if d < lo or d > hi:
                    break
            elif d < 0x80 or d > 0xBF:
                break
            j += 1
        if k > 0 and j == k + 1:
            for m in range(j):
                out.append(b[i + m])
        else:
            out.append(uint8(0xEF))
            out.append(uint8(0xBF))
            out.append(uint8(0xBD))
        i += j
    return __bytes_str(out)

def hexlify(data: list[uint8]) -> str:
    """The bytes as lowercase hexadecimal, two digits each (Python's
    `binascii.hexlify(data).decode()`, `data.hex()`).

    data: the bytes.
    returns: the text.
    """
    var digits = "0123456789abcdef"
    var out: list[uint8] = []
    for x in data:
        out.append(digits.byte(int(x >> 4)))
        out.append(digits.byte(int(x & 15)))
    return __bytes_str(out)

def __hex_digit(c: int) -> int:
    """A hexadecimal digit's value.

    c: the byte.
    returns: 0 to 15, -1 for any other byte.
    """
    if c >= 48 and c <= 57:
        return c - 48
    if c >= 97 and c <= 102:
        return c - 87
    if c >= 65 and c <= 70:
        return c - 55
    return -1

def unhexlify(s: str) -> list[uint8] throws ValueError:
    """The bytes of a hexadecimal text, either case (Python's
    `binascii.unhexlify`).

    s: the text, an even number of digits.
    returns: the bytes.
    throws ValueError: an odd length or a non-digit.
    """
    var n = s.byte_len()
    if n % 2 != 0:
        raise ValueError("Odd number of hexadecimal digits")
    var out: list[uint8] = []
    var i = 0
    while i < n:
        var a = __hex_digit(int(s.byte(i)))
        var b = __hex_digit(int(s.byte(i + 1)))
        if a < 0 or b < 0:
            raise ValueError("Non-hexadecimal digit found")
        out.append(uint8(a * 16 + b))
        i += 2
    return out

def compare_digest(a: list[uint8], b: list[uint8]) -> bool:
    """Are two byte strings equal, in a time that depends on their
    lengths only (Python's `hmac.compare_digest`)?

    a: the first.
    b: the second.
    returns: true when they hold the same bytes.
    """
    if len(a) != len(b):
        return false
    var acc: uint8 = 0
    for i in range(len(a)):
        acc = acc | (a[i] ^ b[i])
    return acc == 0

def random_bytes(n: int) -> list[uint8]:
    """`n` bytes from the operating system's random source (C's
    `getentropy`; Python's `os.urandom`, `secrets.token_bytes`).

    n: the count.
    returns: the bytes.
    """
    var out: list[uint8] = []
    unsafe:
        var p: ptr[uint8] = alloc(256)
        var left = n
        while left > 0:
            var k = left
            if k > 256:
                k = 256
            if __c_getentropy(p, k) != 0:
                p.free()
                panic("RuntimeError: getentropy failed")
            for i in range(k):
                out.append(p[i])
            left -= k
        p.free()
    return out

# ---------------------------------------------------------------- base64

def __b64_encode(data: list[uint8], c62: int, c63: int, pad: bool) -> str:
    """Base64 (RFC 4648) with the two last letters given.

    data: the bytes.
    c62: the letter of 62.
    c63: the letter of 63.
    pad: true to complete the last quantum with `=`.
    returns: the text.
    """
    var abc = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"
    var n = len(data)
    var out: list[uint8] = []
    var i = 0
    while i < n:
        var a = int(data[i])
        var b = 0
        var c = 0
        if i + 1 < n:
            b = int(data[i + 1])
        if i + 2 < n:
            c = int(data[i + 2])
        var w = (a << 16) | (b << 8) | c
        var k = n - i
        for j in range(4):
            var x = (w >> (18 - 6 * j)) & 63
            if j >= 2 and k <= j - 1:
                if pad:
                    out.append(61)
            elif x < 62:
                out.append(abc.byte(x))
            elif x == 62:
                out.append(uint8(c62))
            else:
                out.append(uint8(c63))
        i += 3
    return __bytes_str(out)

def __b64_value(c: int, url: bool) -> int:
    """A base64 letter's value.

    c: the byte.
    url: true for the URL-safe alphabet (`-` and `_` as 62 and 63, `+`
        and `/` as well).
    returns: 0 to 63, -1 for a byte outside the alphabet.
    """
    if c >= 65 and c <= 90:
        return c - 65
    if c >= 97 and c <= 122:
        return c - 71
    if c >= 48 and c <= 57:
        return c + 4
    if c == 43:
        return 62
    if c == 47:
        return 63
    if url and c == 45:
        return 62
    if url and c == 95:
        return 63
    return -1

def __b64_decode(s: str, url: bool, padded: bool, complete: bool) -> list[uint8] throws ValueError:
    """Base64 as Python 3.15's `binascii.a2b_base64` reads it (not
    strict): bytes outside the alphabet and `=` inside the data are
    skipped; the data ends on a whole quantum, or on 2 or 3 letters
    followed by the `=` that complete it.

    s: the text (ASCII).
    url: true for the URL-safe alphabet.
    padded: true to require the padding of a last partial quantum.
    complete: true to complete the text with `=` to a multiple of 4
        first (PyJWT's `base64url_decode`).
    returns: the bytes.
    throws ValueError: text beyond ASCII, 1 letter past a whole
        quantum, or a missing padding.
    """
    var n = s.byte_len()
    for i in range(n):
        if int(s.byte(i)) >= 128:
            raise ValueError("string argument should contain only ASCII characters")
    var extra = 0
    if complete and n % 4 != 0:
        extra = 4 - n % 4
    var out: list[uint8] = []
    var quad = 0
    var left = 0
    var pads = 0
    var data = 0
    for i in range(n + extra):
        var c = 61
        if i < n:
            c = int(s.byte(i))
        if c == 61:
            if quad >= 2:
                pads += 1
            continue
        var v = __b64_value(c, url)
        if v < 0:
            continue
        pads = 0
        data += 1
        if quad == 0:
            quad = 1
            left = v
        elif quad == 1:
            quad = 2
            out.append(uint8(((left << 2) | (v >> 4)) & 255))
            left = v & 15
        elif quad == 2:
            quad = 3
            out.append(uint8(((left << 4) | (v >> 2)) & 255))
            left = v & 3
        else:
            quad = 0
            out.append(uint8(((left << 6) | v) & 255))
            left = 0
    if quad == 1:
        raise ValueError(
            "Invalid base64-encoded string: number of data characters (" + str(data) + ") cannot be 1 more than a multiple of 4",
        )
    if padded and quad != 0 and quad + pads < 4:
        raise ValueError("Incorrect padding")
    return out

def b64encode(data: list[uint8]) -> str:
    """Standard base64 with `=` padding (Python's `base64.b64encode`,
    as text).

    data: the bytes.
    returns: the text.
    """
    return __b64_encode(data, 43, 47, true)

def b64decode(s: str) -> list[uint8] throws ValueError:
    """Standard base64 (Python's `base64.b64decode`): letters outside
    the alphabet skipped, the padding required.

    s: the text.
    returns: the bytes.
    throws ValueError: text beyond ASCII, 1 letter past a whole
        quantum, or a missing padding.
    """
    return __b64_decode(s, false, true, false)

def urlsafe_b64encode(data: list[uint8]) -> str:
    """URL-safe base64 (`-` and `_`) with `=` padding (Python's
    `base64.urlsafe_b64encode`).

    data: the bytes.
    returns: the text.
    """
    return __b64_encode(data, 45, 95, true)

def urlsafe_b64decode(s: str) -> list[uint8] throws ValueError:
    """URL-safe base64 (Python 3.15's `base64.urlsafe_b64decode`; `+`
    and `/` read as well), the padding optional.

    s: the text.
    returns: the bytes.
    throws ValueError: text beyond ASCII, or 1 letter past a whole
        quantum.
    """
    return __b64_decode(s, true, false, false)

def b64encode_nopad(data: list[uint8]) -> str:
    """Standard base64 without padding (the PHC string format's).

    data: the bytes.
    returns: the text.
    """
    return __b64_encode(data, 43, 47, false)

def b64decode_nopad(s: str) -> list[uint8] throws ValueError:
    """Standard base64 with or without its padding.

    s: the text.
    returns: the bytes.
    throws ValueError: text beyond ASCII, or 1 letter past a whole
        quantum.
    """
    return __b64_decode(s, false, true, true)

def urlsafe_b64encode_nopad(data: list[uint8]) -> str:
    """URL-safe base64 without padding (JWT's base64url, PyJWT's
    `base64url_encode`).

    data: the bytes.
    returns: the text.
    """
    return __b64_encode(data, 45, 95, false)

def urlsafe_b64decode_nopad(s: str) -> list[uint8] throws ValueError:
    """URL-safe base64 with or without its padding (PyJWT's
    `base64url_decode`).

    s: the text.
    returns: the bytes.
    throws ValueError: text beyond ASCII, or 1 letter past a whole
        quantum.
    """
    return __b64_decode(s, true, false, true)

# ---------------------------------------------------------------- SHA-256

def __rotr32(x: uint32, n: uint32) -> uint32:
    """A 32-bit word rotated right.

    x: the word.
    n: the count, 1 to 31.
    returns: the rotated word.
    """
    return (x >> n) | (x << (32 - n))

def __sha256_k() -> list[uint32]:
    """SHA-256's round constants (FIPS 180-4).

    returns: the 64 words.
    """
    return [
        0x428a2f98,
        0x71374491,
        0xb5c0fbcf,
        0xe9b5dba5,
        0x3956c25b,
        0x59f111f1,
        0x923f82a4,
        0xab1c5ed5,
        0xd807aa98,
        0x12835b01,
        0x243185be,
        0x550c7dc3,
        0x72be5d74,
        0x80deb1fe,
        0x9bdc06a7,
        0xc19bf174,
        0xe49b69c1,
        0xefbe4786,
        0x0fc19dc6,
        0x240ca1cc,
        0x2de92c6f,
        0x4a7484aa,
        0x5cb0a9dc,
        0x76f988da,
        0x983e5152,
        0xa831c66d,
        0xb00327c8,
        0xbf597fc7,
        0xc6e00bf3,
        0xd5a79147,
        0x06ca6351,
        0x14292967,
        0x27b70a85,
        0x2e1b2138,
        0x4d2c6dfc,
        0x53380d13,
        0x650a7354,
        0x766a0abb,
        0x81c2c92e,
        0x92722c85,
        0xa2bfe8a1,
        0xa81a664b,
        0xc24b8b70,
        0xc76c51a3,
        0xd192e819,
        0xd6990624,
        0xf40e3585,
        0x106aa070,
        0x19a4c116,
        0x1e376c08,
        0x2748774c,
        0x34b0bcb5,
        0x391c0cb3,
        0x4ed8aa4a,
        0x5b9cca4f,
        0x682e6ff3,
        0x748f82ee,
        0x78a5636f,
        0x84c87814,
        0x8cc70208,
        0x90befffa,
        0xa4506ceb,
        0xbef9a3f7,
        0xc67178f2,
    ]

def sha256(data: list[uint8]) -> list[uint8]:
    """SHA-256 (FIPS 180-4; Python's `hashlib.sha256(data).digest()`).

    data: the bytes.
    returns: the 32-byte digest.
    """
    var k = __sha256_k()
    var msg: list[uint8] = []
    for x in data:
        msg.append(x)
    msg.append(0x80)
    while len(msg) % 64 != 56:
        msg.append(0)
    var bits = len(data) * 8
    for j in range(8):
        msg.append(uint8((bits >> (56 - 8 * j)) & 255))
    var hv: list[uint32] = [
        0x6a09e667,
        0xbb67ae85,
        0x3c6ef372,
        0xa54ff53a,
        0x510e527f,
        0x9b05688c,
        0x1f83d9ab,
        0x5be0cd19,
    ]
    unsafe:
        var w: ptr[uint32] = alloc(64)
        var blk = 0
        while blk < len(msg):
            for t in range(16):
                var o = blk + 4 * t
                w[t] = (
                    (uint32(msg[o]) << 24)
                    | (uint32(msg[o + 1]) << 16)
                    | (uint32(msg[o + 2]) << 8)
                    | uint32(msg[o + 3])
                )
            for t in range(16, 64):
                var x = w[t - 15]
                var y = w[t - 2]
                var s0 = __rotr32(x, 7) ^ __rotr32(x, 18) ^ (x >> 3)
                var s1 = __rotr32(y, 17) ^ __rotr32(y, 19) ^ (y >> 10)
                w[t] = w[t - 16].wrapping_add(s0).wrapping_add(w[t - 7]).wrapping_add(s1)
            var a = hv[0]
            var b = hv[1]
            var c = hv[2]
            var d = hv[3]
            var e = hv[4]
            var f = hv[5]
            var g = hv[6]
            var h = hv[7]
            for t in range(64):
                var t1 = h.wrapping_add(__rotr32(e, 6) ^ __rotr32(e, 11) ^ __rotr32(e, 25)).wrapping_add((e & f) ^ (~e & g)).wrapping_add(k[t]).wrapping_add(
                    w[t],
                )
                var t2 = (__rotr32(a, 2) ^ __rotr32(a, 13) ^ __rotr32(a, 22)).wrapping_add(
                    (a & b) ^ (a & c) ^ (b & c),
                )
                h = g
                g = f
                f = e
                e = d.wrapping_add(t1)
                d = c
                c = b
                b = a
                a = t1.wrapping_add(t2)
            hv[0] = hv[0].wrapping_add(a)
            hv[1] = hv[1].wrapping_add(b)
            hv[2] = hv[2].wrapping_add(c)
            hv[3] = hv[3].wrapping_add(d)
            hv[4] = hv[4].wrapping_add(e)
            hv[5] = hv[5].wrapping_add(f)
            hv[6] = hv[6].wrapping_add(g)
            hv[7] = hv[7].wrapping_add(h)
            blk += 64
        w.free()
    var out: list[uint8] = []
    for x in hv:
        out.append(uint8(x >> 24))
        out.append(uint8((x >> 16) & 255))
        out.append(uint8((x >> 8) & 255))
        out.append(uint8(x & 255))
    return out

def sha256_hex(data: list[uint8]) -> str:
    """SHA-256 in hexadecimal (Python's `hashlib.sha256(data).hexdigest()`).

    data: the bytes.
    returns: the 64 lowercase digits.
    """
    return hexlify(sha256(data))

def hmac_sha256(key: list[uint8], msg: list[uint8]) -> list[uint8]:
    """HMAC-SHA256 (RFC 2104; Python's `hmac.new(key, msg, "sha256")
    .digest()`, JWT's HS256 signature).

    key: the key, any length (one past 64 bytes is hashed first).
    msg: the message.
    returns: the 32-byte MAC.
    """
    var k = key
    if len(k) > 64:
        k = sha256(key)
    var inner: list[uint8] = []
    var outer: list[uint8] = []
    for i in range(64):
        var x: uint8 = 0
        if i < len(k):
            x = k[i]
        inner.append(x ^ 0x36)
        outer.append(x ^ 0x5c)
    for x in msg:
        inner.append(x)
    for x in sha256(inner):
        outer.append(x)
    return sha256(outer)

# ---------------------------------------------------------------- BLAKE2b

def __rotr64(x: uint64, n: uint64) -> uint64:
    """A 64-bit word rotated right.

    x: the word.
    n: the count, 1 to 63.
    returns: the rotated word.
    """
    return (x >> n) | (x << (64 - n))

def __b2_iv() -> list[uint64]:
    """BLAKE2b's initialization vector (RFC 7693, SHA-512's).

    returns: the 8 words.
    """
    return [
        0x6a09e667f3bcc908,
        0xbb67ae8584caa73b,
        0x3c6ef372fe94f82b,
        0xa54ff53a5f1d36f1,
        0x510e527fade682d1,
        0x9b05688c2b3e6c1f,
        0x1f83d9abfb41bd6b,
        0x5be0cd19137e2179,
    ]

def __b2_sigma() -> list[int]:
    """BLAKE2b's message schedule (RFC 7693): 10 rows of 16 indices.

    returns: the 160 indices.
    """
    return [
        0,
        1,
        2,
        3,
        4,
        5,
        6,
        7,
        8,
        9,
        10,
        11,
        12,
        13,
        14,
        15,
        14,
        10,
        4,
        8,
        9,
        15,
        13,
        6,
        1,
        12,
        0,
        2,
        11,
        7,
        5,
        3,
        11,
        8,
        12,
        0,
        5,
        2,
        15,
        13,
        10,
        14,
        3,
        6,
        7,
        1,
        9,
        4,
        7,
        9,
        3,
        1,
        13,
        12,
        11,
        14,
        2,
        6,
        5,
        10,
        4,
        0,
        15,
        8,
        9,
        0,
        5,
        7,
        2,
        4,
        10,
        15,
        14,
        1,
        11,
        12,
        6,
        8,
        3,
        13,
        2,
        12,
        6,
        10,
        0,
        11,
        8,
        3,
        4,
        13,
        7,
        5,
        15,
        14,
        1,
        9,
        12,
        5,
        1,
        15,
        14,
        13,
        4,
        10,
        0,
        7,
        6,
        3,
        9,
        2,
        8,
        11,
        13,
        11,
        7,
        14,
        12,
        1,
        3,
        9,
        5,
        0,
        15,
        4,
        8,
        6,
        2,
        10,
        6,
        15,
        14,
        9,
        11,
        3,
        0,
        8,
        12,
        2,
        13,
        7,
        1,
        4,
        10,
        5,
        10,
        2,
        8,
        4,
        7,
        6,
        1,
        5,
        15,
        11,
        9,
        14,
        3,
        12,
        13,
        0,
    ]

def __b2_mix(v: ptr[uint64], a: int, b: int, c: int, d: int, x: uint64, y: uint64):
    """BLAKE2b's G on four words of the work vector.

    v: the work vector.
    a: the first word's index.
    b: the second's.
    c: the third's.
    d: the fourth's.
    x: the first message word.
    y: the second.
    """
    unsafe:
        var va = v[a].wrapping_add(v[b]).wrapping_add(x)
        var vd = __rotr64(v[d] ^ va, 32)
        var vc = v[c].wrapping_add(vd)
        var vb = __rotr64(v[b] ^ vc, 24)
        va = va.wrapping_add(vb).wrapping_add(y)
        vd = __rotr64(vd ^ va, 16)
        vc = vc.wrapping_add(vd)
        vb = __rotr64(vb ^ vc, 63)
        v[a] = va
        v[b] = vb
        v[c] = vc
        v[d] = vd

def __b2_compress(
    h: ptr[uint64],
    m: ptr[uint64],
    v: ptr[uint64],
    iv: list[uint64],
    sigma: list[int],
    t: uint64,
    last: bool,
):
    """BLAKE2b's compression F of one block into the state.

    h: the state (8 words).
    m: the block (16 words).
    v: room for the work vector (16 words).
    iv: the initialization vector.
    sigma: the message schedule.
    t: the bytes hashed so far, this block included.
    last: true for the last block.
    """
    unsafe:
        for i in range(8):
            v[i] = h[i]
            v[i + 8] = iv[i]
        v[12] = v[12] ^ t
        if last:
            v[14] = ~v[14]
        for r in range(12):
            var s = (r % 10) * 16
            __b2_mix(v, 0, 4, 8, 12, m[sigma[s]], m[sigma[s + 1]])
            __b2_mix(v, 1, 5, 9, 13, m[sigma[s + 2]], m[sigma[s + 3]])
            __b2_mix(v, 2, 6, 10, 14, m[sigma[s + 4]], m[sigma[s + 5]])
            __b2_mix(v, 3, 7, 11, 15, m[sigma[s + 6]], m[sigma[s + 7]])
            __b2_mix(v, 0, 5, 10, 15, m[sigma[s + 8]], m[sigma[s + 9]])
            __b2_mix(v, 1, 6, 11, 12, m[sigma[s + 10]], m[sigma[s + 11]])
            __b2_mix(v, 2, 7, 8, 13, m[sigma[s + 12]], m[sigma[s + 13]])
            __b2_mix(v, 3, 4, 9, 14, m[sigma[s + 14]], m[sigma[s + 15]])
        for i in range(8):
            h[i] = h[i] ^ v[i] ^ v[i + 8]

def blake2b(data: list[uint8], digest_size: int = 64, key: list[uint8] = []) -> list[uint8]:
    """BLAKE2b (RFC 7693; Python's `hashlib.blake2b(data,
    digest_size=..., key=...).digest()`).

    data: the bytes.
    digest_size: the digest's length, 1 to 64 bytes.
    key: the key, 0 to 64 bytes (a MAC when given).
    returns: the digest.
    """
    if digest_size < 1 or digest_size > 64:
        panic("RuntimeError: blake2b: digest_size must be 1 to 64")
    if len(key) > 64:
        panic("RuntimeError: blake2b: the key has more than 64 bytes")
    var iv = __b2_iv()
    var sigma = __b2_sigma()
    var buf: list[uint8] = []
    if len(key) > 0:
        for x in key:
            buf.append(x)
        while len(buf) < 128:
            buf.append(0)
    for x in data:
        buf.append(x)
    var n = len(buf)
    var blocks = (n + 127) / 128
    if blocks == 0:
        blocks = 1
    var out: list[uint8] = []
    unsafe:
        var h: ptr[uint64] = alloc(8)
        var m: ptr[uint64] = alloc(16)
        var v: ptr[uint64] = alloc(16)
        for i in range(8):
            h[i] = iv[i]
        h[0] = h[0] ^ 0x01010000 ^ (uint64(len(key)) << 8) ^ uint64(digest_size)
        for blk in range(blocks):
            for i in range(16):
                var w: uint64 = 0
                for j in range(8):
                    var o = blk * 128 + i * 8 + j
                    if o < n:
                        w = w | (uint64(buf[o]) << uint64(8 * j))
                m[i] = w
            var t = (blk + 1) * 128
            if t > n:
                t = n
            __b2_compress(h, m, v, iv, sigma, uint64(t), blk == blocks - 1)
        for i in range(digest_size):
            out.append(uint8((h[i / 8] >> uint64(8 * (i % 8))) & 255))
        h.free()
        m.free()
        v.free()
    return out

# ---------------------------------------------------------------- SHA-512

def __sha512_k() -> list[uint64]:
    """SHA-512's round constants (FIPS 180-4).

    returns: the 80 words.
    """
    return [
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

def sha512(data: list[uint8]) -> list[uint8]:
    """SHA-512 (FIPS 180-4; Python's `hashlib.sha512(data).digest()`).

    data: the bytes.
    returns: the 64-byte digest.
    """
    var k = __sha512_k()
    var hv = __b2_iv()
    var n = len(data)
    # the message, its padding and its length in bits (128 bits, big-endian)
    var total = (n + 17 + 127) / 128 * 128
    var out: list[uint8] = []
    unsafe:
        var msg: ptr[uint8] = alloc(total)
        for i in range(n):
            msg[i] = data[i]
        msg[n] = 0x80
        var bits = uint64(n) * 8
        for j in range(8):
            msg[total - 1 - j] = uint8((bits >> uint64(8 * j)) & 255)
        msg[total - 9] = uint8(uint64(n) >> 61)
        var w: ptr[uint64] = alloc(80)
        var blk = 0
        while blk < total:
            for t in range(16):
                var x: uint64 = 0
                for j in range(8):
                    x = (x << 8) | uint64(msg[blk + 8 * t + j])
                w[t] = x
            for t in range(16, 80):
                var x = w[t - 15]
                var y = w[t - 2]
                var s0 = __rotr64(x, 1) ^ __rotr64(x, 8) ^ (x >> 7)
                var s1 = __rotr64(y, 19) ^ __rotr64(y, 61) ^ (y >> 6)
                w[t] = w[t - 16].wrapping_add(s0).wrapping_add(w[t - 7]).wrapping_add(s1)
            var a = hv[0]
            var b = hv[1]
            var c = hv[2]
            var d = hv[3]
            var e = hv[4]
            var f = hv[5]
            var g = hv[6]
            var h = hv[7]
            for t in range(80):
                var t1 = h.wrapping_add(__rotr64(e, 14) ^ __rotr64(e, 18) ^ __rotr64(e, 41)).wrapping_add((e & f) ^ (~e & g)).wrapping_add(k[t]).wrapping_add(
                    w[t],
                )
                var t2 = (__rotr64(a, 28) ^ __rotr64(a, 34) ^ __rotr64(a, 39)).wrapping_add(
                    (a & b) ^ (a & c) ^ (b & c),
                )
                h = g
                g = f
                f = e
                e = d.wrapping_add(t1)
                d = c
                c = b
                b = a
                a = t1.wrapping_add(t2)
            hv[0] = hv[0].wrapping_add(a)
            hv[1] = hv[1].wrapping_add(b)
            hv[2] = hv[2].wrapping_add(c)
            hv[3] = hv[3].wrapping_add(d)
            hv[4] = hv[4].wrapping_add(e)
            hv[5] = hv[5].wrapping_add(f)
            hv[6] = hv[6].wrapping_add(g)
            hv[7] = hv[7].wrapping_add(h)
            blk += 128
        w.free()
        msg.free()
    for x in hv:
        for j in range(8):
            out.append(uint8((x >> uint64(56 - 8 * j)) & 255))
    return out

def sha512_hex(data: list[uint8]) -> str:
    """SHA-512 in hexadecimal (Python's `hashlib.sha512(data).hexdigest()`).

    data: the bytes.
    returns: the 128 lowercase digits.
    """
    return hexlify(sha512(data))

# ---------------------------------------------------------------- Argon2

def __le32(x: int) -> list[uint8]:
    """A 32-bit integer's little-endian bytes.

    x: the integer, 0 to 2^32 - 1.
    returns: its 4 bytes.
    """
    var o: list[uint8] = []
    for j in range(4):
        o.append(uint8((x >> (8 * j)) & 255))
    return o

def __a2_hprime(input: list[uint8], t: int) -> list[uint8]:
    """Argon2's variable-length hash H' (RFC 9106, 3.3).

    input: the bytes.
    t: the output's length.
    returns: the t bytes.
    """
    var a = __le32(t)
    for x in input:
        a.append(x)
    if t <= 64:
        return blake2b(a, t)
    var r = (t + 31) / 32 - 2
    var v = blake2b(a, 64)
    var out: list[uint8] = []
    for j in range(32):
        out.append(v[j])
    for i in range(2, r + 1):
        v = blake2b(v, 64)
        for j in range(32):
            out.append(v[j])
    for x in blake2b(v, t - 32 * r):
        out.append(x)
    return out

def __a2_bla(x: uint64, y: uint64) -> uint64:
    """Argon2's multiplication-hardened sum (fBlaMka): x + y + 2 lo(x)
    lo(y), modulo 2^64.

    x: the first word.
    y: the second.
    returns: the sum.
    """
    var m = (x & 0xffffffff).wrapping_mul(y & 0xffffffff)
    return x.wrapping_add(y).wrapping_add(m << 1)

def __a2_gb(v: ptr[uint64], a: int, b: int, c: int, d: int):
    """Argon2's GB on four words of a block.

    v: the block.
    a: the first word's index.
    b: the second's.
    c: the third's.
    d: the fourth's.
    """
    unsafe:
        var va = __a2_bla(v[a], v[b])
        var vd = __rotr64(v[d] ^ va, 32)
        var vc = __a2_bla(v[c], vd)
        var vb = __rotr64(v[b] ^ vc, 24)
        va = __a2_bla(va, vb)
        vd = __rotr64(vd ^ va, 16)
        vc = __a2_bla(vc, vd)
        vb = __rotr64(vb ^ vc, 63)
        v[a] = va
        v[b] = vb
        v[c] = vc
        v[d] = vd

def __a2_p(
    v: ptr[uint64],
    i0: int,
    i1: int,
    i2: int,
    i3: int,
    i4: int,
    i5: int,
    i6: int,
    i7: int,
    i8: int,
    i9: int,
    i10: int,
    i11: int,
    i12: int,
    i13: int,
    i14: int,
    i15: int,
):
    """Argon2's permutation P on sixteen words of a block.

    v: the block.
    i0: the first word's index (i1 to i15 the others').
    i1: the second's.
    i2: the third's.
    i3: the fourth's.
    i4: the fifth's.
    i5: the sixth's.
    i6: the seventh's.
    i7: the eighth's.
    i8: the ninth's.
    i9: the tenth's.
    i10: the eleventh's.
    i11: the twelfth's.
    i12: the thirteenth's.
    i13: the fourteenth's.
    i14: the fifteenth's.
    i15: the sixteenth's.
    """
    __a2_gb(v, i0, i4, i8, i12)
    __a2_gb(v, i1, i5, i9, i13)
    __a2_gb(v, i2, i6, i10, i14)
    __a2_gb(v, i3, i7, i11, i15)
    __a2_gb(v, i0, i5, i10, i15)
    __a2_gb(v, i1, i6, i11, i12)
    __a2_gb(v, i2, i7, i8, i13)
    __a2_gb(v, i3, i4, i9, i14)

def __a2_fill(
    x: ptr[uint64],
    y: ptr[uint64],
    out: ptr[uint64],
    with_xor: bool,
    r: ptr[uint64],
    z: ptr[uint64],
):
    """Argon2's compression G(X, Y) into a block (RFC 9106, 3.5), XORed
    with the block's old value from the second pass on (version 0x13).

    x: the previous block (128 words).
    y: the reference block.
    out: the block computed.
    with_xor: true to XOR the result into `out`.
    r: room for 128 words.
    z: room for 128 words.
    """
    unsafe:
        for i in range(128):
            var w = x[i] ^ y[i]
            r[i] = w
            if with_xor:
                z[i] = w ^ out[i]
            else:
                z[i] = w
        for i in range(8):
            var o = 16 * i
            __a2_p(
                r,
                o,
                o + 1,
                o + 2,
                o + 3,
                o + 4,
                o + 5,
                o + 6,
                o + 7,
                o + 8,
                o + 9,
                o + 10,
                o + 11,
                o + 12,
                o + 13,
                o + 14,
                o + 15,
            )
        for i in range(8):
            var o = 2 * i
            __a2_p(
                r,
                o,
                o + 1,
                o + 16,
                o + 17,
                o + 32,
                o + 33,
                o + 48,
                o + 49,
                o + 64,
                o + 65,
                o + 80,
                o + 81,
                o + 96,
                o + 97,
                o + 112,
                o + 113,
            )
        for i in range(128):
            out[i] = z[i] ^ r[i]

def __a2_next_addresses(
    addr: ptr[uint64],
    input: ptr[uint64],
    zero: ptr[uint64],
    r: ptr[uint64],
    z: ptr[uint64],
):
    """The next block of Argon2i's pseudo-random addresses: the counter
    incremented, then G(0, G(0, input)).

    addr: the address block computed.
    input: the input block (its counter, word 6, is incremented).
    zero: a block of zeros.
    r: room for 128 words.
    z: room for 128 words.
    """
    unsafe:
        input[6] = input[6] + 1
        __a2_fill(zero, input, addr, false, r, z)
        __a2_fill(zero, addr, addr, false, r, z)

def __a2_segment(
    mem: ptr[uint64],
    kind: int,
    pass_: int,
    slice: int,
    lane: int,
    lanes: int,
    q: int,
    seg: int,
    passes: int,
    blocks: int,
    work: ptr[uint64],
):
    """Fill one segment of Argon2's memory (RFC 9106, 3.4).

    mem: the memory, `blocks` blocks of 128 words, lane after lane.
    kind: 0 Argon2d, 1 Argon2i, 2 Argon2id.
    pass_: the pass.
    slice: the slice, 0 to 3.
    lane: the lane.
    lanes: the lanes' count.
    q: a lane's length in blocks.
    seg: a segment's length in blocks.
    passes: the passes' count.
    blocks: the memory's blocks.
    work: room for 5 blocks (two scratch blocks, the address, input and
        zero blocks).
    """
    unsafe:
        var r = work
        var z = work.offset(128)
        var addr = work.offset(256)
        var input = work.offset(384)
        var zero = work.offset(512)
        var independent = kind == 1 or (kind == 2 and pass_ == 0 and slice < 2)
        if independent:
            for i in range(128):
                input[i] = 0
                zero[i] = 0
            input[0] = uint64(pass_)
            input[1] = uint64(lane)
            input[2] = uint64(slice)
            input[3] = uint64(blocks)
            input[4] = uint64(passes)
            input[5] = uint64(kind)
        var start = 0
        if pass_ == 0 and slice == 0:
            start = 2
            if independent:
                __a2_next_addresses(addr, input, zero, r, z)
        var cur = lane * q + slice * seg + start
        var prev = cur - 1
        if cur % q == 0:
            prev = cur + q - 1
        var lanes_u = uint64(lanes)
        for i in range(start, seg):
            if cur % q == 1:
                prev = cur - 1
            var rand: uint64 = 0
            if independent:
                if i % 128 == 0:
                    __a2_next_addresses(addr, input, zero, r, z)
                rand = addr[i % 128]
            else:
                rand = mem[prev * 128]
            var ref_lane = int((rand >> 32) % lanes_u)
            if pass_ == 0 and slice == 0:
                ref_lane = lane
            var same = ref_lane == lane
            var area = 0
            if pass_ == 0:
                if slice == 0:
                    area = i - 1
                elif same:
                    area = slice * seg + i - 1
                elif i == 0:
                    area = slice * seg - 1
                else:
                    area = slice * seg
            elif same:
                area = q - seg + i - 1
            elif i == 0:
                area = q - seg - 1
            else:
                area = q - seg
            var j1 = rand & 0xffffffff
            var rel = j1.wrapping_mul(j1) >> 32
            var area_u = uint64(area)
            rel = area_u - 1 - (area_u.wrapping_mul(rel) >> 32)
            var first = 0
            if pass_ != 0 and slice != 3:
                first = (slice + 1) * seg
            var ref_index = (first + int(rel)) % q
            var refb = ref_lane * q + ref_index
            __a2_fill(
                mem.offset(prev * 128),
                mem.offset(refb * 128),
                mem.offset(cur * 128),
                pass_ != 0,
                r,
                z,
            )
            cur += 1
            prev += 1

def __a2_kind(name: str) -> int:
    """An Argon2 variant's number.

    name: "argon2d", "argon2i" or "argon2id".
    returns: 0, 1 or 2; -1 for any other name.
    """
    if name == "argon2d":
        return 0
    if name == "argon2i":
        return 1
    if name == "argon2id":
        return 2
    return -1

def __a2_raw(
    kind: int,
    password: list[uint8],
    salt: list[uint8],
    time_cost: int,
    memory_kib: int,
    parallelism: int,
    hash_len: int,
    secret: list[uint8],
    data: list[uint8],
) -> list[uint8]:
    """Argon2 version 0x13 (RFC 9106), its lanes computed one after the
    other.

    kind: 0 Argon2d, 1 Argon2i, 2 Argon2id.
    password: the password.
    salt: the salt.
    time_cost: the passes.
    memory_kib: the memory in KiB.
    parallelism: the lanes.
    hash_len: the tag's length.
    secret: the secret key K.
    data: the associated data X.
    returns: the tag.
    """
    var h0in: list[uint8] = []
    for v in [parallelism, hash_len, memory_kib, time_cost, 0x13, kind]:
        for x in __le32(v):
            h0in.append(x)
    for part in [password.clone(), salt.clone(), secret.clone(), data.clone()]:
        for x in __le32(len(part)):
            h0in.append(x)
        for x in part:
            h0in.append(x)
    var h0 = blake2b(h0in, 64)
    var blocks = 4 * parallelism * (memory_kib / (4 * parallelism))
    var q = blocks / parallelism
    var seg = q / 4
    var tag: list[uint8] = []
    unsafe:
        var mem: ptr[uint64] = alloc(blocks * 128)
        var work: ptr[uint64] = alloc(5 * 128)
        for lane in range(parallelism):
            for k in range(2):
                var hin: list[uint8] = []
                for x in h0:
                    hin.append(x)
                for x in __le32(k):
                    hin.append(x)
                for x in __le32(lane):
                    hin.append(x)
                var b = __a2_hprime(hin, 1024)
                var base = (lane * q + k) * 128
                for i in range(128):
                    var w: uint64 = 0
                    for j in range(8):
                        w = w | (uint64(b[i * 8 + j]) << uint64(8 * j))
                    mem[base + i] = w
        for pass_ in range(time_cost):
            for slice in range(4):
                for lane in range(parallelism):
                    __a2_segment(
                        mem,
                        kind,
                        pass_,
                        slice,
                        lane,
                        parallelism,
                        q,
                        seg,
                        time_cost,
                        blocks,
                        work,
                    )
        var c: list[uint8] = []
        for i in range(128):
            var w: uint64 = 0
            for lane in range(parallelism):
                w = w ^ mem[(lane * q + q - 1) * 128 + i]
            for j in range(8):
                c.append(uint8((w >> uint64(8 * j)) & 255))
        tag = __a2_hprime(c, hash_len)
        mem.free()
        work.free()
    return tag

def argon2(
    kind: str,
    password: list[uint8],
    salt: list[uint8],
    time_cost: int = 3,
    memory_kib: int = 65536,
    parallelism: int = 4,
    hash_len: int = 32,
    secret: list[uint8] = [],
    data: list[uint8] = [],
) -> list[uint8] throws ValueError:
    """Argon2's raw tag, version 0x13 (RFC 9106; argon2-cffi's
    `hash_secret_raw`), the lanes computed one after the other.

    kind: "argon2id", "argon2i" or "argon2d".
    password: the password.
    salt: the salt, 8 bytes or more.
    time_cost: the passes, 1 or more.
    memory_kib: the memory in KiB, 8 per lane or more.
    parallelism: the lanes, 1 to 2^24 - 1.
    hash_len: the tag's length, 4 bytes or more.
    secret: the secret key K.
    data: the associated data X.
    returns: the tag.
    throws ValueError: an unknown variant or a parameter out of range.
    """
    var k = __a2_kind(kind)
    if k < 0:
        raise ValueError("unknown Argon2 variant: " + kind)
    if len(salt) < 8:
        raise ValueError("Argon2: the salt has fewer than 8 bytes")
    if time_cost < 1:
        raise ValueError("Argon2: time_cost must be 1 or more")
    if parallelism < 1 or parallelism > 16777215:
        raise ValueError("Argon2: parallelism must be 1 to 2^24 - 1")
    if memory_kib < 8 * parallelism or memory_kib > 4294967295:
        raise ValueError("Argon2: memory_kib must be 8 per lane or more")
    if hash_len < 4 or hash_len > 4294967295:
        raise ValueError("Argon2: hash_len must be 4 or more")
    return __a2_raw(k, password, salt, time_cost, memory_kib, parallelism, hash_len, secret, data)

def argon2id_hash(
    password: str,
    salt: list[uint8] = [],
    time_cost: int = 3,
    memory_kib: int = 65536,
    parallelism: int = 4,
    hash_len: int = 32,
) -> str throws ValueError:
    """An Argon2id password hash in the PHC string format (argon2-cffi's
    and pwdlib's `hash`): `$argon2id$v=19$m=...,t=...,p=...$<salt>$<tag>`,
    salt and tag in base64 without padding.

    password: the password (its UTF-8 bytes are hashed).
    salt: the salt; 16 random bytes when empty.
    time_cost: the passes.
    memory_kib: the memory in KiB.
    parallelism: the lanes.
    hash_len: the tag's length.
    returns: the PHC string.
    throws ValueError: a parameter out of range.
    """
    var s = salt
    if len(s) == 0:
        s = random_bytes(16)
    var tag = argon2(
        "argon2id",
        encode_utf8(password),
        s,
        time_cost,
        memory_kib,
        parallelism,
        hash_len,
    )
    return (
        "$argon2id$v=19$m="
        + str(memory_kib)
        + ",t="
        + str(time_cost)
        + ",p="
        + str(parallelism)
        + "$"
        + b64encode_nopad(s)
        + "$"
        + b64encode_nopad(tag)
    )

def __a2_param(field: str, name: str) -> int:
    """A PHC parameter's value (`m=65536`).

    field: the `name=value` text.
    name: the expected name.
    returns: the value; -1 when the field is not that parameter or not
        a decimal number.
    """
    var prefix = name + "="
    if not field.starts_with(prefix):
        return -1
    var text = field.byte_slice(prefix.byte_len(), field.byte_len())
    if text.byte_len() == 0 or text.byte_len() > 10:
        return -1
    var v = 0
    for i in range(text.byte_len()):
        var c = int(text.byte(i))
        if c < 48 or c > 57:
            return -1
        v = v * 10 + c - 48
    return v

def argon2_verify(password: str, phc: str) -> bool:
    """Does a password match an Argon2 hash in the PHC string format
    (`$argon2id$v=19$m=...,t=...,p=...$<salt>$<tag>`; Argon2i and Argon2d
    as well; argon2-cffi's and pwdlib's `verify`)? The tags are compared
    in constant time.

    password: the password (its UTF-8 bytes).
    phc: the hash.
    returns: true when the password gives the hash's tag; false when it
        does not, or when the string is not an Argon2 version 19 hash.
    """
    var parts = phc.split("$")
    if len(parts) != 6 or parts[0] != "" or parts[2] != "v=19":
        return false
    var kind = __a2_kind(parts[1])
    var params = parts[3].split(",")
    if kind < 0 or len(params) != 3:
        return false
    var m = __a2_param(params[0], "m")
    var t = __a2_param(params[1], "t")
    var p = __a2_param(params[2], "p")
    if m < 0 or t < 0 or p < 0:
        return false
    try:
        var salt = b64decode_nopad(parts[4])
        var want = b64decode_nopad(parts[5])
        var got = argon2(parts[1], encode_utf8(password), salt, t, m, p, len(want))
        return compare_digest(got, want)
    except ValueError:
        return false

# ---------------------------------------------------------------- Ed25519
#
# RFC 8032's Ed25519 (pure, no context). Field elements mod 2^255 - 19 are
# 5 limbs of 51 bits in uint64 memory, products in 128 bits (mul_high);
# points are extended coordinates (X, Y, Z, T), 20 words. The scalar
# reduction mod L is TweetNaCl's (public domain). Everything that touches
# the secret key or the nonce runs with no branch and no memory index that
# depends on them: the key's multiple of the base point reads its window
# table by masks, the scalars are reduced by arithmetic alone.

def __fe_mul(o: ptr[uint64], a: ptr[uint64], b: ptr[uint64]):
    """o = a b mod p (limbs under 2^54 in, under 2^52 out; o may be a or b).

    o: the result.
    a: the first factor.
    b: the second.
    """
    unsafe:
        var a0 = a[0]
        var a1 = a[1]
        var a2 = a[2]
        var a3 = a[3]
        var a4 = a[4]
        var b0 = b[0]
        var b1 = b[1]
        var b2 = b[2]
        var b3 = b[3]
        var b4 = b[4]
        var c1 = b1.wrapping_mul(19)
        var c2 = b2.wrapping_mul(19)
        var c3 = b3.wrapping_mul(19)
        var c4 = b4.wrapping_mul(19)
        var x: uint64 = 0
        var s: uint64 = 0
        # r0
        var l0 = a0.wrapping_mul(b0)
        var h0 = a0.mul_high(b0)
        x = a1.wrapping_mul(c4)
        s = l0.wrapping_add(x)
        h0 = h0.wrapping_add(a1.mul_high(c4)).wrapping_add(((l0 & x) | ((l0 | x) & ~s)) >> 63)
        l0 = s
        x = a2.wrapping_mul(c3)
        s = l0.wrapping_add(x)
        h0 = h0.wrapping_add(a2.mul_high(c3)).wrapping_add(((l0 & x) | ((l0 | x) & ~s)) >> 63)
        l0 = s
        x = a3.wrapping_mul(c2)
        s = l0.wrapping_add(x)
        h0 = h0.wrapping_add(a3.mul_high(c2)).wrapping_add(((l0 & x) | ((l0 | x) & ~s)) >> 63)
        l0 = s
        x = a4.wrapping_mul(c1)
        s = l0.wrapping_add(x)
        h0 = h0.wrapping_add(a4.mul_high(c1)).wrapping_add(((l0 & x) | ((l0 | x) & ~s)) >> 63)
        l0 = s
        # r1
        var l1 = a0.wrapping_mul(b1)
        var h1 = a0.mul_high(b1)
        x = a1.wrapping_mul(b0)
        s = l1.wrapping_add(x)
        h1 = h1.wrapping_add(a1.mul_high(b0)).wrapping_add(((l1 & x) | ((l1 | x) & ~s)) >> 63)
        l1 = s
        x = a2.wrapping_mul(c4)
        s = l1.wrapping_add(x)
        h1 = h1.wrapping_add(a2.mul_high(c4)).wrapping_add(((l1 & x) | ((l1 | x) & ~s)) >> 63)
        l1 = s
        x = a3.wrapping_mul(c3)
        s = l1.wrapping_add(x)
        h1 = h1.wrapping_add(a3.mul_high(c3)).wrapping_add(((l1 & x) | ((l1 | x) & ~s)) >> 63)
        l1 = s
        x = a4.wrapping_mul(c2)
        s = l1.wrapping_add(x)
        h1 = h1.wrapping_add(a4.mul_high(c2)).wrapping_add(((l1 & x) | ((l1 | x) & ~s)) >> 63)
        l1 = s
        # r2
        var l2 = a0.wrapping_mul(b2)
        var h2 = a0.mul_high(b2)
        x = a1.wrapping_mul(b1)
        s = l2.wrapping_add(x)
        h2 = h2.wrapping_add(a1.mul_high(b1)).wrapping_add(((l2 & x) | ((l2 | x) & ~s)) >> 63)
        l2 = s
        x = a2.wrapping_mul(b0)
        s = l2.wrapping_add(x)
        h2 = h2.wrapping_add(a2.mul_high(b0)).wrapping_add(((l2 & x) | ((l2 | x) & ~s)) >> 63)
        l2 = s
        x = a3.wrapping_mul(c4)
        s = l2.wrapping_add(x)
        h2 = h2.wrapping_add(a3.mul_high(c4)).wrapping_add(((l2 & x) | ((l2 | x) & ~s)) >> 63)
        l2 = s
        x = a4.wrapping_mul(c3)
        s = l2.wrapping_add(x)
        h2 = h2.wrapping_add(a4.mul_high(c3)).wrapping_add(((l2 & x) | ((l2 | x) & ~s)) >> 63)
        l2 = s
        # r3
        var l3 = a0.wrapping_mul(b3)
        var h3 = a0.mul_high(b3)
        x = a1.wrapping_mul(b2)
        s = l3.wrapping_add(x)
        h3 = h3.wrapping_add(a1.mul_high(b2)).wrapping_add(((l3 & x) | ((l3 | x) & ~s)) >> 63)
        l3 = s
        x = a2.wrapping_mul(b1)
        s = l3.wrapping_add(x)
        h3 = h3.wrapping_add(a2.mul_high(b1)).wrapping_add(((l3 & x) | ((l3 | x) & ~s)) >> 63)
        l3 = s
        x = a3.wrapping_mul(b0)
        s = l3.wrapping_add(x)
        h3 = h3.wrapping_add(a3.mul_high(b0)).wrapping_add(((l3 & x) | ((l3 | x) & ~s)) >> 63)
        l3 = s
        x = a4.wrapping_mul(c4)
        s = l3.wrapping_add(x)
        h3 = h3.wrapping_add(a4.mul_high(c4)).wrapping_add(((l3 & x) | ((l3 | x) & ~s)) >> 63)
        l3 = s
        # r4
        var l4 = a0.wrapping_mul(b4)
        var h4 = a0.mul_high(b4)
        x = a1.wrapping_mul(b3)
        s = l4.wrapping_add(x)
        h4 = h4.wrapping_add(a1.mul_high(b3)).wrapping_add(((l4 & x) | ((l4 | x) & ~s)) >> 63)
        l4 = s
        x = a2.wrapping_mul(b2)
        s = l4.wrapping_add(x)
        h4 = h4.wrapping_add(a2.mul_high(b2)).wrapping_add(((l4 & x) | ((l4 | x) & ~s)) >> 63)
        l4 = s
        x = a3.wrapping_mul(b1)
        s = l4.wrapping_add(x)
        h4 = h4.wrapping_add(a3.mul_high(b1)).wrapping_add(((l4 & x) | ((l4 | x) & ~s)) >> 63)
        l4 = s
        x = a4.wrapping_mul(b0)
        s = l4.wrapping_add(x)
        h4 = h4.wrapping_add(a4.mul_high(b0)).wrapping_add(((l4 & x) | ((l4 | x) & ~s)) >> 63)
        l4 = s
        # the carries, each under 2^64
        x = (l0 >> 51) | (h0 << 13)
        l0 = l0 & 0x7ffffffffffff
        s = l1.wrapping_add(x)
        h1 = h1.wrapping_add(((l1 & x) | ((l1 | x) & ~s)) >> 63)
        l1 = s
        x = (l1 >> 51) | (h1 << 13)
        l1 = l1 & 0x7ffffffffffff
        s = l2.wrapping_add(x)
        h2 = h2.wrapping_add(((l2 & x) | ((l2 | x) & ~s)) >> 63)
        l2 = s
        x = (l2 >> 51) | (h2 << 13)
        l2 = l2 & 0x7ffffffffffff
        s = l3.wrapping_add(x)
        h3 = h3.wrapping_add(((l3 & x) | ((l3 | x) & ~s)) >> 63)
        l3 = s
        x = (l3 >> 51) | (h3 << 13)
        l3 = l3 & 0x7ffffffffffff
        s = l4.wrapping_add(x)
        h4 = h4.wrapping_add(((l4 & x) | ((l4 | x) & ~s)) >> 63)
        l4 = s
        x = (l4 >> 51) | (h4 << 13)
        l4 = l4 & 0x7ffffffffffff
        # 2^255 is 19: the top carry times 19 into r0, in 128 bits
        var y = x.wrapping_mul(19)
        var hy = x.mul_high(19)
        s = l0.wrapping_add(y)
        hy = hy.wrapping_add(((l0 & y) | ((l0 | y) & ~s)) >> 63)
        o[0] = s & 0x7ffffffffffff
        o[1] = l1.wrapping_add((s >> 51) | (hy << 13))
        o[2] = l2
        o[3] = l3
        o[4] = l4

def __fe_carry(o: ptr[uint64]):
    """Bring every limb under 2^52 (limbs under 2^63 in).

    o: the element, in place.
    """
    unsafe:
        var c: uint64 = 0
        for i in range(4):
            c = o[i] >> 51
            o[i] = o[i] & 0x7ffffffffffff
            o[i + 1] = o[i + 1] + c
        c = o[4] >> 51
        o[4] = o[4] & 0x7ffffffffffff
        o[0] = o[0] + c * 19
        c = o[0] >> 51
        o[0] = o[0] & 0x7ffffffffffff
        o[1] = o[1] + c

def __fe_add(o: ptr[uint64], a: ptr[uint64], b: ptr[uint64]):
    """o = a + b (o may be a or b).

    o: the result.
    a: the first term.
    b: the second.
    """
    unsafe:
        for i in range(5):
            o[i] = a[i] + b[i]
    __fe_carry(o)

def __fe_sub(o: ptr[uint64], a: ptr[uint64], b: ptr[uint64]):
    """o = a - b, as a + 4p - b (o may be a or b).

    o: the result.
    a: the first term.
    b: the one taken off (limbs under 2^53).
    """
    unsafe:
        o[0] = a[0] + 0x1fffffffffffb4 - b[0]
        for i in range(1, 5):
            o[i] = a[i] + 0x1ffffffffffffc - b[i]
    __fe_carry(o)

def __fe_copy(o: ptr[uint64], a: ptr[uint64]):
    """o = a.

    o: the copy.
    a: the element.
    """
    unsafe:
        for i in range(5):
            o[i] = a[i]

def __fe_set(o: ptr[uint64], w: list[uint64]):
    """o = the limbs given.

    o: the element.
    w: its 5 limbs.
    """
    unsafe:
        for i in range(5):
            o[i] = w[i]

def __fe_sqn(o: ptr[uint64], a: ptr[uint64], n: int):
    """o = a^(2^n), n squarings (o may be a).

    o: the result.
    a: the element.
    n: the count, 1 or more.
    """
    __fe_mul(o, a, a)
    for i in range(1, n):
        __fe_mul(o, o, o)

def __fe_pow_chain(o: ptr[uint64], z: ptr[uint64], t: ptr[uint64], invert: bool):
    """z^(p - 2) (the inverse) or z^((p - 5) / 8), by the addition chain of
    ref10: the exponent is public, the steps the same for every z.

    o: the result (not z, not in t).
    z: the element.
    t: 20 words of room.
    invert: true for the inverse.
    """
    unsafe:
        var z2 = t
        var z9 = t.offset(5)
        var z11 = t.offset(10)
        var u = t.offset(15)
        __fe_mul(z2, z, z)
        __fe_sqn(u, z2, 2)
        __fe_mul(z9, u, z)
        __fe_mul(z11, z9, z2)
        __fe_mul(u, z11, z11)
        # z^(2^5 - 1), in z2 from here on
        __fe_mul(z2, u, z9)
        __fe_sqn(u, z2, 5)
        # z^(2^10 - 1), in z9
        __fe_mul(z9, u, z2)
        __fe_sqn(u, z9, 10)
        # z^(2^20 - 1), in o
        __fe_mul(o, u, z9)
        __fe_sqn(u, o, 20)
        __fe_mul(u, u, o)
        __fe_sqn(u, u, 10)
        # z^(2^50 - 1), in z2
        __fe_mul(z2, u, z9)
        __fe_sqn(u, z2, 50)
        # z^(2^100 - 1), in z9
        __fe_mul(z9, u, z2)
        __fe_sqn(u, z9, 100)
        __fe_mul(u, u, z9)
        __fe_sqn(u, u, 50)
        # z^(2^250 - 1)
        __fe_mul(u, u, z2)
        if invert:
            __fe_sqn(u, u, 5)
            __fe_mul(o, u, z11)
        else:
            __fe_sqn(u, u, 2)
            __fe_mul(o, u, z)

def __fe_from_bytes(o: ptr[uint64], b: list[uint8], at: int):
    """o = the 255 low bits of 32 little-endian bytes (the top bit dropped).

    o: the element.
    b: the bytes.
    at: where the 32 start.
    """
    unsafe:
        var w: ptr[uint64] = alloc(4)
        for i in range(4):
            var x: uint64 = 0
            for j in range(8):
                x = x | (uint64(b[at + 8 * i + j]) << uint64(8 * j))
            w[i] = x
        o[0] = w[0] & 0x7ffffffffffff
        o[1] = ((w[0] >> 51) | (w[1] << 13)) & 0x7ffffffffffff
        o[2] = ((w[1] >> 38) | (w[2] << 26)) & 0x7ffffffffffff
        o[3] = ((w[2] >> 25) | (w[3] << 39)) & 0x7ffffffffffff
        o[4] = (w[3] >> 12) & 0x7ffffffffffff
        w.free()

def __fe_to_bytes(a: ptr[uint64]) -> list[uint8]:
    """The canonical 32 little-endian bytes of an element (fully reduced,
    in constant time).

    a: the element (limbs under 2^54).
    returns: the bytes.
    """
    var out: list[uint8] = []
    unsafe:
        var h: ptr[uint64] = alloc(5)
        __fe_copy(h, a)
        __fe_carry(h)
        __fe_carry(h)
        # q = 1 when h >= p: h + 19 reaches 2^255
        var q = (h[0] + 19) >> 51
        for i in range(1, 5):
            q = (h[i] + q) >> 51
        h[0] = h[0] + 19 * q
        for i in range(4):
            h[i + 1] = h[i + 1] + (h[i] >> 51)
            h[i] = h[i] & 0x7ffffffffffff
        h[4] = h[4] & 0x7ffffffffffff
        var w0 = h[0] | (h[1] << 51)
        var w1 = (h[1] >> 13) | (h[2] << 38)
        var w2 = (h[2] >> 26) | (h[3] << 25)
        var w3 = (h[3] >> 39) | (h[4] << 12)
        for x in [w0, w1, w2, w3]:
            for j in range(8):
                out.append(uint8((x >> uint64(8 * j)) & 255))
        h.free()
    return out

def __fe_cmov(o: ptr[uint64], a: ptr[uint64], n: int, mask: uint64):
    """o = a where the mask is all ones, o kept where it is zero, by masks
    alone, over n words.

    o: the words replaced.
    a: the words that replace them.
    n: the count.
    mask: 0 or 0xffffffffffffffff.
    """
    unsafe:
        for i in range(n):
            o[i] = o[i] ^ (mask & (o[i] ^ a[i]))

def __ed_consts(k: ptr[uint64]):
    """The constants, in 5-word elements: 0 the zero, 5 one, 10 2d,
    15 d, 20 sqrt(-1), 25 the base point (X, Y, Z, T: 20 words).

    k: 45 words.
    """
    unsafe:
        for i in range(45):
            k[i] = 0
        k[5] = 1
        __fe_set(
            k.offset(10),
            [0x69b9426b2f159, 0x35050762add7a, 0x3cf44c0038052, 0x6738cc7407977, 0x2406d9dc56dff],
        )
        __fe_set(
            k.offset(15),
            [0x34dca135978a3, 0x1a8283b156ebd, 0x5e7a26001c029, 0x739c663a03cbb, 0x52036cee2b6ff],
        )
        __fe_set(
            k.offset(20),
            [0x61b274a0ea0b0, 0xd5a5fc8f189d, 0x7ef5e9cbd0c60, 0x78595a6804c9e, 0x2b8324804fc1d],
        )
        __fe_set(
            k.offset(25),
            [0x62d608f25d51a, 0x412a4b4f6592a, 0x75b7171a4b31d, 0x1ff60527118fe, 0x216936d3cd6e5],
        )
        __fe_set(
            k.offset(30),
            [0x6666666666658, 0x4cccccccccccc, 0x1999999999999, 0x3333333333333, 0x6666666666666],
        )
        k[35] = 1
        __fe_set(
            k.offset(40),
            [0x68ab3a5b7dda3, 0xeea2a5eadbb, 0x2af8df483c27e, 0x332b375274732, 0x67875f0fd78b7],
        )

def __ge_identity(o: ptr[uint64]):
    """o = the neutral point (0, 1, 1, 0).

    o: 20 words.
    """
    unsafe:
        for i in range(20):
            o[i] = 0
        o[5] = 1
        o[10] = 1

def __ge_add(r: ptr[uint64], p: ptr[uint64], q: ptr[uint64], t: ptr[uint64], d2: ptr[uint64]):
    """r = p + q (RFC 8032's addition, complete: doubling and the neutral
    point included; r may be p or q).

    r: the sum.
    p: the first point.
    q: the second.
    t: 40 words of room.
    d2: the constant 2d.
    """
    unsafe:
        var a = t
        var b = t.offset(5)
        var c = t.offset(10)
        var d = t.offset(15)
        var e = t.offset(20)
        var f = t.offset(25)
        var g = t.offset(30)
        var h = t.offset(35)
        __fe_sub(a, p.offset(5), p)
        __fe_sub(e, q.offset(5), q)
        __fe_mul(a, a, e)
        __fe_add(b, p.offset(5), p)
        __fe_add(e, q.offset(5), q)
        __fe_mul(b, b, e)
        __fe_mul(c, p.offset(15), q.offset(15))
        __fe_mul(c, c, d2)
        __fe_mul(d, p.offset(10), q.offset(10))
        __fe_add(d, d, d)
        __fe_sub(e, b, a)
        __fe_sub(f, d, c)
        __fe_add(g, d, c)
        __fe_add(h, b, a)
        __fe_mul(r, e, f)
        __fe_mul(r.offset(5), g, h)
        __fe_mul(r.offset(10), f, g)
        __fe_mul(r.offset(15), e, h)

def __ge_double(r: ptr[uint64], p: ptr[uint64], t: ptr[uint64]):
    """r = 2p (dbl-2008-hwcd with a = -1; r may be p).

    r: the double.
    p: the point.
    t: 40 words of room.
    """
    unsafe:
        var a = t
        var b = t.offset(5)
        var c = t.offset(10)
        var e = t.offset(15)
        var f = t.offset(20)
        var g = t.offset(25)
        var h = t.offset(30)
        var z = t.offset(35)
        __fe_mul(a, p, p)
        __fe_mul(b, p.offset(5), p.offset(5))
        __fe_mul(c, p.offset(10), p.offset(10))
        __fe_add(c, c, c)
        __fe_add(e, p, p.offset(5))
        __fe_mul(e, e, e)
        __fe_sub(e, e, a)
        __fe_sub(e, e, b)
        __fe_sub(g, b, a)
        __fe_sub(f, g, c)
        for i in range(5):
            z[i] = 0
        __fe_add(h, a, b)
        __fe_sub(h, z, h)
        __fe_mul(r, e, f)
        __fe_mul(r.offset(5), g, h)
        __fe_mul(r.offset(10), f, g)
        __fe_mul(r.offset(15), e, h)

def __ge_to_bytes(p: ptr[uint64]) -> list[uint8]:
    """A point's 32-byte encoding: y, and x's parity in the top bit.

    p: the point.
    returns: the bytes.
    """
    var out: list[uint8] = []
    unsafe:
        var t: ptr[uint64] = alloc(35)
        var zi = t.offset(20)
        var x = t.offset(25)
        var y = t.offset(30)
        __fe_pow_chain(zi, p.offset(10), t, true)
        __fe_mul(x, p, zi)
        __fe_mul(y, p.offset(5), zi)
        out = __fe_to_bytes(y)
        var xb = __fe_to_bytes(x)
        out[31] = out[31] | ((xb[0] & 1) << 7)
        t.free()
    return out

def __ge_from_bytes(o: ptr[uint64], s: list[uint8], k: ptr[uint64]) -> bool:
    """Decode a point (RFC 8032, 5.1.3): a y of p or more, or a y with no
    x, is refused. Not constant time: public data only.

    o: the point (20 words).
    s: its 32 bytes.
    k: the constants (`__ed_consts`).
    returns: true when the bytes encode a point.
    """
    var ys: list[uint8] = []
    for i in range(32):
        ys.append(s[i])
    var sign = int(ys[31] >> 7)
    ys[31] = ys[31] & 127
    var ok = true
    unsafe:
        var t: ptr[uint64] = alloc(60)
        var y = o.offset(5)
        var u = t.offset(20)
        var v = t.offset(25)
        var x = t.offset(30)
        var w = t.offset(35)
        var v3 = t.offset(40)
        __fe_from_bytes(y, ys, 0)
        if __fe_to_bytes(y) != ys:
            ok = false
        # u = y^2 - 1, v = d y^2 + 1
        __fe_mul(u, y, y)
        __fe_mul(v, u, k.offset(15))
        __fe_sub(u, u, k.offset(5))
        __fe_add(v, v, k.offset(5))
        # x = u v^3 (u v^7)^((p - 5) / 8)
        __fe_mul(v3, v, v)
        __fe_mul(v3, v3, v)
        __fe_mul(w, v3, v3)
        __fe_mul(w, w, v)
        __fe_mul(w, w, u)
        __fe_pow_chain(x, w, t, false)
        __fe_mul(x, x, v3)
        __fe_mul(x, x, u)
        # v x^2 against u and -u
        __fe_mul(w, x, x)
        __fe_mul(w, w, v)
        var vx2 = __fe_to_bytes(w)
        __fe_sub(w, k, u)
        if vx2 == __fe_to_bytes(w):
            __fe_mul(x, x, k.offset(20))
        elif vx2 != __fe_to_bytes(u):
            ok = false
        var xb = __fe_to_bytes(x)
        var zero = true
        for b in xb:
            if b != 0:
                zero = false
        if zero and sign == 1:
            ok = false
        if int(xb[0] & 1) != sign:
            __fe_sub(x, k, x)
        __fe_copy(o, x)
        __fe_copy(o.offset(10), k.offset(5))
        __fe_mul(o.offset(15), x, y)
        t.free()
    return ok

def __ge_table(tb: ptr[uint64], p: ptr[uint64], t: ptr[uint64], d2: ptr[uint64]):
    """The multiples 0 p to 15 p, 20 words each.

    tb: 320 words.
    p: the point.
    t: 40 words of room.
    d2: the constant 2d.
    """
    unsafe:
        __ge_identity(tb)
        for i in range(20):
            tb[20 + i] = p[i]
        for j in range(2, 16):
            __ge_add(tb.offset(20 * j), tb.offset(20 * (j - 1)), p, t, d2)

def __nibble(s: list[uint8], i: int) -> uint64:
    """A scalar's 4-bit digit.

    s: the scalar's 32 little-endian bytes.
    i: the digit's place, 0 to 63.
    returns: the digit.
    """
    return uint64((s[i / 2] >> uint8(4 * (i % 2))) & 15)

def __ge_base_mul(o: ptr[uint64], s: list[uint8], k: ptr[uint64]):
    """o = s B, for a secret s: 4-bit windows, each digit's multiple read
    from the table by masks over all 16 entries.

    o: the point (20 words).
    s: the scalar's 32 little-endian bytes.
    k: the constants (`__ed_consts`).
    """
    unsafe:
        var m: ptr[uint64] = alloc(400)
        var tb = m
        var t = m.offset(320)
        var sel = m.offset(360)
        var d2 = k.offset(10)
        __ge_table(tb, k.offset(25), t, d2)
        __ge_identity(o)
        var i = 63
        while i >= 0:
            if i != 63:
                for j in range(4):
                    __ge_double(o, o, t)
            var digit = __nibble(s, i)
            __ge_identity(sel)
            for j in range(16):
                # all ones when j is the digit: (x - 1) has its top bit
                # set only for x = 0
                var x = digit ^ uint64(j)
                var mask = ((x.wrapping_sub(1)) >> 63).wrapping_neg()
                __fe_cmov(sel, tb.offset(20 * j), 20, mask)
            __ge_add(o, o, sel, t, d2)
            i -= 1
        m.free()

def __ge_double_mul(o: ptr[uint64], a: list[uint8], p: ptr[uint64], b: list[uint8], k: ptr[uint64]):
    """o = a B + b p, for public scalars (the digits index the tables).

    o: the point (20 words).
    a: the base point's scalar, 32 little-endian bytes.
    p: the other point.
    b: its scalar.
    k: the constants (`__ed_consts`).
    """
    unsafe:
        var m: ptr[uint64] = alloc(680)
        var tb = m
        var tp = m.offset(320)
        var t = m.offset(640)
        var d2 = k.offset(10)
        __ge_table(tb, k.offset(25), t, d2)
        __ge_table(tp, p, t, d2)
        __ge_identity(o)
        var i = 63
        while i >= 0:
            if i != 63:
                for j in range(4):
                    __ge_double(o, o, t)
            __ge_add(o, o, tb.offset(20 * int(__nibble(a, i))), t, d2)
            __ge_add(o, o, tp.offset(20 * int(__nibble(b, i))), t, d2)
            i -= 1
        m.free()

def __sc_l() -> list[int]:
    """L = 2^252 + 27742317777372353535851937790883648493, the base point's
    order, in 32 little-endian bytes.

    returns: the bytes.
    """
    return [
        0xed,
        0xd3,
        0xf5,
        0x5c,
        0x1a,
        0x63,
        0x12,
        0x58,
        0xd6,
        0x9c,
        0xf7,
        0xa2,
        0xde,
        0xf9,
        0xde,
        0x14,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0x10,
    ]

def __sc_reduce(x: ptr[int]) -> list[uint8]:
    """A number mod L, by TweetNaCl's modL (arithmetic only, no branch on
    the value).

    x: 64 signed digits of 8 bits, little-endian (each under 2^21 in
        size; overwritten).
    returns: the 32 bytes of the remainder.
    """
    var l = __sc_l()
    var out: list[uint8] = []
    unsafe:
        var i = 63
        while i >= 32:
            var carry = 0
            var j = i - 32
            while j < i - 12:
                x[j] = x[j] + carry - 16 * x[i] * l[j - (i - 32)]
                carry = (x[j] + 128) >> 8
                x[j] = x[j] - carry * 256
                j += 1
            x[j] = x[j] + carry
            x[i] = 0
            i -= 1
        var carry = 0
        for j in range(32):
            x[j] = x[j] + carry - (x[31] >> 4) * l[j]
            carry = x[j] >> 8
            x[j] = x[j] & 255
        for j in range(32):
            x[j] = x[j] - carry * l[j]
        for j in range(32):
            x[j + 1] = x[j + 1] + (x[j] >> 8)
            out.append(uint8(x[j] & 255))
    return out

def __sc_muladd(a: list[uint8], b: list[uint8], c: list[uint8]) -> list[uint8]:
    """(a b + c) mod L.

    a: 32 little-endian bytes.
    b: 32 little-endian bytes.
    c: 32 little-endian bytes.
    returns: the 32 bytes of the result.
    """
    unsafe:
        var x: ptr[int] = alloc(64)
        for i in range(32):
            x[i] = int(c[i])
        for i in range(32):
            for j in range(32):
                x[i + j] = x[i + j] + int(a[i]) * int(b[j])
        var r = __sc_reduce(x)
        x.free()
        return r

def __sc_reduce64(h: list[uint8]) -> list[uint8]:
    """A 64-byte hash, little-endian, mod L.

    h: the 64 bytes.
    returns: the 32 bytes of the remainder.
    """
    unsafe:
        var x: ptr[int] = alloc(64)
        for i in range(64):
            x[i] = int(h[i])
        var r = __sc_reduce(x)
        x.free()
        return r

def __ed_expand(seed: list[uint8]) -> (list[uint8], list[uint8]):
    """The secret scalar (clamped) and the nonce prefix of a seed (RFC 8032,
    5.1.5).

    seed: the 32-byte seed.
    returns: the scalar's 32 bytes, the prefix's 32.
    """
    var h = sha512(seed)
    var a: list[uint8] = []
    var prefix: list[uint8] = []
    for i in range(32):
        a.append(h[i])
        prefix.append(h[32 + i])
    a[0] = a[0] & 248
    a[31] = (a[31] & 127) | 64
    return (a, prefix)

def __ed_seed(secret: list[uint8]) -> list[uint8] throws ValueError:
    """The seed of a secret key: the 32-byte seed itself, or the first half
    of the 64-byte form (seed, then public key).

    secret: the key.
    returns: the seed.
    throws ValueError: a key of another length.
    """
    if len(secret) != 32 and len(secret) != 64:
        raise ValueError(f"ed25519: the secret key has {len(secret)} bytes, not 32 or 64")
    var seed: list[uint8] = []
    for i in range(32):
        seed.append(secret[i])
    return seed

def ed25519_public_key(seed: list[uint8]) -> list[uint8] throws ValueError:
    """The Ed25519 public key of a secret seed (RFC 8032, 5.1.5; Python
    cryptography's `Ed25519PrivateKey.from_private_bytes(seed)
    .public_key().public_bytes_raw()`).

    seed: the 32-byte seed (or the 64-byte secret key, whose first half
        is the seed).
    returns: the 32-byte public key.
    throws ValueError: a key of another length.
    """
    return __ed_public(__ed_seed(seed))

def __ed_public(seed: list[uint8]) -> list[uint8]:
    """The public key of a 32-byte seed.

    seed: the 32-byte seed, its length already checked.
    returns: the 32-byte public key, the point of the clamped scalar
        times the base point, encoded.
    """
    var ex = __ed_expand(seed)
    var a = ex[0]
    var out: list[uint8] = []
    unsafe:
        var k: ptr[uint64] = alloc(45)
        var p: ptr[uint64] = alloc(20)
        __ed_consts(k)
        __ge_base_mul(p, a, k)
        out = __ge_to_bytes(p)
        p.free()
        k.free()
    return out

def __ed_pair(seed: list[uint8]) -> (list[uint8], list[uint8]):
    """The 64-byte secret key and the public key of a 32-byte seed.

    seed: the 32-byte seed, its length already checked.
    returns: the secret key (the seed, then the public key) and the
        32-byte public key.
    """
    var public = __ed_public(seed)
    var secret: list[uint8] = []
    for x in seed:
        secret.append(x)
    for x in public:
        secret.append(x)
    return (secret, public)

def ed25519_keypair() -> (list[uint8], list[uint8]):
    """A new Ed25519 key pair from 32 bytes of `random_bytes`
    (cryptography's `Ed25519PrivateKey.generate`): the secret key in its
    64-byte form (the seed, then the public key: libsodium's and NaCl's)
    and the public key.

    returns: the 64-byte secret key, the 32-byte public key.
    """
    return __ed_pair(random_bytes(32))

def ed25519_keypair_from_seed(seed: list[uint8]) -> (list[uint8], list[uint8]) throws ValueError:
    """The Ed25519 key pair of a seed (cryptography's
    `Ed25519PrivateKey.from_private_bytes`), in the form
    `ed25519_keypair` gives.

    seed: the 32-byte seed.
    returns: the 64-byte secret key, the 32-byte public key.
    throws ValueError: a seed of another length.
    """
    if len(seed) != 32:
        raise ValueError(f"ed25519_keypair_from_seed: the seed has {len(seed)} bytes, not 32")
    return __ed_pair(seed)

def ed25519_sign(secret: list[uint8], msg: list[uint8]) -> list[uint8] throws ValueError:
    """An Ed25519 signature (RFC 8032, 5.1.6; deterministic: the same key
    and message give the same bytes). Constant time with respect to the
    key and the nonce.

    secret: the 32-byte seed, or the 64-byte secret key (seed, then public
        key) whose public half is checked against the seed.
    msg: the message.
    returns: the 64-byte signature (R, then S).
    throws ValueError: a key of another length, or a 64-byte key whose
        public half is not its own.
    """
    var a, prefix = __ed_expand(__ed_seed(secret))
    var sig: list[uint8] = []
    unsafe:
        var k: ptr[uint64] = alloc(45)
        var p: ptr[uint64] = alloc(20)
        __ed_consts(k)
        __ge_base_mul(p, a, k)
        var public = __ge_to_bytes(p)
        if len(secret) == 64:
            var given: list[uint8] = []
            for i in range(32, 64):
                given.append(secret[i])
            if not compare_digest(public, given):
                p.free()
                k.free()
                raise ValueError("ed25519_sign: the secret key's public half is not its own")
        var rh: list[uint8] = []
        for x in prefix:
            rh.append(x)
        for x in msg:
            rh.append(x)
        var r = __sc_reduce64(sha512(rh))
        __ge_base_mul(p, r, k)
        var rb = __ge_to_bytes(p)
        var kh: list[uint8] = []
        for x in rb:
            kh.append(x)
        for x in public:
            kh.append(x)
        for x in msg:
            kh.append(x)
        var s = __sc_muladd(__sc_reduce64(sha512(kh)), a, r)
        for x in rb:
            sig.append(x)
        for x in s:
            sig.append(x)
        p.free()
        k.free()
    return sig

def ed25519_verify(public: list[uint8], msg: list[uint8], sig: list[uint8]) -> bool:
    """Is a signature the public key's on the message (RFC 8032, 5.1.7,
    the equation without the cofactor: [S]B = R + [k]A, compared as
    encodings)? A signature whose S is not under L, a public key or an R
    that does not decode, a y of p or more, the wrong lengths: all false.

    public: the 32-byte public key.
    msg: the message.
    sig: the 64-byte signature.
    returns: true when it verifies.
    """
    if len(public) != 32 or len(sig) != 64:
        return false
    var rb: list[uint8] = []
    var s: list[uint8] = []
    for i in range(32):
        rb.append(sig[i])
        s.append(sig[32 + i])
    # S < L, compared from the top byte
    var l = __sc_l()
    var i = 31
    while i >= 0:
        if int(s[i]) < l[i]:
            break
        if int(s[i]) > l[i] or i == 0:
            return false
        i -= 1
    var ok = false
    unsafe:
        var k: ptr[uint64] = alloc(45)
        var pa: ptr[uint64] = alloc(20)
        var r: ptr[uint64] = alloc(20)
        __ed_consts(k)
        if __ge_from_bytes(pa, public, k):
            var kh: list[uint8] = []
            for x in rb:
                kh.append(x)
            for x in public:
                kh.append(x)
            for x in msg:
                kh.append(x)
            var h = __sc_reduce64(sha512(kh))
            # -A: x and t negated
            __fe_sub(pa, k, pa)
            __fe_sub(pa.offset(15), k, pa.offset(15))
            __ge_double_mul(r, s, pa, h, k)
            ok = __ge_to_bytes(r) == rb
        r.free()
        pa.free()
        k.free()
    return ok

# ---------------------------------------------------------------- ECDSA P-256
#
# ECDSA verification over NIST P-256 with SHA-256 (FIPS 186-5, SEC1;
# JOSE's and COSE's ES256, the signatures of WebAuthn passkeys). Numbers
# mod p and mod n are 4 limbs of 64 bits, least significant first, in
# uint64 memory, multiplied in Montgomery form (R = 2^256) with 128-bit
# products through mul_high; points are Jacobian (X, Y, Z: 12 words), Z =
# 0 the point at infinity. Verification works on public data only, so
# the code branches on it: the addition treats P + P, P + (-P) and the
# point at infinity apart.

def __p256_lt(x: uint64, y: uint64) -> uint64:
    """1 when x < y, else 0, by bits alone: the borrow of x - y.

    x: the first word.
    y: the second.
    returns: the borrow.
    """
    return ((~x & y) | (~(x ^ y) & x.wrapping_sub(y))) >> 63

def __p256_mont_mul(o: ptr[uint64], a: ptr[uint64], b: ptr[uint64], m: ptr[uint64], minv: uint64):
    """o = a b / 2^256 mod m (Montgomery's product, CIOS; o may be a or b).

    o: the result, under m.
    a: the first factor, under 2^256.
    b: the second, under m.
    m: the odd modulus, 4 limbs.
    minv: -1 / m mod 2^64.
    """
    unsafe:
        var b0 = b[0]
        var b1 = b[1]
        var b2 = b[2]
        var b3 = b[3]
        var m0 = m[0]
        var m1 = m[1]
        var m2 = m[2]
        var m3 = m[3]
        var t0: uint64 = 0
        var t1: uint64 = 0
        var t2: uint64 = 0
        var t3: uint64 = 0
        var t4: uint64 = 0
        var lo: uint64 = 0
        var hi: uint64 = 0
        var s: uint64 = 0
        var c: uint64 = 0
        for i in range(4):
            var x = a[i]
            # t += x b
            lo = x.wrapping_mul(b0)
            hi = x.mul_high(b0)
            s = t0.wrapping_add(lo)
            c = hi + __p256_lt(s, lo)
            t0 = s
            lo = x.wrapping_mul(b1)
            hi = x.mul_high(b1)
            s = t1.wrapping_add(lo)
            hi = hi + __p256_lt(s, lo)
            t1 = s.wrapping_add(c)
            c = hi + __p256_lt(t1, c)
            lo = x.wrapping_mul(b2)
            hi = x.mul_high(b2)
            s = t2.wrapping_add(lo)
            hi = hi + __p256_lt(s, lo)
            t2 = s.wrapping_add(c)
            c = hi + __p256_lt(t2, c)
            lo = x.wrapping_mul(b3)
            hi = x.mul_high(b3)
            s = t3.wrapping_add(lo)
            hi = hi + __p256_lt(s, lo)
            t3 = s.wrapping_add(c)
            c = hi + __p256_lt(t3, c)
            t4 = t4.wrapping_add(c)
            var t5 = __p256_lt(t4, c)
            # t = (t + q m) / 2^64, q making the low word zero
            var q = t0.wrapping_mul(minv)
            lo = q.wrapping_mul(m0)
            hi = q.mul_high(m0)
            s = t0.wrapping_add(lo)
            c = hi + __p256_lt(s, lo)
            lo = q.wrapping_mul(m1)
            hi = q.mul_high(m1)
            s = t1.wrapping_add(lo)
            hi = hi + __p256_lt(s, lo)
            t0 = s.wrapping_add(c)
            c = hi + __p256_lt(t0, c)
            lo = q.wrapping_mul(m2)
            hi = q.mul_high(m2)
            s = t2.wrapping_add(lo)
            hi = hi + __p256_lt(s, lo)
            t1 = s.wrapping_add(c)
            c = hi + __p256_lt(t1, c)
            lo = q.wrapping_mul(m3)
            hi = q.mul_high(m3)
            s = t3.wrapping_add(lo)
            hi = hi + __p256_lt(s, lo)
            t2 = s.wrapping_add(c)
            c = hi + __p256_lt(t2, c)
            t3 = t4.wrapping_add(c)
            t4 = t5 + __p256_lt(t3, c)
        # under 2m: m taken off once when t is m or more
        var ge = t4 != 0
        if not ge:
            ge = __p256_ge4(t0, t1, t2, t3, m)
        if ge:
            var d = t0.wrapping_sub(m0)
            var br = __p256_lt(t0, m0)
            t0 = d
            d = t1.wrapping_sub(m1)
            var b2r = __p256_lt(t1, m1) | __p256_lt(d, br)
            t1 = d.wrapping_sub(br)
            br = b2r
            d = t2.wrapping_sub(m2)
            b2r = __p256_lt(t2, m2) | __p256_lt(d, br)
            t2 = d.wrapping_sub(br)
            br = b2r
            t3 = t3.wrapping_sub(m3).wrapping_sub(br)
        o[0] = t0
        o[1] = t1
        o[2] = t2
        o[3] = t3

def __p256_ge4(t0: uint64, t1: uint64, t2: uint64, t3: uint64, m: ptr[uint64]) -> bool:
    """Is the number of these limbs m or more?

    t0: the lowest limb.
    t1: the next.
    t2: the next.
    t3: the highest.
    m: the other number, 4 limbs.
    returns: true when t >= m.
    """
    unsafe:
        if t3 != m[3]:
            return t3 > m[3]
        if t2 != m[2]:
            return t2 > m[2]
        if t1 != m[1]:
            return t1 > m[1]
        return t0 >= m[0]

def __p256_ge(a: ptr[uint64], m: ptr[uint64]) -> bool:
    """Is a m or more?

    a: a number, 4 limbs.
    m: the other.
    returns: true when a >= m.
    """
    unsafe:
        return __p256_ge4(a[0], a[1], a[2], a[3], m)

def __p256_sub_raw(o: ptr[uint64], a: ptr[uint64], b: ptr[uint64]) -> uint64:
    """o = a - b mod 2^256 (o may be a or b).

    o: the difference.
    a: the first term.
    b: the one taken off.
    returns: the borrow, 1 when b > a.
    """
    var br: uint64 = 0
    unsafe:
        for i in range(4):
            var x = a[i]
            var y = b[i]
            var d = x.wrapping_sub(y)
            var nb = __p256_lt(x, y) | __p256_lt(d, br)
            o[i] = d.wrapping_sub(br)
            br = nb
    return br

def __p256_add_raw(o: ptr[uint64], a: ptr[uint64], b: ptr[uint64]) -> uint64:
    """o = a + b mod 2^256 (o may be a or b).

    o: the sum.
    a: the first term.
    b: the second.
    returns: the carry.
    """
    var c: uint64 = 0
    unsafe:
        for i in range(4):
            var s = a[i].wrapping_add(b[i])
            var nc = __p256_lt(s, b[i])
            s = s.wrapping_add(c)
            o[i] = s
            c = nc | __p256_lt(s, c)
    return c

def __p256_add(o: ptr[uint64], a: ptr[uint64], b: ptr[uint64], m: ptr[uint64]):
    """o = a + b mod m (a and b under m; o may be a or b).

    o: the sum.
    a: the first term.
    b: the second.
    m: the modulus.
    """
    var c = __p256_add_raw(o, a, b)
    if c != 0 or __p256_ge(o, m):
        __p256_sub_raw(o, o, m)

def __p256_sub(o: ptr[uint64], a: ptr[uint64], b: ptr[uint64], m: ptr[uint64]):
    """o = a - b mod m (a and b under m; o may be a or b).

    o: the difference.
    a: the first term.
    b: the one taken off.
    m: the modulus.
    """
    if __p256_sub_raw(o, a, b) != 0:
        __p256_add_raw(o, o, m)

def __p256_is_zero(a: ptr[uint64]) -> bool:
    """Is a zero?

    a: a number, 4 limbs.
    returns: true when every limb is zero.
    """
    unsafe:
        return (a[0] | a[1] | a[2] | a[3]) == 0

def __p256_eq(a: ptr[uint64], b: ptr[uint64]) -> bool:
    """Are a and b the same number?

    a: a number, 4 limbs.
    b: the other.
    returns: true when every limb is equal.
    """
    unsafe:
        return ((a[0] ^ b[0]) | (a[1] ^ b[1]) | (a[2] ^ b[2]) | (a[3] ^ b[3])) == 0

def __p256_copy(o: ptr[uint64], a: ptr[uint64], n: int):
    """o = a, n words.

    o: the copy.
    a: the words.
    n: the count.
    """
    unsafe:
        for i in range(n):
            o[i] = a[i]

def __p256_set(o: ptr[uint64], w: list[uint64]):
    """o = the limbs given.

    o: the number.
    w: its 4 limbs, least significant first.
    """
    unsafe:
        for i in range(4):
            o[i] = w[i]

def __p256_from_bytes(o: ptr[uint64], b: list[uint8], at: int):
    """o = the number of 32 big-endian bytes.

    o: the number, 4 limbs.
    b: the bytes.
    at: where the 32 start.
    """
    unsafe:
        for i in range(4):
            var x: uint64 = 0
            for j in range(8):
                x = (x << 8) | uint64(b[at + 8 * (3 - i) + j])
            o[i] = x

def __p256_to_bytes(a: ptr[uint64]) -> list[uint8]:
    """The 32 big-endian bytes of a number.

    a: the number, 4 limbs.
    returns: the bytes.
    """
    var out: list[uint8] = []
    unsafe:
        var i = 3
        while i >= 0:
            var x = a[i]
            var j = 7
            while j >= 0:
                out.append(uint8((x >> uint64(8 * j)) & 255))
                j -= 1
            i -= 1
    return out

def __p256_pow(
    o: ptr[uint64],
    a: ptr[uint64],
    e: list[uint64],
    m: ptr[uint64],
    minv: uint64,
    one: ptr[uint64],
):
    """o = a^e in Montgomery form, by squarings and products from the top
    bit (the exponent is public; o is not a).

    o: the power.
    a: the base, in Montgomery form.
    e: the exponent, 4 limbs.
    m: the modulus.
    minv: -1 / m mod 2^64.
    one: R mod m, 1 in Montgomery form.
    """
    __p256_copy(o, one, 4)
    var i = 255
    while i >= 0:
        __p256_mont_mul(o, o, o, m, minv)
        if ((e[i / 64] >> uint64(i % 64)) & 1) != 0:
            __p256_mont_mul(o, o, a, m, minv)
        i -= 1

def __p256_consts(k: ptr[uint64]):
    """The constants, 4 limbs each: 0 p, 4 n, 8 R^2 mod p, 12 R^2 mod n,
    16 R mod p (1 in Montgomery form), 20 b, 24 the base point G (X, Y,
    Z: 12 words), 36 R mod n, 40 zero; field elements in Montgomery form.

    k: 44 words.
    """
    unsafe:
        __p256_set(k, [0xffffffffffffffff, 0xffffffff, 0x0, 0xffffffff00000001])
        __p256_set(
            k.offset(4),
            [0xf3b9cac2fc632551, 0xbce6faada7179e84, 0xffffffffffffffff, 0xffffffff00000000],
        )
        __p256_set(k.offset(8), [0x3, 0xfffffffbffffffff, 0xfffffffffffffffe, 0x4fffffffd])
        __p256_set(
            k.offset(12),
            [0x83244c95be79eea2, 0x4699799c49bd6fa6, 0x2845b2392b6bec59, 0x66e12d94f3d95620],
        )
        __p256_set(k.offset(16), [0x1, 0xffffffff00000000, 0xffffffffffffffff, 0xfffffffe])
        __p256_set(
            k.offset(20),
            [0xd89cdf6229c4bddf, 0xacf005cd78843090, 0xe5a220abf7212ed6, 0xdc30061d04874834],
        )
        __p256_set(
            k.offset(24),
            [0x79e730d418a9143c, 0x75ba95fc5fedb601, 0x79fb732b77622510, 0x18905f76a53755c6],
        )
        __p256_set(
            k.offset(28),
            [0xddf25357ce95560a, 0x8b4ab8e4ba19e45c, 0xd2e88688dd21f325, 0x8571ff1825885d85],
        )
        __p256_set(k.offset(32), [0x1, 0xffffffff00000000, 0xffffffffffffffff, 0xfffffffe])
        __p256_set(k.offset(36), [0xc46353d039cdaaf, 0x4319055258e8617b, 0x0, 0xffffffff])
        __p256_set(k.offset(40), [0x0, 0x0, 0x0, 0x0])

def __p256_double(r: ptr[uint64], p: ptr[uint64], k: ptr[uint64], t: ptr[uint64]):
    """r = 2p (dbl-2001-b, a = -3; the point at infinity and a point of
    order 2 give Z = 0; r may be p).

    r: the double.
    p: the point.
    k: the constants (`__p256_consts`).
    t: 20 words of room.
    """
    unsafe:
        var d = t
        var g = t.offset(4)
        var be = t.offset(8)
        var al = t.offset(12)
        var u = t.offset(16)
        var x = p
        var y = p.offset(4)
        var z = p.offset(8)
        __p256_mont_mul(d, z, z, k, 1)
        __p256_mont_mul(g, y, y, k, 1)
        __p256_mont_mul(be, x, g, k, 1)
        __p256_sub(al, x, d, k)
        __p256_add(u, x, d, k)
        __p256_mont_mul(al, al, u, k, 1)
        __p256_add(u, al, al, k)
        __p256_add(al, u, al, k)
        # Z3 = (Y + Z)^2 - gamma - delta
        __p256_add(u, y, z, k)
        __p256_mont_mul(u, u, u, k, 1)
        __p256_sub(u, u, g, k)
        __p256_sub(r.offset(8), u, d, k)
        # X3 = alpha^2 - 8 beta
        __p256_add(be, be, be, k)
        __p256_add(be, be, be, k)
        __p256_add(u, be, be, k)
        __p256_mont_mul(r, al, al, k, 1)
        __p256_sub(r, r, u, k)
        # Y3 = alpha (4 beta - X3) - 8 gamma^2
        __p256_sub(u, be, r, k)
        __p256_mont_mul(u, al, u, k, 1)
        __p256_mont_mul(g, g, g, k, 1)
        __p256_add(g, g, g, k)
        __p256_add(g, g, g, k)
        __p256_add(g, g, g, k)
        __p256_sub(r.offset(4), u, g, k)

def __p256_add_points(
    r: ptr[uint64],
    p: ptr[uint64],
    q: ptr[uint64],
    k: ptr[uint64],
    t: ptr[uint64],
):
    """r = p + q (add-1998-cmo-2; the point at infinity on either side,
    p = q and p = -q taken apart; r may be p or q).

    r: the sum.
    p: the first point.
    q: the second.
    k: the constants (`__p256_consts`).
    t: 60 words of room.
    """
    unsafe:
        if __p256_is_zero(p.offset(8)):
            __p256_copy(r, q, 12)
            return
        if __p256_is_zero(q.offset(8)):
            __p256_copy(r, p, 12)
            return
        var z1z1 = t
        var z2z2 = t.offset(4)
        var u1 = t.offset(8)
        var u2 = t.offset(12)
        var s1 = t.offset(16)
        var s2 = t.offset(20)
        var h = t.offset(24)
        var rr = t.offset(28)
        var x3 = t.offset(32)
        var y3 = t.offset(36)
        __p256_mont_mul(z1z1, p.offset(8), p.offset(8), k, 1)
        __p256_mont_mul(z2z2, q.offset(8), q.offset(8), k, 1)
        __p256_mont_mul(u1, p, z2z2, k, 1)
        __p256_mont_mul(u2, q, z1z1, k, 1)
        __p256_mont_mul(s1, p.offset(4), q.offset(8), k, 1)
        __p256_mont_mul(s1, s1, z2z2, k, 1)
        __p256_mont_mul(s2, q.offset(4), p.offset(8), k, 1)
        __p256_mont_mul(s2, s2, z1z1, k, 1)
        __p256_sub(h, u2, u1, k)
        __p256_sub(rr, s2, s1, k)
        if __p256_is_zero(h):
            if __p256_is_zero(rr):
                __p256_double(r, p, k, t.offset(40))
            else:
                for i in range(12):
                    r[i] = 0
            return
        var hh = z1z1
        var hhh = z2z2
        var v = u2
        var zz = s2
        __p256_mont_mul(hh, h, h, k, 1)
        __p256_mont_mul(hhh, h, hh, k, 1)
        __p256_mont_mul(v, u1, hh, k, 1)
        __p256_mont_mul(zz, p.offset(8), q.offset(8), k, 1)
        __p256_mont_mul(zz, zz, h, k, 1)
        # X3 = rr^2 - HHH - 2V
        __p256_mont_mul(x3, rr, rr, k, 1)
        __p256_sub(x3, x3, hhh, k)
        __p256_sub(x3, x3, v, k)
        __p256_sub(x3, x3, v, k)
        # Y3 = rr (V - X3) - S1 HHH
        __p256_sub(y3, v, x3, k)
        __p256_mont_mul(y3, rr, y3, k, 1)
        __p256_mont_mul(s1, s1, hhh, k, 1)
        __p256_sub(y3, y3, s1, k)
        __p256_copy(r, x3, 4)
        __p256_copy(r.offset(4), y3, 4)
        __p256_copy(r.offset(8), zz, 4)

def __p256_rhs(o: ptr[uint64], x: ptr[uint64], k: ptr[uint64]):
    """o = x^3 - 3x + b, the curve's right side (Montgomery form; o is not
    x).

    o: the result.
    x: the abscissa.
    k: the constants (`__p256_consts`).
    """
    unsafe:
        __p256_mont_mul(o, x, x, k, 1)
        __p256_mont_mul(o, o, x, k, 1)
        __p256_sub(o, o, x, k)
        __p256_sub(o, o, x, k)
        __p256_sub(o, o, x, k)
        __p256_add(o, o, k.offset(20), k)

def __p256_point(o: ptr[uint64], public: list[uint8], k: ptr[uint64]) -> bool:
    """Read a SEC1 public key, uncompressed (65 bytes, 0x04 X Y) or
    compressed (33 bytes, 0x02 or 0x03 by the parity of Y, then X), into a
    Jacobian point with Z = 1 (Montgomery form).

    o: the point, 12 words.
    public: the encoding.
    k: the constants (`__p256_consts`).
    returns: false for another length or first byte, a coordinate of p or
    more, a point not on the curve.
    """
    var ok = true
    unsafe:
        var t: ptr[uint64] = alloc(8)
        var x = o
        var y = o.offset(4)
        if len(public) == 65 and public[0] == 4:
            __p256_from_bytes(x, public, 1)
            __p256_from_bytes(y, public, 33)
            if __p256_ge(x, k) or __p256_ge(y, k):
                ok = false
            else:
                __p256_mont_mul(x, x, k.offset(8), k, 1)
                __p256_mont_mul(y, y, k.offset(8), k, 1)
                __p256_rhs(t, x, k)
                __p256_mont_mul(t.offset(4), y, y, k, 1)
                ok = __p256_eq(t, t.offset(4))
        elif len(public) == 33 and (public[0] == 2 or public[0] == 3):
            __p256_from_bytes(x, public, 1)
            if __p256_ge(x, k):
                ok = false
            else:
                __p256_mont_mul(x, x, k.offset(8), k, 1)
                __p256_rhs(t, x, k)
                # p = 3 mod 4: the root is rhs^((p + 1) / 4), when there is one
                __p256_pow(
                    y,
                    t,
                    [0x0, 0x40000000, 0x4000000000000000, 0x3fffffffc0000000],
                    k,
                    1,
                    k.offset(16),
                )
                __p256_mont_mul(t.offset(4), y, y, k, 1)
                if __p256_eq(t, t.offset(4)):
                    # the parity of y itself, out of Montgomery form
                    __p256_set(t.offset(4), [0x1, 0x0, 0x0, 0x0])
                    __p256_mont_mul(t, y, t.offset(4), k, 1)
                    if (t[0] & 1) != uint64(public[0] & 1):
                        __p256_sub(y, k.offset(40), y, k)
                else:
                    ok = false
        else:
            ok = false
        __p256_copy(o.offset(8), k.offset(16), 4)
        t.free()
    return ok

def __p256_nibble(a: ptr[uint64], i: int) -> int:
    """A number's 4-bit digit.

    a: the number, 4 limbs.
    i: the digit's place, 0 to 63.
    returns: the digit.
    """
    unsafe:
        return int((a[i / 16] >> uint64(4 * (i % 16))) & 15)

def __p256_table(tb: ptr[uint64], p: ptr[uint64], k: ptr[uint64], t: ptr[uint64]):
    """The multiples 0 p to 15 p, 12 words each.

    tb: 192 words.
    p: the point.
    k: the constants (`__p256_consts`).
    t: 60 words of room.
    """
    unsafe:
        for i in range(12):
            tb[i] = 0
        __p256_copy(tb.offset(12), p, 12)
        for j in range(2, 16):
            __p256_add_points(tb.offset(12 * j), tb.offset(12 * (j - 1)), p, k, t)

def __p256_double_mul(
    o: ptr[uint64],
    a: ptr[uint64],
    q: ptr[uint64],
    b: ptr[uint64],
    k: ptr[uint64],
):
    """o = a G + b q, for public scalars (Shamir's trick over 4-bit
    windows; the digits index the tables).

    o: the point, 12 words.
    a: the base point's scalar, 4 limbs.
    q: the other point.
    b: its scalar, 4 limbs.
    k: the constants (`__p256_consts`).
    """
    unsafe:
        var m: ptr[uint64] = alloc(444)
        var tg = m
        var tq = m.offset(192)
        var t = m.offset(384)
        __p256_table(tg, k.offset(24), k, t)
        __p256_table(tq, q, k, t)
        for i in range(12):
            o[i] = 0
        var i = 63
        while i >= 0:
            if i != 63:
                for j in range(4):
                    __p256_double(o, o, k, t)
            __p256_add_points(o, o, tg.offset(12 * __p256_nibble(a, i)), k, t)
            __p256_add_points(o, o, tq.offset(12 * __p256_nibble(b, i)), k, t)
            i -= 1
        m.free()

def __p256_verify_rs(public: list[uint8], msg: list[uint8], sig: list[uint8], at: int) -> bool:
    """Is (r, s) the public key's signature on the message? r and s are
    32 big-endian bytes each, from sig[at].

    public: the SEC1 public key.
    msg: the message.
    sig: the bytes holding r then s.
    at: where r starts.
    returns: true when it verifies.
    """
    var ok = false
    unsafe:
        var k: ptr[uint64] = alloc(44)
        var m: ptr[uint64] = alloc(52)
        __p256_consts(k)
        var n = k.offset(4)
        var nv: uint64 = 0xccd1c8aaee00bc4f
        var r = m
        var s = m.offset(4)
        var e = m.offset(8)
        var w = m.offset(12)
        var u = m.offset(16)
        var q = m.offset(20)
        var x = m.offset(32)
        var pt = m.offset(40)
        __p256_from_bytes(r, sig, at)
        __p256_from_bytes(s, sig, at + 32)
        var in_range = not __p256_is_zero(r) and not __p256_is_zero(s)
        in_range = in_range and not __p256_ge(r, n) and not __p256_ge(s, n)
        if in_range and __p256_point(q, public, k):
            # e = SHA-256(msg) as a number, under 2^256 < 2n: n taken off once
            __p256_from_bytes(e, sha256(msg), 0)
            if __p256_ge(e, n):
                __p256_sub_raw(e, e, n)
            # w = 1 / s mod n by Fermat, in Montgomery form; e w and r w come
            # out of it in plain form
            __p256_mont_mul(x, s, k.offset(12), n, nv)
            __p256_pow(
                w,
                x,
                [0xf3b9cac2fc63254f, 0xbce6faada7179e84, 0xffffffffffffffff, 0xffffffff00000000],
                n,
                nv,
                k.offset(36),
            )
            __p256_mont_mul(u, e, w, n, nv)
            __p256_mont_mul(w, r, w, n, nv)
            __p256_double_mul(pt, u, q, w, k)
            if not __p256_is_zero(pt.offset(8)):
                # x(R) mod n = r, without an inverse: X = x Z^2 for x = r
                # or, when it is under p, x = r + n
                __p256_mont_mul(u, pt.offset(8), pt.offset(8), k, 1)
                __p256_mont_mul(x, r, k.offset(8), k, 1)
                __p256_mont_mul(x, x, u, k, 1)
                ok = __p256_eq(x, pt)
                if not ok and __p256_add_raw(e, r, n) == 0 and not __p256_ge(e, k):
                    __p256_mont_mul(x, e, k.offset(8), k, 1)
                    __p256_mont_mul(x, x, u, k, 1)
                    ok = __p256_eq(x, pt)
        m.free()
        k.free()
    return ok

def p256_verify(public: list[uint8], msg: list[uint8], sig: list[uint8]) -> bool:
    """Is a signature the public key's ECDSA signature on the message,
    over P-256 with SHA-256 (ES256)? The signature is r then s, 32
    big-endian bytes each (IEEE P1363, JOSE's and COSE's form). False for
    an r or an s out of [1, n - 1], a public key that is not a point on
    the curve or not 65 or 33 bytes, and a signature that is not 64
    bytes.

    public: the SEC1 public key: uncompressed (65 bytes, 0x04, X, Y) or
        compressed (33 bytes, 0x02 or 0x03, X).
    msg: the message (hashed here with SHA-256).
    sig: the 64-byte signature.
    returns: true when it verifies.
    """
    if len(sig) != 64:
        return false
    return __p256_verify_rs(public, msg, sig, 0)

def __p256_der_int(der: list[uint8], at: int, out: var list[uint8]) -> int:
    """Read a DER INTEGER of a P-256 signature: positive, minimal, at most
    33 bytes (a 0x00 before a byte of 0x80 or more), its value written as
    32 big-endian bytes.

    der: the encoding.
    at: where the INTEGER's tag is.
    out: 32 bytes for the value.
    returns: the position after it, or -1 when it is not such an INTEGER.
    """
    if at + 2 > len(der) or der[at] != 0x02:
        return -1
    var l = int(der[at + 1])
    var start = at + 2
    if l == 0 or l > 33 or start + l > len(der):
        return -1
    if (der[start] & 0x80) != 0:
        return -1
    if l > 1 and der[start] == 0 and (der[start + 1] & 0x80) == 0:
        return -1
    if l == 33:
        if der[start] != 0:
            return -1
        start += 1
        l = 32
    for i in range(32):
        out[i] = 0
    for i in range(l):
        out[32 - l + i] = der[start + i]
    return start + l

def p256_verify_der(public: list[uint8], msg: list[uint8], der_sig: list[uint8]) -> bool:
    """`p256_verify` with the signature in ASN.1 DER (a SEQUENCE of the
    two INTEGERs r and s: X.509's, TLS's and WebAuthn's form), read
    strictly: false for any other encoding (a long or indefinite length,
    a negative or non-minimal integer, an integer of more than 33 bytes,
    bytes after the SEQUENCE).

    public: the SEC1 public key (65 or 33 bytes).
    msg: the message.
    der_sig: the DER signature.
    returns: true when it verifies.
    """
    var n = len(der_sig)
    if n < 8 or der_sig[0] != 0x30 or der_sig[1] >= 0x80 or int(der_sig[1]) != n - 2:
        return false
    var rs: list[uint8] = [uint8(0)] * 64
    var r: list[uint8] = [uint8(0)] * 32
    var at = __p256_der_int(der_sig, 2, r)
    if at < 0:
        return false
    var s: list[uint8] = [uint8(0)] * 32
    at = __p256_der_int(der_sig, at, s)
    if at != n:
        return false
    for i in range(32):
        rs[i] = r[i]
        rs[32 + i] = s[i]
    return __p256_verify_rs(public, msg, rs, 0)

def p256_public_key_from_xy(x: list[uint8], y: list[uint8]) -> list[uint8] throws ValueError:
    """The uncompressed SEC1 public key (65 bytes: 0x04, x, y) of a point
    given by its coordinates (a COSE or JWK key's x and y), checked to be
    on P-256.

    x: the abscissa, 32 big-endian bytes.
    y: the ordinate, 32 big-endian bytes.
    returns: the 65-byte key `p256_verify` takes.
    throws ValueError: a coordinate is not 32 bytes, or the point is not
        on the curve.
    """
    if len(x) != 32 or len(y) != 32:
        raise ValueError(
            f"p256_public_key_from_xy: coordinates of {len(x)} and {len(y)} bytes, not 32",
        )
    var public: list[uint8] = [uint8(4)]
    for b in x:
        public.append(b)
    for b in y:
        public.append(b)
    var ok = false
    unsafe:
        var k: ptr[uint64] = alloc(44)
        var q: ptr[uint64] = alloc(12)
        __p256_consts(k)
        ok = __p256_point(q, public, k)
        q.free()
        k.free()
    if not ok:
        raise ValueError("p256_public_key_from_xy: the point is not on P-256")
    return public
