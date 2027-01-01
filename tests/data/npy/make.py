"""The malformed and hostile .npy files tests/data/npy/hostile.pat loads,
written in the current directory (version 1.0 headers, padded as NumPy
pads them):

- ok.npy: two float64 values, the control
- huge.npy: 2**61 float64 values claimed, none there (the bytes overflow)
- big.npy: 2**40 float64 values claimed, eight bytes there
- zero_huge.npy: a zero extent beside two of 2**62 (the strides overflow)
- digits.npy: an extent of 20 digits (over int64)
- negative.npy: the extent -3
- junk_shape.npy: "(2 3)", no comma between the extents
- dims33.npy: 33 extents of 1
- descr_utf8.npy: a descr of non-ASCII bytes
- descr_long.npy: a descr of 40 characters
- nul_byte.npy: a NUL byte in the header before the descr
- short_header.npy: a header length past the end of the file
- trunc.npy: 4 float64 values claimed, one there

hostile.txt is what hostile.pat prints, in every mode.
"""
import struct


def npy(header, data=b""):
    h = header.encode("utf-8")
    pad = (64 - (10 + len(h) + 1) % 64) % 64
    h = h + b" " * pad + b"\n"
    return b"\x93NUMPY\x01\x00" + struct.pack("<H", len(h)) + h + data


def f8(shape):
    return "{'descr': '<f8', 'fortran_order': False, 'shape': %s, }" % shape


files = {
    "ok.npy": npy(f8("(2,)"), struct.pack("<2d", 1.5, -2.25)),
    "huge.npy": npy(f8("(2305843009213693952,)")),
    "big.npy": npy(f8("(1099511627776,)"), b"\0" * 8),
    "zero_huge.npy": npy(f8("(0, 4611686018427387904, 4611686018427387904)")),
    "digits.npy": npy(f8("(99999999999999999999,)")),
    "negative.npy": npy(f8("(-3,)")),
    "junk_shape.npy": npy(f8("(2 3)"), b"\0" * 48),
    "dims33.npy": npy(f8("(" + ", ".join(["1"] * 33) + ")"), b"\0" * 8),
    "descr_utf8.npy": npy("{'descr': '\u00e9\u00e98', 'fortran_order': False, 'shape': (1,), }", b"\0" * 8),
    "descr_long.npy": npy("{'descr': '" + "<" * 40 + "', 'fortran_order': False, 'shape': (1,), }", b"\0" * 8),
    "nul_byte.npy": npy("{\0'descr': '<f8', 'fortran_order': False, 'shape': (1,), }", b"\0" * 8),
    "short_header.npy": b"\x93NUMPY\x01\x00" + struct.pack("<H", 4000) + b"{'descr'",
    "trunc.npy": npy(f8("(4,)"), b"\0" * 8),
}
for name, b in files.items():
    with open(name, "wb") as f:
        f.write(b)
