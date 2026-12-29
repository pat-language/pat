# names: zip_open ZipReader ZipEntry ZipEntryReader
# calls: fs filename
"""std.zip: reading zip archives (Python's `zipfile.ZipFile` for
reading), in every mode. The archive is read in place with `pread`: its
central directory once, at `zip_open`, then each entry's bytes when they
are asked for, so an archive larger than memory is read one entry at a
time, and an entry larger than memory a chunk at a time. Stored and
deflated entries (zlib's raw inflate, through the C runtime's
`pat_zip_*`), ZIP64 sizes, offsets and counts; each entry's CRC-32 and
size are checked when its last byte is read."""

extern "C":
    fn __c_pat_zip_open(path: str, out: ptr[int]) -> int
    fn __c_pat_zip_close(fd: int)
    fn __c_pat_zip_pread(fd: int, buf: ptr[uint8], n: int, at: int) -> int
    fn __c_pat_zip_inflate_new() -> int
    fn __c_pat_zip_inflate(z: int, src: ptr[uint8], n: int, dst: ptr[uint8], cap: int, io: ptr[int]) -> int
    fn __c_pat_zip_inflate_free(z: int)
    fn __c_pat_zip_crc32(crc: int, p: ptr[uint8], n: int) -> int
    fn __c_strerror(e: int32) -> ptr[uint8]
    fn __c_strlen(s: ptr[uint8]) -> int
    fn __c_pat_utf8_valid(p: ptr[uint8], n: int) -> int

# the compressed bytes read from the archive at a time
ZIP_CHUNK = 65536

# the most room a whole entry's read starts with (it doubles as the
# bytes come)
ZIP_FIRST_ROOM = 1048576

# the code points of bytes 128 to 255 in code page 437, the names' encoding
# when an entry's UTF-8 flag (bit 11) is clear (Python's zipfile)
ZIP_CP437 = [
    199,
    252,
    233,
    226,
    228,
    224,
    229,
    231,
    234,
    235,
    232,
    239,
    238,
    236,
    196,
    197,
    201,
    230,
    198,
    244,
    246,
    242,
    251,
    249,
    255,
    214,
    220,
    162,
    163,
    165,
    8359,
    402,
    225,
    237,
    243,
    250,
    241,
    209,
    170,
    186,
    191,
    8976,
    172,
    189,
    188,
    161,
    171,
    187,
    9617,
    9618,
    9619,
    9474,
    9508,
    9569,
    9570,
    9558,
    9557,
    9571,
    9553,
    9559,
    9565,
    9564,
    9563,
    9488,
    9492,
    9524,
    9516,
    9500,
    9472,
    9532,
    9566,
    9567,
    9562,
    9556,
    9577,
    9574,
    9568,
    9552,
    9580,
    9575,
    9576,
    9572,
    9573,
    9561,
    9560,
    9554,
    9555,
    9579,
    9578,
    9496,
    9484,
    9608,
    9604,
    9612,
    9616,
    9600,
    945,
    223,
    915,
    960,
    931,
    963,
    181,
    964,
    934,
    920,
    937,
    948,
    8734,
    966,
    949,
    8745,
    8801,
    177,
    8805,
    8804,
    8992,
    8993,
    247,
    8776,
    176,
    8729,
    183,
    8730,
    8319,
    178,
    9632,
    160,
]

@clone
class ZipEntry:
    """An entry of an archive, as its central directory describes it
    (Python's `ZipInfo`).

    name: its name, a path with `/` separators (a directory's ends with
        `/`).
    size: its size in bytes, uncompressed.
    compressed_size: its size in the archive.
    method: its compression method: 0 stored, 8 deflated (others cannot
        be read).
    date_time: its modification time as the archive stores it (local
        time, two-second resolution): year, month, day, hour, minute,
        second (Python's `date_time`).
    crc: the CRC-32 of its bytes.
    __flags: its general purpose flags.
    __offset: the offset of its local header in the archive.
    """
    name: str
    size: int
    compressed_size: int
    method: int
    date_time: (int, int, int, int, int, int)
    crc: int
    __flags: int
    __offset: int

    def is_dir(self) -> bool:
        """Is it a directory (its name ends with `/`)?

        returns: whether it is one.
        """
        return self.name.ends_with("/")

class ZipReader:
    """A zip archive open for reading (`zip_open`). Reading takes no
    `var`: entries can be read while the entry list is walked.

    path: the archive's path.
    __fd: its descriptor (-1 once closed).
    __entries: its entries, in the central directory's order.
    __index: each name's last entry.
    """
    path: str
    __fd: int
    __entries: list[ZipEntry]
    __index: dict[str, int]

    def entries(self) -> list[ZipEntry]:
        """The entries, in the archive's order (Python's `infolist`).

        returns: a copy of them.
        """
        return self.__entries.clone()

    def names(self) -> list[str]:
        """The entries' names, in the archive's order (Python's
        `namelist`).

        returns: the names.
        """
        var out: list[str] = []
        for e in self.__entries:
            out.append(e.name)
        return out

    def get(self, name: str) -> Option[ZipEntry]:
        """The entry of a name (the last one, when several have it, as
        Python's `getinfo`).

        name: the name.
        returns: the entry, or None.
        """
        match self.__index.get(name):
            case Some(i):
                return Some(self.__entries[i].clone())
            case None:
                return None

    def read(self, name: str) -> Result[list[uint8], IoError]:
        """An entry's bytes, all of them (Python's `ZipFile.read`).

        name: the entry's name.
        returns: its bytes, or an IoError: no entry of that name, a
            method other than stored and deflated, an encrypted entry,
            corrupt data, a bad CRC-32.
        """
        try:
            return Ok(self.__open(self.__entry(name), false).__read_all())
        except IoError as e:
            return Err(e)

    def read_text(self, name: str) -> Result[str, IoError]:
        """An entry's bytes as text, all of them (Python's
        `ZipFile.read(name).decode()`), made in one copy: the faster way
        to a text entry (a JSON document) than `read`.

        name: the entry's name.
        returns: the text, or an IoError (as `read`; bytes that are not
            UTF-8: `zip read x in a.zip: not UTF-8 text`).
        """
        try:
            return Ok(self.__open(self.__entry(name), false).__read_text())
        except IoError as e:
            return Err(e)

    def read_entry(self, entry: ZipEntry) -> Result[list[uint8], IoError]:
        """An entry's bytes, all of them (`read`, by the entry: a name
        several entries have).

        entry: the entry (from `entries`).
        returns: its bytes, or an IoError (as `read`).
        """
        try:
            return Ok(self.__open(entry, false).__read_all())
        except IoError as e:
            return Err(e)

    def open(self, name: str) -> Result[ZipEntryReader, IoError]:
        """An entry's bytes as a stream, read a chunk at a time (Python's
        `ZipFile.open`). The stream opens the archive again: it may
        outlive this reader.

        name: the entry's name.
        returns: the stream, or an IoError (as `read`).
        """
        try:
            return Ok(self.__open(self.__entry(name), true))
        except IoError as e:
            return Err(e)

    def open_entry(self, entry: ZipEntry) -> Result[ZipEntryReader, IoError]:
        """An entry's bytes as a stream (`open`, by the entry).

        entry: the entry (from `entries`).
        returns: the stream, or an IoError (as `read`).
        """
        try:
            return Ok(self.__open(entry, true))
        except IoError as e:
            return Err(e)

    def close(var self):
        """Close the archive (dropping the reader closes it too); its
        streams stay open."""
        unsafe:
            __c_pat_zip_close(self.__fd)
        self.__fd = -1

    def drop(own self):
        """Close the archive (unless `close` did)."""
        unsafe:
            __c_pat_zip_close(self.__fd)

    def __entry(self, name: str) -> ZipEntry throws IoError:
        """The entry of a name.

        name: the name.
        returns: the entry.
        throws IoError: there is none.
        """
        match self.__index.get(name):
            case Some(i):
                return self.__entries[i].clone()
            case None:
                raise IoError(f"zip read {name} in {self.path}: no such entry")

    def __open(self, e: ZipEntry, own_fd: bool) -> ZipEntryReader throws IoError:
        """A stream over an entry's data: its local header read, the
        method checked.

        e: the entry.
        own_fd: open the archive again (the stream closes it), else
            read through this reader's descriptor.
        returns: the stream.
        throws IoError: the archive is closed or cannot be read, the
            entry is encrypted or of another method, its local header
            is not one.
        """
        if self.__fd < 0:
            raise IoError(f"zip read {e.name} in {self.path}: the archive is closed")
        var where = f"zip read {e.name} in {self.path}"
        if e.__flags % 2 == 1:
            raise IoError(f"{where}: encrypted entries are not supported")
        if e.method != 0 and e.method != 8:
            raise IoError(
                f"{where}: compression method {e.method} is not supported (stored and deflated are)",
            )
        var fd = self.__fd
        if own_fd:
            fd = __zip_open_fd(self.path, where)[0]
        var start = 0
        unsafe:
            var h: ptr[uint8] = alloc(30)
            var got = __c_pat_zip_pread(fd, h, 30, e.__offset)
            var sig = __zip_u32(h, 0)
            var nlen = __zip_u16(h, 26)
            var xlen = __zip_u16(h, 28)
            h.free()
            if got < 0 or got < 30 or sig != 67324752:
                if own_fd:
                    __c_pat_zip_close(fd)
                if got < 0:
                    raise __zip_os_error(where, -got)
                raise IoError(
                    f"{where}: no local header at offset {e.__offset} (a corrupt archive)",
                )
            start = e.__offset + 30 + nlen + xlen
        var z = 0
        var inbuf = 0
        unsafe:
            if e.method == 8:
                z = __c_pat_zip_inflate_new()
                var b: ptr[uint8] = alloc(ZIP_CHUNK)
                inbuf = b.addr()
        return ZipEntryReader(
            e.name,
            where,
            fd,
            own_fd,
            start,
            e.compressed_size,
            e.size,
            0,
            e.method,
            z,
            inbuf,
            0,
            0,
            0,
            e.crc,
            false,
            false,
        )

class ZipEntryReader:
    """An entry's bytes read as a stream (`ZipReader.open`): `read(n)`
    gives the next chunk, `[]` at the end, once the CRC-32 and the size
    were checked.

    name: the entry's name.
    __where: the start of its errors' messages.
    __fd: the archive's descriptor (-1 once closed).
    __own: whether the stream closes it.
    __pos: the archive offset of the next compressed byte to read.
    __left: the compressed bytes not yet read.
    __size: the entry's size.
    __made: the bytes given so far.
    __method: 0 stored, 8 deflated.
    __z: the inflater's address (0: none).
    __in: the compressed bytes' buffer (ZIP_CHUNK bytes; 0: none).
    __in_at: the first of them not inflated yet.
    __in_len: how many it holds.
    __crc: the CRC-32 of the bytes given so far.
    __want: the CRC-32 the archive gives.
    __ended: the deflate stream's end was inflated.
    __done: the end was reached and checked.
    """
    name: str
    __where: str
    __fd: int
    __own: bool
    __pos: int
    __left: int
    __size: int
    __made: int
    __method: int
    __z: int
    __in: int
    __in_at: int
    __in_len: int
    __crc: int
    __want: int
    __ended: bool
    __done: bool

    def read(var self, n: int = 65536) -> Result[list[uint8], IoError]:
        """The next bytes, at most n (Python's `ZipExtFile.read(n)`).

        n: the most to give (more than 0).
        returns: the bytes, `[]` at the end; or an IoError: corrupt
            data, a size or CRC-32 that does not match the archive's.
        """
        if n <= 0:
            panic(f"ValueError: ZipEntryReader.read: n must be more than 0, not {n}")
        unsafe:
            var buf: ptr[uint8] = alloc(n)
            try:
                var k = self.__fill(buf, n)
                var out = __zip_bytes(buf, k)
                buf.free()
                return Ok(out)
            except IoError as e:
                buf.free()
                return Err(e)

    def close(var self):
        """Let go of the stream's buffers and descriptor (dropping it
        does too)."""
        self.__release()

    def drop(own self):
        """Let go of the stream's buffers and descriptor."""
        self.__release()

    def __release(var self):
        """Free the inflater and the buffer; close the descriptor when
        the stream opened it."""
        unsafe:
            if self.__z != 0:
                __c_pat_zip_inflate_free(self.__z)
            if self.__in != 0:
                var b: ptr[uint8] = ptr_at(self.__in)
                b.free()
            if self.__own:
                __c_pat_zip_close(self.__fd)
        self.__z = 0
        self.__in = 0
        self.__fd = -1
        self.__own = false

    def __read_all(var self) -> list[uint8] throws IoError:
        """All the entry's bytes.

        returns: the bytes.
        throws IoError: as `read`.
        """
        unsafe:
            var buf = self.__read_buffer()
            var out = __zip_bytes(buf, self.__made)
            buf.free()
            return out

    def __read_text(var self) -> str throws IoError:
        """All the entry's bytes as text.

        returns: the text.
        throws IoError: as `read`, or they are not UTF-8.
        """
        unsafe:
            var buf = self.__read_buffer()
            if __c_pat_utf8_valid(buf, self.__made) == 0:
                buf.free()
                raise IoError(f"{self.__where}: not UTF-8 text")
            var s = __str_make_lossy(buf, self.__made)
            buf.free()
            return s

    def __read_buffer(var self) -> ptr[uint8] throws IoError:
        """All the entry's bytes, in one buffer freed by the caller;
        `__made` is their count. The buffer starts at the entry's size
        and one more byte, at most ZIP_FIRST_ROOM, and doubles as the
        bytes come, up to that: a size the archive claims is not
        allocated before its bytes are there (`__fill` refuses more
        than the size).

        returns: the buffer.
        throws IoError: as `read`.
        """
        unsafe:
            var cap = ZIP_FIRST_ROOM
            if self.__size >= 0 and self.__size < ZIP_FIRST_ROOM:
                cap = self.__size + 1
            var buf: ptr[uint8] = alloc(cap)
            var k = 0
            try:
                while true:
                    if k == cap:
                        cap = cap * 2 if cap < self.__size + 1 - cap else self.__size + 1
                        buf = buf.resize(cap)
                    var r = self.__fill(buf.offset(k), cap - k)
                    if r == 0:
                        break
                    k += r
            except IoError as e:
                buf.free()
                raise e
            return buf

    def __fill(var self, dst: ptr[uint8], cap: int) -> int throws IoError:
        """The next bytes into dst; 0 at the end, once the size and the
        CRC-32 were checked.

        dst: where to put them.
        cap: the room there (more than 0).
        returns: how many were put.
        throws IoError: the archive cannot be read, the data is corrupt,
            the size or the CRC-32 does not match.
        """
        if self.__done:
            return 0
        if self.__fd < 0:
            raise IoError(f"{self.__where}: the stream is closed")
        var k = 0
        unsafe:
            if self.__method == 0:
                var want = cap if cap < self.__left else self.__left
                if want > 0:
                    k = __c_pat_zip_pread(self.__fd, dst, want, self.__pos)
                    if k < 0:
                        raise __zip_os_error(self.__where, -k)
                    if k < want:
                        raise IoError(f"{self.__where}: the archive ends inside the entry")
                    self.__pos += k
                    self.__left -= k
            else:
                var io: ptr[int] = alloc(2)
                var src: ptr[uint8] = ptr_at(self.__in)
                while k == 0 and not self.__ended:
                    if self.__in_at == self.__in_len and self.__left > 0:
                        var want = ZIP_CHUNK if ZIP_CHUNK < self.__left else self.__left
                        var got = __c_pat_zip_pread(self.__fd, src, want, self.__pos)
                        if got < want:
                            io.free()
                            if got < 0:
                                raise __zip_os_error(self.__where, -got)
                            raise IoError(f"{self.__where}: the archive ends inside the entry")
                        self.__pos += got
                        self.__left -= got
                        self.__in_at = 0
                        self.__in_len = got
                    var avail = self.__in_len - self.__in_at
                    var r = __c_pat_zip_inflate(
                        self.__z,
                        src.offset(self.__in_at),
                        avail,
                        dst,
                        cap,
                        io,
                    )
                    self.__in_at += io[0]
                    k = io[1]
                    if r < 0:
                        io.free()
                        raise IoError(f"{self.__where}: corrupt deflate data")
                    if r == 1:
                        self.__ended = true
                    elif k == 0 and io[0] == 0:
                        # no progress: the compressed bytes are all used
                        io.free()
                        raise IoError(f"{self.__where}: the deflate data ends early")
                io.free()
            if k > 0:
                self.__crc = __c_pat_zip_crc32(self.__crc, dst, k)
                self.__made += k
        if self.__made > self.__size:
            raise IoError(f"{self.__where}: more bytes than its size, {self.__size}")
        if k == 0:
            self.__check()
        return k

    def __check(var self) throws IoError:
        """The end: the size and the CRC-32 compared with the archive's.

        throws IoError: either differs.
        """
        if self.__made != self.__size:
            raise IoError(
                f"{self.__where}: {self.__made} bytes where the archive gives {self.__size}",
            )
        if self.__crc != self.__want:
            raise IoError(f"{self.__where}: bad CRC-32")
        self.__done = true

def zip_open(path: str) -> Result[ZipReader, IoError]:
    """Open a zip archive for reading (Python's `zipfile.ZipFile(path)`):
    its central directory is read, the entries' data is read when asked
    for.

    path: the archive.
    returns: the reader, or an IoError: the file cannot be opened
        (`zip_open x: No such file or directory (os error 2)`), or it
        is not a zip archive or a corrupt one (`zip_open x: not a zip
        file`).
    """
    try:
        return Ok(__zip_open(path))
    except IoError as e:
        return Err(e)

def __zip_open(path: str) -> ZipReader throws IoError:
    """`zip_open`.

    path: the archive.
    returns: the reader.
    throws IoError: as `zip_open`.
    """
    if __name_holds_nul(path):
        raise __nul_error("zip_open", path)
    var where = f"zip_open {path}"
    var opened = __zip_open_fd(path, where)
    var fd = opened[0]
    try:
        var entries = __zip_directory(fd, opened[1], where)
        var index: dict[str, int] = {}
        for i in range(len(entries)):
            index[entries[i].name] = i
        return ZipReader(path, fd, entries, index)
    except IoError as e:
        unsafe:
            __c_pat_zip_close(fd)
        raise e

def __zip_open_fd(path: str, where: str) -> (int, int) throws IoError:
    """The archive's descriptor and size.

    path: the archive.
    where: the start of an error's message.
    returns: the descriptor and the size in bytes.
    throws IoError: it cannot be opened.
    """
    unsafe:
        var out: ptr[int] = alloc(1)
        var fd = __c_pat_zip_open(path, out)
        var size = out[0]
        out.free()
        if fd < 0:
            raise __zip_os_error(where, -fd)
        return (fd, size)

def __zip_directory(fd: int, size: int, where: str) -> list[ZipEntry] throws IoError:
    """The central directory's entries: the end record found in the last
    65557 bytes, its ZIP64 record when it has one, then the directory.

    fd: the archive's descriptor.
    size: its size in bytes.
    where: the start of an error's message.
    returns: the entries.
    throws IoError: the archive cannot be read, or is not a zip archive.
    """
    var count = 0
    var cd_size = 0
    var cd_at = 0
    unsafe:
        var tail_len = size if size < 65557 else 65557
        var tail_at = size - tail_len
        var t: ptr[uint8] = alloc(tail_len + 1)
        var got = __c_pat_zip_pread(fd, t, tail_len, tail_at)
        if got < 0:
            t.free()
            raise __zip_os_error(where, -got)
        # the end of central directory record: the last signature whose
        # comment reaches the file's end
        var e = got - 22
        var found = -1
        while e >= 0 and found < 0:
            if (
                int(t[e]) == 80
                and __zip_u32(t, e) == 101010256
                and e + 22 + __zip_u16(t, e + 20) == got
            ):
                found = e
            e -= 1
        if found < 0:
            t.free()
            raise IoError(f"{where}: not a zip file")
        count = __zip_u16(t, found + 10)
        cd_size = __zip_u32(t, found + 12)
        cd_at = __zip_u32(t, found + 16)
        var eocd_at = tail_at + found
        t.free()
        # a ZIP64 locator just before it: the ZIP64 end record's offset
        if eocd_at >= 20:
            var loc: ptr[uint8] = alloc(56)
            if (
                __c_pat_zip_pread(fd, loc, 20, eocd_at - 20) == 20
                and __zip_u32(loc, 0) == 117853008
            ):
                var rec_at = __zip_u64(loc, 8)
                if __c_pat_zip_pread(fd, loc, 56, rec_at) != 56 or __zip_u32(loc, 0) != 101075792:
                    loc.free()
                    raise IoError(f"{where}: a corrupt ZIP64 end record")
                count = __zip_u64(loc, 32)
                cd_size = __zip_u64(loc, 40)
                cd_at = __zip_u64(loc, 48)
            loc.free()
        if cd_at < 0 or cd_size < 0 or cd_size > size or cd_at > size - cd_size:
            raise IoError(f"{where}: not a zip file (its central directory is outside it)")
    var entries: list[ZipEntry] = []
    unsafe:
        var cd: ptr[uint8] = alloc(cd_size + 1)
        var got = __c_pat_zip_pread(fd, cd, cd_size, cd_at)
        if got != cd_size:
            cd.free()
            if got < 0:
                raise __zip_os_error(where, -got)
            raise IoError(f"{where}: a truncated central directory")
        var at = 0
        while at + 46 <= cd_size:
            if __zip_u32(cd, at) != 33639248:
                break
            var flags = __zip_u16(cd, at + 8)
            var method = __zip_u16(cd, at + 10)
            var time = __zip_u16(cd, at + 12)
            var date = __zip_u16(cd, at + 14)
            var crc = __zip_u32(cd, at + 16)
            var csize = __zip_u32(cd, at + 20)
            var usize = __zip_u32(cd, at + 24)
            var nlen = __zip_u16(cd, at + 28)
            var xlen = __zip_u16(cd, at + 30)
            var clen = __zip_u16(cd, at + 32)
            var offset = __zip_u32(cd, at + 42)
            if at + 46 + nlen + xlen + clen > cd_size:
                cd.free()
                raise IoError(f"{where}: a truncated central directory")
            var name = __zip_name(cd.offset(at + 46), nlen, flags)
            # the ZIP64 extra field: the 8-byte values of the fields
            # that hold 0xffffffff, in this order
            var x = at + 46 + nlen
            var xend = x + xlen
            while x + 4 <= xend:
                var id = __zip_u16(cd, x)
                var len_ = __zip_u16(cd, x + 2)
                if id == 1:
                    var v = x + 4
                    if usize == 4294967295 and v + 8 <= x + 4 + len_:
                        usize = __zip_u64(cd, v)
                        v += 8
                    if csize == 4294967295 and v + 8 <= x + 4 + len_:
                        csize = __zip_u64(cd, v)
                        v += 8
                    if offset == 4294967295 and v + 8 <= x + 4 + len_:
                        offset = __zip_u64(cd, v)
                x += 4 + len_
            var date_time = (
                1980 + date / 512 % 128,
                date / 32 % 16,
                date % 32,
                time / 2048,
                time / 32 % 64,
                time % 32 * 2,
            )
            entries.append(ZipEntry(name, usize, csize, method, date_time, crc, flags, offset))
            at += 46 + nlen + xlen + clen
        cd.free()
    if len(entries) != count:
        raise IoError(
            f"{where}: a corrupt central directory ({len(entries)} entries where its end record gives {count})",
        )
    return entries

def __zip_name(p: ptr[uint8], n: int, flags: int) -> str:
    """An entry's name from its bytes: UTF-8 when the flag's bit 11 is
    set, code page 437 otherwise (Python's zipfile).

    p: the bytes.
    n: their count.
    flags: the entry's flags.
    returns: the name.
    """
    var ascii = true
    unsafe:
        for i in range(n):
            if int(p[i]) >= 128:
                ascii = false
        if ascii or flags / 2048 % 2 == 1:
            return __str_make_lossy(p, n)
        # each byte from 128 up: its code point's UTF-8 (2 or 3 bytes)
        var b: ptr[uint8] = alloc(3 * n + 1)
        var k = 0
        for i in range(n):
            var c = int(p[i])
            if c >= 128:
                c = ZIP_CP437[c - 128]
            if c < 128:
                b[k] = uint8(c)
                k += 1
            elif c < 2048:
                b[k] = uint8(192 + c / 64)
                b[k + 1] = uint8(128 + c % 64)
                k += 2
            else:
                b[k] = uint8(224 + c / 4096)
                b[k + 1] = uint8(128 + c / 64 % 64)
                b[k + 2] = uint8(128 + c % 64)
                k += 3
        var s = __str_make_lossy(b, k)
        b.free()
        return s

def __zip_bytes(p: ptr[uint8], n: int) -> list[uint8]:
    """Bytes in memory as a list.

    p: the bytes.
    n: their count.
    returns: the list.
    """
    unsafe:
        return p.to_bytes(n)

def __zip_u16(p: ptr[uint8], at: int) -> int:
    """A little-endian 16-bit number.

    p: the bytes.
    at: its offset.
    returns: the number.
    """
    unsafe:
        return int(p[at]) + int(p[at + 1]) * 256

def __zip_u32(p: ptr[uint8], at: int) -> int:
    """A little-endian 32-bit number.

    p: the bytes.
    at: its offset.
    returns: the number.
    """
    return __zip_u16(p, at) + __zip_u16(p, at + 2) * 65536

def __zip_u64(p: ptr[uint8], at: int) -> int:
    """A little-endian 64-bit number (one of 2^63 or more is -1: no
    offset or size is).

    p: the bytes.
    at: its offset.
    returns: the number.
    """
    unsafe:
        if int(p[at + 7]) >= 128:
            return -1
    return __zip_u32(p, at) + __zip_u32(p, at + 4) * 4294967296

def __zip_os_error(where: str, e: int) -> IoError:
    """An IoError with the system's reason.

    where: the start of the message.
    e: the errno (5, EIO, when not positive).
    returns: `where: <strerror> (os error e)`.
    """
    var code = e if e > 0 else 5
    unsafe:
        var m = __c_strerror(int32(code))
        var reason = __str_make_lossy(m, __c_strlen(m))
        return IoError(f"{where}: {reason} (os error {code})")
