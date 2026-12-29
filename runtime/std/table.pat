# names: LineReader line_reader ByteReader byte_reader byte_ranges LineIndex index_lines scan_floats scan_values
# calls: fs builtins filename
"""std.table: a delimited table's lines read fast, in every mode.

A `LineReader` gives the lines that start in a byte range of a file,
read with pread in blocks of 8 MB and split at `\\n` with memchr: the
current line is `buf[a:e]` (its `\\r`s before the `\\n` left out), at
file offset `start()`. Ranges that meet hold every line once: a range's
first line is the first to start at or after its start, its last line
the one that starts last before its end, read whole past the end. A
table is read in parallel by giving `byte_ranges` to tasks, each with a
reader of its own (`index_lines` does so for the lines' places).

A `ByteReader` reads a file's bytes at an offset (pread): the lines a
`LineIndex` placed are read again with it.

`scan_floats` and `scan_values` read a line's fields as floats where
they lie, with no string made: dense, every field (a missing value where
a field does not parse), or sparse, the fields holding a value that is
not 0 with their place. Runs of empty fields are skipped eight bytes at
a time.
"""

extern "C":
    fn __c_pat_open_read(path: str) -> int64
    fn __c_close(fd: int32) -> int32
    fn __c_memchr(s: ptr[uint8], c: int32, n: int) -> ptr[uint8]
    fn __c_memmove(dest: ptr[uint8], src: ptr[uint8], n: int) -> ptr[uint8]
    fn __c_pat_pread_full(fd: int64, buf: ptr[uint8], n: int64, at: int64) -> int64

# the bytes a reader asks for at a time; past its range's end it reads
# TABLE_TAIL bytes at a time, to finish its last line
TABLE_BLOCK = 8388608
TABLE_TAIL = 65536

class LineReader:
    """The lines that start in a byte range of a file, one at a time.

    path: the file's path.
    buf: the block read; the current line is buf[a:e].
    a: the current line's first byte in buf.
    e: past its last byte, its `\\r`s before the `\\n` and the `\\n` left out.
    offset: the file offset of buf's first byte.
    __fd: the file's descriptor (-1 once closed).
    __cap: buf's room in bytes.
    __fill: the bytes buf holds.
    __pos: the first byte of buf not yet given as a line.
    __after: past the current line's line break, in buf.
    __end: the range's end (a file offset).
    __eof: whether the file's end was read.
    __skip: whether the bytes before the range's first line are still to skip.
    """
    path: str
    buf: ptr[uint8]
    a: int
    e: int
    offset: int
    __fd: int
    __cap: int
    __fill: int
    __pos: int
    __after: int
    __end: int
    __eof: bool
    __skip: bool

    def next_line(var self) -> bool throws IoError:
        """Move to the next line of the range.

        returns: true with the line in buf[a:e], false past the range's last line.
        throws IoError: the file cannot be read.
        """
        if self.__fd < 0:
            return false
        unsafe:
            while true:
                if not self.__skip and self.offset + self.__pos >= self.__end:
                    return false
                var nl = -1
                if self.__pos < self.__fill:
                    var hit = __c_memchr(
                        self.buf.offset(self.__pos),
                        int32(10),
                        self.__fill - self.__pos,
                    )
                    if not hit.is_null():
                        nl = hit.addr() - self.buf.addr()
                if nl < 0:
                    if self.__eof:
                        if self.__pos < self.__fill and not self.__skip:
                            nl = self.__fill
                        else:
                            return false
                    else:
                        self.__refill()
                        continue
                var stop = nl
                var after = nl + 1
                if after > self.__fill:
                    after = self.__fill
                if self.__skip:
                    self.__skip = false
                    self.__pos = after
                    continue
                while stop > self.__pos and self.buf[stop - 1] == uint8(13):
                    stop -= 1
                self.a = self.__pos
                self.e = stop
                self.__after = after
                self.__pos = after
                return true
        return false

    def __refill(var self) throws IoError:
        """Keep the partial line at buf's start and read more after it.

        throws IoError: the file cannot be read.
        """
        unsafe:
            if self.__pos > 0:
                __c_memmove(self.buf, self.buf.offset(self.__pos), self.__fill - self.__pos)
                self.offset += self.__pos
                self.__fill -= self.__pos
                self.__after -= self.__pos
                self.__pos = 0
            if self.__fill == self.__cap:
                self.__cap *= 2
                self.buf = self.buf.resize(self.__cap)
            var room = self.__end - (self.offset + self.__fill)
            if room < 0:
                room = 0
            if room > self.__cap:
                room = self.__cap
            var want = min(self.__cap - self.__fill, room + TABLE_TAIL)
            var got = __c_pat_pread_full(
                self.__fd,
                self.buf.offset(self.__fill),
                want,
                self.offset + self.__fill,
            )
            if got < 0:
                raise IoError(f"cannot read {self.path}")
            if got < want:
                self.__eof = true
            self.__fill += got

    def start(self) -> int:
        """The current line's file offset.

        returns: the offset of its first byte.
        """
        return self.offset + self.a

    def len(self) -> int:
        """The current line's length, its line break left out.

        returns: e - a.
        """
        return self.e - self.a

    def after(self) -> int:
        """The file offset past the current line's line break (the next line's start; the file's size after a last line without one).

        returns: the offset.
        """
        return self.offset + self.__after

    def text(self) -> str:
        """The current line as a string (UTF-8; the interpreter checks).

        returns: buf[a:e], copied.
        """
        unsafe:
            return self.buf.offset(self.a).to_str(self.e - self.a)

    def close(var self):
        """Close the file and free the block (a closed reader has no more lines)."""
        __table_release(self.__fd, self.buf)
        self.__fd = -1
        self.buf = null()

    def drop(own self):
        """Close the file (unless `close` did)."""
        __table_release(self.__fd, self.buf)

def __table_release(fd: int, buf: ptr[uint8]):
    """Close a reader's file and free its buffer.

    fd: the file's descriptor (-1: closed already).
    buf: the buffer (null: freed already).
    """
    if fd < 0:
        return
    unsafe:
        __c_close(int32(fd))
        if not buf.is_null():
            buf.free()

def __table_open(path: str) -> int throws IoError:
    """Open a file for reading, a descriptor with no stdio stream: tasks
    open and close their readers' files at once.

    path: the file.
    returns: its descriptor.
    throws IoError: the file cannot be opened.
    """
    if __name_holds_nul(path):
        raise __nul_error("cannot open", path)
    __files_settle()
    var fd = -1
    unsafe:
        fd = __c_pat_open_read(path)
    if fd < 0:
        raise IoError(f"cannot open {path}")
    return fd

def line_reader(path: str, start: int = 0, end: int = -1) -> LineReader throws IoError:
    """A reader of the lines that start in [start, end) of a file.

    A line starts at offset 0 or past a `\\n`. The first line given is
    the first to start at or after `start`; the last, the one that
    starts last before `end`, read whole. Readers of ranges that meet
    give every line once, in order. A last line without its `\\n` is a
    line; an empty line is a line (a == e).

    path: the file.
    start: the range's first byte.
    end: past its last byte (-1: the end of the file).
    returns: the reader, before its first line (call `next_line`).
    throws IoError: the file cannot be opened.
    """
    var fd = __table_open(path)
    var stop = end
    if stop < 0:
        stop = 9223372036854775807
    var skip = start > 0
    var at = start
    if skip:
        at = start - 1
    var cap = TABLE_BLOCK
    if end >= 0 and end - at + TABLE_TAIL < cap:
        cap = max(end - at + TABLE_TAIL, 4096)
    var buf: ptr[uint8] = null()
    unsafe:
        buf = alloc(cap)
    return LineReader(path, buf, 0, 0, at, fd, cap, 0, 0, 0, stop, false, skip)

class ByteReader:
    """A file read at offsets (pread), one range at a time into `buf`.

    path: the file's path.
    buf: the bytes the last `read_at` read.
    __fd: the file's descriptor (-1 once closed).
    __cap: buf's room in bytes.
    """
    path: str
    buf: ptr[uint8]
    __fd: int
    __cap: int

    def read_at(var self, at: int, n: int) -> int throws IoError:
        """Read n bytes at a file offset into buf[0:n].

        at: the offset.
        n: the bytes wanted.
        returns: the bytes read (fewer than n past the file's end).
        throws IoError: the reader is closed or the file cannot be read.
        """
        if self.__fd < 0:
            raise IoError(f"{self.path}: the reader is closed")
        unsafe:
            if n > self.__cap:
                while n > self.__cap:
                    self.__cap *= 2
                self.buf = self.buf.resize(self.__cap)
            var got = __c_pat_pread_full(self.__fd, self.buf, n, at)
            if got < 0:
                raise IoError(f"cannot read {self.path}")
            return got

    def read_text(var self, at: int, n: int) -> str throws IoError:
        """n bytes at a file offset as a string (UTF-8; the interpreter checks).

        at: the offset.
        n: the bytes wanted.
        returns: the bytes read (fewer than n past the file's end).
        throws IoError: the reader is closed or the file cannot be read.
        """
        var got = self.read_at(at, n)
        unsafe:
            return self.buf.to_str(got)

    def close(var self):
        """Close the file and free the buffer."""
        __table_release(self.__fd, self.buf)
        self.__fd = -1
        self.buf = null()

    def drop(own self):
        """Close the file (unless `close` did)."""
        __table_release(self.__fd, self.buf)

def byte_reader(path: str) -> ByteReader throws IoError:
    """A reader of a file's bytes at offsets.

    path: the file.
    returns: the reader.
    throws IoError: the file cannot be opened.
    """
    var fd = __table_open(path)
    var buf: ptr[uint8] = null()
    unsafe:
        buf = alloc(65536)
    return ByteReader(path, buf, fd, 65536)

def byte_ranges(start: int, end: int, k: int) -> list[(int, int)]:
    """[start, end) cut into k byte ranges of about the same size that
    meet: the ranges for k line readers (some may hold no line start).

    start: the first byte.
    end: past the last.
    k: the ranges (at least 1).
    returns: the ranges, in order.
    """
    var n = max(k, 1)
    var out: list[(int, int)] = []
    var span = max(end - start, 0)
    for i in range(n):
        out.append((start + span * i / n, start + span * (i + 1) / n))
    return out

class LineIndex:
    """The places of a file's lines: each line's offset and length, its line break left out.

    path: the file.
    off: each line's file offset.
    len: its length.
    """
    path: str
    off: list[int]
    len: list[int]

    def count(self) -> int:
        """The lines.

        returns: their count.
        """
        return len(self.off)

    def lines(self, js: list[int]) -> list[str] throws IoError:
        """Some lines read again from the file (one pread each).

        js: the lines' numbers (from 0), in any order.
        returns: their texts, in the order of js.
        throws IoError: the file cannot be read, or a number is out of range.
        """
        var r = byte_reader(self.path)
        var out: list[str] = []
        for j in js:
            if j < 0 or j >= len(self.off):
                raise IoError(f"{self.path}: no line {j} ({len(self.off)} lines)")
            out.append(r.read_text(self.off[j], self.len[j]))
        r.close()
        return out

def __index_range(path: str, r: (int, int)) -> (list[int], list[int]) throws IoError:
    """The places of the lines that start in a range.

    path: the file.
    r: the range.
    returns: their offsets and lengths.
    throws IoError: the file cannot be read.
    """
    var rd = line_reader(path, r[0], r[1])
    var off: list[int] = []
    var n: list[int] = []
    while rd.next_line():
        off.append(rd.start())
        n.append(rd.e - rd.a)
    rd.close()
    return (off, n)

def index_lines(path: str, start: int = 0, tasks: int = 8) -> LineIndex throws IoError:
    """The places of the lines that start at or after `start`, the file
    cut into `tasks` byte ranges each read by a task (the same as one pass).

    path: the file.
    start: the first line's offset (0, or past a line break: past a header).
    tasks: the ranges (1: one pass on the calling thread).
    returns: the index.
    throws IoError: the file cannot be read.
    """
    var size = file_size(path)?
    var ix = LineIndex(path, [], [])
    if tasks <= 1:
        var one = __index_range(path, (start, size))
        ix.off = one[0].clone()
        ix.len = one[1].clone()
        return ix
    var parts = par_map(byte_ranges(start, size, tasks), lambda r: __index_range(path, r))
    for p in parts:
        ix.off.extend(p[0].clone())
        ix.len.extend(p[1].clone())
    return ix

def scan_floats(
    buf: ptr[uint8],
    a: int,
    e: int,
    sep: uint8,
    out: ptr[float],
    n: int,
    missing: float,
) -> int:
    """A line's fields as floats, every one: buf[a:e] split at `sep`,
    field i (from 0) written to out[i] for i < n. A field is a value
    when it parses whole (`ptr.parse_float`'s grammar); any other field
    (empty, `NA`, a blank around it) is `missing`.

    buf: the bytes.
    a: the line's first byte.
    e: past its last.
    sep: the separator's byte.
    out: room for n floats.
    n: the fields written at most.
    missing: the value of a field that does not parse.
    returns: the line's fields, those past n counted (an empty line has one).
    """
    var i = 0
    var f = a
    var run8 = uint64(sep) * uint64(0x0101010101010101)
    unsafe:
        var base = buf.addr()
        while true:
            # eight empty fields at once: eight separators in a row
            while f + 8 <= e and i + 8 <= n:
                var w: ptr[uint64] = ptr_at(base + f)
                if w[0] != run8:
                    break
                for k in range(8):
                    out[i + k] = missing
                i += 8
                f += 8
            var g = f
            while g < e and buf[g] != sep:
                g += 1
            if i < n:
                out[i] = buf.parse_float(f, g).unwrap_or(missing)
            i += 1
            if g >= e:
                break
            f = g + 1
    return i

def scan_values(
    buf: ptr[uint8],
    a: int,
    e: int,
    sep: uint8,
    idx: ptr[int],
    vals: ptr[float],
    cap: int,
) -> int:
    """A line's values, sparse: the fields of buf[a:e] (split at `sep`)
    that parse whole (`ptr.parse_float`'s grammar) to a value other
    than 0, each with its field number (from 0), in field order; empty
    fields, `NA` and 0 are left out.

    buf: the bytes.
    a: the line's first byte.
    e: past its last.
    sep: the separator's byte.
    idx: room for cap field numbers.
    vals: room for cap values.
    cap: the values written at most.
    returns: the line's values, those past cap counted.
    """
    var i = 0
    var m = 0
    var f = a
    var run8 = uint64(sep) * uint64(0x0101010101010101)
    unsafe:
        var base = buf.addr()
        while true:
            while f + 8 <= e:
                var w: ptr[uint64] = ptr_at(base + f)
                if w[0] != run8:
                    break
                i += 8
                f += 8
            var g = f
            while g < e and buf[g] != sep:
                g += 1
            if g > f:
                var v = buf.parse_float(f, g).unwrap_or(0.0)
                if v != 0.0:
                    if m < cap:
                        idx[m] = i
                        vals[m] = v
                    m += 1
            i += 1
            if g >= e:
                break
            f = g + 1
    return m
