# names: gz_open
# calls: fs names
"""std.gzip in Pat (typed MIR, milestone 6) for the compiled modes (the
interpreter keeps its own, the reference), over zlib: reading gzip, BGZF
(concatenated gzip members) through zlib's gz functions and plain text
as File reads it, writing gzip through zlib; writing BGZF compresses 0xff00-byte blocks into a
stdio stream, each a gzip member with the BC extra field holding its
size, then the empty block as the end marker. `GzFile` replaces the
checker's opaque type of the name when the library is compiled with the
program. (zlib's `uLong` is a word: the 64-bit hosts' C ABI.)"""

extern "C":
    fn __c_gzopen(path: str, mode: str) -> ptr[uint8]
    fn __c_gzdopen(fd: int32, mode: str) -> ptr[uint8]
    fn __c_lseek(fd: int32, offset: int, whence: int32) -> int
    fn __c_dup(fd: int32) -> int32
    fn __c_setvbuf(f: ptr[uint8], buf: ptr[uint8], mode: int32, size: int) -> int32
    fn __c_gzbuffer(gz: ptr[uint8], size: uint32) -> int32
    fn __c_gzread(gz: ptr[uint8], buf: ptr[uint8], n: uint32) -> int32
    fn __c_gzwrite(gz: ptr[uint8], buf: ptr[uint8], n: uint32) -> int32
    fn __c_gzclose(gz: ptr[uint8]) -> int32
    fn __c_gzerror(gz: ptr[uint8], number: ptr[int32]) -> ptr[uint8]
    fn __c_compressBound(n: int) -> int
    fn __c_compress2(dest: ptr[uint8], dest_len: ptr[int], src: ptr[uint8], n: int, level: int32) -> int32
    fn __c_crc32(crc: int, buf: ptr[uint8], n: uint32) -> int
    fn __c_memchr(s: ptr[uint8], c: int32, n: int) -> ptr[uint8]
    fn __c_memmove(dest: ptr[uint8], src: ptr[uint8], n: int) -> ptr[uint8]

# what a read of compressed data fails with, besides an errno
GZ_CORRUPT = -1
GZ_CUT = -2

class GzFile:
    """A gzip or BGZF file: its words are zlib's stream (0 when none; a
    plain file read: its stdio stream), whether it reads (1, 2 for a
    plain file), the BGZF stdio stream (0 when none), the BGZF
    block, the block's length, the read buffer and its capacity, the
    first unread byte, the end of the data read, the last line's start,
    the last line's length (-1 when there is none), and what a read
    failed with, until it is reported (`__gz_failed`), or whether a write
    that failed was reported, and the errno of zlib's first failed read.

    __d: the address of the words.
    """
    __d: int

    def read_line(self) -> Result[str, IoError]:
        """A line without its newline; "" at the end.

        returns: the line.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            if d[0] == 0 or d[1] == 0:
                panic("RuntimeError: the file is not open for reading")
            var n = __gz_line(d)
            if n < 0:
                if d[11] != 0:
                    return Err(IoError(__gz_failed(d)))
                return Ok("")
            return Ok(__gz_text(d, n))

    def next(var self) -> Option[str]:
        """`for line in g`: the next line without its newline, None at
        the end (a RuntimeError panic when not reading, or when the read
        fails: a loop has no other way to say it).

        returns: the line.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            if d[0] == 0 or d[1] == 0:
                panic("RuntimeError: the file is not open for reading")
            var n = __gz_line(d)
            if n < 0:
                if d[11] != 0:
                    panic("RuntimeError: " + __gz_failed(d))
                return None
            return Some(__gz_text(d, n))

    def skip_line(var self) -> int:
        """The next line passed over without making a string (a RuntimeError
        panic when not reading, or when the read fails).

        returns: its length in bytes without the newline, -1 at the end.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            if d[0] == 0 or d[1] == 0:
                panic("RuntimeError: the file is not open for reading")
            var n = __gz_line(d)
            if n < 0 and d[11] != 0:
                panic("RuntimeError: " + __gz_failed(d))
            return n

    def line_byte(self, i: int) -> uint8:
        """A byte of the line last read (by `next`, `read_line` or
        `skip_line`), read in place.

        i: its offset (from the end when negative); out of the line, an
            IndexError panic.
        returns: the byte.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            var n = d[10]
            var j = i
            if j < 0:
                j += n
            if j < 0 or j >= n:
                panic("IndexError: line byte offset out of bounds")
            var buf: ptr[uint8] = ptr_at(d[5])
            return buf[d[9] + j]

    def line_text(self) -> str:
        """The line last read (by `next`, `read_line` or `skip_line`) as a
        new string; "" when there is none.

        returns: the line.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            if d[10] < 0:
                return ""
            return __gz_text(d, d[10])

    def line_slice(self, i: int, j: int) -> str:
        """The bytes between two offsets of the line last read (by `next`,
        `read_line` or `skip_line`) as a new string, without copying the
        whole line.

        i: the first byte's offset.
        j: the offset past the last byte; 0 <= i <= j <= the line's
            length and neither offset inside a UTF-8 character (at a
            continuation byte), else an IndexError panic.
        returns: the string.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            if i < 0 or j < i or j > d[10]:
                panic("IndexError: line byte offsets out of bounds")
            var buf: ptr[uint8] = ptr_at(d[5])
            var t = buf.offset(d[9])
            if (i < d[10] and int(t[i]) & 192 == 128) or (j < d[10] and int(t[j]) & 192 == 128):
                panic("IndexError: line byte offset inside a UTF-8 character (slice at a character's first byte)")
            return __str_make_lossy(t.offset(i), j - i)

    def lines(self) -> Result[list[str], IoError]:
        """The remaining lines, without their newlines.

        returns: the lines.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            if d[0] == 0 or d[1] == 0:
                panic("RuntimeError: the file is not open for reading")
            var out: list[str] = []
            while true:
                var n = __gz_line(d)
                if n < 0:
                    break
                out.append(__gz_text(d, n))
            if d[11] != 0:
                return Err(IoError(__gz_failed(d)))
            return Ok(out)

    def read(self) -> Result[str, IoError]:
        """The rest of the file as one string.

        returns: the text, or an IoError: a read that failed, corrupt or
            truncated data.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            if d[0] == 0 or d[1] == 0:
                panic("RuntimeError: the file is not open for reading")
            d[10] = -1
            while __gz_fill(d) > 0:
                pass
            if d[11] != 0:
                return Err(IoError(__gz_failed(d)))
            var buf: ptr[uint8] = ptr_at(d[5])
            var s = __str_make_lossy(buf.offset(d[7]), d[8] - d[7])
            d[7] = d[8]
            return Ok(s)

    def write(self, s: str) -> Result[none, IoError]:
        """Write a string.

        s: the string.
        returns: Ok, or the IoError of a failed write.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            var t = __str_text(s)
            var n = __str_bytes(s)
            var e = 0
            if d[0] != 0 and d[1] == 0:
                if n > 0 and int(__c_gzwrite(ptr_at(d[0]), t, uint32(n))) != n:
                    e = __gz_errno()
            elif d[2] != 0:
                var block: ptr[uint8] = ptr_at(d[3])
                var at = 0
                while at < n and e == 0:
                    var k = n - at
                    if 65280 - d[4] < k:
                        k = 65280 - d[4]
                    for i in range(k):
                        block[d[4] + i] = t[at + i]
                    d[4] = d[4] + k
                    at += k
                    if d[4] == 65280:
                        e = __bgzf_block(ptr_at(d[2]), block, d[4])
                        d[4] = 0
            else:
                panic("RuntimeError: the file is not open for writing")
            if e != 0:
                d[11] = 1
                return Err(__write_error(e))
            return Ok(none)

    def close(self) -> Result[none, IoError]:
        """Write what is left and close (a BGZF stream gets its end
        marker).

        returns: Ok (a second close too), or the IoError of a write that
            failed and that `write` did not report; the file is closed all
            the same.
        """
        unsafe:
            var e = __gz_finish(ptr_at(self.__d))
            if e != 0:
                return Err(__write_error(e))
            return Ok(none)

    @trait(Display)
    def fmt(self) -> str:
        """A file prints as the interpreter's does.

        returns: "<GzFile>".
        """
        return "<GzFile>"

    def drop(own self):
        """Finish and close the file, free its buffers."""
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            __gz_finish(d)
            var line: ptr[uint8] = ptr_at(d[5])
            line.free()
            d.free()

def __gz_file_end(g: GzFile) -> none throws IoError:
    """The end of a `with` block that holds the file: it is closed.

    g: the file.
    throws IoError: as `close`.
    """
    g.close()?

def __gz_line(d: ptr[int]) -> int:
    """The next line in the read buffer (`__gz_scan`), its length kept as
    the last line's.

    d: the file's words (reading).
    returns: the line's length in bytes, -1 at the end or when a read
        failed.
    """
    unsafe:
        var n = __gz_scan(d)
        d[10] = n
        return n

def __gz_scan(d: ptr[int]) -> int:
    """The next line in the read buffer, its newline (`\n` or `\r\n`)
    removed: found with
    `memchr`, the buffer filled by `gzread` as needed (a plain file's
    bytes as they are, a compressed one's inflated), as File's.

    d: the file's words (reading).
    returns: the line's length in bytes (it starts at the buffer's byte
        d[9]), -1 at the end, and when a read failed (d[11]): the bytes
        read since the last newline stay in the buffer.
    """
    unsafe:
        var scanned = d[7]
        while true:
            var buf: ptr[uint8] = ptr_at(d[5])
            var nl = __c_memchr(buf.offset(scanned), int32(10), d[8] - scanned)
            if not nl.is_null():
                var at = nl.addr() - buf.addr()
                d[9] = d[7]
                d[7] = at + 1
                # a CRLF line ends at its `\r` too
                if at > d[9] and buf[at - 1] == uint8(13):
                    return at - 1 - d[9]
                return at - d[9]
            # what is scanned stays scanned once the buffer moves
            scanned = d[8] - d[7]
            if __gz_fill(d) == 0:
                if d[7] == d[8] or d[11] != 0:
                    return -1
                d[9] = d[7]
                d[7] = d[8]
                return d[8] - d[9]
            scanned = scanned + d[7]

def __gz_fill(d: ptr[int]) -> int:
    """Read more into the buffer: the unread bytes moved to its start,
    its capacity doubled when less than 64 KB is free.

    d: the file's words (reading).
    returns: the bytes read, 0 at the end, or when a read failed: d[11]
        then says with what.
    """
    unsafe:
        if d[11] != 0:
            return 0
        var buf: ptr[uint8] = ptr_at(d[5])
        var left = d[8] - d[7]
        if d[7] > 0:
            __c_memmove(buf, buf.offset(d[7]), left)
            d[7] = 0
            d[8] = left
        if d[6] - left < 65536:
            buf = buf.resize(d[6] * 2)
            d[5] = buf.addr()
            d[6] = d[6] * 2
        var got = __gz_read_into(d, buf.offset(left), d[6] - left)
        if got <= 0:
            return 0
        d[8] = left + got
        return got

def __gz_read_into(d: ptr[int], buf: ptr[uint8], n: int) -> int:
    """Read up to n bytes: a plain file's as File reads them (no copy out
    of zlib's buffer), a compressed one's inflated. What a read fails
    with goes to d[11]: an errno, GZ_CORRUPT or GZ_CUT.

    d: the file's words (reading).
    buf: where to.
    n: how many at most.
    returns: the bytes read, 0 at the end, -1 when the read failed.
    """
    unsafe:
        if d[1] == 2:
            var got = __c_pat_stream_read(__c_pat_stream_number(ptr_at(d[0])), buf, n)
            if got < 0:
                d[11] = -got
                return -1
            return got
        var got = int(__c_gzread(ptr_at(d[0]), buf, uint32(n)))
        if got > 0:
            return got
        # zlib's word on it: Z_ERRNO is the system's error, Z_BUF_ERROR a
        # file that ends inside its compressed data
        var e = __c_pat_errno()
        var number: ptr[int32] = alloc(1)
        __c_gzerror(ptr_at(d[0]), number)
        var why = int(number[0])
        number.free()
        if why == -1:
            # zlib asks the system no more after a failure: its number is
            # the first one's
            if d[12] == 0:
                d[12] = e
            d[11] = d[12]
        elif why == -5:
            d[11] = GZ_CUT
        elif got < 0:
            d[11] = GZ_CORRUPT
        return 0 if d[11] == 0 else -1

def __gz_failed(d: ptr[int]) -> str:
    """The reason of a failed read, reported once.

    d: the file's words.
    returns: `Input/output error (os error 5)`, or what is wrong with the
        compressed data.
    """
    unsafe:
        var e = d[11]
        d[11] = 0
        if e == GZ_CORRUPT:
            return "corrupt compressed data"
        if e == GZ_CUT:
            return "truncated compressed data"
        var m = __c_strerror(int32(e))
        return f"{__str_make_lossy(m, __c_strlen(m))} (os error {e})"

def __gz_text(d: ptr[int], n: int) -> str:
    """The line `__gz_line` found, as a string.

    d: the file's words.
    n: its length in bytes.
    returns: the line.
    """
    unsafe:
        var buf: ptr[uint8] = ptr_at(d[5])
        return __str_make_lossy(buf.offset(d[9]), n)

def __bgzf_block(f: ptr[uint8], data: ptr[uint8], n: int) -> int:
    """Write one BGZF block: a gzip member of raw deflate data whose BC
    extra field holds the member's size.

    f: the stdio stream.
    data: the block's bytes.
    n: how many (0: the end marker).
    returns: 0, or the errno of a failed write.
    """
    unsafe:
        var bound = __c_compressBound(n)
        var z: ptr[uint8] = alloc(bound)
        var zl: ptr[int] = alloc(1)
        zl[0] = bound
        if int(__c_compress2(z, zl, data, n, int32(-1))) != 0:
            z.free()
            zl.free()
            # zlib has no room to work in: ENOMEM
            return 12
        # a zlib stream: a 2-byte header, raw deflate, a 4-byte adler32
        var dl = zl[0] - 6
        zl.free()
        var size = 18 + dl + 8
        var h: ptr[uint8] = alloc(26)
        var head = [
            31,
            139,
            8,
            4,
            0,
            0,
            0,
            0,
            0,
            255,
            6,
            0,
            66,
            67,
            2,
            0,
            (size - 1) & 255,
            (size - 1) >> 8,
        ]
        for i in range(18):
            h[i] = uint8(head[i])
        var crc = __c_crc32(0, data, uint32(n))
        for i in range(4):
            h[18 + i] = uint8((crc >> (8 * i)) & 255)
            h[22 + i] = uint8((n >> (8 * i)) & 255)
        var e = __c_pat_stream_write(f, h, 18)
        if e == 0:
            e = __c_pat_stream_write(f, z.offset(2), dl)
        if e == 0:
            e = __c_pat_stream_write(f, h.offset(18), 8)
        h.free()
        z.free()
        return e

def __gz_errno() -> int:
    """The errno of a write that just failed.

    returns: the system's number, or EIO's when it gave none.
    """
    unsafe:
        var e = __c_pat_errno()
        return e if e != 0 else 5

def __gz_finish(d: ptr[int]) -> int:
    """Close a file: zlib's stream, or a BGZF stream after its last block
    and the end marker.

    d: the file's words.
    returns: 0, or the errno of a write that failed and was not reported.
    """
    unsafe:
        var e = 0
        if d[0] != 0 and d[1] == 2:
            __c_pat_fclose(ptr_at(d[0]))
            d[0] = 0
        if d[0] != 0:
            var reading = d[1] != 0
            if int(__c_gzclose(ptr_at(d[0]))) != 0 and not reading:
                e = __gz_errno()
            d[0] = 0
        if d[2] != 0:
            var f: ptr[uint8] = ptr_at(d[2])
            var block: ptr[uint8] = ptr_at(d[3])
            if d[4] > 0 and d[11] == 0:
                e = __bgzf_block(f, block, d[4])
            if e == 0 and d[11] == 0:
                e = __bgzf_block(f, block, 0)
            if int(__c_pat_fclose(f)) != 0 and e == 0:
                e = __gz_errno()
            d[2] = 0
            block.free()
        return e if d[11] == 0 else 0

def __gz_open(path: str, mode: str) -> Result[GzFile, IoError]:
    """`gz_open(path, mode)`: "r" reads gzip, BGZF or plain text; "w"
    writes gzip; "bgzf" writes BGZF.

    path: the file.
    mode: how.
    returns: the GzFile, or an IoError.
    """
    if mode != "r" and mode != "w" and mode != "bgzf":
        panic("TypeError: unknown gz_open mode (\"r\", \"w\" or \"bgzf\")")
    if __name_holds_nul(path):
        return Err(__nul_error("cannot open", path))
    __files_settle()
    unsafe:
        var d: ptr[int] = alloc(13)
        d[10] = -1
        var line: ptr[uint8] = alloc(131072)
        d[5] = line.addr()
        d[6] = 131072
        if mode == "r":
            # gzip's magic number (0x1f 0x8b) or a plain file, read as
            # File reads it, the bytes looked at kept in the buffer
            var f = __c_pat_fopen(path, "rb")
            if not f.is_null() and __c_lseek(int32(__c_pat_stream_number(f)), 0, int32(1)) < 0:
                # a pipe: the magic number cannot be read back, so zlib
                # reads the descriptor from its start (gzip, or plain
                # text as it is)
                var fd = __c_dup(int32(__c_pat_stream_number(f)))
                __c_pat_fclose(f)
                d[0] = __c_gzdopen(fd, "rb").addr()
                d[1] = 1
            elif not f.is_null():
                var got = __c_pat_stream_read(__c_pat_stream_number(f), line, 2)
                if got == 2 and int(line[0]) == 31 and int(line[1]) == 139:
                    # gzip: zlib reads the same descriptor from its start
                    # (opening the path again would not: /dev/stdin on
                    # macOS shares the offset already past the magic)
                    var fd = __c_dup(int32(__c_pat_stream_number(f)))
                    __c_pat_fclose(f)
                    if fd < int32(0):
                        # no dup (WASI): zlib opens the path again
                        d[0] = __c_gzopen(path, "rb").addr()
                    else:
                        __c_lseek(fd, 0, int32(0))
                        d[0] = __c_gzdopen(fd, "rb").addr()
                    d[1] = 1
                else:
                    d[0] = f.addr()
                    d[1] = 2
                    if got > 0:
                        d[8] = got
                    elif got < 0:
                        d[11] = -got
        elif mode == "w":
            d[0] = __c_gzopen(path, "wb").addr()
        else:
            d[2] = __c_pat_fopen(path, "wb").addr()
        if d[0] == 0 and d[2] == 0:
            line.free()
            d.free()
            return Err(IoError(f"cannot open {path}"))
        if d[0] != 0 and d[1] != 2:
            __c_gzbuffer(ptr_at(d[0]), uint32(65536))
        if d[2] != 0:
            __c_setvbuf(ptr_at(d[2]), null(), int32(0), 65536)
            var block: ptr[uint8] = alloc(65280)
            d[3] = block.addr()
        return Ok(GzFile(d.addr()))
