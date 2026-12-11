"""Fuzz harness for std.crypto's codecs: the input's bytes decoded as
UTF-8 (strict and lossy), and its text decoded as base64 (four
alphabets) and hex; each decoded value is encoded and decoded again."""

from std.args import argv
from std.crypto import (
    b64decode,
    b64decode_nopad,
    b64encode,
    b64encode_nopad,
    decode_utf8,
    decode_utf8_lossy,
    encode_utf8,
    hexlify,
    unhexlify,
    urlsafe_b64decode,
    urlsafe_b64decode_nopad,
    urlsafe_b64encode,
    urlsafe_b64encode_nopad,
)

def main() throws IoError:
    """Read the case named by the first argument.

    throws IoError: the case cannot be read.
    """
    var b = read_bytes(argv()[0])?
    var lossy = decode_utf8_lossy(b)
    print("lossy", len(lossy), lossy.byte_len())
    try:
        var s = decode_utf8(b)
        if encode_utf8(s) != b:
            panic("utf8 round trip")
        if s != lossy:
            panic("decode_utf8 and decode_utf8_lossy differ on valid UTF-8")
        print("utf8", len(s))
    except ValueError as e:
        print("utf8 ValueError", e.message().split("\0")[0])
    var text = lossy.trim()
    try:
        var d = b64decode(text)
        print("b64", d)
        if b64decode(b64encode(d)) != d:
            panic("b64 round trip")
    except ValueError as e:
        print("b64 ValueError", e.message().split("\0")[0])
    try:
        var d = urlsafe_b64decode(text)
        print("urlsafe", d)
        if urlsafe_b64decode(urlsafe_b64encode(d)) != d:
            panic("urlsafe b64 round trip")
    except ValueError as e:
        print("urlsafe ValueError", e.message().split("\0")[0])
    try:
        var d = b64decode_nopad(text)
        print("nopad", d)
        if b64decode_nopad(b64encode_nopad(d)) != d:
            panic("nopad b64 round trip")
    except ValueError as e:
        print("nopad ValueError", e.message().split("\0")[0])
    try:
        var d = urlsafe_b64decode_nopad(text)
        print("urlsafe nopad", d)
        if urlsafe_b64decode_nopad(urlsafe_b64encode_nopad(d)) != d:
            panic("urlsafe nopad b64 round trip")
    except ValueError as e:
        print("urlsafe nopad ValueError", e.message().split("\0")[0])
    try:
        var d = unhexlify(text)
        print("hex", d)
        if unhexlify(hexlify(d)) != d:
            panic("hex round trip")
    except ValueError as e:
        print("hex ValueError", e.message().split("\0")[0])
