# names: __x25519_public __x25519
# calls: tls13_chacha
"""X25519 (RFC 7748): a secret shared through two public keys.

A number modulo p = 2^255 - 19 is five parts of 51 bits, in memory. Those that come out of a
product are 2^51 at most, and those that go into one may have 53 bits, so that a sum or a
difference of two products goes into the next one as it is. Nothing branches on a secret, nor
reads memory at an address that it gives: the ladder takes the same steps for every key, and
exchanges its points through a mask.

Experimental, and for `--target aarch64-edios` alone: see runtime/std/tls13.pat.
"""

__X25519_KEY = 32
__X25519_PART: uint64 = 0x7ffffffffffff
# the numbers that the ladder works on, and their bytes
__X25519_NUMBERS = 16
__X25519_ROOM = 640

def __x25519_lows(
    a0: uint64,
    b0: uint64,
    a1: uint64,
    b1: uint64,
    a2: uint64,
    b2: uint64,
    a3: uint64,
    b3: uint64,
    a4: uint64,
    b4: uint64,
) -> uint64:
    """Add up the 51 low bits of five products.

    a0: a factor under 2^53.
    b0: the one it goes with, under 2^58.
    a1: the same.
    b1: the same.
    a2: the same.
    b2: the same.
    a3: the same.
    b3: the same.
    a4: the same.
    b4: the same.
    returns: the sum, under 2^54.
    """
    first = (a0.wrapping_mul(b0) & __X25519_PART).wrapping_add(a1.wrapping_mul(b1) & __X25519_PART)
    second = (a2.wrapping_mul(b2) & __X25519_PART).wrapping_add(a3.wrapping_mul(b3) & __X25519_PART)
    return first.wrapping_add(second).wrapping_add(a4.wrapping_mul(b4) & __X25519_PART)

def __x25519_over(a: uint64, b: uint64) -> uint64:
    """Take what a product has past its 51 low bits.

    a: a factor under 2^53.
    b: the other, under 2^58.
    returns: a b / 2^51.
    """
    return (a << 7).mul_high(b << 6)

def __x25519_highs(
    a0: uint64,
    b0: uint64,
    a1: uint64,
    b1: uint64,
    a2: uint64,
    b2: uint64,
    a3: uint64,
    b3: uint64,
    a4: uint64,
    b4: uint64,
) -> uint64:
    """Add up what five products have past their 51 low bits.

    a0: a factor under 2^53.
    b0: the one it goes with, under 2^58.
    a1: the same.
    b1: the same.
    a2: the same.
    b2: the same.
    a3: the same.
    b3: the same.
    a4: the same.
    b4: the same.
    returns: the sum, under 2^63.
    """
    first = __x25519_over(a0, b0).wrapping_add(__x25519_over(a1, b1))
    second = __x25519_over(a2, b2).wrapping_add(__x25519_over(a3, b3))
    return first.wrapping_add(second).wrapping_add(__x25519_over(a4, b4))

def __x25519_multiply(out: ptr[uint64], a: ptr[uint64], b: ptr[uint64]):
    """Multiply modulo p.

    out: the product, which may take a factor's place.
    a: a factor.
    b: the other.
    """
    unsafe:
        a0 = a[0]
        a1 = a[1]
        a2 = a[2]
        a3 = a[3]
        a4 = a[4]
        b0 = b[0]
        b1 = b[1]
        b2 = b[2]
        b3 = b[3]
        b4 = b[4]
        # 2^255 is 19: what goes past the top comes back at the bottom 19 times
        c1 = b1.wrapping_mul(19)
        c2 = b2.wrapping_mul(19)
        c3 = b3.wrapping_mul(19)
        c4 = b4.wrapping_mul(19)
        low0 = __x25519_lows(a0, b0, a1, c4, a2, c3, a3, c2, a4, c1)
        low1 = __x25519_lows(a0, b1, a1, b0, a2, c4, a3, c3, a4, c2)
        low2 = __x25519_lows(a0, b2, a1, b1, a2, b0, a3, c4, a4, c3)
        low3 = __x25519_lows(a0, b3, a1, b2, a2, b1, a3, b0, a4, c4)
        low4 = __x25519_lows(a0, b4, a1, b3, a2, b2, a3, b1, a4, b0)
        high0 = __x25519_highs(a0, b0, a1, c4, a2, c3, a3, c2, a4, c1)
        high1 = __x25519_highs(a0, b1, a1, b0, a2, c4, a3, c3, a4, c2)
        high2 = __x25519_highs(a0, b2, a1, b1, a2, b0, a3, c4, a4, c3)
        high3 = __x25519_highs(a0, b3, a1, b2, a2, b1, a3, b0, a4, c4)
        high4 = __x25519_highs(a0, b4, a1, b3, a2, b2, a3, b1, a4, b0)
        r0 = low0.wrapping_add(high4.wrapping_mul(19))
        r1 = low1.wrapping_add(high0).wrapping_add(r0 >> 51)
        r2 = low2.wrapping_add(high1).wrapping_add(r1 >> 51)
        r3 = low3.wrapping_add(high2).wrapping_add(r2 >> 51)
        r4 = low4.wrapping_add(high3).wrapping_add(r3 >> 51)
        last = (r0 & __X25519_PART).wrapping_add((r4 >> 51).wrapping_mul(19))
        out[0] = last & __X25519_PART
        out[1] = (r1 & __X25519_PART).wrapping_add(last >> 51)
        out[2] = r2 & __X25519_PART
        out[3] = r3 & __X25519_PART
        out[4] = r4 & __X25519_PART

def __x25519_square(out: ptr[uint64], a: ptr[uint64], times: int):
    """Square a number, again and again.

    out: the result, which may take the number's place.
    a: the number.
    times: how many times, 1 or more.
    """
    __x25519_multiply(out, a, a)
    for _ in range(1, times):
        __x25519_multiply(out, out, out)

def __x25519_add(out: ptr[uint64], a: ptr[uint64], b: ptr[uint64]):
    """Add two products.

    out: the sum.
    a: a term.
    b: the other.
    """
    unsafe:
        for i in range(5):
            out[i] = a[i].wrapping_add(b[i])

def __x25519_subtract(out: ptr[uint64], a: ptr[uint64], b: ptr[uint64]):
    """Take a product from another: 2p is added, which keeps every part above zero.

    out: the difference.
    a: what it is taken from.
    b: what is taken.
    """
    unsafe:
        out[0] = a[0].wrapping_add(0xfffffffffffda).wrapping_sub(b[0])
        for i in range(1, 5):
            out[i] = a[i].wrapping_add(0xffffffffffffe).wrapping_sub(b[i])

def __x25519_exchange(a: ptr[uint64], b: ptr[uint64], mask: uint64):
    """Exchange two numbers or leave them, by the same steps.

    a: a number.
    b: the other.
    mask: all ones to exchange them, or 0.
    """
    unsafe:
        for i in range(5):
            x = mask & (a[i] ^ b[i])
            a[i] = a[i] ^ x
            b[i] = b[i] ^ x

def __x25519_invert(out: ptr[uint64], a: ptr[uint64], t: ptr[uint64]):
    """Compute 1 / a, which is a^(p - 2): 2^255 - 21 is 250 ones in a row, then 01011.

    out: the inverse; 0 when a is 0.
    a: the number.
    t: room for three numbers.
    """
    unsafe:
        var u = t.offset(5)
        var a11 = t.offset(10)
        # a^11, then a^(2^n - 1) for n of 5, 10, 20, 40, 50, 100, 200 and 250
        __x25519_square(t, a, 1)
        __x25519_square(u, t, 2)
        __x25519_multiply(out, u, a)
        __x25519_multiply(a11, out, t)
        __x25519_square(u, a11, 1)
        __x25519_multiply(out, u, out)
        __x25519_square(u, out, 5)
        __x25519_multiply(t, u, out)
        __x25519_square(u, t, 10)
        __x25519_multiply(out, u, t)
        __x25519_square(u, out, 20)
        __x25519_multiply(u, u, out)
        __x25519_square(u, u, 10)
        __x25519_multiply(t, u, t)
        __x25519_square(u, t, 50)
        __x25519_multiply(out, u, t)
        __x25519_square(u, out, 100)
        __x25519_multiply(u, u, out)
        __x25519_square(u, u, 50)
        __x25519_multiply(u, u, t)
        __x25519_square(u, u, 5)
        __x25519_multiply(out, u, a11)

def __x25519_load(out: ptr[uint64], bytes: ptr[uint64]):
    """Read a number: 255 bits, the 256th is ignored (RFC 7748, section 5).

    out: the number.
    bytes: its four words.
    """
    unsafe:
        out[0] = bytes[0] & __X25519_PART
        out[1] = ((bytes[0] >> 51) | (bytes[1] << 13)) & __X25519_PART
        out[2] = ((bytes[1] >> 38) | (bytes[2] << 26)) & __X25519_PART
        out[3] = ((bytes[2] >> 25) | (bytes[3] << 39)) & __X25519_PART
        out[4] = (bytes[3] >> 12) & __X25519_PART

def __x25519_store(out: ptr[uint64], a: ptr[uint64]):
    """Write a number as the least one that equals it modulo p.

    out: its four words.
    a: the number, a product; it is changed.
    """
    unsafe:
        # a product is under 2p; with 19 more it reaches 2^255 when it is p or more: p is
        # then taken off
        var more = a[0].wrapping_add(19) >> 51
        for i in range(1, 5):
            more = a[i].wrapping_add(more) >> 51
        a[0] = a[0].wrapping_add(more.wrapping_mul(19))
        for i in range(4):
            a[i + 1] = a[i + 1].wrapping_add(a[i] >> 51)
            a[i] = a[i] & __X25519_PART
        a[4] = a[4] & __X25519_PART
        out[0] = a[0] | (a[1] << 51)
        out[1] = (a[1] >> 13) | (a[2] << 38)
        out[2] = (a[2] >> 26) | (a[3] << 25)
        out[3] = (a[3] >> 39) | (a[4] << 12)

def __x25519_ladder(out: ptr[uint64], secret: ptr[uint64], point: ptr[uint64], t: ptr[uint64]):
    """Multiply a point by a secret: RFC 7748's ladder, with its names.

    out: the result's four words.
    secret: the secret's, its fixed bits set.
    point: the point's.
    t: room for __X25519_NUMBERS numbers, all zeros.
    """
    unsafe:
        var x1 = t
        var x2 = t.offset(5)
        var z2 = t.offset(10)
        var x3 = t.offset(15)
        var z3 = t.offset(20)
        var a = t.offset(25)
        var aa = t.offset(30)
        var b = t.offset(35)
        var bb = t.offset(40)
        var e = t.offset(45)
        var da = t.offset(50)
        var cb = t.offset(55)
        var a24 = t.offset(60)
        __x25519_load(x1, point)
        __x25519_load(x3, point)
        x2[0] = 1
        z3[0] = 1
        a24[0] = 121665
        var swapped: uint64 = 0
        for i in range(254, -1, -1):
            bit = (secret[i // 64] >> uint64(i % 64)) & 1
            mask = (swapped ^ bit).wrapping_neg()
            swapped = bit
            __x25519_exchange(x2, x3, mask)
            __x25519_exchange(z2, z3, mask)
            __x25519_add(a, x2, z2)
            __x25519_subtract(b, x2, z2)
            # e serves for c, then for d
            __x25519_add(e, x3, z3)
            __x25519_multiply(cb, e, b)
            __x25519_subtract(e, x3, z3)
            __x25519_multiply(da, e, a)
            __x25519_square(aa, a, 1)
            __x25519_square(bb, b, 1)
            __x25519_add(a, da, cb)
            __x25519_square(x3, a, 1)
            __x25519_subtract(a, da, cb)
            __x25519_square(a, a, 1)
            __x25519_multiply(z3, a, x1)
            __x25519_multiply(x2, aa, bb)
            __x25519_subtract(e, aa, bb)
            __x25519_multiply(b, e, a24)
            __x25519_add(b, b, aa)
            __x25519_multiply(z2, e, b)
        # the secret's last bit is 0: every point is back in its place
        __x25519_invert(a, z2, t.offset(65))
        __x25519_multiply(x2, x2, a)
        __x25519_store(out, x2)

def __x25519_compute(secret: list[uint8], point: list[uint8]) -> list[uint8]:
    """Multiply a point by a secret: the function X25519 of RFC 7748.

    secret: 32 bytes.
    point: 32 bytes.
    returns: 32 bytes, all zeros for a point of small order.
    """
    unsafe:
        var t: ptr[uint64] = alloc(5 * __X25519_NUMBERS)
        var words: ptr[uint64] = alloc(12)
        var bytes: ptr[uint8] = ptr_at(words.addr())
        __chacha_put(bytes, 0, secret, 0, __X25519_KEY)
        __chacha_put(bytes, __X25519_KEY, point, 0, __X25519_KEY)
        # a multiple of 8, with the bit 254 for its highest
        bytes[0] = bytes[0] & 248
        bytes[31] = (bytes[31] & 127) | 64
        __x25519_ladder(words.offset(8), words, words.offset(4), t)
        out = bytes.offset(2 * __X25519_KEY).to_bytes(__X25519_KEY)
        __chacha_erase(ptr_at(t.addr()), __X25519_ROOM)
        __chacha_erase(bytes, 3 * __X25519_KEY)
        t.free()
        words.free()
        return out

def __x25519_public(secret: list[uint8]) -> list[uint8]:
    """Compute the public key of a secret.

    secret: 32 random bytes.
    returns: 32 bytes.
    """
    if len(secret) != __X25519_KEY:
        panic("ValueError: a secret of X25519 is 32 bytes")
    # the curve's base point
    var base: list[uint8] = [0] * __X25519_KEY
    base[0] = 9
    return __x25519_compute(secret, base)

def __x25519(secret: list[uint8], public: list[uint8]) -> Option[list[uint8]]:
    """Compute the secret shared with the owner of a public key.

    secret: this end's 32 bytes.
    public: the other end's 32 bytes, whatever they are.
    returns: 32 bytes; None when they are all zeros, which a public key of small order gives
        for every secret (RFC 8446, section 7.4.2).
    """
    if len(secret) != __X25519_KEY:
        panic("ValueError: a secret of X25519 is 32 bytes")
    if len(public) != __X25519_KEY:
        panic("ValueError: a public key of X25519 is 32 bytes")
    shared = __x25519_compute(secret, public)
    var bits: uint8 = 0
    for byte in shared:
        bits = bits | byte
    if bits == 0:
        return None
    return Some(move shared)
