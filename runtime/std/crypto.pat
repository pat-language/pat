# names: sha256 sha256_hex hmac_sha256 blake2b argon2 argon2id_hash argon2_verify b64encode b64decode urlsafe_b64encode urlsafe_b64decode b64encode_nopad b64decode_nopad urlsafe_b64encode_nopad urlsafe_b64decode_nopad hexlify unhexlify random_bytes compare_digest encode_utf8 decode_utf8 decode_utf8_lossy
# calls: fmt
"""std.crypto: hashes, MACs, password hashing, base64, OS randomness.

Bytes are `list[uint8]` (Python's `bytes`); text is `str`, its UTF-8
bytes through `encode_utf8` and back through `decode_utf8`. Each
function gives the bytes its reference gives: hashlib (`sha256`,
`blake2b`), hmac, base64 and binascii, argon2-cffi / pwdlib (Argon2,
RFC 9106 version 0x13). Pure pat: the hot loops (Argon2's compression,
the hashes' rounds) run over `ptr` memory inside `unsafe`, the same in
the interpreter and every compiled mode.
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
