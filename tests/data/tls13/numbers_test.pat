"""Large numbers, against Python's: `pat test numbers_test.pat`, here."""

from std.crypto import hexlify, unhexlify

def raw(text: str) -> list[uint8]:
    """Bytes written in hexadecimal.

    text: two digits a byte.
    returns: the bytes.
    """
    try:
        return unhexlify(text)
    except ValueError as e:
        panic(f"{text}: {e.message()}")

def bytes_of(text: str) -> list[uint8]:
    """A number's bytes.

    text: its digits in hexadecimal, as many as it needs.
    returns: the bytes, the highest first.
    """
    return raw(text if text.byte_len() % 2 == 0 else "0" + text)

def short(bytes: list[uint8]) -> str:
    """A number as Python writes it.

    bytes: its bytes.
    returns: its digits in hexadecimal, without zeros ahead.
    """
    text = hexlify(bytes[__bignum_leading_zeros(bytes):])
    if text == "":
        return "0"
    return text[1:] if text[0] == '0' else text

def field_of(modulus: str, places: int) -> __BignumField:
    """A field.

    modulus: the modulus in hexadecimal.
    places: how many numbers it holds.
    returns: the field.
    """
    return __bignum_new_field(bytes_of(modulus), places).unwrap()

def test_python():
    """Python's sums, differences, products and powers, each at a place of its own."""
    var count = 0
    for line in read_file("testdata/numbers.txt").unwrap().trim().split("\n"):
        if line.starts_with("#"):
            continue
        n = line.split(" ")
        var field = field_of(n[0], 6)
        a = __BIGNUM_FIRST
        b = __BIGNUM_FIRST + 1
        to = __BIGNUM_FIRST + 2
        assert field.load(a, bytes_of(n[1])) and field.load(b, bytes_of(n[2])), line
        field.add(to, a, b)
        assert short(field.store(to)) == n[4], f"{n[1]} + {n[2]} modulo {n[0]}"
        field.subtract(to, a, b)
        assert short(field.store(to)) == n[5], f"{n[1]} - {n[2]} modulo {n[0]}"
        field.copy(__BIGNUM_FIRST + 3, a)
        field.enter(__BIGNUM_FIRST + 3)
        field.multiply(to, __BIGNUM_FIRST + 3, b)
        assert short(field.store(to)) == n[6], f"{n[1]} {n[2]} modulo {n[0]}"
        field.power(to, __BIGNUM_FIRST + 3, bytes_of(n[3]))
        field.leave(to)
        assert short(field.store(to)) == n[7], f"{n[1]} to the {n[3]} modulo {n[0]}"
        # what the calculations read has not changed, and no neighbour either
        assert short(field.store(a)) == n[1] and short(field.store(b)) == n[2], line
        assert field.is_zero(__BIGNUM_FIRST + 4) and field.is_zero(__BIGNUM_FIRST + 5), line
        assert short(field.store(__BIGNUM_MODULUS)) == n[0], line
        count += 1
    assert count == 156, f"{count} cases"

def test_same_place():
    """A result in the place of what it comes from, and a number with itself."""
    for line in read_file("testdata/numbers.txt").unwrap().trim().split("\n"):
        if line.starts_with("#"):
            continue
        n = line.split(" ")
        var field = field_of(n[0], 3)
        a = __BIGNUM_FIRST
        b = __BIGNUM_FIRST + 1
        to = __BIGNUM_FIRST + 2
        for second in [false, true]:
            assert field.load(a, bytes_of(n[1])) and field.load(b, bytes_of(n[2]))
            place = b if second else a
            field.add(place, a, b)
            assert short(field.store(place)) == n[4], line
            assert field.load(a, bytes_of(n[1])) and field.load(b, bytes_of(n[2]))
            field.subtract(place, a, b)
            assert short(field.store(place)) == n[5], line
            assert field.load(a, bytes_of(n[1])) and field.load(b, bytes_of(n[2]))
            field.enter(a)
            field.multiply(place, a, b)
            assert short(field.store(place)) == n[6], line
        # a - a, and (a + a) a against a a + a a
        assert field.load(a, bytes_of(n[1]))
        field.subtract(to, a, a)
        assert field.is_zero(to), line
        field.add(to, a, a)
        field.multiply(to, to, a)
        field.multiply(b, a, a)
        field.add(b, b, b)
        assert field.compare(to, b) == 0, line

def test_own_places():
    """What a field makes for itself: 1, R and R^2 below the modulus."""
    for modulus in ["3", "ff", "ffffffffffffffff", "10000000000000001", "8000000000000001"]:
        var field = field_of(modulus, 1)
        assert short(field.store(__BIGNUM_PLAIN_ONE)) == "1"
        for place in [__BIGNUM_ONE, __BIGNUM_SQUARE]:
            assert field.compare(place, __BIGNUM_MODULUS) < 0
        field.copy(__BIGNUM_FIRST, __BIGNUM_PLAIN_ONE)
        field.enter(__BIGNUM_FIRST)
        assert field.compare(__BIGNUM_FIRST, __BIGNUM_ONE) == 0, modulus
        field.enter(__BIGNUM_FIRST)
        assert field.compare(__BIGNUM_FIRST, __BIGNUM_SQUARE) == 0, modulus
        field.leave(__BIGNUM_FIRST)
        field.leave(__BIGNUM_FIRST)
        assert field.compare(__BIGNUM_FIRST, __BIGNUM_PLAIN_ONE) == 0, modulus

def test_moduli():
    """The moduli that are refused, and the longest that is not."""
    for bad in ["", "00", "01", "0001", "02", "0100", "fffffffffffffffe"]:
        assert __bignum_new_field(raw(bad), 1).is_none(), bad
    longest = [uint8(0xff)] * (__BIGNUM_MOST_BITS // 8)
    assert __bignum_new_field(longest, 1).is_some()
    var longer: list[uint8] = [1]
    longer.extend(longest.clone())
    assert __bignum_new_field(longer, 1).is_none()
    # zeros ahead count for nothing
    longer[0] = 0
    var field = __bignum_new_field(longer, 1).unwrap()
    assert len(field.store(__BIGNUM_ONE)) == __BIGNUM_MOST_BITS // 8
    field = __bignum_new_field([0, 0, 0, 0, 0, 0, 0, 0, 0, 7], 1).unwrap()
    assert field.store(__BIGNUM_MODULUS) == [7]

def test_load():
    """A number is read only when it is below the modulus."""
    var field = field_of("10000000000000007", 2)
    for good in ["", "00", "01", "010000000000000006", "0000000000000000000000000000000000000005"]:
        assert field.load(__BIGNUM_FIRST, raw(good)), good
        assert short(field.store(__BIGNUM_FIRST)) == short(raw(good)), good
    for bad in [
        "010000000000000007",
        "010000000000000008",
        "020000000000000000",
        "ffffffffffffffffffffffffffffffff",
        "0100000000000000000000000000000000",
    ]:
        assert field.load(__BIGNUM_FIRST, [3]) and not field.load(__BIGNUM_FIRST, raw(bad)), bad
        assert field.is_zero(__BIGNUM_FIRST), bad
    # below twice the modulus, it is taken off once
    for near, less in [
        ("06", "6"),
        ("010000000000000006", "10000000000000006"),
        ("010000000000000007", "0"),
        ("010000000000000009", "2"),
        ("02000000000000000d", "10000000000000006"),
    ]:
        assert field.load_near(__BIGNUM_FIRST, raw(near)), near
        assert short(field.store(__BIGNUM_FIRST)) == less, near
    for bad in ["02000000000000000e", "0100000000000000000000000000000000"]:
        assert not field.load_near(__BIGNUM_FIRST, raw(bad)), bad
        assert field.is_zero(__BIGNUM_FIRST), bad

def test_compare():
    """The order of numbers, decided by the highest word that differs."""
    var field = field_of("ffffffffffffffffffffffffffffffffffffffffffffffff", 2)
    numbers = [
        "",
        "01",
        "ffffffffffffffff",
        "010000000000000000",
        "01ffffffffffffffff",
        "0200000000000000000000000000000000",
        "020000000000000000ffffffffffffffff",
        "800000000000000000000000000000000000000000000000",
    ]
    for i, a in enumerate(numbers):
        for j, b in enumerate(numbers):
            assert field.load(__BIGNUM_FIRST, raw(a))
            assert field.load(__BIGNUM_FIRST + 1, raw(b))
            wanted = -1 if i < j else 1 if i > j else 0
            assert field.compare(__BIGNUM_FIRST, __BIGNUM_FIRST + 1) == wanted, f"{a} {b}"

def test_lengths():
    """Bits and zeros counted."""
    for text, zeros, bits in [
        ("", 0, 0),
        ("0000", 2, 0),
        ("01", 0, 1),
        ("0080", 1, 8),
        ("0100", 0, 9),
    ]:
        bytes = raw(text)
        assert __bignum_leading_zeros(bytes) == zeros and __bignum_bit_length(bytes) == bits, text

@panics("no such place")
def test_place():
    """A place that is not there stops the program, before any memory is read."""
    var field = field_of("7", 1)
    field.clear(__BIGNUM_FIRST + 1)

@panics("no such place")
def test_empty_field():
    """A field that `__bignum_new_field` did not make has no places, and no memory to read."""
    assert __BignumField().is_zero(__BIGNUM_FIRST)

@panics("place of its own")
def test_power_place():
    """A power cannot take its base's place."""
    var field = field_of("7", 1)
    field.power(__BIGNUM_FIRST, __BIGNUM_FIRST, [3])
