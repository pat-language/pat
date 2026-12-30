# names: bgzf_open tabix_open BgzfReader Tabix
# calls: fs crypto builtins names
"""std.bgzf: random access into BGZF files (htslib's blocked gzip:
`.vcf.gz`, `.bed.gz`, BAM's container) and tabix region queries, in
every mode. A block is read and inflated by the runtime's
`pat_bgzf_block` (pread, the BC extra field's size, raw inflate, the
CRC checked); the reader keeps one inflated block. A virtual offset is
htslib's: the block's byte offset in the file times 65536 plus the
offset inside its inflated data."""

extern "C":
    fn __c_pat_fopen(path: str, mode: str) -> ptr[uint8]
    fn __c_pat_fclose(f: ptr[uint8]) -> int32
    fn __c_pat_stream_number(f: ptr[uint8]) -> int
    fn __c_memchr(s: ptr[uint8], c: int32, n: int) -> ptr[uint8]
    fn __c_memmove(dest: ptr[uint8], src: ptr[uint8], n: int) -> ptr[uint8]
    fn __c_pat_bgzf_block(fd: int64, at: int64, out: ptr[uint8], scratch: ptr[uint8], csize: ptr[int]) -> int64

# the size of a block's inflated data and of a block, at most
BGZF_MAX = 65536

class BgzfReader:
    """A BGZF file open for reading with random access.

    path: the file's path.
    __f: the stdio stream's address (0 once closed).
    __block: the inflated block's buffer (65536 bytes).
    __scratch: the compressed block's buffer (65536 bytes).
    __line: the buffer a line spanning blocks is gathered in.
    __line_cap: its capacity.
    __len: the inflated length of the current block.
    __pos: the next unread byte in it.
    __at: the current block's byte offset in the file.
    __next: the next block's (at the end: `__at`).
    __gzi: the `.gzi` index's (compressed, uncompressed) offset pairs.
    __gzi_read: whether the index was looked for.
    """
    path: str
    __f: int
    __block: int
    __scratch: int
    __line: int
    __line_cap: int
    __len: int
    __pos: int
    __at: int
    __next: int
    __gzi: list[(int, int)]
    __gzi_read: bool

    def read_line(var self) -> Result[str, IoError]:
        """The next line without its newline; "" at the end.

        returns: the line, or an IoError when a block is corrupt.
        """
        try:
            match self.__line_next():
                case Some(s):
                    return Ok(s)
                case None:
                    return Ok("")
        except IoError as e:
            return Err(e)

    def next(var self) -> Option[str]:
        """`for line in r`: the next line without its newline, None at the
        end (a corrupt block panics with its IoError).

        returns: the line.
        """
        try:
            return self.__line_next()
        except IoError as e:
            panic(f"IoError: {e.message()}")

    def tell(self) -> int:
        """The virtual offset of the next unread byte (htslib's
        `bgzf_tell`).

        returns: the block's file offset * 65536 + the offset in its data.
        """
        if self.__pos >= self.__len:
            return self.__next * BGZF_MAX
        return self.__at * BGZF_MAX + self.__pos

    def seek(var self, voffset: int) -> Result[none, IoError]:
        """Move to a virtual offset (from `tell`, or an index's).

        voffset: the block's file offset * 65536 + the offset in its data.
        returns: none, or an IoError when no block starts there or the
            offset passes its data.
        """
        try:
            self.__seek(voffset)
            return Ok(none)
        except IoError as e:
            return Err(e)

    def seek_offset(var self, offset: int) -> Result[none, IoError]:
        """Move to an offset in the uncompressed data: from the nearest
        point of the `.gzi` index beside the file (`bgzip -i`) when there
        is one, else from the start, block by block.

        offset: the byte offset in the uncompressed data.
        returns: none, or an IoError when the offset is past the end or a
            block is corrupt.
        """
        try:
            self.__seek_offset(offset)
            return Ok(none)
        except IoError as e:
            return Err(e)

    def __seek(var self, voffset: int) throws IoError:
        """`seek`, raising its error.

        voffset: the virtual offset.
        throws IoError: as `seek`.
        """
        if voffset < 0:
            raise IoError(f"{self.path}: a negative virtual offset")
        self.__load(voffset // BGZF_MAX)
        var within = voffset % BGZF_MAX
        if within > self.__len:
            raise IoError(f"{self.path}: virtual offset {voffset} is past its block's data")
        self.__pos = within

    def __seek_offset(var self, offset: int) throws IoError:
        """`seek_offset`, raising its error.

        offset: the uncompressed offset.
        throws IoError: as `seek_offset`.
        """
        if offset < 0:
            raise IoError(f"{self.path}: a negative offset")
        if not self.__gzi_read:
            match __bgzf_read_gzi(self.path + ".gzi"):
                case Ok(g):
                    self.__gzi = g
                case Err(e):
                    raise e
            self.__gzi_read = true
        var at = 0
        var base = 0
        for p in self.__gzi:
            if p[1] <= offset:
                at = p[0]
                base = p[1]
        while true:
            self.__load(at)
            if offset - base < self.__len or (self.__len == 0 and offset == base):
                self.__pos = offset - base
                return
            if self.__len == 0 and self.__next == at:
                raise IoError(f"{self.path}: offset {offset} is past the end ({base} bytes)")
            base = base + self.__len
            at = self.__next

    def close(var self):
        """Close the file (a closed reader is at its end)."""
        __bgzf_release(self.__f, self.__block, self.__scratch, self.__line)
        self.__f = 0
        self.__len = 0
        self.__pos = 0
        self.__next = self.__at

    def drop(own self):
        """Close the file (unless `close` did)."""
        __bgzf_release(self.__f, self.__block, self.__scratch, self.__line)

    def __load(var self, at: int) throws IoError:
        """Read and inflate the block at file offset `at` (past the last

        at: the block's byte offset in the file.
        one: an empty block, `__next` left at `at`). [not a parameter]
        throws IoError: the bytes there are not a BGZF block, or corrupt.
        """
        if self.__f == 0:
            raise IoError(f"{self.path}: the reader is closed")
        unsafe:
            var f: ptr[uint8] = ptr_at(self.__f)
            var cs: ptr[int] = alloc(1)
            var n = int(
                __c_pat_bgzf_block(
                    __c_pat_stream_number(f),
                    at,
                    ptr_at(self.__block),
                    ptr_at(self.__scratch),
                    cs,
                ),
            )
            var size = cs[0]
            cs.free()
            if n == -2:
                raise IoError(f"{self.path}: no valid BGZF block at byte {at}")
            self.__at = at
            self.__pos = 0
            if n == -1:
                self.__len = 0
                self.__next = at
            else:
                self.__len = n
                self.__next = at + size

    def __line_next(var self) -> Option[str] throws IoError:
        """The next line, across blocks; None at the end.

        returns: the line.
        throws IoError: a block is corrupt.
        """
        unsafe:
            var n = 0
            var any = false
            while true:
                if self.__pos >= self.__len:
                    if self.__next == self.__at and self.__len == 0:
                        break
                    if self.__f == 0:
                        break
                    self.__load(self.__next)
                    continue
                any = true
                var block: ptr[uint8] = ptr_at(self.__block)
                var start = block.offset(self.__pos)
                var left = self.__len - self.__pos
                var nl = __c_memchr(start, int32(10), left)
                var take = left
                if not nl.is_null():
                    take = nl.addr() - start.addr()
                if n + take > self.__line_cap:
                    var cap = self.__line_cap * 2
                    while cap < n + take:
                        cap = cap * 2
                    var line: ptr[uint8] = ptr_at(self.__line)
                    line = line.resize(cap)
                    self.__line = line.addr()
                    self.__line_cap = cap
                var dst: ptr[uint8] = ptr_at(self.__line)
                __c_memmove(dst.offset(n), start, take)
                n = n + take
                if not nl.is_null():
                    self.__pos = self.__pos + take + 1
                    return Some(__str_make_lossy(dst, n))
                self.__pos = self.__len
            if not any:
                return None
            var dst: ptr[uint8] = ptr_at(self.__line)
            return Some(__str_make_lossy(dst, n))

def __bgzf_release(f: int, block: int, scratch: int, line: int):
    """Close a reader's stream and free its buffers (none when f is 0:
    closed already).

    f: the stdio stream's address.
    block: the inflated block's.
    scratch: the read buffer's.
    line: the line buffer's.
    """
    if f == 0:
        return
    unsafe:
        var fp: ptr[uint8] = ptr_at(f)
        __c_pat_fclose(fp)
        var b: ptr[uint8] = ptr_at(block)
        b.free()
        var s: ptr[uint8] = ptr_at(scratch)
        s.free()
        var l: ptr[uint8] = ptr_at(line)
        l.free()

def bgzf_open(path: str) -> Result[BgzfReader, IoError]:
    """Open a BGZF file for reading with random access (`tell`, `seek`,
    `seek_offset`); its first block is read.

    path: the file.
    returns: the reader at the start of the data, or an IoError when the
        file cannot be opened or does not start with a BGZF block (a plain
        gzip file is read with gz_open).
    """
    if __name_holds_nul(path):
        return Err(__nul_error("cannot open", path))
    __files_settle()
    unsafe:
        var f = __c_pat_fopen(path, "rb")
        if f.is_null():
            return Err(IoError(f"cannot open {path}"))
        var block: ptr[uint8] = alloc(BGZF_MAX)
        var scratch: ptr[uint8] = alloc(BGZF_MAX)
        var line: ptr[uint8] = alloc(4096)
        var r = BgzfReader(
            path,
            f.addr(),
            block.addr(),
            scratch.addr(),
            line.addr(),
            4096,
            0,
            0,
            0,
            0,
            [],
            false,
        )
        try:
            r.__load(0)
        except IoError:
            return Err(IoError(f"{path}: not a BGZF file (no BGZF block at its start)"))
        return Ok(r)

def __bgzf_read_gzi(path: str) -> Result[list[(int, int)], IoError]:
    """A `.gzi` index (bgzip -i): its (compressed, uncompressed) offset
    pairs; none when the file is missing.

    path: the index's path.
    returns: the pairs, in file order, or an IoError when the index
        cannot be read or is truncated.
    """
    if not exists(path):
        return Ok([])
    match read_bytes(path):
        case Ok(b):
            try:
                var n = __bgzf_le(b, 0, 8, path)
                if n > (len(b) - 8) // 16:
                    return Err(IoError(f"{path}: a truncated .gzi index"))
                var out: list[(int, int)] = []
                for i in range(n):
                    out.append(
                        (__bgzf_le(b, 8 + 16 * i, 8, path), __bgzf_le(b, 16 + 16 * i, 8, path)),
                    )
                return Ok(out)
            except IoError as e:
                return Err(e)
        case Err(e):
            return Err(e)

def __bgzf_le(b: list[uint8], at: int, n: int, path: str) -> int throws IoError:
    """A little-endian unsigned integer of n bytes (at most 8) of an
    index.

    b: the index's bytes.
    at: where it starts.
    n: its width.
    path: the index's path (for the error).
    returns: its value.
    throws IoError: the index ends before it, or an 8-byte one is 2^63
        or more (no offset or count is: the index is corrupt).
    """
    if at < 0 or at + n > len(b):
        raise IoError(f"{path}: a truncated index (a value at byte {at} past its {len(b)} bytes)")
    if n == 8 and int(b[at + 7]) >= 128:
        raise IoError(f"{path}: a corrupt index (a value at byte {at} is 2^63 or more)")
    var v = 0
    var i = n - 1
    while i >= 0:
        v = v * 256 + int(b[at + i])
        i -= 1
    return v

def __bgzf_inflate_all(path: str) -> list[uint8] throws IoError:
    """A whole BGZF file's data (a `.tbi` index).

    path: the file.
    returns: its bytes.
    throws IoError: it cannot be opened or is not BGZF.
    """
    var r = bgzf_open(path)?
    var out: list[uint8] = []
    unsafe:
        while true:
            if r.__pos >= r.__len:
                if r.__next == r.__at and r.__len == 0:
                    break
                r.__load(r.__next)
                continue
            var block: ptr[uint8] = ptr_at(r.__block)
            for i in range(r.__pos, r.__len):
                out.append(block[i])
            r.__pos = r.__len
    return out

class Tabix:
    """A tabix-indexed BGZF file (`.tbi` beside it): region queries.

    reader: the data file's reader.
    names: the sequence names, in the index's order.
    __fmt: the index's format word (the preset; 0-based coordinates).
    __col_seq: the sequence name's column (from 1).
    __col_beg: the start's column.
    __col_end: the end's column (0: none).
    __meta: the byte that starts a header line.
    __bins: per sequence, each bin's chunks (virtual offset ranges).
    __ioff: per sequence, the linear index (a virtual offset per 16 kb).
    """
    reader: BgzfReader
    names: list[str]
    __fmt: int
    __col_seq: int
    __col_beg: int
    __col_end: int
    __meta: int
    __bins: list[dict[int, list[(int, int)]]]
    __ioff: list[list[int]]

    def fetch(var self, chrom: str, beg: int, end: int) -> Result[list[str], IoError]:
        """The lines of `chrom` overlapping [beg, end), coordinates counted
        from 0 with `end` excluded (pysam's `fetch`; tabix's `chr:1-500`
        is `fetch("chr", 0, 500)`), in file order, without their newlines.

        chrom: the sequence name.
        beg: the region's start (0-based).
        end: the region's end (excluded).
        returns: the lines (none for an unknown sequence or an empty
            region), or an IoError when the data file is corrupt.
        """
        try:
            return Ok(self.__fetch(chrom, beg, end))
        except IoError as e:
            return Err(e)

    def __fetch(var self, chrom: str, beg: int, end: int) -> list[str] throws IoError:
        """The lines of `chrom` overlapping [beg, end), coordinates counted
        from 0 with `end` excluded (pysam's `fetch`; tabix's `chr:1-500`
        is `fetch("chr", 0, 500)`), in file order, without their newlines.

        chrom: the sequence name.
        beg: the region's start (0-based).
        end: the region's end (excluded).
        returns: the lines (none for an unknown sequence or an empty region).
        throws IoError: the data file is corrupt.
        """
        var tid = -1
        for i in range(len(self.names)):
            if self.names[i] == chrom:
                tid = i
        var b0 = max(beg, 0)
        var out: list[str] = []
        if tid < 0 or end <= b0:
            return out
        var ioff = self.__ioff[tid]
        var min_off = 0
        if len(ioff) > 0:
            min_off = ioff[min(b0 // 16384, len(ioff) - 1)]
        var chunks: list[(int, int)] = []
        for bin in __bgzf_reg2bins(b0, end):
            match self.__bins[tid].get(bin):
                case Some(cs):
                    for c in cs:
                        if c[1] > min_off:
                            chunks.append((c[0], c[1]))
                case None:
                    pass
        chunks.sort()
        var merged: list[(int, int)] = []
        for c in chunks:
            var k = len(merged)
            if k > 0 and c[0] <= merged[k - 1][1]:
                if c[1] > merged[k - 1][1]:
                    merged[k - 1] = (merged[k - 1][0], c[1])
            else:
                merged.append((c[0], c[1]))
        for c in merged:
            self.reader.__seek(c[0])
            while self.reader.tell() < c[1]:
                match self.reader.__line_next():
                    case Some(line):
                        var span = self.__span(line)
                        if span[2] == chrom:
                            if span[0] >= end:
                                return out
                            if span[1] > b0:
                                out.append(line)
                    case None:
                        break
        return out

    def __span(self, line: str) -> (int, int, str):
        """A data line's [begin, end) and sequence, by the index's columns
        and preset (VCF: the REF length or INFO's END; generic: the end
        column, 1-based unless the index says 0-based as BED's); a meta
        or malformed line gives an empty name.

        line: the line.
        returns: its start, end and sequence name.
        """
        if line.byte_len() == 0 or int(line.byte(0)) == self.__meta:
            return (0, 0, "")
        var cols = line.split("\t")
        var need = max(self.__col_seq, max(self.__col_beg, self.__col_end))
        if len(cols) < need:
            return (0, 0, "")
        var b = __bgzf_num(cols[self.__col_beg - 1])
        if b < 0:
            return (0, 0, "")
        var preset = self.__fmt % 65536
        var zero_based = (self.__fmt // 65536) % 2 == 1
        if not zero_based:
            b = b - 1
        var e = b + 1
        if preset == 2 and len(cols) > 4:
            e = b + cols[3].byte_len()
            # INFO's END=, when the line has an INFO column
            if len(cols) > 7:
                for kv in cols[7].split(";"):
                    if kv.starts_with("END="):
                        var v = __bgzf_num(kv.byte_slice(4, kv.byte_len()))
                        if v > b:
                            e = v
        elif preset == 0 and self.__col_end > 0 and self.__col_end != self.__col_beg:
            var v = __bgzf_num(cols[self.__col_end - 1])
            if v >= 0:
                e = v
        return (b, e, cols[self.__col_seq - 1])

def __bgzf_num(s: str) -> int:
    """A non-negative decimal integer; -1 when s is not one (or is past
    the 64-bit range).

    s: the digits.
    returns: the value.
    """
    if s.byte_len() == 0:
        return -1
    var v = 0
    for i in range(s.byte_len()):
        var c = int(s.byte(i))
        if c < 48 or c > 57 or v > 922337203685477579:
            return -1
        v = v * 10 + c - 48
    return v

def __bgzf_reg2bins(beg: int, end: int) -> list[int]:
    """The bins of the tabix/BAI binning scheme (6 levels, 16 kb leaves)
    that may hold a record overlapping [beg, end).

    beg: the region's start.
    end: its end (excluded).
    returns: the bin numbers.
    """
    var e = min(end, 536870912) - 1
    var out: list[int] = [0]
    var t = 1
    var s = 26
    while s >= 14:
        for k in range(t + beg // (1 << s), t + e // (1 << s) + 1):
            out.append(k)
        t = t * 8 + 1
        s -= 3
    return out

def tabix_open(path: str) -> Result[Tabix, IoError]:
    """Open a BGZF file and its tabix index (`path + ".tbi"`, as
    `tabix -p vcf|bed|...` writes it) for region queries.

    path: the data file.
    returns: the indexed file, or an IoError when either file cannot be
        read or the index is not tabix's.
    """
    try:
        return Ok(__bgzf_tabix_open(path))
    except IoError as e:
        return Err(e)

def __bgzf_tabix_open(path: str) -> Tabix throws IoError:
    """Open a BGZF file and its tabix index (`path + ".tbi"`, as
    `tabix -p vcf|bed|...` writes it) for region queries.

    path: the data file.
    returns: the indexed file.
    throws IoError: either file cannot be read, or the index is not tabix's.
    """
    var b = __bgzf_inflate_all(path + ".tbi")
    var ix = path + ".tbi"
    if len(b) < 36 or int(b[0]) != 84 or int(b[1]) != 66 or int(b[2]) != 73 or int(b[3]) != 1:
        raise IoError(f"{ix}: not a tabix index")
    var n_ref = __bgzf_le(b, 4, 4, ix)
    var l_nm = __bgzf_le(b, 32, 4, ix)
    if 36 + l_nm > len(b):
        raise IoError(f"{ix}: a truncated index (its names run past its {len(b)} bytes)")
    var names: list[str] = []
    var p = 36
    var start = p
    while p < 36 + l_nm:
        if int(b[p]) == 0:
            var bs: list[uint8] = []
            for i in range(start, p):
                bs.append(b[i])
            names.append(try decode_utf8(bs) except "")
            start = p + 1
        p += 1
    var bins: list[dict[int, list[(int, int)]]] = []
    var ioffs: list[list[int]] = []
    for _ in range(n_ref):
        var d: dict[int, list[(int, int)]] = {}
        var n_bin = __bgzf_le(b, p, 4, ix)
        p += 4
        for _ in range(n_bin):
            var bin = __bgzf_le(b, p, 4, ix)
            var n_chunk = __bgzf_le(b, p + 4, 4, ix)
            p += 8
            var cs: list[(int, int)] = []
            for _ in range(n_chunk):
                cs.append((__bgzf_le(b, p, 8, ix), __bgzf_le(b, p + 8, 8, ix)))
                p += 16
            d.set(bin, cs)
        var n_intv = __bgzf_le(b, p, 4, ix)
        p += 4
        var ioff: list[int] = []
        for _ in range(n_intv):
            ioff.append(__bgzf_le(b, p, 8, ix))
            p += 8
        bins.append(d)
        ioffs.append(ioff)
    var r = bgzf_open(path)?
    return Tabix(
        r,
        names,
        __bgzf_le(b, 8, 4, ix),
        __bgzf_le(b, 12, 4, ix),
        __bgzf_le(b, 16, 4, ix),
        __bgzf_le(b, 20, 4, ix),
        __bgzf_le(b, 24, 4, ix),
        bins,
        ioffs,
    )
