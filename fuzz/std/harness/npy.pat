"""Fuzz harness for std.array's .npy files: the input loaded as each
element type and rank below, and mapped. An array read is written back
with `save_npy` and must read again as itself; the mapped array must
equal the loaded one, and a file one refuses the other refuses alike."""

from std.args import argv
from std.array import load_npy, map_npy, save_npy

def same(what: str, a: str, b: str):
    """Two texts that must agree.

    what: what they are.
    a: the first.
    b: the second.
    """
    if a != b:
        panic(what + " differ")

def as_float_1(p: str):
    """The case as an `ndarray[float, 1]`.

    p: the case.
    """
    var r: Result[ndarray[float, 1], IoError] = load_npy(p)
    var m: Result[ndarray[float, 1], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("float/1", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("float/1", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[float, 1], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_float_2(p: str):
    """The case as an `ndarray[float, 2]`.

    p: the case.
    """
    var r: Result[ndarray[float, 2], IoError] = load_npy(p)
    var m: Result[ndarray[float, 2], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("float/2", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("float/2", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[float, 2], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_float_3(p: str):
    """The case as an `ndarray[float, 3]`.

    p: the case.
    """
    var r: Result[ndarray[float, 3], IoError] = load_npy(p)
    var m: Result[ndarray[float, 3], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("float/3", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("float/3", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[float, 3], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_int_1(p: str):
    """The case as an `ndarray[int, 1]`.

    p: the case.
    """
    var r: Result[ndarray[int, 1], IoError] = load_npy(p)
    var m: Result[ndarray[int, 1], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("int/1", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("int/1", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[int, 1], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_int_2(p: str):
    """The case as an `ndarray[int, 2]`.

    p: the case.
    """
    var r: Result[ndarray[int, 2], IoError] = load_npy(p)
    var m: Result[ndarray[int, 2], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("int/2", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("int/2", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[int, 2], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_int32_1(p: str):
    """The case as an `ndarray[int32, 1]`.

    p: the case.
    """
    var r: Result[ndarray[int32, 1], IoError] = load_npy(p)
    var m: Result[ndarray[int32, 1], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("int32/1", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("int32/1", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[int32, 1], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_uint8_1(p: str):
    """The case as an `ndarray[uint8, 1]`.

    p: the case.
    """
    var r: Result[ndarray[uint8, 1], IoError] = load_npy(p)
    var m: Result[ndarray[uint8, 1], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("uint8/1", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("uint8/1", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[uint8, 1], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_uint8_3(p: str):
    """The case as an `ndarray[uint8, 3]`.

    p: the case.
    """
    var r: Result[ndarray[uint8, 3], IoError] = load_npy(p)
    var m: Result[ndarray[uint8, 3], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("uint8/3", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("uint8/3", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[uint8, 3], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_float32_2(p: str):
    """The case as an `ndarray[float32, 2]`.

    p: the case.
    """
    var r: Result[ndarray[float32, 2], IoError] = load_npy(p)
    var m: Result[ndarray[float32, 2], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("float32/2", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("float32/2", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[float32, 2], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_float16_1(p: str):
    """The case as an `ndarray[float16, 1]`.

    p: the case.
    """
    var r: Result[ndarray[float16, 1], IoError] = load_npy(p)
    var m: Result[ndarray[float16, 1], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("float16/1", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("float16/1", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[float16, 1], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_uint64_1(p: str):
    """The case as an `ndarray[uint64, 1]`.

    p: the case.
    """
    var r: Result[ndarray[uint64, 1], IoError] = load_npy(p)
    var m: Result[ndarray[uint64, 1], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("uint64/1", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("uint64/1", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[uint64, 1], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_int8_1(p: str):
    """The case as an `ndarray[int8, 1]`.

    p: the case.
    """
    var r: Result[ndarray[int8, 1], IoError] = load_npy(p)
    var m: Result[ndarray[int8, 1], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("int8/1", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("int8/1", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[int8, 1], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_uint16_1(p: str):
    """The case as an `ndarray[uint16, 1]`.

    p: the case.
    """
    var r: Result[ndarray[uint16, 1], IoError] = load_npy(p)
    var m: Result[ndarray[uint16, 1], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("uint16/1", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("uint16/1", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[uint16, 1], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_uint32_1(p: str):
    """The case as an `ndarray[uint32, 1]`.

    p: the case.
    """
    var r: Result[ndarray[uint32, 1], IoError] = load_npy(p)
    var m: Result[ndarray[uint32, 1], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("uint32/1", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("uint32/1", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[uint32, 1], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def as_int16_1(p: str):
    """The case as an `ndarray[int16, 1]`.

    p: the case.
    """
    var r: Result[ndarray[int16, 1], IoError] = load_npy(p)
    var m: Result[ndarray[int16, 1], IoError] = map_npy(p)
    match r:
        case Err(e):
            print("int16/1", e.message())
            match m:
                case Ok(_):
                    panic("map_npy read what load_npy refused")
                case Err(f):
                    same("the errors", e.message(), f.message())
        case Ok(a):
            var text = str(a)
            print("int16/1", a.shape(), text)
            match m:
                case Ok(b):
                    same("load_npy and map_npy", text, str(b))
                case Err(f):
                    panic("map_npy refused what load_npy read: " + f.message())
            save_npy(p + ".rt.npy", a).unwrap()
            var c: Result[ndarray[int16, 1], IoError] = load_npy(p + ".rt.npy")
            same("the round trip", text, str(c.unwrap()))

def main():
    """Read the case named by the first argument as every type."""
    var p = argv()[0]
    as_float_1(p)
    as_float_2(p)
    as_float_3(p)
    as_int_1(p)
    as_int_2(p)
    as_int32_1(p)
    as_uint8_1(p)
    as_uint8_3(p)
    as_float32_2(p)
    as_float16_1(p)
    as_uint64_1(p)
    as_int8_1(p)
    as_uint16_1(p)
    as_uint32_1(p)
    as_int16_1(p)
