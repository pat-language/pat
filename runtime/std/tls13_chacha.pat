# names: __CHACHA_TAG __chacha_whole __chacha_put __chacha_erase __chacha_same __chacha_seal __chacha_open
"""ChaCha20-Poly1305 (RFC 8439): text sealed under a key, and opened.

Nothing here branches on a key, on a text in clear or on what is made from them, nor reads
memory at an address that they give. Arithmetic on them is the wrapping one: the checked one
branches.

Experimental, and for `--target aarch64-edios` alone: see runtime/std/tls13.pat.
"""

__CHACHA_KEY = 32
__CHACHA_NONCE = 12
__CHACHA_TAG = 16
# bytes of the stream made at once: four blocks of 64
__CHACHA_STRETCH = 256

# "expand 32-byte k"
__CHACHA_CONSTANTS: list[uint32] = [0x61707865, 0x3320646e, 0x79622d32, 0x6b206574]
# the state's bytes, with room for a stretch
__CHACHA_STATE = 512
__CHACHA_ONES: uint32 = 0xffffffff

__CHACHA_LOW_26: uint64 = 0x3ffffff
__CHACHA_LOW_32: uint64 = 0xffffffff

def __chacha_whole(count: int, unit: int) -> int:
    """Round up to whole units.

    count: how many bytes.
    unit: a unit's.
    returns: the bytes of the units that hold them.
    """
    return (count + unit - 1) // unit * unit

def __chacha_put(to: ptr[uint8], at: int, bytes: list[uint8], first: int, count: int):
    """Copy bytes of a list into raw memory.

    to: the memory.
    at: where the first one goes.
    bytes: the list.
    first: where the first one is in it.
    count: how many.
    """
    unsafe:
        for i in range(count):
            # the compiler is told that this changes no list, or it reads the list's place
            # again each time
            to.set_data(at + i, bytes[first + i])

def __chacha_erase(bytes: ptr[uint8], count: int):
    """Write zeros over a secret: volatile, or the compiler would leave them out before a free.

    bytes: where it is, at a multiple of 8.
    count: its bytes, a multiple of 8.
    """
    unsafe:
        var words: ptr[uint64] = ptr_at(bytes.addr())
        for i in range(count // 8):
            words.write_volatile(i, 0)

def __chacha_same(mine: ptr[uint8], bytes: list[uint8], at: int, count: int) -> bool:
    """Compare a tag with the one received, in a time that does not say where they differ.

    mine: the tag.
    bytes: what holds the other.
    at: where it is in it.
    count: a tag's bytes.
    returns: whether they are equal.
    """
    var differences: uint8 = 0
    unsafe:
        for i in range(count):
            differences = differences | (mine[i] ^ bytes[at + i])
    return differences == 0

def __chacha_new_state(key: list[uint8], nonce: list[uint8]) -> ptr[uint8]:
    """Set out the cipher's state: four rows of four words, for four blocks side by side.

    key: the key.
    nonce: the nonce.
    returns: the rows, and room for a stretch of the stream: __CHACHA_STATE bytes to erase and
        free.
    """
    unsafe:
        var state: ptr[uint8] = alloc(__CHACHA_STATE)
        var words: ptr[uint32] = ptr_at(state.addr())
        for block in range(4):
            for i in range(4):
                words[4 * block + i] = __CHACHA_CONSTANTS[i]
            __chacha_put(state, 64 + 16 * block, key, 0, 16)
            __chacha_put(state, 128 + 16 * block, key, 16, 16)
            # the row's first word is the block's number
            __chacha_put(state, 196 + 16 * block, nonce, 0, __CHACHA_NONCE)
        return state

def __chacha_lasts(count: int) -> simd[uint32, 16]:
    """Choose the last words of each block's four.

    count: how many: 1, 2 or 3.
    returns: a mask, ones in their places.
    """
    var every: simd[uint32, 16] = simd(__CHACHA_ONES)
    last = every.shift_lanes(15)
    one = last | last.shift_lanes(-4) | last.shift_lanes(-8) | last.shift_lanes(-12)
    if count == 1:
        return one
    two = one | one.shift_lanes(-1)
    if count == 2:
        return two
    return two | one.shift_lanes(-2)

def __chacha_stream(state: ptr[uint8], first: int, bytes: ptr[uint8], stretches: int):
    """Mix the cipher's stream into bytes.

    state: the cipher's, from `__chacha_new_state`.
    first: the number of the stream's block to start with.
    bytes: the bytes, at a multiple of 16.
    stretches: how many times __CHACHA_STRETCH bytes.
    """
    unsafe:
        var rows: ptr[simd[uint32, 16]] = ptr_at(state.addr())
        var made: ptr[simd[uint32, 4]] = ptr_at(state.addr() + __CHACHA_STRETCH)
        var out: ptr[simd[uint32, 4]] = ptr_at(bytes.addr())
        var numbers: ptr[uint32] = ptr_at(state.addr() + 192)
        for block in range(4):
            numbers[4 * block] = uint32(first + block)
        last_1 = __chacha_lasts(1)
        last_2 = __chacha_lasts(2)
        last_3 = __chacha_lasts(3)
        first_1 = last_3 ^ __CHACHA_ONES
        first_2 = last_2 ^ __CHACHA_ONES
        first_3 = last_1 ^ __CHACHA_ONES
        for stretch in range(stretches):
            var a = rows[0]
            var b = rows[1]
            var c = rows[2]
            var d = rows[3]
            for _ in range(10):
                # the columns
                a = a + b
                d = (d ^ a).rotate_left(16)
                c = c + d
                b = (b ^ c).rotate_left(12)
                a = a + b
                d = (d ^ a).rotate_left(8)
                c = c + d
                b = (b ^ c).rotate_left(7)
                # the diagonals: the rows turn by 1, 2 and 3 places, which makes them
                # columns, and back
                b = (b.shift_lanes(-1) & first_3) | (b.shift_lanes(3) & last_1)
                c = (c.shift_lanes(-2) & first_2) | (c.shift_lanes(2) & last_2)
                d = (d.shift_lanes(-3) & first_1) | (d.shift_lanes(1) & last_3)
                a = a + b
                d = (d ^ a).rotate_left(16)
                c = c + d
                b = (b ^ c).rotate_left(12)
                a = a + b
                d = (d ^ a).rotate_left(8)
                c = c + d
                b = (b ^ c).rotate_left(7)
                b = (b.shift_lanes(-3) & first_1) | (b.shift_lanes(1) & last_3)
                c = (c.shift_lanes(-2) & first_2) | (c.shift_lanes(2) & last_2)
                d = (d.shift_lanes(-1) & first_3) | (d.shift_lanes(3) & last_1)
            rows[4] = a + rows[0]
            rows[5] = b + rows[1]
            rows[6] = c + rows[2]
            rows[7] = d + rows[3]
            rows[3] = rows[3] + (first_1 & uint32(4))
            for block in range(4):
                for row in range(4):
                    at = 16 * stretch + 4 * block + row
                    out[at] = out[at] ^ made[4 * row + block]

def __chacha_products(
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
    """Add up five products.

    a0: a factor under 2^28.
    b0: the one it goes with, under 2^29.
    a1: the same.
    b1: the same.
    a2: the same.
    b2: the same.
    a3: the same.
    b3: the same.
    a4: the same.
    b4: the same.
    returns: a0 b0 + a1 b1 + a2 b2 + a3 b3 + a4 b4.
    """
    first = a0.wrapping_mul(b0).wrapping_add(a1.wrapping_mul(b1))
    return first.wrapping_add(a2.wrapping_mul(b2)).wrapping_add(a3.wrapping_mul(b3)).wrapping_add(
        a4.wrapping_mul(b4),
    )

def __chacha_authenticate(pad: ptr[uint8], bytes: ptr[uint8], blocks: int, tag: ptr[uint8]):
    """Poly1305 over whole blocks: a number of 130 bits, held as five of 26.

    pad: the 32 bytes that serve once: what multiplies, and what is added at the end.
    bytes: the message, at a multiple of 8.
    blocks: how many times 16 bytes.
    tag: where the 16 bytes of the tag go.
    """
    unsafe:
        var key: ptr[uint64] = ptr_at(pad.addr())
        var words: ptr[uint64] = ptr_at(bytes.addr())
        low = key[0] & 0x0ffffffc0fffffff
        high = key[1] & 0x0ffffffc0ffffffc
        r0 = low & __CHACHA_LOW_26
        r1 = (low >> 26) & __CHACHA_LOW_26
        r2 = ((low >> 52) | (high << 12)) & __CHACHA_LOW_26
        r3 = (high >> 14) & __CHACHA_LOW_26
        r4 = high >> 40
        # 2^130 is 5: what goes past the top comes back at the bottom five times
        s1 = r1.wrapping_mul(5)
        s2 = r2.wrapping_mul(5)
        s3 = r3.wrapping_mul(5)
        s4 = r4.wrapping_mul(5)
        var h0: uint64 = 0
        var h1: uint64 = 0
        var h2: uint64 = 0
        var h3: uint64 = 0
        var h4: uint64 = 0
        for block in range(blocks):
            m0 = words[2 * block]
            m1 = words[2 * block + 1]
            h0 = h0.wrapping_add(m0 & __CHACHA_LOW_26)
            h1 = h1.wrapping_add((m0 >> 26) & __CHACHA_LOW_26)
            h2 = h2.wrapping_add(((m0 >> 52) | (m1 << 12)) & __CHACHA_LOW_26)
            h3 = h3.wrapping_add((m1 >> 14) & __CHACHA_LOW_26)
            h4 = h4.wrapping_add((m1 >> 40) | (1 << 24))
            d0 = __chacha_products(h0, r0, h1, s4, h2, s3, h3, s2, h4, s1)
            d1 = __chacha_products(h0, r1, h1, r0, h2, s4, h3, s3, h4, s2).wrapping_add(d0 >> 26)
            d2 = __chacha_products(h0, r2, h1, r1, h2, r0, h3, s4, h4, s3).wrapping_add(d1 >> 26)
            d3 = __chacha_products(h0, r3, h1, r2, h2, r1, h3, r0, h4, s4).wrapping_add(d2 >> 26)
            d4 = __chacha_products(h0, r4, h1, r3, h2, r2, h3, r1, h4, r0).wrapping_add(d3 >> 26)
            h0 = (d0 & __CHACHA_LOW_26).wrapping_add((d4 >> 26).wrapping_mul(5))
            h1 = (d1 & __CHACHA_LOW_26).wrapping_add(h0 >> 26)
            h0 = h0 & __CHACHA_LOW_26
            h2 = d2 & __CHACHA_LOW_26
            h3 = d3 & __CHACHA_LOW_26
            h4 = d4 & __CHACHA_LOW_26
        # every part under 2^26
        h2 = h2.wrapping_add(h1 >> 26)
        h1 = h1 & __CHACHA_LOW_26
        h3 = h3.wrapping_add(h2 >> 26)
        h2 = h2 & __CHACHA_LOW_26
        h4 = h4.wrapping_add(h3 >> 26)
        h3 = h3 & __CHACHA_LOW_26
        h0 = h0.wrapping_add((h4 >> 26).wrapping_mul(5))
        h4 = h4 & __CHACHA_LOW_26
        h1 = h1.wrapping_add(h0 >> 26)
        h0 = h0 & __CHACHA_LOW_26
        # less 2^130 - 5, which is plus 5 without the bit 130, if that is not below zero
        var g0 = h0.wrapping_add(5)
        var g1 = h1.wrapping_add(g0 >> 26)
        var g2 = h2.wrapping_add(g1 >> 26)
        var g3 = h3.wrapping_add(g2 >> 26)
        var g4 = h4.wrapping_add(g3 >> 26)
        less = (g4 >> 26).wrapping_neg()
        h0 = h0 ^ (less & (h0 ^ (g0 & __CHACHA_LOW_26)))
        h1 = h1 ^ (less & (h1 ^ (g1 & __CHACHA_LOW_26)))
        h2 = h2 ^ (less & (h2 ^ (g2 & __CHACHA_LOW_26)))
        h3 = h3 ^ (less & (h3 ^ (g3 & __CHACHA_LOW_26)))
        h4 = h4 ^ (less & (h4 ^ (g4 & __CHACHA_LOW_26)))
        # the sum with the pad's second half, 32 bits at a time
        t0 = h0 | (h1 << 26) | (h2 << 52)
        t1 = (h2 >> 12) | (h3 << 14) | (h4 << 40)
        low_sum = (t0 & __CHACHA_LOW_32).wrapping_add(key[2] & __CHACHA_LOW_32)
        second = (t0 >> 32).wrapping_add(key[2] >> 32).wrapping_add(low_sum >> 32)
        third = (t1 & __CHACHA_LOW_32).wrapping_add(key[3] & __CHACHA_LOW_32).wrapping_add(
            second >> 32,
        )
        fourth = (t1 >> 32).wrapping_add(key[3] >> 32).wrapping_add(third >> 32)
        var out: ptr[uint64] = ptr_at(tag.addr())
        out[0] = (low_sum & __CHACHA_LOW_32) | (second << 32)
        out[1] = (third & __CHACHA_LOW_32) | (fourth << 32)

def __chacha_check_sizes(key: list[uint8], nonce: list[uint8]):
    """Panic on a key or a nonce of another length.

    key: the key.
    nonce: the nonce.
    """
    if len(key) != __CHACHA_KEY:
        panic("ValueError: a key of ChaCha20-Poly1305 is 32 bytes")
    if len(nonce) != __CHACHA_NONCE:
        panic("ValueError: a nonce of ChaCha20-Poly1305 is 12 bytes")

def __chacha_put_lengths(at: ptr[uint8], extra: int, text: int):
    """Write the message's last block, the two lengths.

    at: where, at a multiple of 8.
    extra: the bytes of the extra data.
    text: those of the text.
    """
    unsafe:
        var words: ptr[uint64] = ptr_at(at.addr())
        words[0] = uint64(extra)
        words[1] = uint64(text)

# The message that Poly1305 reads is made in one piece of memory, and the text is sealed and
# opened in its place there:
#     the extra data, zeros up to a whole block, the sealed text, zeros, the two lengths
# The stream's block 0 gives the pad, and the text starts at block 1.

def __chacha_seal(
    key: list[uint8],
    nonce: list[uint8],
    extra: list[uint8],
    text: list[uint8],
) -> list[uint8]:
    """Seal a text.

    key: the key, 32 bytes.
    nonce: 12 bytes, never twice the same with a key.
    extra: bytes that are not sealed, and that the tag covers too.
    text: the text in clear.
    returns: the sealed text, and its tag in the 16 bytes that follow.
    """
    __chacha_check_sizes(key, nonce)
    n = len(text)
    start = __chacha_whole(len(extra), 16)
    end = start + __chacha_whole(n, 16)
    unsafe:
        var state = __chacha_new_state(key, nonce)
        var pad: ptr[uint8] = alloc(__CHACHA_STRETCH)
        __chacha_stream(state, 0, pad, 1)
        var message: ptr[uint8] = alloc(start + __chacha_whole(n, __CHACHA_STRETCH) + 16)
        __chacha_put(message, 0, extra, 0, len(extra))
        __chacha_put(message, start, text, 0, n)
        __chacha_stream(
            state,
            1,
            message.offset(start),
            __chacha_whole(n, __CHACHA_STRETCH) // __CHACHA_STRETCH,
        )
        for i in range(start + n, end):
            message[i] = 0
        __chacha_put_lengths(message.offset(end), len(extra), n)
        var tag: ptr[uint8] = alloc(__CHACHA_TAG)
        __chacha_authenticate(pad, message, end // 16 + 1, tag)
        for i in range(__CHACHA_TAG):
            message[start + n + i] = tag[i]
        sealed = message.offset(start).to_bytes(n + __CHACHA_TAG)
        __chacha_erase(state, __CHACHA_STATE)
        __chacha_erase(pad, __CHACHA_STRETCH)
        state.free()
        pad.free()
        message.free()
        tag.free()
        return sealed

def __chacha_open(
    key: list[uint8],
    nonce: list[uint8],
    extra: list[uint8],
    sealed: list[uint8],
) -> Option[list[uint8]]:
    """Open what `__chacha_seal` made.

    key: the key, 32 bytes.
    nonce: the 12 bytes it was sealed with.
    extra: the bytes that the tag covers too.
    sealed: the sealed text and its tag.
    returns: the text in clear; None when the tag is not the one of these bytes, or is missing.
    """
    __chacha_check_sizes(key, nonce)
    if len(sealed) < __CHACHA_TAG:
        return None
    n = len(sealed) - __CHACHA_TAG
    start = __chacha_whole(len(extra), 16)
    end = start + __chacha_whole(n, 16)
    room = start + __chacha_whole(n, __CHACHA_STRETCH) + 16
    unsafe:
        var state = __chacha_new_state(key, nonce)
        var pad: ptr[uint8] = alloc(__CHACHA_STRETCH)
        __chacha_stream(state, 0, pad, 1)
        var message: ptr[uint8] = alloc(room)
        __chacha_put(message, 0, extra, 0, len(extra))
        __chacha_put(message, start, sealed, 0, n)
        __chacha_put_lengths(message.offset(end), len(extra), n)
        var tag: ptr[uint8] = alloc(__CHACHA_TAG)
        __chacha_authenticate(pad, message, end // 16 + 1, tag)
        good = __chacha_same(tag, sealed, n, __CHACHA_TAG)
        var text: list[uint8] = []
        if good:
            __chacha_stream(
                state,
                1,
                message.offset(start),
                __chacha_whole(n, __CHACHA_STRETCH) // __CHACHA_STRETCH,
            )
            text = message.offset(start).to_bytes(n)
            __chacha_erase(message, room)
        # the right tag of a forged message is a secret too
        __chacha_erase(tag, __CHACHA_TAG)
        __chacha_erase(state, __CHACHA_STATE)
        __chacha_erase(pad, __CHACHA_STRETCH)
        state.free()
        pad.free()
        message.free()
        tag.free()
        if not good:
            return None
        return Some(move text)
