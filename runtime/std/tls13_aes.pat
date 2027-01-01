# names: __aes_gcm_seal __aes_gcm_open
# calls: tls13_chacha
"""AES-128-GCM (NIST SP 800-38D): text sealed under a key, and opened.

Tables would read memory at addresses that the key gives, so there are none. AES is a circuit
of gates on words that hold one bit of every byte of several blocks. GHASH's products without
carries are made of the processor's own, on numbers with holes that take the carries. Both
ways, and the order of the bits, are those of BearSSL's aes_ct64 and ghash_ctmul64 (Thomas
Pornin; LICENSE-BearSSL.txt). As in tls13_chacha.pat, nothing branches on a secret.

Experimental, and for `--target aarch64-edios` alone: see runtime/std/tls13.pat.
"""

__AES_KEY = 16
__AES_NONCE = 12
__AES_ROUNDS = 10
# blocks encrypted at once, four in each lane of a vector, and their bytes
__AES_BLOCKS = 8
__AES_STRETCH = 128
# the round keys' bytes, 8 vectors for each
__AES_KEYS = 1408
__AES_ONES: uint64 = 0xffffffffffffffff

def __aes_swap(q: ptr[simd[uint64, 2]], i: int, j: int, low: uint64, by: uint64):
    """Exchange groups of bits between two vectors: the high ones of the first, the low ones of
    the second.

    q: the vectors.
    i: the first one's place.
    j: the second one's.
    low: where the low groups are.
    by: how many bits a group has.
    """
    unsafe:
        a = q[i]
        b = q[j]
        q[i] = (a & low) | ((b & low) << by)
        q[j] = ((a >> by) & low) | (b & (low << by))

def __aes_slice(q: ptr[simd[uint64, 2]]):
    """Turn bytes into bits: vector i takes bit i of each byte. Done twice, it changes nothing.

    q: the eight vectors.
    """
    for i in range(0, 8, 2):
        __aes_swap(q, i, i + 1, 0x5555555555555555, 1)
    for i in range(0, 8, 4):
        __aes_swap(q, i, i + 2, 0x3333333333333333, 2)
        __aes_swap(q, i + 1, i + 3, 0x3333333333333333, 2)
    for i in range(4):
        __aes_swap(q, i, i + 4, 0x0f0f0f0f0f0f0f0f, 4)

def __aes_sub_bytes(q: ptr[simd[uint64, 2]]):
    """Put every byte through AES's S-box, by the circuit of Boyar and Peralta (eprint 2011/332).

    q: the sliced state.
    """
    unsafe:
        x0 = q[7]
        x1 = q[6]
        x2 = q[5]
        x3 = q[4]
        x4 = q[3]
        x5 = q[2]
        x6 = q[1]
        x7 = q[0]
        # a first layer without products
        y14 = x3 ^ x5
        y13 = x0 ^ x6
        y9 = x0 ^ x3
        y8 = x0 ^ x5
        t0 = x1 ^ x2
        y1 = t0 ^ x7
        y4 = y1 ^ x3
        y12 = y13 ^ y14
        y2 = y1 ^ x0
        y5 = y1 ^ x6
        y3 = y5 ^ y8
        t1 = x4 ^ y12
        y15 = t1 ^ x5
        y20 = t1 ^ x1
        y6 = y15 ^ x7
        y10 = y15 ^ t0
        y11 = y20 ^ y9
        y7 = x7 ^ y11
        y17 = y10 ^ y11
        y19 = y10 ^ y8
        y16 = t0 ^ y11
        y21 = y13 ^ y16
        y18 = x0 ^ y16
        # the inverse in the field of 256
        t2 = y12 & y15
        t3 = y3 & y6
        t4 = t3 ^ t2
        t5 = y4 & x7
        t6 = t5 ^ t2
        t7 = y13 & y16
        t8 = y5 & y1
        t9 = t8 ^ t7
        t10 = y2 & y7
        t11 = t10 ^ t7
        t12 = y9 & y11
        t13 = y14 & y17
        t14 = t13 ^ t12
        t15 = y8 & y10
        t16 = t15 ^ t12
        t17 = t4 ^ t14
        t18 = t6 ^ t16
        t19 = t9 ^ t14
        t20 = t11 ^ t16
        t21 = t17 ^ y20
        t22 = t18 ^ y19
        t23 = t19 ^ y21
        t24 = t20 ^ y18
        t25 = t21 ^ t22
        t26 = t21 & t23
        t27 = t24 ^ t26
        t28 = t25 & t27
        t29 = t28 ^ t22
        t30 = t23 ^ t24
        t31 = t22 ^ t26
        t32 = t31 & t30
        t33 = t32 ^ t24
        t34 = t23 ^ t33
        t35 = t27 ^ t33
        t36 = t24 & t35
        t37 = t36 ^ t34
        t38 = t27 ^ t36
        t39 = t29 & t38
        t40 = t25 ^ t39
        t41 = t40 ^ t37
        t42 = t29 ^ t33
        t43 = t29 ^ t40
        t44 = t33 ^ t37
        t45 = t42 ^ t41
        z0 = t44 & y15
        z1 = t37 & y6
        z2 = t33 & x7
        z3 = t43 & y16
        z4 = t40 & y1
        z5 = t29 & y7
        z6 = t42 & y11
        z7 = t45 & y17
        z8 = t41 & y10
        z9 = t44 & y12
        z10 = t37 & y3
        z11 = t33 & y4
        z12 = t43 & y13
        z13 = t40 & y5
        z14 = t29 & y2
        z15 = t42 & y9
        z16 = t45 & y14
        z17 = t41 & y8
        # a last layer without products
        t46 = z15 ^ z16
        t47 = z10 ^ z11
        t48 = z5 ^ z13
        t49 = z9 ^ z10
        t50 = z2 ^ z12
        t51 = z2 ^ z5
        t52 = z7 ^ z8
        t53 = z0 ^ z3
        t54 = z6 ^ z7
        t55 = z16 ^ z17
        t56 = z12 ^ t48
        t57 = t50 ^ t53
        t58 = z4 ^ t46
        t59 = z3 ^ t54
        t60 = t46 ^ t57
        t61 = z14 ^ t57
        t62 = t52 ^ t58
        t63 = t49 ^ t58
        t64 = z4 ^ t59
        t65 = t61 ^ t62
        t66 = z1 ^ t63
        s0 = t59 ^ t63
        s6 = t56 ^ t62 ^ __AES_ONES
        s7 = t48 ^ t60 ^ __AES_ONES
        t67 = t64 ^ t65
        s3 = t53 ^ t66
        s4 = t51 ^ t66
        s5 = t47 ^ t65
        s1 = t64 ^ s3 ^ __AES_ONES
        s2 = t55 ^ t67 ^ __AES_ONES
        q[7] = s0
        q[6] = s1
        q[5] = s2
        q[4] = s3
        q[3] = s4
        q[2] = s5
        q[1] = s6
        q[0] = s7

def __aes_shift_rows(q: ptr[simd[uint64, 2]]):
    """AES's ShiftRows: in each vector, 16 bits are a row of four blocks, and turn by 0, 4, 8 or 12.

    q: the sliced state.
    """
    unsafe:
        for i in range(8):
            x = q[i]
            second = ((x & 0x00000000fff00000) >> 4) | ((x & 0x00000000000f0000) << 12)
            third = ((x & 0x0000ff0000000000) >> 8) | ((x & 0x000000ff00000000) << 8)
            fourth = ((x & 0xf000000000000000) >> 12) | ((x & 0x0fff000000000000) << 4)
            q[i] = (x & 0x000000000000ffff) | second | third | fourth

def __aes_mix_columns(q: ptr[simd[uint64, 2]]):
    """AES's MixColumns: each byte becomes twice itself, three times the next one, and the two
    others.

    q: the sliced state.
    """
    unsafe:
        q0 = q[0]
        q1 = q[1]
        q2 = q[2]
        q3 = q[3]
        q4 = q[4]
        q5 = q[5]
        q6 = q[6]
        q7 = q[7]
        # the byte below, in the next row
        r0 = q0.rotate_right(16)
        r1 = q1.rotate_right(16)
        r2 = q2.rotate_right(16)
        r3 = q3.rotate_right(16)
        r4 = q4.rotate_right(16)
        r5 = q5.rotate_right(16)
        r6 = q6.rotate_right(16)
        r7 = q7.rotate_right(16)
        # what doubling pushes out comes back at bits 0, 1, 3 and 4
        out = q7 ^ r7
        q[0] = out ^ r0 ^ (q0 ^ r0).rotate_right(32)
        q[1] = q0 ^ r0 ^ out ^ r1 ^ (q1 ^ r1).rotate_right(32)
        q[2] = q1 ^ r1 ^ r2 ^ (q2 ^ r2).rotate_right(32)
        q[3] = q2 ^ r2 ^ out ^ r3 ^ (q3 ^ r3).rotate_right(32)
        q[4] = q3 ^ r3 ^ out ^ r4 ^ (q4 ^ r4).rotate_right(32)
        q[5] = q4 ^ r4 ^ r5 ^ (q5 ^ r5).rotate_right(32)
        q[6] = q5 ^ r5 ^ r6 ^ (q6 ^ r6).rotate_right(32)
        q[7] = q6 ^ r6 ^ r7 ^ (q7 ^ r7).rotate_right(32)

def __aes_add_key(q: ptr[simd[uint64, 2]], keys: ptr[simd[uint64, 2]], round: int):
    """AES's AddRoundKey.

    q: the sliced state.
    keys: the round keys, sliced.
    round: which one.
    """
    unsafe:
        for i in range(8):
            q[i] = q[i] ^ keys[8 * round + i]

def __aes_spread(x: simd[uint64, 2]) -> simd[uint64, 2]:
    """Put a block's 32 bits in every other byte.

    x: 32 bits in each lane.
    returns: their four bytes, at 0, 2, 4 and 6.
    """
    y = (x | (x << 16)) & 0x0000ffff0000ffff
    return (y | (y << 8)) & 0x00ff00ff00ff00ff

def __aes_gather(x: simd[uint64, 2]) -> simd[uint64, 2]:
    """Undo `__aes_spread`.

    x: four bytes in each lane, at 0, 2, 4 and 6; the others are of no account.
    returns: the 32 bits.
    """
    y = x & 0x00ff00ff00ff00ff
    z = (y | (y >> 8)) & 0x0000ffff0000ffff
    return (z | (z >> 16)) & 0x00000000ffffffff

def __aes_place(block: int, half: int) -> int:
    """Find a half of a block among those to encrypt.

    block: the block, 0 to 7.
    half: 0 for its first 8 bytes, 1 for the others.
    returns: the place of its word.
    """
    return 4 * (block % 4) + 2 * half + block // 4

def __aes_encrypt(
    keys: ptr[simd[uint64, 2]],
    blocks: ptr[simd[uint64, 2]],
    q: ptr[simd[uint64, 2]],
):
    """Encrypt eight blocks in their place.

    keys: the round keys.
    blocks: the blocks, their halves set out by `__aes_place`.
    q: room for eight vectors.
    """
    unsafe:
        for i in range(4):
            first = blocks[2 * i]
            second = blocks[2 * i + 1]
            q[i] = __aes_spread(first & 0xffffffff) | (__aes_spread(second & 0xffffffff) << 8)
            q[i + 4] = __aes_spread(first >> 32) | (__aes_spread(second >> 32) << 8)
        __aes_slice(q)
        __aes_add_key(q, keys, 0)
        for round in range(1, __AES_ROUNDS):
            __aes_sub_bytes(q)
            __aes_shift_rows(q)
            __aes_mix_columns(q)
            __aes_add_key(q, keys, round)
        __aes_sub_bytes(q)
        __aes_shift_rows(q)
        __aes_add_key(q, keys, __AES_ROUNDS)
        __aes_slice(q)
        for i in range(4):
            blocks[2 * i] = __aes_gather(q[i]) | (__aes_gather(q[i + 4]) << 32)
            blocks[2 * i + 1] = __aes_gather(q[i] >> 8) | (__aes_gather(q[i + 4] >> 8) << 32)

def __aes_expand_key(key: list[uint8], q: ptr[simd[uint64, 2]]) -> ptr[simd[uint64, 2]]:
    """Make the round keys.

    key: the key.
    q: room for eight vectors.
    returns: the keys, sliced: __AES_KEYS bytes to erase and free.
    """
    unsafe:
        var keys: ptr[simd[uint64, 2]] = alloc(8 * (__AES_ROUNDS + 1))
        var words: ptr[uint32] = alloc(4 * (__AES_ROUNDS + 1))
        var bytes: ptr[uint8] = ptr_at(words.addr())
        __chacha_put(bytes, 0, key, 0, __AES_KEY)
        var constant: uint32 = 1
        for i in range(4, 4 * (__AES_ROUNDS + 1)):
            var word = words[i - 1]
            if i % 4 == 0:
                # one word through the S-box, in the place of the first block's first one
                for j in range(8):
                    q[j] = simd(uint64(0))
                q[0] = simd(uint64(word.rotate_right(8)))
                __aes_slice(q)
                __aes_sub_bytes(q)
                __aes_slice(q)
                word = uint32.wrapping(q[0][0]) ^ constant
                # twice the last one, in the field of 256
                constant = (constant << 1) ^ ((constant >> 7) * 0x11b)
            words[i] = words[i - 4] ^ word
        for round in range(__AES_ROUNDS + 1):
            var here = keys.offset(8 * round)
            var w0: simd[uint64, 2] = simd(uint64(words[4 * round]))
            var w1: simd[uint64, 2] = simd(uint64(words[4 * round + 1]))
            var w2: simd[uint64, 2] = simd(uint64(words[4 * round + 2]))
            var w3: simd[uint64, 2] = simd(uint64(words[4 * round + 3]))
            for i in range(4):
                here[i] = __aes_spread(w0) | (__aes_spread(w2) << 8)
                here[i + 4] = __aes_spread(w1) | (__aes_spread(w3) << 8)
            __aes_slice(here)
        __chacha_erase(bytes, 16 * (__AES_ROUNDS + 1))
        words.free()
        return keys

def __aes_put_counters(blocks: ptr[uint64], nonce: list[uint8], first: int):
    """Write eight of GCM's counter blocks: the nonce, and a number of 32 bits.

    blocks: where, set out by `__aes_place`.
    nonce: the nonce.
    first: the first one's number.
    """
    unsafe:
        var low: uint64 = 0
        var high: uint64 = 0
        for i in range(8):
            low = low | (uint64(nonce[i]) << uint64(8 * i))
        for i in range(4):
            high = high | (uint64(nonce[8 + i]) << uint64(8 * i))
        for block in range(__AES_BLOCKS):
            number = uint32(first + block).swap_bytes()
            blocks[__aes_place(block, 0)] = low
            blocks[__aes_place(block, 1)] = high | (uint64(number) << 32)

def __aes_multiply(x: uint64, y: uint64) -> uint64:
    """Multiply without carries, and keep the low half.

    The bits are dealt into four numbers with three holes between two bits. At most 15 ones add
    up in a place, and the holes hold them; the topmost may have 16, whose carry falls off the top.

    x: a factor.
    y: the other.
    returns: the product's 64 low bits.
    """
    x0 = x & 0x1111111111111111
    x1 = x & 0x2222222222222222
    x2 = x & 0x4444444444444444
    x3 = x & 0x8888888888888888
    y0 = y & 0x1111111111111111
    y1 = y & 0x2222222222222222
    y2 = y & 0x4444444444444444
    y3 = y & 0x8888888888888888
    z0 = x0.wrapping_mul(y0) ^ x1.wrapping_mul(y3) ^ x2.wrapping_mul(y2) ^ x3.wrapping_mul(y1)
    z1 = x0.wrapping_mul(y1) ^ x1.wrapping_mul(y0) ^ x2.wrapping_mul(y3) ^ x3.wrapping_mul(y2)
    z2 = x0.wrapping_mul(y2) ^ x1.wrapping_mul(y1) ^ x2.wrapping_mul(y0) ^ x3.wrapping_mul(y3)
    z3 = x0.wrapping_mul(y3) ^ x1.wrapping_mul(y2) ^ x2.wrapping_mul(y1) ^ x3.wrapping_mul(y0)
    low = (z0 & 0x1111111111111111) | (z1 & 0x2222222222222222)
    return low | (z2 & 0x4444444444444444) | (z3 & 0x8888888888888888)

def __aes_mirror(x: uint64) -> uint64:
    """Put the bits in the other order: the high half of a product is the low one of the mirrors'.

    x: a word.
    returns: its mirror.
    """
    a = ((x & 0x5555555555555555) << 1) | ((x >> 1) & 0x5555555555555555)
    b = ((a & 0x3333333333333333) << 2) | ((a >> 2) & 0x3333333333333333)
    c = ((b & 0x0f0f0f0f0f0f0f0f) << 4) | ((b >> 4) & 0x0f0f0f0f0f0f0f0f)
    return c.swap_bytes()

def __aes_authenticate(hash_key: ptr[uint64], bytes: ptr[uint8], blocks: int, tag: ptr[uint64]):
    """GHASH over whole blocks.

    hash_key: the 16 bytes that multiply.
    bytes: the message, at a multiple of 8.
    blocks: how many times 16 bytes.
    tag: what is added to the result, which takes its place: 16 bytes.
    """
    unsafe:
        var words: ptr[uint64] = ptr_at(bytes.addr())
        h1 = hash_key[0].swap_bytes()
        h0 = hash_key[1].swap_bytes()
        h2 = h0 ^ h1
        h0_mirror = __aes_mirror(h0)
        h1_mirror = __aes_mirror(h1)
        h2_mirror = h0_mirror ^ h1_mirror
        var y1: uint64 = 0
        var y0: uint64 = 0
        for block in range(blocks):
            y1 = y1 ^ words[2 * block].swap_bytes()
            y0 = y0 ^ words[2 * block + 1].swap_bytes()
            y0_mirror = __aes_mirror(y0)
            y1_mirror = __aes_mirror(y1)
            # three products in place of four (Karatsuba), each in two halves
            low = __aes_multiply(y0, h0)
            high = __aes_multiply(y1, h1)
            both = __aes_multiply(y0 ^ y1, h2) ^ low ^ high
            low_mirror = __aes_multiply(y0_mirror, h0_mirror)
            high_mirror = __aes_multiply(y1_mirror, h1_mirror)
            both_mirror = (
                __aes_multiply(y0_mirror ^ y1_mirror, h2_mirror)
                ^ low_mirror
                ^ high_mirror
            )
            v0 = low
            v1 = (__aes_mirror(low_mirror) >> 1) ^ both
            v2 = high ^ (__aes_mirror(both_mirror) >> 1)
            v3 = __aes_mirror(high_mirror) >> 1
            # GCM's bits are in the other order: the product moves up by one
            w3 = (v3 << 1) | (v2 >> 63)
            w2 = (v2 << 1) | (v1 >> 63)
            w1 = (v1 << 1) | (v0 >> 63)
            w0 = v0 << 1
            # and is reduced by x^128 + x^7 + x^2 + x + 1
            u2 = w2 ^ w0 ^ (w0 >> 1) ^ (w0 >> 2) ^ (w0 >> 7)
            u1 = w1 ^ (w0 << 63) ^ (w0 << 62) ^ (w0 << 57)
            y1 = w3 ^ u1 ^ (u1 >> 1) ^ (u1 >> 2) ^ (u1 >> 7)
            y0 = u2 ^ (u1 << 63) ^ (u1 << 62) ^ (u1 << 57)
        tag[0] = tag[0] ^ y1.swap_bytes()
        tag[1] = tag[1] ^ y0.swap_bytes()

class __AesCipher:
    """What a key and a nonce make, in memory to erase and free.

    keys: the round keys.
    q: room for eight vectors.
    blocks: blocks to encrypt.
    hash_key: GHASH's, 16 bytes.
    tag: the encrypted block 1, to which GHASH is added: 16 bytes.
    nonce: the nonce.
    """
    keys: ptr[simd[uint64, 2]]
    q: ptr[simd[uint64, 2]]
    blocks: ptr[uint64]
    hash_key: ptr[uint64]
    tag: ptr[uint64]
    nonce: list[uint8]

    def drop(own self):
        """Erase and free it all."""
        unsafe:
            __chacha_erase(ptr_at(self.keys.addr()), __AES_KEYS)
            __chacha_erase(ptr_at(self.q.addr()), __AES_STRETCH)
            __chacha_erase(ptr_at(self.blocks.addr()), __AES_STRETCH)
            __chacha_erase(ptr_at(self.hash_key.addr()), __CHACHA_TAG)
            __chacha_erase(ptr_at(self.tag.addr()), __CHACHA_TAG)
            self.keys.free()
            self.q.free()
            self.blocks.free()
            self.hash_key.free()
            self.tag.free()

    def stream(self, bytes: ptr[uint8], stretches: int):
        """Mix the cipher's stream into bytes, from block 2 on.

        bytes: the bytes, at a multiple of 8.
        stretches: how many times __AES_STRETCH bytes.
        """
        unsafe:
            var words: ptr[uint64] = ptr_at(bytes.addr())
            for stretch in range(stretches):
                __aes_put_counters(self.blocks, self.nonce, 2 + __AES_BLOCKS * stretch)
                __aes_encrypt(self.keys, ptr_at(self.blocks.addr()), self.q)
                for block in range(__AES_BLOCKS):
                    for half in range(2):
                        at = 2 * (__AES_BLOCKS * stretch + block) + half
                        words[at] = words[at] ^ self.blocks[__aes_place(block, half)]

def __aes_new_cipher(key: list[uint8], nonce: list[uint8]) -> __AesCipher:
    """Make ready for one message. Panics on a key or a nonce of another length.

    key: the key.
    nonce: the nonce.
    returns: the cipher.
    """
    if len(key) != __AES_KEY:
        panic("ValueError: a key of AES-128-GCM is 16 bytes")
    if len(nonce) != __AES_NONCE:
        panic("ValueError: a nonce of AES-128-GCM is 12 bytes")
    unsafe:
        var q: ptr[simd[uint64, 2]] = alloc(8)
        var blocks: ptr[uint64] = alloc(2 * __AES_BLOCKS)
        var hash_key: ptr[uint64] = alloc(2)
        var tag: ptr[uint64] = alloc(2)
        var keys = __aes_expand_key(key, q)
        # block 1 hides the tag; GHASH's key is the encryption of zeros
        __aes_put_counters(blocks, nonce, 1)
        blocks[__aes_place(1, 0)] = 0
        blocks[__aes_place(1, 1)] = 0
        __aes_encrypt(keys, ptr_at(blocks.addr()), q)
        for half in range(2):
            tag[half] = blocks[__aes_place(0, half)]
            hash_key[half] = blocks[__aes_place(1, half)]
        return __AesCipher(keys, q, blocks, hash_key, tag, nonce.clone())

def __aes_put_lengths(at: ptr[uint8], extra: int, text: int):
    """Write the message's last block, the two lengths in bits.

    at: where, at a multiple of 8.
    extra: the bytes of the extra data.
    text: those of the text.
    """
    unsafe:
        var words: ptr[uint64] = ptr_at(at.addr())
        words[0] = uint64(8 * extra).swap_bytes()
        words[1] = uint64(8 * text).swap_bytes()

# The message that GHASH reads is made in one piece of memory, as in tls13_chacha.pat:
#     the extra data, zeros up to a whole block, the sealed text, zeros, the two lengths

def __aes_gcm_seal(
    key: list[uint8],
    nonce: list[uint8],
    extra: list[uint8],
    text: list[uint8],
) -> list[uint8]:
    """Seal a text.

    key: the key, 16 bytes.
    nonce: 12 bytes, never twice the same with a key.
    extra: bytes that are not sealed, and that the tag covers too.
    text: the text in clear.
    returns: the sealed text, and its tag in the 16 bytes that follow.
    """
    cipher = __aes_new_cipher(key, nonce)
    n = len(text)
    start = __chacha_whole(len(extra), 16)
    end = start + __chacha_whole(n, 16)
    unsafe:
        var message: ptr[uint8] = alloc(start + __chacha_whole(n, __AES_STRETCH) + 16)
        __chacha_put(message, 0, extra, 0, len(extra))
        __chacha_put(message, start, text, 0, n)
        cipher.stream(message.offset(start), __chacha_whole(n, __AES_STRETCH) // __AES_STRETCH)
        for i in range(start + n, end):
            message[i] = 0
        __aes_put_lengths(message.offset(end), len(extra), n)
        __aes_authenticate(cipher.hash_key, message, end // 16 + 1, cipher.tag)
        var tag: ptr[uint8] = ptr_at(cipher.tag.addr())
        for i in range(__CHACHA_TAG):
            message[start + n + i] = tag[i]
        sealed = message.offset(start).to_bytes(n + __CHACHA_TAG)
        message.free()
        return sealed

def __aes_gcm_open(
    key: list[uint8],
    nonce: list[uint8],
    extra: list[uint8],
    sealed: list[uint8],
) -> Option[list[uint8]]:
    """Open what `__aes_gcm_seal` made.

    key: the key, 16 bytes.
    nonce: the 12 bytes it was sealed with.
    extra: the bytes that the tag covers too.
    sealed: the sealed text and its tag.
    returns: the text in clear; None when the tag is not the one of these bytes, or is missing.
    """
    cipher = __aes_new_cipher(key, nonce)
    if len(sealed) < __CHACHA_TAG:
        return None
    n = len(sealed) - __CHACHA_TAG
    start = __chacha_whole(len(extra), 16)
    end = start + __chacha_whole(n, 16)
    room = start + __chacha_whole(n, __AES_STRETCH) + 16
    unsafe:
        var message: ptr[uint8] = alloc(room)
        __chacha_put(message, 0, extra, 0, len(extra))
        __chacha_put(message, start, sealed, 0, n)
        __aes_put_lengths(message.offset(end), len(extra), n)
        __aes_authenticate(cipher.hash_key, message, end // 16 + 1, cipher.tag)
        if not __chacha_same(ptr_at(cipher.tag.addr()), sealed, n, __CHACHA_TAG):
            message.free()
            return None
        cipher.stream(message.offset(start), __chacha_whole(n, __AES_STRETCH) // __AES_STRETCH)
        text = message.offset(start).to_bytes(n)
        __chacha_erase(message, room)
        message.free()
        return Some(move text)
