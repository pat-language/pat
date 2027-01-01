# names: __DER_BOOLEAN __DER_INTEGER __DER_BIT_STRING __DER_OCTET_STRING __DER_NULL __DER_OID __DER_SEQUENCE __DER_SET __DerError __DerValue __DerReader __der_whole __der_inside __der_copy_of __der_contents_of __der_holds __der_same __der_read_boolean __der_check_integer __der_read_positive __der_read_small __der_read_bits __der_read_flags __der_check_oid __der_read_time
# calls: builtins fmt
"""DER read strictly: the encoding of certificates and of ECDSA signatures (X.690).

Nothing is copied: a `__DerValue` says where a value is in the bytes, and a `__DerReader` walks
through the values that follow each other in a part of them. Whatever the bytes are, a
call ends with a result or a `__DerError`, and a value never goes past the one that it is
in. A tag has one byte: certificates have no other.

Experimental, and for `--target aarch64-edios` alone: see runtime/std/tls13.pat.
"""

__DER_BOOLEAN = 0x01
__DER_INTEGER = 0x02
__DER_BIT_STRING = 0x03
__DER_OCTET_STRING = 0x04
__DER_NULL = 0x05
__DER_OID = 0x06
__DER_UTC_TIME = 0x17
__DER_GENERALIZED_TIME = 0x18
__DER_SEQUENCE = 0x30
__DER_SET = 0x31

# a tag whose number goes on in the next bytes has all these bits
__DER_LONG_TAG = 0x1f
# a first byte of length that says how many bytes of length follow
__DER_LONG_LENGTH = 0x80
# those bytes, at most: this is enough for 4 GB
__DER_MOST_LENGTH_BYTES = 4

__DER_DAY = 86400
__DER_ZERO = 0x30
__DER_LETTER_Z = 0x5a

class __DerError:
    """Bytes that are not the DER that is expected.

    what: what is wrong with them.
    """
    what: str

    @trait(Error)
    def message(self) -> str:
        """Why.

        returns: what is wrong.
        """
        return self.what

@copy
class __DerValue:
    """Where a value is.

    tag: its tag, whole.
    start: the tag's place.
    at: where the contents start.
    end: the first place past them.
    """
    tag: int
    start: int
    at: int
    end: int

@copy
class __DerReader:
    """A walk through values that follow each other.

    at: where the next one starts.
    end: the first place past the last one.
    """
    at: int
    end: int

    def more(self) -> bool:
        """Is there another value?

        returns: whether there is.
        """
        return self.at < self.end

    def next(var self, bytes: list[uint8]) -> __DerValue throws __DerError:
        """The next value, whatever it is.

        bytes: where the values are.
        returns: where it is.
        throws __DerError: there is none, or it is not well made.
        """
        value = __der_read_value(bytes, self.at, self.end)
        self.at = value.end
        return value

    def take(var self, bytes: list[uint8], tag: int) -> __DerValue throws __DerError:
        """The next value, which has to be of one kind.

        bytes: where the values are.
        tag: the kind.
        returns: where it is.
        throws __DerError: it is of another kind, or there is none, or it is not well made.
        """
        value = self.next(bytes)
        if value.tag != tag:
            raise __DerError(f"tag {value.tag:#x} where {tag:#x} is expected")
        return value

    def take_if(var self, bytes: list[uint8], tag: int) -> Option[__DerValue] throws __DerError:
        """The next value, if it is of one kind.

        bytes: where the values are.
        tag: the kind.
        returns: where it is; None, and the walk stays there, when the next value is of
            another kind or there is none.
        throws __DerError: it is of that kind and not well made.
        """
        if self.at >= self.end or int(bytes[self.at]) != tag:
            return None
        return Some(self.next(bytes))

    def finish(self) throws __DerError:
        """Check that no value is left.

        throws __DerError: there is one.
        """
        if self.at != self.end:
            raise __DerError("more values than expected")

def __der_read_value(bytes: list[uint8], at: int, end: int) -> __DerValue throws __DerError:
    """Read a tag and a length.

    bytes: where the value is.
    at: where it starts.
    end: where what it is in ends, which is in `bytes`.
    returns: where it is.
    throws __DerError: it does not end in time, or its length is not in the shortest form.
    """
    if end - at < 2:
        raise __DerError("a value is cut short")
    tag = int(bytes[at])
    if tag & __DER_LONG_TAG == __DER_LONG_TAG:
        raise __DerError("a tag of several bytes")
    first = int(bytes[at + 1])
    var length = first
    var start = at + 2
    if first >= __DER_LONG_LENGTH:
        count = first - __DER_LONG_LENGTH
        # 0 is BER's length without a number, where an end mark follows
        if count == 0 or count > __DER_MOST_LENGTH_BYTES:
            raise __DerError("a length that is not definite, or too long")
        if end - start < count:
            raise __DerError("a length is cut short")
        length = 0
        for i in range(count):
            length = length << 8 | int(bytes[start + i])
        if length < __DER_LONG_LENGTH or length >> (8 * (count - 1)) == 0:
            raise __DerError("a length that is not in its shortest form")
        start += count
    if length > end - start:
        raise __DerError("a value goes past what it is in")
    return __DerValue(tag, at, start, start + length)

def __der_whole(bytes: list[uint8], tag: int) -> __DerValue throws __DerError:
    """Read the one value that all the bytes make.

    bytes: the value.
    tag: what it has to be.
    returns: where it is.
    throws __DerError: it is of another kind or not well made, or something follows it.
    """
    var reader = __DerReader(0, len(bytes))
    value = reader.take(bytes, tag)
    reader.finish()
    return value

def __der_inside(value: __DerValue) -> __DerReader:
    """Walk through the values that a value is made of.

    value: a SEQUENCE, a SET, an OCTET STRING that holds DER...
    returns: the walk.
    """
    return __DerReader(value.at, value.end)

def __der_copy_of(bytes: list[uint8], value: __DerValue) -> list[uint8]:
    """A value with its tag and its length.

    bytes: where it is.
    value: which one.
    returns: a copy.
    """
    return bytes[value.start:value.end]

def __der_contents_of(bytes: list[uint8], value: __DerValue) -> list[uint8]:
    """A value without its tag and its length.

    bytes: where it is.
    value: which one.
    returns: a copy.
    """
    return bytes[value.at:value.end]

def __der_holds(bytes: list[uint8], value: __DerValue, wanted: list[uint8]) -> bool:
    """Are these the contents of a value? An OID is compared so.

    bytes: where the value is.
    value: which one.
    wanted: the contents to compare with.
    returns: whether they are the same.
    """
    if value.end - value.at != len(wanted):
        return false
    for i, byte in enumerate(wanted):
        if bytes[value.at + i] != byte:
            return false
    return true

def __der_same(bytes: list[uint8], one: __DerValue, other: __DerValue) -> bool:
    """Are two values the same, tag and length included?

    bytes: where both are.
    one: the first.
    other: the second.
    returns: whether they are.
    """
    if one.end - one.start != other.end - other.start:
        return false
    for i in range(one.end - one.start):
        if bytes[one.start + i] != bytes[other.start + i]:
            return false
    return true

def __der_read_boolean(bytes: list[uint8], value: __DerValue) -> bool throws __DerError:
    """The truth of a BOOLEAN.

    bytes: where it is.
    value: which one.
    returns: it.
    throws __DerError: it is neither 0 nor 0xff, or not of one byte.
    """
    if value.end - value.at != 1:
        raise __DerError("a BOOLEAN that is not of one byte")
    byte = bytes[value.at]
    if byte != 0 and byte != 0xff:
        raise __DerError("a BOOLEAN that is neither 0 nor 0xff")
    return byte == 0xff

def __der_check_integer(bytes: list[uint8], value: __DerValue) throws __DerError:
    """Check that an INTEGER is in its shortest form.

    bytes: where it is.
    value: which one.
    throws __DerError: it has no byte, or one that says nothing.
    """
    if value.at == value.end:
        raise __DerError("an INTEGER without a byte")
    if value.end - value.at > 1:
        next_is_high = bytes[value.at + 1] >= 0x80
        first = bytes[value.at]
        if (first == 0 and not next_is_high) or (first == 0xff and next_is_high):
            raise __DerError("an INTEGER that is not in its shortest form")

def __der_read_positive(bytes: list[uint8], value: __DerValue) -> list[uint8] throws __DerError:
    """The bytes of an INTEGER above 0.

    bytes: where it is.
    value: which one.
    returns: them, the highest first, which is not 0.
    throws __DerError: it is 0 or below, or not in its shortest form.
    """
    __der_check_integer(bytes, value)
    if bytes[value.at] >= 0x80:
        raise __DerError("an INTEGER below 0")
    if bytes[value.at] != 0:
        return __der_contents_of(bytes, value)
    if value.end - value.at == 1:
        raise __DerError("an INTEGER that is 0")
    return bytes[value.at + 1:value.end]

def __der_read_small(bytes: list[uint8], value: __DerValue, most: int) -> int throws __DerError:
    """An INTEGER that is a count.

    bytes: where it is.
    value: which one.
    most: what it is taken for when it is larger.
    returns: it, from 0 to `most`.
    throws __DerError: it is below 0, or not in its shortest form.
    """
    __der_check_integer(bytes, value)
    if bytes[value.at] >= 0x80:
        raise __DerError("an INTEGER below 0")
    var number = 0
    for i in range(value.at, value.end):
        number = number << 8 | int(bytes[i])
        if number > most:
            return most
    return number

def __der_read_bits(bytes: list[uint8], value: __DerValue) -> list[uint8] throws __DerError:
    """A BIT STRING that is made of whole bytes: a key, a signature.

    bytes: where it is.
    value: which one.
    returns: a copy of the bytes.
    throws __DerError: it has bits that are not used.
    """
    if value.at == value.end or bytes[value.at] != 0:
        raise __DerError("a BIT STRING that is not made of whole bytes")
    return bytes[value.at + 1:value.end]

def __der_read_flags(bytes: list[uint8], value: __DerValue) -> int throws __DerError:
    """A BIT STRING that is a set of flags: the first 16 of them.

    bytes: where it is.
    value: which one.
    returns: a number of 16 bits, where flag 0 is the highest.
    throws __DerError: its count of bits that are not used is wrong, or one of them is set.
    """
    if value.at == value.end:
        raise __DerError("a BIT STRING without a byte")
    unused = int(bytes[value.at])
    count = value.end - value.at - 1
    if unused > 7 or (count == 0 and unused != 0):
        raise __DerError("a BIT STRING with a wrong count of bits")
    if count > 0 and int(bytes[value.end - 1]) & ((1 << unused) - 1) != 0:
        raise __DerError("a BIT STRING with a bit set past its end")
    high = int(bytes[value.at + 1]) if count > 0 else 0
    low = int(bytes[value.at + 2]) if count > 1 else 0
    return high << 8 | low

def __der_check_oid(bytes: list[uint8], value: __DerValue) throws __DerError:
    """Check that an OID is well made, so that two that are equal have the same bytes.

    bytes: where it is.
    value: which one.
    throws __DerError: it has no byte, or a number in it is cut short or not in its shortest
        form.
    """
    if value.at == value.end:
        raise __DerError("an OID without a byte")
    var starts = true
    for i in range(value.at, value.end):
        if starts and bytes[i] == 0x80:
            raise __DerError("an OID with a number that is not in its shortest form")
        starts = bytes[i] < 0x80
    if not starts:
        raise __DerError("an OID that is cut short")

def __der_days_of(year: int, month: int, day: int) -> int:
    """The number of a day.

    year: from 1.
    month: from 1.
    day: from 1.
    returns: the days from 1970-01-01 to it.
    """
    # years counted from March on: the day that some of them have more is their last
    y = year - 1 if month <= 2 else year
    m = month + 9 if month <= 2 else month - 3
    return y * 365 + y // 4 - y // 100 + y // 400 + (153 * m + 2) // 5 + day - 719469

def __der_read_time(bytes: list[uint8], value: __DerValue) -> int throws __DerError:
    """A date, in the two forms of RFC 5280: YYMMDDHHMMSSZ and YYYYMMDDHHMMSSZ.

    bytes: where it is.
    value: a UTCTime or a GeneralizedTime.
    returns: seconds since 1970, below 0 for what is before.
    throws __DerError: it has another tag or another form, or there is no such date.
    """
    year_digits = match value.tag:
        case 0x17: 2
        case 0x18: 4
        case _: 0
    if year_digits == 0:
        raise __DerError("a date of another kind")
    last = value.end - 1
    if value.end - value.at != year_digits + 11 or bytes[last] != __DER_LETTER_Z:
        raise __DerError("a date that is not written to the second, in UTC")
    for i in range(value.at, last):
        if bytes[i] < __DER_ZERO or bytes[i] > __DER_ZERO + 9:
            raise __DerError("a date with something else than digits")
    at = value.at + year_digits
    short = __der_two_digits(bytes, value.at)
    # RFC 5280: a UTCTime is between 1950 and 2049
    year = (short * 100 + __der_two_digits(bytes, value.at + 2) if year_digits == 4 else short + (1900 if short >= 50 else 2000))
    month = __der_two_digits(bytes, at)
    day = __der_two_digits(bytes, at + 2)
    hour = __der_two_digits(bytes, at + 4)
    minute = __der_two_digits(bytes, at + 6)
    second = __der_two_digits(bytes, at + 8)
    if year < 1 or month < 1 or month > 12 or day < 1:
        raise __DerError("a date that does not exist")
    next_month = __der_days_of(year + month // 12, month % 12 + 1, 1)
    number = __der_days_of(year, month, day)
    if number >= next_month or hour > 23 or minute > 59 or second > 59:
        raise __DerError("a date that does not exist")
    return number * __DER_DAY + hour * 3600 + minute * 60 + second

def __der_two_digits(bytes: list[uint8], at: int) -> int:
    """A number of two digits, which were checked.

    bytes: where it is.
    at: the first digit.
    returns: the number.
    """
    return int(bytes[at] - __DER_ZERO) * 10 + int(bytes[at + 1] - __DER_ZERO)
