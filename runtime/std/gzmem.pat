# names: gzip gunzip
"""std.gzip's functions on bytes in memory, over zlib through the C
runtime (`pat_gz_deflate`, `pat_gz_inflate`): the same pat in the
interpreter and every compiled mode. Python's `gzip.compress` and
`gzip.decompress`."""

extern "C":
    fn __c_pat_gz_inflate(src: ptr[uint8], n: int, out: ptr[int]) -> int
    fn __c_pat_gz_deflate(src: ptr[uint8], n: int, level: int, out: ptr[int]) -> int
    fn __c_free(p: ptr[uint8])

def __gz_bytes_in(b: list[uint8]) -> ptr[uint8]:
    """A copy of bytes in memory the C runtime reads.

    b: the bytes.
    returns: the copy (one byte more, never empty), freed by the caller.
    """
    var n = len(b)
    unsafe:
        var p: ptr[uint8] = alloc(n + 1)
        for i in range(n):
            p[i] = b[i]
        return p

def __gz_bytes_out(addr: int, n: int) -> list[uint8]:
    """The bytes of a buffer the C runtime made, which is freed.

    addr: its address (0 for none).
    n: its length.
    returns: the bytes.
    """
    var out: list[uint8] = []
    if addr == 0:
        return out
    unsafe:
        var p: ptr[uint8] = ptr_at(addr)
        for i in range(n):
            out.append(p[i])
        __c_free(p)
    return out

def gunzip(b: list[uint8]) -> Result[list[uint8], IoError]:
    """Decompress gzip data held in memory (Python's `gzip.decompress`):
    every member of a multi-member stream in turn, as `gz_open` reads
    a file, zero bytes between and after members skipped.

    b: the compressed bytes.
    returns: the bytes, or an IoError (`gunzip: not gzip data`, `gunzip:
        truncated gzip data`, `gunzip: corrupt gzip data`: a bad CRC32 or
        length among them).
    """
    var n = len(b)
    var r = 0
    var addr = 0
    unsafe:
        var src = __gz_bytes_in(b)
        var out: ptr[int] = alloc(1)
        r = __c_pat_gz_inflate(src, n, out)
        addr = out[0]
        out.free()
        src.free()
    if r == -1:
        return Err(IoError("gunzip: not gzip data"))
    if r == -2:
        return Err(IoError("gunzip: truncated gzip data"))
    if r < 0:
        return Err(IoError("gunzip: corrupt gzip data"))
    return Ok(__gz_bytes_out(addr, r))

def gzip(b: list[uint8], level: int = 6) -> list[uint8]:
    """Compress bytes into one gzip member (Python's `gzip.compress`),
    with no file name and modification time 0: the same bytes give the
    same result.

    b: the bytes.
    level: zlib's compression level, 0 (stored) to 9 (smallest); another
        is a fault (a panic).
    returns: the gzip bytes.
    """
    if level < 0 or level > 9:
        panic(f"ValueError: gzip level {level} is not 0 to 9")
    var n = len(b)
    var r = 0
    var addr = 0
    unsafe:
        var src = __gz_bytes_in(b)
        var out: ptr[int] = alloc(1)
        r = __c_pat_gz_deflate(src, n, level, out)
        addr = out[0]
        out.free()
        src.free()
    return __gz_bytes_out(addr, r)
