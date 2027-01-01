# names: open read_file read_bytes read_head write_file write_bytes exists remove read_line flush stdin mkdir makedirs rename list_dir is_dir is_file file_size mtime realpath getcwd file_mode chmod is_link stat lstat
"""Files in Pat (typed MIR, milestone 6): std.fs and std.io for the
compiled modes, over C's stdio and file descriptors (the interpreter
keeps its own, the reference). `File` replaces the checker's opaque type
of the name when the library is compiled with the program; the functions
start with `__` and the MIR rewrite (src/mir_lib.rs) calls them for the
prelude names.

A write goes to the stream's buffer; every operation that opens, reads,
tests or removes a file, or starts a child (std.process, std.pty), first
flushes all the streams, so the program and its children see its own
writes as the interpreter's unbuffered ones (no system call a write, as
Python). A flush that fails there leaves its errno with the
stream: the file's next write, or its close, reports it. A read goes
through the File's own buffer, filled by `read(2)` (what is there, never
waiting for more: a pipe or a terminal reads a line as it comes); a line
is found with `memchr` and copied once, into its string.

Standard input's reader is the whole program's: a task that reads it has
it alone, from the search of a line to the line's string (`__take`,
`__let_go`), so each line goes to one task. What the program does with the
line, and the panic of a read that failed, come after the reader is let
go. The string is moved out: a loop over the lines touches no count.

A failed operation's IoError names it, the path and the system's
reason, as std.process words an errno: `read /etc/shadow: Permission
denied (os error 13)`.
"""

extern "C":
    fn __c_pat_fopen(path: str, mode: str) -> ptr[uint8]
    fn __c_pat_fclose(f: ptr[uint8]) -> int32
    fn __c_pat_console_flush()
    fn __c_pat_files_settle()
    fn __c_fileno(f: ptr[uint8]) -> int32
    fn __c_memchr(s: ptr[uint8], c: int32, n: int) -> ptr[uint8]
    fn __c_memmove(dest: ptr[uint8], src: ptr[uint8], n: int) -> ptr[uint8]
    fn __c_pat_stdin_words() -> int
    fn __c_pat_stdin_made(words: int)
    fn __c_pat_stdin_lock()
    fn __c_pat_stdin_unlock()
    fn __c_pat_stream_read(fd: int, to: ptr[uint8], n: int) -> int
    fn __c_pat_stream_write(f: ptr[uint8], text: ptr[uint8], n: int) -> int
    fn __c_pat_stream_watch(f: ptr[uint8], word: ptr[int])
    fn __c_pat_stream_number(f: ptr[uint8]) -> int
    fn __c_pat_stream_room() -> int
    fn __c_pat_stream_close(f: ptr[uint8]) -> int
    fn __c_pat_stream_can(f: ptr[uint8], writes: int) -> int
    fn __c_pat_stream_back(fd: int, n: int) -> int
    fn __c_pat_stream_flush(f: ptr[uint8])
    fn __c_pat_stdio(which: int) -> ptr[uint8]
    fn __c_pat_utf8_valid(p: ptr[uint8], n: int) -> int
    fn __c_pat_fs_exists(path: str, n: int) -> int
    fn __c_pat_fs_stat(path: str, n: int, out: ptr[int]) -> int
    fn __c_pat_fs_mkdir(path: str, n: int, parents: int) -> int
    fn __c_pat_fs_list(path: str, n: int, out: ptr[int]) -> int
    fn __c_pat_fs_getcwd() -> ptr[uint8]
    fn __c_pat_fs_mode(path: str, n: int) -> int
    fn __c_pat_fs_is_link(path: str, n: int) -> int
    fn __c_pat_fs_lstat(path: str, n: int, out: ptr[int]) -> int
    fn __c_pat_fs_chmod(path: str, n: int, mode: int) -> int
    fn __c_free(p: ptr[uint8])
    fn __c_pat_fs_fopen(path: str, n: int, mode: str) -> int
    fn __c_pat_fs_remove(path: str, n: int) -> int
    fn __c_pat_fs_rename(src: str, n: int, dst: str, m: int) -> int
    fn __c_pat_fs_resolve(path: str, n: int) -> int
    fn __c_pat_errno() -> int
    fn __c_pat_fs_error(what: str, path: str, n: int, e: int) -> ptr[uint8]
    fn __c_strerror(e: int32) -> ptr[uint8]

class File:
    """An open file. Its words: the stdio stream (0 once closed), the
    read buffer, its capacity, the first byte not yet read and the end
    of the bytes in it, the file descriptor, where the last line read
    starts, 1 for standard input's (`stdin()`: the reader
    `read_line` reads too, kept for the program's life) and 2 to 5 for
    a File without a stream (`__file_none`), the errno of a read or a
    flush that failed, until it is reported, and 1 when `read_bytes` met
    the end after some bytes, until the next read gives it (the buffer
    is empty then): a terminal says its end once.

    __d: the address of the words.
    """
    __d: int

    def read_line(self) -> Result[str, IoError]:
        """A line without its newline; "" at the end.

        returns: the line.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            __take(d)
            return __line_or_error(d, "")

    def write(self, s: str) -> Result[none, IoError]:
        """Write a string.

        s: the string.
        returns: Ok, or the IoError of a failed write: this one, or an
            earlier one the buffer had taken.
        """
        unsafe:
            return __put(ptr_at(self.__d), __str_text(s), __str_bytes(s))

    def write_bytes(self, b: list[uint8]) -> Result[none, IoError]:
        """Write bytes, as they are.

        b: the bytes.
        returns: as `write`.
        """
        unsafe:
            if __list_rawk(b):
                return __put(ptr_at(self.__d), __list_items(b), len(b))
            # (boxes of them)
            var n = len(b)
            var run: ptr[uint8] = alloc(n + 1)
            for i in range(n):
                run[i] = b[i]
            var r = __put(ptr_at(self.__d), run, n)
            run.free()
            return r

    def __flushed(self) -> Result[none, IoError]:
        """Whether this one's text is written, after a flush of every
        stream (`Process.send`).

        returns: Ok, or the IoError of a failed write.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            __c_pat_stream_flush(ptr_at(d[0]))
            if d[8] != 0:
                return Err(IoError("write: " + __reason(d)))
            return Ok(none)

    def read(self) -> Result[str, IoError]:
        """The rest of the file as one string.

        returns: the text.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            __take(d)
            while __fill(d) > 0:
                pass
            if d[8] != 0:
                var why = __reason(d)
                __let_go(d)
                return Err(IoError(why))
            var buf: ptr[uint8] = ptr_at(d[1])
            var s = __str_make_lossy(buf.offset(d[3]), d[4] - d[3])
            d[3] = d[4]
            __let_go(d)
            return Ok(s)

    def read_bytes(self, n: int) -> Result[list[uint8], IoError]:
        """The next bytes, as they are: it waits until it has them all or
        the file ends.

        n: how many (1 when not positive).
        returns: the bytes, fewer than `n` at the end of the file alone,
            [] once there are none.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            __take(d)
            var out = __next_bytes(d, n if n > 0 else 1)
            if d[8] != 0:
                var why = __reason(d)
                __let_go(d)
                return Err(IoError(why))
            __let_go(d)
            return Ok(move out)

    def lines(self) -> Result[list[str], IoError]:
        """The remaining lines, without their newlines.

        returns: the lines.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            __take(d)
            var out: list[str] = []
            while true:
                var n = __next_line(d)
                if n < 0:
                    break
                var buf: ptr[uint8] = ptr_at(d[1])
                out.append(__str_make_lossy(buf.offset(d[6]), n))
            if d[8] != 0:
                var why = __reason(d)
                __let_go(d)
                return Err(IoError(why))
            __let_go(d)
            return Ok(out)

    def next(var self) -> Option[str]:
        """`for line in f`: the next line without its newline, None at
        the end (a RuntimeError panic once closed, or when a read fails:
        a loop has no other way to say it).

        returns: the line.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            __take(d)
            var n = __next_line(d)
            if n < 0:
                return __no_line(d)
            var buf: ptr[uint8] = ptr_at(d[1])
            var line = __str_make_lossy(buf.offset(d[6]), n)
            __let_go(d)
            return Some(move line)

    def __next_raw(var self) -> Option[str]:
        """The next line with its line end (`\n`, `\r\n`, none at the end
        of the file) kept, None at the end: std.csv's reader keeps a
        quoted field's line ends as they are.

        returns: the line.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            __take(d)
            if __next_line(d) < 0:
                return __no_line(d)
            var buf: ptr[uint8] = ptr_at(d[1])
            var line = __str_make_lossy(buf.offset(d[6]), d[3] - d[6])
            __let_go(d)
            return Some(move line)

    def fileno(self) -> int:
        """The file's descriptor, as Python's `f.fileno()`: for `poll`
        or a child's `pass_fds`. The File still owns it: closing the File
        closes it.

        returns: the descriptor (0 for `stdin()`).
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            if d[0] == 0:
                __no_stream(d)
            return int(__c_fileno(ptr_at(d[0])))

    def close(self) -> Result[none, IoError]:
        """Write what the buffer holds and close the file (a later read or
        write is a RuntimeError panic).

        returns: Ok (a second close too), or the IoError of a failed
            write or close; the file is closed all the same.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            __hold(d)
            if d[0] == 0:
                __let_go(d)
                return Ok(none)
            var e = __c_pat_stream_close(ptr_at(d[0]))
            d[0] = 0
            if e == 0:
                __let_go(d)
                return Ok(none)
            d[8] = e if e > 0 else -e
            var why = __reason(d)
            __let_go(d)
            return Err(IoError(("write: " if e > 0 else "close: ") + why))

    def take(var self) -> File:
        """The open file, moved out: what holds it may be of no other use to
        the taker (`spawn reads(p.stdout.take())`). This File has no stream
        from then on: an operation other than `close` panics.

        returns: the file, where it was: what is read or written goes on.
        """
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            __take(d)
            __let_go(d)
        var left = __file_none(5)
        var at = left.__d
        left.__d = self.__d
        self.__d = at
        return left

    @trait(Display)
    def fmt(self) -> str:
        """A file prints as the interpreter's native values do.

        returns: "<native>".
        """
        return "<native>"

    def drop(own self):
        """Close the stream, free the buffer (standard input's stay)."""
        unsafe:
            var d: ptr[int] = ptr_at(self.__d)
            if d[7] != 1:
                if d[0] != 0:
                    __c_pat_fclose(ptr_at(d[0]))
                if d[1] != 0:
                    var buf: ptr[uint8] = ptr_at(d[1])
                    buf.free()
                d.free()

def __hold(d: ptr[int]):
    """A File's words are this task's alone, until `__let_go`: standard
    input's, which every task reads; another File is its owner's.

    d: the File's words.
    """
    unsafe:
        if d[7] == 1:
            __c_pat_stdin_lock()

def __let_go(d: ptr[int]):
    """The end of `__hold`: the next task that waits has the words.

    d: the File's words.
    """
    unsafe:
        if d[7] == 1:
            __c_pat_stdin_unlock()

def __take(d: ptr[int]):
    """`__hold`, for a read or a write: a File without a stream is a panic.

    d: the File's words.
    """
    __hold(d)
    unsafe:
        if d[0] == 0:
            __let_go(d)
            __no_stream(d)

def __no_line(d: ptr[int]) -> Option[str]:
    """What an iteration gives when `__next_line` found none, the words
    let go: None at the end, a panic when the read failed.

    d: the File's words, taken.
    returns: None.
    """
    unsafe:
        if d[8] != 0:
            var why = __reason(d)
            __let_go(d)
            panic("RuntimeError: " + why)
    __let_go(d)
    return None

def __no_stream(d: ptr[int]) -> Never:
    """The panic of an operation on a File without a stream.

    d: the File's words.
    """
    unsafe:
        if d[7] == 2:
            panic("RuntimeError: the process has no pipes (it was started with pipes = false)")
        if d[7] == 3:
            panic("RuntimeError: the process has no pipe here (start_process was given a file)")
        if d[7] == 5:
            panic("RuntimeError: the file was taken (`take`)")
        panic("RuntimeError: file is closed")

def __file_none(why: int) -> File:
    """A File without a stream: each operation but `close` panics.

    why: 2 for the stdin, stdout or stderr of a child started without
        pipes, 3 for one that a file was given for, 4 for a file that is
        not given, 5 for one that `take` left.
    returns: the File.
    """
    unsafe:
        var d: ptr[int] = alloc(10)
        d[7] = why
        return File(d.addr())

def __file_number(f: File, writes: bool) -> int:
    """The number by which the system knows a file, for a child that is
    to read or write it.

    f: the file.
    writes: the child writes it.
    returns: the number; -1 for `__file_none(4)`; or why the child cannot
        have it: -2 it is closed, -3 it is open the other way, -5 it is
        another child's stream that has no pipe.
    """
    unsafe:
        var d: ptr[int] = ptr_at(f.__d)
        if d[7] == 4:
            return -1
        if d[7] == 2 or d[7] == 3:
            return -5
        if d[0] == 0:
            return -2
        var no = __c_pat_stream_can(ptr_at(d[0]), 1 if writes else 0)
        return d[5] if no == 0 else no

def __file_back(f: File) -> int:
    """Move a file back to where the program stopped reading it: what
    the buffer holds is there for the next reader, whichever program it
    is. A pipe or a terminal cannot go back: the buffer keeps it.

    f: the file.
    returns: 0, or the errno.
    """
    unsafe:
        var d: ptr[int] = ptr_at(f.__d)
        __hold(d)
        var e = 0
        if d[0] != 0 and d[3] != d[4]:
            e = __c_pat_stream_back(d[5], d[4] - d[3])
            if e == 0:
                d[3] = 0
                d[4] = 0
        __let_go(d)
        return e if e > 0 else 0

def __files_settle():
    """Flush every stream (see the module's docstring)."""
    unsafe:
        __c_pat_files_settle()

def __write_error(e: int) -> IoError:
    """The IoError of a failed write to an open file.

    e: the errno.
    returns: `write: <strerror> (os error e)`.
    """
    unsafe:
        var m = __c_strerror(int32(e))
        return IoError(f"write: {__str_make_lossy(m, __c_strlen(m))} (os error {e})")

def __fs_error(what: str, path: str, e: int) -> IoError:
    """The IoError of a failed operation on a path.

    what: the operation (`read`, `open`, ...).
    path: the path.
    e: the errno (5, EIO, when not positive), or 4096 for a name that
        holds a NUL, where the system cannot be asked.
    returns: `what path: <strerror> (os error e)`, or `what path: file
        name contained an unexpected NUL byte` (pat_fs_error).
    """
    unsafe:
        return IoError(__fs_c_text(__c_pat_fs_error(what, path, __str_bytes(path), e)))

def __read_words(fd: int) -> ptr[int]:
    """A reader's words (see `File`) over a file descriptor, with an
    empty buffer.

    fd: the descriptor.
    returns: the words (the stream word is left 0).
    """
    unsafe:
        var d: ptr[int] = alloc(10)
        var room = __c_pat_stream_room()
        var buf: ptr[uint8] = alloc(room)
        d[1] = buf.addr()
        d[2] = room
        d[5] = fd
        return d

def __fill(d: ptr[int]) -> int:
    """Read more bytes into a reader's buffer, moving the unread ones to
    its start first, growing it when they fill it.

    d: the reader's words.
    returns: the bytes read, 0 at the end of the file or on an error,
        whose errno is then d[8].
    """
    unsafe:
        if d[8] != 0:
            return 0
        if d[9] != 0:
            d[9] = 0
            return 0
        var buf: ptr[uint8] = ptr_at(d[1])
        if d[3] > 0:
            __c_memmove(buf, buf.offset(d[3]), d[4] - d[3])
            d[4] = d[4] - d[3]
            d[3] = 0
        if d[4] == d[2]:
            buf = buf.resize(d[2] * 2)
            d[1] = buf.addr()
            d[2] = d[2] * 2
        var want = d[2] - d[4]
        var got = __c_pat_stream_read(d[5], buf.offset(d[4]), want)
        if got <= 0:
            d[8] = -got
            return 0
        d[4] = d[4] + got
        return got

def __next_bytes(d: ptr[int], n: int) -> list[uint8]:
    """The next bytes of a reader. Fewer than its buffer holds are copied
    out of it; more are read into the list itself, after what the buffer
    has, and the list grows as they come (`n` may be far more than there
    is).

    d: the reader's words.
    n: how many, 1 at least.
    returns: the bytes, fewer than `n` at the end of the file, which the
        next read then gives without asking the system; [] when a read
        failed (d[8] is its errno): what was read before it is in the
        buffer, for a later read.
    """
    unsafe:
        if d[9] != 0:
            d[9] = 0
            return []
        var room = d[2]
        while n < room and d[4] - d[3] < n and __fill(d) > 0:
            pass
        if d[8] != 0:
            return []
        var buf: ptr[uint8] = ptr_at(d[1])
        var start = buf.offset(d[3])
        var got = d[4] - d[3]
        if got > n:
            got = n
        d[3] = d[3] + got
        if n < room:
            if got > 0 and got < n:
                d[9] = 1
            return start.to_bytes(got)
        var out: list[uint8] = __list_new()
        # (1 MiB at first over a buffer of 64 KiB)
        var first = got + (16 * room if room < 65536 else 1048576)
        __list_reserve(out, n if n < first else first)
        var l = __list_data(out)
        var items: ptr[uint8] = ptr_at(l[0])
        __c_memmove(items, start, got)
        l[1] = got
        while got < n:
            if got == l[2]:
                __list_reserve(out, n - got if n - got < got else got)
                items = ptr_at(l[0])
            var more = __c_pat_stream_read(d[5], items.offset(got), l[2] - got)
            if more < 0:
                d[8] = -more
                if got > d[2]:
                    buf = buf.resize(got)
                    d[1] = buf.addr()
                    d[2] = got
                __c_memmove(buf, items, got)
                d[3] = 0
                d[4] = got
                return []
            if more == 0:
                if got > 0:
                    d[9] = 1
                break
            got += more
            l[1] = got
        return out

def __put(d: ptr[int], p: ptr[uint8], n: int) -> Result[none, IoError]:
    """A File's write of a run of bytes.

    d: the File's words.
    p: the bytes.
    n: how many.
    returns: Ok, or the IoError of a failed write: this one, or an earlier
        one the buffer had taken.
    """
    __take(d)
    unsafe:
        if d[8] == 0:
            d[8] = __c_pat_stream_write(ptr_at(d[0]), p, n)
        if d[8] != 0:
            var why = __reason(d)
            __let_go(d)
            return Err(IoError("write: " + why))
    __let_go(d)
    return Ok(none)

def __next_line(d: ptr[int]) -> int:
    """The next line of a reader, its newline (`\n` or `\r\n`) removed:
    it starts at the buffer's byte d[6].

    d: the reader's words.
    returns: the line's length in bytes, -1 at the end of the file, and
        when a read failed (d[8] is its errno): the bytes read since the
        last newline stay in the buffer, for a later read.
    """
    unsafe:
        var scanned = d[3]
        while true:
            var buf: ptr[uint8] = ptr_at(d[1])
            var nl = __c_memchr(buf.offset(scanned), int32(10), d[4] - scanned)
            if not nl.is_null():
                var at = nl.addr() - buf.addr()
                d[6] = d[3]
                d[3] = at + 1
                # a CRLF line ends at its `\r` too
                if at > d[6] and buf[at - 1] == uint8(13):
                    return at - 1 - d[6]
                return at - d[6]
            # what is scanned stays scanned once the buffer moves
            scanned = d[4] - d[3]
            if __fill(d) == 0:
                if d[3] == d[4] or d[8] != 0:
                    return -1
                d[6] = d[3]
                d[3] = d[4]
                return d[4] - d[6]
            scanned = scanned + d[3]

def __file_end(f: File) -> none throws IoError:
    """The end of a `with` block that holds the file: it is closed.
    Standard input stays open, as when `stdin()` is dropped.

    f: the file.
    throws IoError: as `close`.
    """
    unsafe:
        var d: ptr[int] = ptr_at(f.__d)
        if d[7] == 1:
            return
    f.close()?

def __reason(d: ptr[int]) -> str:
    """The reason of a failed read, or write, reported once.

    d: the file's words (the last is the errno).
    returns: `Input/output error (os error 5)`.
    """
    unsafe:
        var e = d[8]
        d[8] = 0
        var m = __c_strerror(int32(e))
        var reason = __str_make_lossy(m, __c_strlen(m))
        return f"{reason} (os error {e})"

def __line_or_error(d: ptr[int], what: str) -> Result[str, IoError]:
    """A reader's next line, "" at its end, the words let go.

    d: the reader's words, taken.
    what: how the error's text starts.
    returns: the line, or the IoError of a read that failed before its
        end.
    """
    unsafe:
        var n = __next_line(d)
        if n < 0:
            if d[8] != 0:
                var why = __reason(d)
                __let_go(d)
                return Err(IoError(what + why))
            __let_go(d)
            return Ok("")
        var buf: ptr[uint8] = ptr_at(d[1])
        var line = __str_make_lossy(buf.offset(d[6]), n)
        __let_go(d)
        return Ok(move line)

def __file_of(f: ptr[uint8]) -> File:
    """A File over a stream: writes through the stream's 64 KiB buffer
    (one system call a buffer), reads through the File's.

    f: the stream.
    returns: the File.
    """
    unsafe:
        var d = __read_words(__c_pat_stream_number(f))
        d[0] = f.addr()
        __c_pat_stream_watch(f, d.offset(8))
        return File(d.addr())

def __fs_open(path: str, mode: str) -> Result[File, IoError]:
    """`open(path, mode)`: "r", "w" or "a".

    path: the file.
    mode: how.
    returns: the File, or an IoError.
    """
    if mode != "r" and mode != "w" and mode != "a":
        panic("TypeError: unknown open mode")
    __files_settle()
    unsafe:
        var r = __c_pat_fs_fopen(path, __str_bytes(path), mode)
        if r < 0:
            return Err(__fs_error("open", path, -r))
        return Ok(__file_of(ptr_at(r)))

def __fs_open_read(path: str) -> Result[File, IoError]:
    """`open(path)`: `open(path, "r")`.

    path: the file.
    returns: the File, or an IoError.
    """
    return __fs_open(path, "r")

def __fs_read_file(path: str) -> Result[str, IoError]:
    """`read_file(path)`: a file's text (UTF-8; other bytes are an
    IoError: read_bytes reads them).

    path: the file.
    returns: the text, or an IoError.
    """
    __files_settle()
    unsafe:
        var r = __c_pat_fs_fopen(path, __str_bytes(path), "r")
        if r < 0:
            return Err(__fs_error("read", path, -r))
        var f: ptr[uint8] = ptr_at(r)
        var d = __read_words(__c_pat_stream_number(f))
        while __fill(d) > 0:
            pass
        __c_pat_fclose(f)
        var buf: ptr[uint8] = ptr_at(d[1])
        var n = d[4]
        if d[8] != 0:
            var e = d[8]
            buf.free()
            d.free()
            return Err(__fs_error("read", path, e))
        if __c_pat_utf8_valid(buf, n) == 0:
            buf.free()
            d.free()
            return Err(IoError(f"read {path}: not UTF-8 text (read_bytes reads its bytes)"))
        var s = __str_make(buf, n)
        buf.free()
        d.free()
        return Ok(s)

def __fs_read_bytes(path: str) -> Result[list[uint8], IoError]:
    """`read_bytes(path)`: a file's bytes.

    path: the file.
    returns: the bytes, or an IoError.
    """
    __files_settle()
    unsafe:
        var r = __c_pat_fs_fopen(path, __str_bytes(path), "r")
        if r < 0:
            return Err(__fs_error("read", path, -r))
        var f: ptr[uint8] = ptr_at(r)
        var d = __read_words(__c_pat_stream_number(f))
        while __fill(d) > 0:
            pass
        __c_pat_fclose(f)
        var buf: ptr[uint8] = ptr_at(d[1])
        var n = d[4]
        if d[8] != 0:
            var e = d[8]
            buf.free()
            d.free()
            return Err(__fs_error("read", path, e))
        var out: list[uint8] = __list_new()
        __list_reserve(out, n)
        for i in range(n):
            __list_append(out, buf[i])
        buf.free()
        d.free()
        return Ok(out)

def __fs_read_head(path: str, n: int) -> Result[list[uint8], IoError]:
    """`read_head(path, n)`: a file's first bytes.

    path: the file.
    n: at most this many bytes (fewer when the file is shorter).
    returns: the bytes, or an IoError.
    """
    __files_settle()
    unsafe:
        var fr = __c_pat_fs_fopen(path, __str_bytes(path), "r")
        if fr < 0:
            return Err(__fs_error("read", path, -fr))
        var f: ptr[uint8] = ptr_at(fr)
        var fd = __c_pat_stream_number(f)
        var want = n if n > 0 else 0
        var buf: ptr[uint8] = alloc(want + 1)
        var got = 0
        var r = 1
        while got < want and r > 0:
            r = __c_pat_stream_read(fd, buf.offset(got), want - got)
            if r > 0:
                got += r
        __c_pat_fclose(f)
        if r < 0:
            buf.free()
            return Err(__fs_error("read", path, -r))
        var out: list[uint8] = __list_new()
        __list_reserve(out, got)
        for i in range(got):
            __list_append(out, buf[i])
        buf.free()
        return Ok(out)

def __written(f: ptr[uint8], text: ptr[uint8], n: int) -> int:
    """Write a whole file and close it.

    f: the stream.
    text: its bytes.
    n: how many.
    returns: 0, or the errno of what failed first.
    """
    unsafe:
        var e = __c_pat_stream_write(f, text, n)
        var c = __c_pat_stream_close(f)
        if e != 0:
            return e
        return c if c >= 0 else -c

def __fs_write_file(path: str, contents: str) -> Result[none, IoError]:
    """`write_file(path, contents)`: replace a file's text.

    path: the file.
    contents: the text.
    returns: Ok, or an IoError.
    """
    __files_settle()
    unsafe:
        var r = __c_pat_fs_fopen(path, __str_bytes(path), "w")
        if r < 0:
            return Err(__fs_error("write", path, -r))
        var f: ptr[uint8] = ptr_at(r)
        var e = __written(f, __str_text(contents), __str_bytes(contents))
        if e != 0:
            return Err(__fs_error("write", path, e))
        return Ok(none)

def __fs_write_bytes(path: str, data: list[uint8]) -> Result[none, IoError]:
    """`write_bytes(path, data)`: replace a file's bytes.

    path: the file.
    data: the bytes.
    returns: Ok, or an IoError.
    """
    __files_settle()
    var n = len(data)
    unsafe:
        var r = __c_pat_fs_fopen(path, __str_bytes(path), "w")
        if r < 0:
            return Err(__fs_error("write", path, -r))
        var f: ptr[uint8] = ptr_at(r)
        var buf: ptr[uint8] = alloc(n + 1)
        for i in range(n):
            buf[i] = data[i]
        var e = __written(f, buf, n)
        buf.free()
        if e != 0:
            return Err(__fs_error("write", path, e))
        return Ok(none)

def __fs_exists(path: str) -> bool:
    """`exists(path)`.

    path: the file.
    returns: whether it exists.
    """
    __files_settle()
    unsafe:
        return __c_pat_fs_exists(path, __str_bytes(path)) != 0

def __fs_remove(path: str) -> Result[none, IoError]:
    """`remove(path)`.

    path: the file.
    returns: Ok, or an IoError.
    """
    __files_settle()
    unsafe:
        var e = __c_pat_fs_remove(path, __str_bytes(path))
        if e != 0:
            return Err(__fs_error("remove", path, e))
        return Ok(none)

def __fs_mkdir(path: str) -> Result[none, IoError]:
    """`mkdir(path)`: a new directory (its parent must exist, and the
    path must not).

    path: the directory.
    returns: Ok, or an IoError.
    """
    __files_settle()
    unsafe:
        var e = __c_pat_fs_mkdir(path, __str_bytes(path), 0)
        if e != 0:
            return Err(__fs_error("mkdir", path, e))
        return Ok(none)

def __fs_makedirs(path: str) -> Result[none, IoError]:
    """`makedirs(path)`: the directory and the missing ones above it; an
    existing directory is Ok (as `mkdir -p`).

    path: the directory.
    returns: Ok, or an IoError.
    """
    __files_settle()
    unsafe:
        var e = __c_pat_fs_mkdir(path, __str_bytes(path), 1)
        if e != 0:
            return Err(__fs_error("makedirs", path, e))
        return Ok(none)

def __fs_rename(src: str, dst: str) -> Result[none, IoError]:
    """`rename(src, dst)`: move a file or directory, replacing a file at
    dst (atomic within one file system).

    src: the current path.
    dst: the new path.
    returns: Ok, or an IoError.
    """
    __files_settle()
    unsafe:
        var e = __c_pat_fs_rename(src, __str_bytes(src), dst, __str_bytes(dst))
        if e != 0:
            return Err(__fs_error("rename", f"{src} to {dst}", e))
        return Ok(none)

def __fs_stat(path: str, field: int) -> int:
    """One word of a file's metadata (pat_fs_stat): 0 its kind, 1 its
    size, 2 its modification time in ns; -1 when it cannot be read.

    path: the file.
    field: the word.
    returns: it.
    """
    __files_settle()
    unsafe:
        var out: ptr[int] = alloc(3)
        var v = -1
        if __c_pat_fs_stat(path, __str_bytes(path), out) == 0:
            v = out[field]
        out.free()
        return v

def __fs_is_dir(path: str) -> bool:
    """`is_dir(path)`: a directory (a link to one included).

    path: the path.
    returns: whether it is one.
    """
    return __fs_stat(path, 0) == 2

def __fs_stat_kind(k: int) -> str:
    """A kind of file as `stat` names it.

    k: pat_fs_stat's number (1 a file, 2 a directory, 4 a link).
    returns: "file", "dir", "link" or "other".
    """
    if k == 1:
        return "file"
    if k == 2:
        return "dir"
    if k == 4:
        return "link"
    return "other"

def __fs_stat_made(
    what: str,
    path: str,
    rc: int,
    out: ptr[int],
) -> Result[tuple[str, int, int], IoError]:
    """What `stat(path)` and `lstat(path)` return.

    what: the function's name.
    path: the path.
    rc: 0, or the errno.
    out: the words read (pat_fs_stat), freed here.
    returns: (kind, size in bytes, modification time in ns since the
        epoch), or an IoError.
    """
    unsafe:
        if rc != 0:
            out.free()
            return Err(__fs_error(what, path, rc))
        var r = (__fs_stat_kind(out[0]), out[1], out[2])
        out.free()
        return Ok(r)

def __fs_stat_path(path: str) -> Result[tuple[str, int, int], IoError]:
    """`stat(path)`: a link's target.

    path: the path.
    returns: (kind, size, mtime in ns), or an IoError.
    """
    __files_settle()
    unsafe:
        var out: ptr[int] = alloc(3)
        return __fs_stat_made("stat", path, __c_pat_fs_stat(path, __str_bytes(path), out), out)

def __fs_lstat_path(path: str) -> Result[tuple[str, int, int], IoError]:
    """`lstat(path)`: a link itself.

    path: the path.
    returns: (kind, size, mtime in ns), or an IoError.
    """
    __files_settle()
    unsafe:
        var out: ptr[int] = alloc(3)
        return __fs_stat_made("lstat", path, __c_pat_fs_lstat(path, __str_bytes(path), out), out)

def __fs_is_link(path: str) -> bool:
    """`is_link(path)`: a symbolic link (itself, not its target).

    path: the path.
    returns: whether it is one.
    """
    __files_settle()
    unsafe:
        return __c_pat_fs_is_link(path, __str_bytes(path)) == 1

def __fs_is_file(path: str) -> bool:
    """`is_file(path)`: a regular file (a link to one included).

    path: the path.
    returns: whether it is one.
    """
    return __fs_stat(path, 0) == 1

def __fs_file_size(path: str) -> Result[int, IoError]:
    """`file_size(path)`: the size in bytes.

    path: the file.
    returns: it, or an IoError.
    """
    match __fs_stat_path(path):
        case Ok(st):
            return Ok(st[1])
        case Err(e):
            return Err(e)

def __fs_mtime(path: str) -> Result[float, IoError]:
    """`mtime(path)`: the last modification time, in seconds since the
    epoch.

    path: the file.
    returns: it, or an IoError.
    """
    match __fs_stat_path(path):
        case Ok(st):
            return Ok(float(st[2]) / 1000000000.0)
        case Err(e):
            return Err(e)

def __fs_list_dir(path: str) -> Result[list[str], IoError]:
    """`list_dir(path)`: the names in a directory, `.` and `..` left
    out, sorted (byte order).

    path: the directory.
    returns: the names, or an IoError.
    """
    __files_settle()
    var names: list[str] = []
    unsafe:
        var out: ptr[int] = alloc(1)
        var n = __c_pat_fs_list(path, __str_bytes(path), out)
        var buf: ptr[uint8] = ptr_at(out[0])
        out.free()
        if n < 0:
            return Err(__fs_error("list", path, -n))
        var start = 0
        for i in range(n):
            if buf[i] == uint8(0):
                names.append(__str_make_lossy(buf.offset(start), i - start))
                start = i + 1
        __c_free(buf)
    names.sort()
    return Ok(names)

def __io_flush():
    """`flush()`: what `print` wrote reaches standard output now."""
    unsafe:
        __c_pat_console_flush()

def __io_stdin_words() -> ptr[int]:
    """Standard input's reader, made once, at its first use, and kept for
    the program's life (in a C word). A task that reads does not delay it.

    returns: its words.
    """
    unsafe:
        if __c_pat_stdin_words() == 0:
            __c_pat_stdin_lock()
            if __c_pat_stdin_words() == 0:
                var d = __read_words(__c_pat_stream_number(__c_pat_stdio(0)))
                d[0] = __c_pat_stdio(0).addr()
                d[7] = 1
                __c_pat_stdin_made(d.addr())
            __c_pat_stdin_unlock()
        return ptr_at(__c_pat_stdin_words())

def __io_stdin() -> File:
    """`stdin()`: standard input as a File, over the reader `read_line`
    reads (`for line in stdin()` ends at the end of input).

    returns: the File.
    """
    unsafe:
        return File(__io_stdin_words().addr())

def __io_read_line() -> Result[str, IoError]:
    """`read_line()`: a line of standard input without its newline; ""
    at the end.

    returns: the line.
    """
    __files_settle()
    var d = __io_stdin_words()
    __hold(d)
    return __line_or_error(d, "read stdin: ")

def __fs_c_text(p: ptr[uint8]) -> str:
    """A malloc'd C string as a str, freed.

    p: the string (not null).
    returns: its text.
    """
    unsafe:
        var t = __str_make_lossy(p, __c_strlen(p))
        __c_free(p)
        return t

def __fs_realpath(path: str) -> Result[str, IoError]:
    """`realpath(path)`: the path made absolute, its symbolic links and
    `.` and `..` resolved.

    path: the path.
    returns: it, or an IoError when the path does not exist.
    """
    __files_settle()
    unsafe:
        var r = __c_pat_fs_resolve(path, __str_bytes(path))
        if r < 0:
            return Err(__fs_error("realpath", path, -r))
        return Ok(__fs_c_text(ptr_at(r)))

def __fs_getcwd() -> str:
    """`getcwd()`: the current directory.

    returns: its absolute path.
    """
    unsafe:
        var p = __c_pat_fs_getcwd()
        if p.is_null():
            panic("RuntimeError: getcwd: the current directory is gone")
        return __fs_c_text(p)

def __fs_file_mode(path: str) -> Result[int, IoError]:
    """`file_mode(path)`: the permission bits (`0o755`).

    path: the path (a link's target).
    returns: them, or an IoError.
    """
    __files_settle()
    var m = 0
    unsafe:
        m = __c_pat_fs_mode(path, __str_bytes(path))
    if m < 0:
        return Err(__fs_error("stat", path, -m))
    return Ok(m)

def __fs_chmod(path: str, mode: int) -> Result[none, IoError]:
    """`chmod(path, mode)`: set the permission bits.

    path: the path.
    mode: the bits (`0o644`).
    returns: Ok, or an IoError.
    """
    __files_settle()
    var e = 0
    unsafe:
        e = __c_pat_fs_chmod(path, __str_bytes(path), mode)
    if e != 0:
        return Err(__fs_error("chmod", path, e))
    return Ok(none)
