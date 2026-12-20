"""Fuzz harness for the C runtime's value codec (`pat_value_decode` and
`pat_value_encode`, what a notebook's state file holds): the input
decoded as one value and encoded again; those bytes, decoded and
encoded once more, must come back the same (a decoded value may
normalise the input: a set's order, a bool's byte)."""

from std.args import argv

extern "C":
    fn pat_value_decode(p: ptr[uint8], n: int) -> int
    fn pat_value_encode(v: int, out: ptr[int], n: ptr[int]) -> int
    fn pat_release(v: int)
    fn free(p: ptr[uint8])

def round(b: list[uint8]) -> Option[list[uint8]]:
    """Bytes decoded as a value and encoded again.

    b: the bytes.
    returns: the value's bytes, None when they are not a value or it
        cannot be encoded.
    """
    var n = len(b)
    unsafe:
        var p: ptr[uint8] = alloc(n)
        for i in range(n):
            p[i] = b[i]
        var v = pat_value_decode(p, n)
        p.free()
        if v == 0:
            return None
        var out: ptr[int] = alloc(1)
        var len_out: ptr[int] = alloc(1)
        var r: Option[list[uint8]] = None
        if pat_value_encode(v, out, len_out) == 0:
            var q: ptr[uint8] = ptr_at(out[0])
            r = Some(q.to_bytes(len_out[0]))
            free(q)
        pat_release(v)
        out.free()
        len_out.free()
        return r

def main() throws IoError:
    """Decode the case named by the first argument.

    throws IoError: the case cannot be read.
    """
    match round(read_bytes(argv()[0])?):
        case None:
            print("not a value, or not encodable")
        case Some(once):
            print("a value of", len(once), "bytes")
            match round(once):
                case None:
                    panic("an encoded value does not decode")
                case Some(twice):
                    if twice != once:
                        panic("the codec is not stable")
