"""load_npy and map_npy on malformed and hostile files
(tests/data/npy/make.py): each an IoError, never an array larger than
its memory."""

import std.array

def show(name: str):
    """Load a file as a rank-1 float array, then map it.

    name: the file, in tests/data/npy.
    """
    var r: Result[ndarray[float, 1], IoError] = load_npy(name)
    match r:
        case Ok(a):
            print(name, "loaded", a.size(), a[0])
        case Err(e):
            print(e)
    var m: Result[ndarray[float, 1], IoError] = map_npy(name)
    match m:
        case Ok(a):
            print(name, "mapped", a.size())
        case Err(e):
            print(e)

def main():
    """Every file in turn."""
    for name in [
        "ok.npy",
        "huge.npy",
        "big.npy",
        "digits.npy",
        "negative.npy",
        "junk_shape.npy",
        "dims33.npy",
        "descr_utf8.npy",
        "descr_long.npy",
        "nul_byte.npy",
        "short_header.npy",
        "trunc.npy",
    ]:
        show(name)
    var z: Result[ndarray[float, 3], IoError] = load_npy("zero_huge.npy")
    match z:
        case Ok(a):
            print("zero_huge.npy loaded", a.size())
        case Err(e):
            print(e)
