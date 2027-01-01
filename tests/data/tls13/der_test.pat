"""The reader of DER: `pat test der_test.pat`, here."""

WRONG = "refused"

def hex(text: str) -> list[uint8]:
    """Bytes.

    text: them, in hexadecimal; blanks count for nothing.
    returns: the bytes.
    """
    try:
        return unhexlify(text.replace(" ", ""))
    except ValueError as e:
        panic(e.message())

def value_of(text: str) -> str:
    """How a value is read.

    text: its bytes, in hexadecimal.
    returns: its tag and its contents, or WRONG.
    """
    bytes = hex(text)
    try:
        v = __der_read_value(bytes, 0, len(bytes))
        assert v.start == 0 and v.end <= len(bytes)
        return f"{v.tag:02x}:{hexlify(__der_contents_of(bytes, v))}"
    except __DerError:
        return WRONG

def read_as(kind: str, text: str) -> str:
    """What a value says.

    kind: how to read it.
    text: its bytes, in hexadecimal.
    returns: what it says, or WRONG.
    """
    bytes = hex(text)
    try:
        v = __der_read_value(bytes, 0, len(bytes))
        if kind == "boolean":
            return str(__der_read_boolean(bytes, v))
        if kind == "integer":
            __der_check_integer(bytes, v)
            return "good"
        if kind == "positive":
            return hexlify(__der_read_positive(bytes, v))
        if kind == "small":
            return str(__der_read_small(bytes, v, 1000))
        if kind == "bits":
            return hexlify(__der_read_bits(bytes, v))
        if kind == "flags":
            return f"{__der_read_flags(bytes, v):04x}"
        if kind == "oid":
            __der_check_oid(bytes, v)
            return "good"
        return str(__der_read_time(bytes, v))
    except __DerError:
        return WRONG

def time(tag: str, text: str) -> str:
    """What a date says.

    tag: its tag, in hexadecimal.
    text: its contents.
    returns: seconds since 1970, or WRONG.
    """
    return read_as("time", f"{tag}{len(text):02x}{hexlify(encode_utf8(text))}")

def check(kind: str, cases: list[(str, str)]):
    """Check how values are read.

    kind: how to read them.
    cases: for each, its bytes and the answer.
    """
    for text, answer in cases:
        got = read_as(kind, text)
        assert got == answer, f"{kind} {text}: {got}, not {answer}"

def test_lengths():
    """A length is definite, in its shortest form, and stays inside."""
    assert value_of("0400") == "04:"
    assert value_of("0401 05") == "04:05"
    # what follows the value is left alone
    assert value_of("0401 05 06") == "04:05"
    long = "00" * 127
    assert value_of(f"047f {long}") == f"04:{long}"
    assert value_of(f"0481 80 {long} 00") == f"04:{long}00"
    assert value_of(f"0481 7f {long}") == WRONG, "127 has a shorter form"
    assert value_of("0481 01 05") == WRONG
    assert value_of("0481 00") == WRONG
    more = "00" * 256
    assert value_of(f"0482 0100 {more}") == f"04:{more}"
    assert value_of(f"0482 00ff {more}") == WRONG, "255 has a shorter form"
    assert value_of(f"0483 000100 {more}") == WRONG
    assert value_of(f"0484 00000100 {more}") == WRONG
    assert value_of("0480 0000") == WRONG, "a length that is not definite"
    assert value_of("0485 0000000001 05") == WRONG
    assert value_of("04ff 05") == WRONG
    for cut in [
        "",
        "04",
        "0401",
        "0402 05",
        "0481",
        "0482 01",
        "0484 ffffffff",
        "0484 ffffffff 00",
    ]:
        assert value_of(cut) == WRONG, cut
    # a tag of several bytes
    assert value_of("1f20 00") == WRONG
    assert value_of("bf8100 00") == WRONG
    var big = [uint8(0)] * 70005
    big[0] = 0x04
    big[1] = 0x83
    big[2] = 0x01
    big[3] = 0x11
    big[4] = 0x70
    try:
        v = __der_whole(big, __DER_OCTET_STRING)
        assert v.at == 5 and v.end == 70005
    except __DerError as e:
        panic(e.what)

def test_inside():
    """A value never goes past the one that it is in, whatever follows."""
    bytes = hex("3003 0202 01 02 0500")
    try:
        outer = __der_read_value(bytes, 0, len(bytes))
        assert outer.end == 5
        var reader = __der_inside(outer)
        _ = reader.next(bytes)
        assert false, "a value went past its parent"
    except __DerError as e:
        assert e.what.contains("past"), e.what

def test_walk() throws __DerError:
    """Values follow each other, each of the kind that is expected.

    throws __DerError: one is not.
    """
    bytes = hex("300a 020105 0101ff 0402aabb")
    var reader = __der_inside(__der_whole(bytes, __DER_SEQUENCE))
    assert reader.take_if(bytes, __DER_BOOLEAN).is_none(), "the walk stays there"
    number = reader.take(bytes, __DER_INTEGER)
    assert __der_holds(bytes, number, [5]) and not __der_holds(bytes, number, [6])
    assert not __der_holds(bytes, number, []) and not __der_holds(bytes, number, [5, 5])
    truth = reader.take_if(bytes, __DER_BOOLEAN).expect("a BOOLEAN")
    assert __der_read_boolean(bytes, truth)
    assert (try finish(reader) except WRONG) == WRONG
    assert (try take(reader, bytes, __DER_INTEGER) except WRONG) == WRONG
    last = reader.take(bytes, __DER_OCTET_STRING)
    assert (
        __der_contents_of(bytes, last) == hex("aabb")
        and __der_copy_of(bytes, last) == hex("0402aabb")
    )
    reader.finish()
    assert not reader.more() and reader.take_if(bytes, __DER_OCTET_STRING).is_none()
    assert (try take(reader, bytes, __DER_INTEGER) except WRONG) == WRONG

def finish(reader: __DerReader) -> str throws __DerError:
    """End a walk.

    reader: it.
    returns: nothing.
    throws __DerError: it is not at its end.
    """
    reader.finish()
    return ""

def take(reader: __DerReader, bytes: list[uint8], tag: int) -> str throws __DerError:
    """Take a value.

    reader: the walk.
    bytes: where the values are.
    tag: the kind.
    returns: nothing.
    throws __DerError: there is no such value.
    """
    var walk = reader
    _ = walk.take(bytes, tag)
    return ""

def test_whole():
    """Nothing follows a value that is alone."""
    for text, good in [("3000", true), ("3000 00", false), ("3100", false), ("", false)]:
        bytes = hex(text)
        var is_good = true
        try:
            _ = __der_whole(bytes, __DER_SEQUENCE)
        except __DerError:
            is_good = false
        assert is_good == good, text

def test_same() throws __DerError:
    """Two values are the same when all their bytes are.

    throws __DerError: they are not read.
    """
    bytes = hex("020105 020105 020106 040105 02020505")
    var reader = __DerReader(0, len(bytes))
    var all: list[__DerValue] = []
    while reader.more():
        all.append(reader.next(bytes))
    assert [__der_same(bytes, all[0], v) for v in all] == [true, true, false, false, false]

def test_boolean():
    """Two values, and no other."""
    check(
        "boolean",
        [
            ("0101ff", "true"),
            ("010100", "false"),
            ("010101", WRONG),
            ("0100", WRONG),
            ("0102ffff", WRONG),
        ],
    )

def test_integer():
    """The shortest form alone."""
    check(
        "integer",
        [
            ("020100", "good"),
            ("0201ff", "good"),
            ("02020080", "good"),
            ("0202ff7f", "good"),
            ("0200", WRONG),
            ("0202007f", WRONG),
            ("0202ff80", WRONG),
            ("02020000", WRONG),
        ],
    )
    check(
        "positive",
        [
            ("020105", "05"),
            ("02020080", "80"),
            ("0203010001", "010001"),
            ("020100", WRONG),
            ("020180", WRONG),
            ("0202ff7f", WRONG),
            ("02020001", WRONG),
            ("0200", WRONG),
        ],
    )
    check(
        "small",
        [
            ("020100", "0"),
            ("020103", "3"),
            ("020203e7", "999"),
            ("020203e8", "1000"),
            ("020203e9", "1000"),
            (f"0210 7f{"ff" * 15}", "1000"),
            ("0201ff", WRONG),
            ("0200", WRONG),
            ("02020003", WRONG),
        ],
    )

def test_bits():
    """Whole bytes, or flags with the bits that are not used at 0."""
    check("bits", [("030100", ""), ("0303000102", "0102"), ("0300", WRONG), ("0303010102", WRONG)])
    check(
        "flags",
        [
            ("03020780", "8000"),
            ("03020106", "0600"),
            ("0303070080", "0080"),
            ("030100", "0000"),
            ("030400800001", "8000"),
            ("0300", WRONG),
            ("030101", WRONG),
            ("03020880", WRONG),
            ("03020107", WRONG),
            ("030207c0", WRONG),
        ],
        # the third byte of flags is not looked at
    )

def test_oid():
    """Numbers in their shortest form, which end."""
    check(
        "oid",
        [
            ("0603551d11", "good"),
            ("06032a8648", "good"),
            ("06022a86", WRONG),
            ("06042a864886", WRONG),
            ("06062a864886f70d", "good"),
            ("0600", WRONG),
            ("0603558011", WRONG),
            ("0602802a", WRONG),
            ("0603818001", "good"),
        ],
    )

def test_time():
    """The two forms of RFC 5280, and days that exist."""
    assert time("17", "700101000000Z") == "0"
    assert time("17", "270101000000Z") == "1798761600"
    assert time("17", "491231235959Z") == "2524607999"
    assert time("17", "500101000000Z") == "-631152000", "1950, not 2050"
    assert time("17", "000229120000Z") == "951825600"
    assert time("18", "20500101000000Z") == "2524608000"
    assert time("18", "20270101000000Z") == "1798761600"
    assert time("18", "99991231235959Z") == "253402300799"
    assert time("18", "00010101000000Z") == "-62135596800"
    for text in [
        "270101000000",
        "2701010000Z",
        "270101000000+0100",
        "270101000000z",
        "270001000000Z",
        "271301000000Z",
        "270100000000Z",
        "270132000000Z",
        "270431000000Z",
        "270229000000Z",
        "270101240000Z",
        "270101006000Z",
        "270101000060Z",
        "2701010000 0Z",
        "2701010000/0Z",
        "2701010000:0Z",
        "-70101000000Z",
        "20270101000000Z",
        "",
        "Z",
    ]:
        assert time("17", text) == WRONG, text
    for text in [
        "270101000000Z",
        "20270101000000",
        "202701010000Z",
        "20270101000000.5Z",
        "20270101000000+0000",
        "21000229000000Z",
        "00000101000000Z",
    ]:
        assert time("18", text) == WRONG, text
    assert time("16", "270101000000Z") == WRONG
    # each day from 1950 to 2150 follows the one before
    var day = __der_days_of(1950, 1, 1)
    for year in range(1950, 2151):
        for month in range(1, 13):
            assert __der_days_of(year, month, 1) == day, f"{year}-{month}"
            is_leap = year % 4 == 0 and (year % 100 != 0 or year % 400 == 0)
            february = 29 if is_leap else 28
            day += february if month == 2 else (30 if month in [4, 6, 9, 11] else 31)

def test_any_bytes():
    """Bytes drawn at random are read or refused, and no value goes past its place."""
    var rng = chacha8(9)
    tags: list[uint8] = [0x01, 0x02, 0x03, 0x06, 0x17, 0x30, 0x80, 0x81, 0x82, 0xff, 0x00, 0x04]
    var values = 0
    for _ in range(20000):
        bytes = [tags[rng.randrange(0, 12)] for _ in range(rng.randrange(0, 24))]
        var reader = __DerReader(0, len(bytes))
        try:
            while reader.more():
                before = reader.at
                v = reader.next(bytes)
                assert v.start == before and v.at > before and v.at <= v.end and v.end <= len(bytes)
                values += 1
                for kind in range(7):
                    try_read(bytes, v, kind)
        except __DerError:
            pass
    assert values > 1000, f"{values} values"

def try_read(bytes: list[uint8], v: __DerValue, kind: int):
    """Read a value in one way; what it gives does not count.

    bytes: where it is.
    v: which one.
    kind: the way.
    """
    try:
        if kind == 0:
            _ = __der_read_boolean(bytes, v)
        elif kind == 1:
            _ = __der_read_positive(bytes, v)
        elif kind == 2:
            _ = __der_read_small(bytes, v, 100)
        elif kind == 3:
            _ = __der_read_bits(bytes, v)
        elif kind == 4:
            _ = __der_read_flags(bytes, v)
        elif kind == 5:
            __der_check_oid(bytes, v)
        else:
            _ = __der_read_time(bytes, v)
    except __DerError:
        pass
