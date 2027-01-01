"""ChaCha20-Poly1305 on the host: `pat test chacha_test.pat`, here. AES-GCM's tests use its checks."""

from std.crypto import hexlify, sha256, unhexlify
from std.ptr import alloc

def bytes_of(digits: str) -> list[uint8]:
    """Read a field of a file of cases.

    digits: two digits for each byte, or `-` for none.
    returns: the bytes.
    """
    if digits == "-":
        return []
    try:
        return unhexlify(digits)
    except ValueError as e:
        panic(f"a file of cases: {e.message()}")

def cases(text: str) -> list[list[str]]:
    """Read a file of cases.

    text: the file's: a line that says what it is, and one for each case.
    returns: the fields of each case.
    """
    return [line.split(" ") for line in text.trim().split("\n")[1:]]

def sample(count: int, seed: int) -> list[uint8]:
    """Make bytes that have no pattern of a block's size.

    count: how many.
    seed: which sample.
    returns: the bytes: those of the files of lengths, whose first line says how.
    """
    return [uint8((167 * i + 31 * (i // 256) + 59 * seed + 13) % 256) for i in range(count)]

def check_cases(
    seal: fn(list[uint8], list[uint8], list[uint8], list[uint8]) -> list[uint8],
    open_: fn(list[uint8], list[uint8], list[uint8], list[uint8]) -> Option[list[uint8]],
    text: str,
    valid: int,
    invalid: int,
):
    """Seal and open the cases of a file.

    seal: the cipher's way to seal.
    open_: its way to open.
    text: the file's text.
    valid: how many cases it has to seal and open.
    invalid: how many that must not open.
    """
    var good = 0
    var bad = 0
    for i, case_ in enumerate(cases(text), 1):
        key = bytes_of(case_[1])
        nonce = bytes_of(case_[2])
        extra = bytes_of(case_[3])
        clear = bytes_of(case_[4])
        sealed = bytes_of(case_[5])
        opened = open_(key, nonce, extra, sealed)
        made = seal(key, nonce, extra, clear)
        if case_[0] == "valid":
            good += 1
            assert made == sealed, f"case {i}: sealed"
            assert opened.expect(f"case {i}: refused") == clear, f"case {i}: opened"
        else:
            bad += 1
            assert opened.is_none(), f"case {i}: taken"
            assert made != sealed, f"case {i}: the seal is wrong and was made"
    assert (good, bad) == (valid, invalid), f"{good} valid cases and {bad} others"

def check_lengths(
    seal: fn(list[uint8], list[uint8], list[uint8], list[uint8]) -> list[uint8],
    open_: fn(list[uint8], list[uint8], list[uint8], list[uint8]) -> Option[list[uint8]],
    text: str,
    key_size: int,
):
    """Seal texts of many lengths as another implementation did, and open them.

    seal: the cipher's way to seal.
    open_: its way to open.
    text: the file of lengths.
    key_size: a key's bytes.
    """
    lines = cases(text)
    assert len(lines) == 392, f"{len(lines)} lengths"
    for line in lines:
        n = line[0].parse_int().unwrap()
        more = line[1].parse_int().unwrap()
        key = sample(key_size, n)
        nonce = sample(12, n + 1)
        extra = sample(more, n + 2)
        clear = sample(n, n + 3)
        sealed = seal(key, nonce, extra, clear)
        assert len(sealed) == n + 16, f"{n} bytes make {len(sealed)}"
        assert hexlify(sha256(sealed)[:8]) == line[2], f"{n} bytes, and {more}"
        assert open_(key, nonce, extra, sealed).unwrap() == clear, f"{n} bytes, and {more}: opened"

def check_changes(
    seal: fn(list[uint8], list[uint8], list[uint8], list[uint8]) -> list[uint8],
    open_: fn(list[uint8], list[uint8], list[uint8], list[uint8]) -> Option[list[uint8]],
    key_size: int,
):
    """Change one bit anywhere, or a length: it no longer opens.

    seal: the cipher's way to seal.
    open_: its way to open.
    key_size: a key's bytes.
    """
    key = sample(key_size, 1)
    nonce = sample(12, 2)
    for n, more in [(45, 13), (0, 0), (0, 16), (64, 0), (16, 17)]:
        extra = sample(more, 3)
        clear = sample(n, 4)
        sealed = seal(key, nonce, extra, clear)
        assert open_(key, nonce, extra, sealed).unwrap() == clear
        for bit in range(8 * len(sealed)):
            changed = flip(sealed, bit)
            assert open_(key, nonce, extra, changed).is_none(), f"{n}, {more}: sealed, bit {bit}"
        for bit in range(8 * more):
            changed = flip(extra, bit)
            assert open_(key, nonce, changed, sealed).is_none(), f"{n}, {more}: extra, bit {bit}"
        for bit in range(96):
            changed = flip(nonce, bit)
            assert open_(key, changed, extra, sealed).is_none(), f"{n}, {more}: nonce, bit {bit}"
        for bit in range(8 * key_size):
            changed = flip(key, bit)
            assert open_(changed, nonce, extra, sealed).is_none(), f"{n}, {more}: key, bit {bit}"
        for short in range(len(sealed)):
            assert open_(key, nonce, extra, sealed[:short]).is_none(), f"{n}, {more}: {short} bytes"
        for zeros in range(1, 18):
            var longer = clear_of_tag(sealed)
            longer.extend([0] * zeros)
            longer.extend(sealed[n:])
            assert open_(key, nonce, extra, longer).is_none(), f"{n}, {more}: {zeros} zeros"
            var wider = extra.clone()
            wider.extend([0] * zeros)
            assert open_(key, nonce, wider, sealed).is_none(), f"{n}, {more}: extra, {zeros} zeros"
    # a whole piece of TLS, one bit in every stretch of 97
    extra = sample(5, 3)
    sealed = seal(key, nonce, extra, sample(16385, 4))
    for bit in range(0, 8 * len(sealed), 97 * 8 + 1):
        assert open_(key, nonce, extra, flip(sealed, bit)).is_none(), f"a piece, bit {bit}"

def clear_of_tag(sealed: list[uint8]) -> list[uint8]:
    """Take the tag away.

    sealed: a sealed text.
    returns: it, without its 16 last bytes.
    """
    return sealed[:len(sealed) - 16]

def flip(bytes: list[uint8], bit: int) -> list[uint8]:
    """Change one bit.

    bytes: some bytes.
    bit: which one.
    returns: the bytes, with that one changed.
    """
    var out = bytes.clone()
    out[bit // 8] = out[bit // 8] ^ (uint8(1) << (bit % 8))
    return out

def test_rfc():
    """The RFC's own examples."""
    check_cases(__chacha_seal, __chacha_open, embed_str("testdata/chacha_rfc8439.txt"), 2, 0)

def test_wycheproof():
    """A third of Project Wycheproof's: 86 to seal and open, 20 whose tag is wrong."""
    check_cases(__chacha_seal, __chacha_open, embed_str("testdata/chacha_wycheproof.txt"), 86, 20)

def test_lengths():
    """Every length up to 300, and some round 16 KB."""
    check_lengths(__chacha_seal, __chacha_open, embed_str("testdata/chacha_lengths.txt"), 32)

def test_changes():
    """Nothing opens that was changed."""
    check_changes(__chacha_seal, __chacha_open, 32)

def test_poly1305():
    """Sums at the edges of p = 2^130 - 5, which no text reaches by chance (RFC 8439, A.3, 7 to 11)."""
    # three are ours. 2^130 - 2, which is p + 3; p + 1; and 2^131 - 2, whose last carry goes through
    # every part and back to the first
    for multiplier, message, want in [
        (
            "01000000000000000000000000000000",
            "fffffffffffffffffffffffffffffffff0ffffffffffffffffffffffffffffff11000000000000000000000000000000",
            "05000000000000000000000000000000",
        ),
        (
            "01000000000000000000000000000000",
            "fffffffffffffffffffffffffffffffffbfefefefefefefefefefefefefefefe01010101010101010101010101010101",
            "00000000000000000000000000000000",
        ),
        (
            "02000000000000000000000000000000",
            "fdffffffffffffffffffffffffffffff",
            "faffffffffffffffffffffffffffffff",
        ),
        (
            "01000000000000000400000000000000",
            "e33594d7505e43b900000000000000003394d7505e4379cd01000000000000000000000000000000000000000000000001000000000000000000000000000000",
            "14000000000000005500000000000000",
        ),
        (
            "01000000000000000400000000000000",
            "e33594d7505e43b900000000000000003394d7505e4379cd010000000000000000000000000000000000000000000000",
            "13000000000000000000000000000000",
        ),
        (
            "02000000000000000000000000000000",
            "ffffffffffffffffffffffffffffffff",
            "03000000000000000000000000000000",
        ),
        (
            "02000000000000000000000000000000",
            "feffffffffffffffffffffffffffffff",
            "01000000000000000000000000000000",
        ),
        (
            "02000000000000000000000000000000",
            "00000000000000000000000000000000ffffffffffffffffffffffffffffffff",
            "08000000000000000000000000000000",
        ),
    ]:
        bytes = bytes_of(message)
        unsafe:
            var pad: ptr[uint8] = alloc(32)
            var room: ptr[uint8] = alloc(len(bytes))
            var tag: ptr[uint8] = alloc(__CHACHA_TAG)
            __chacha_put(pad, 0, bytes_of(multiplier), 0, 16)
            __chacha_put(room, 0, bytes, 0, len(bytes))
            __chacha_authenticate(pad, room, len(bytes) // 16, tag)
            assert hexlify(tag.to_bytes(__CHACHA_TAG)) == want
            pad.free()
            room.free()
            tag.free()

def test_erase():
    """What held a secret holds zeros, and what is beside it stays."""
    unsafe:
        var room: ptr[uint8] = alloc(64)
        __chacha_put(room, 0, sample(64, 1), 0, 64)
        __chacha_erase(room.offset(8), 48)
        var want = sample(64, 1)
        for i in range(8, 56):
            want[i] = 0
        assert room.to_bytes(64) == want
        room.free()

@panics("a key of ChaCha20-Poly1305 is 32 bytes")
def test_short_key():
    """A key of AES's length is a mistake of the program."""
    print(__chacha_seal(sample(16, 1), sample(12, 2), [], []))

@panics("a key of ChaCha20-Poly1305 is 32 bytes")
def test_long_key():
    """So is a longer one, to open too."""
    print(__chacha_open(sample(33, 1), sample(12, 2), [], sample(40, 3)))

@panics("a nonce of ChaCha20-Poly1305 is 12 bytes")
def test_short_nonce():
    """A nonce of 8 bytes, the first ChaCha20's."""
    print(__chacha_seal(sample(32, 1), sample(8, 2), [], []))

@panics("a nonce of ChaCha20-Poly1305 is 12 bytes")
def test_long_nonce():
    """A nonce of 24 bytes, XChaCha20's."""
    print(__chacha_open(sample(32, 1), sample(24, 2), [], sample(40, 3)))
