# names: start_pty Pty
# calls: fs fmt sync
"""std.pty for the compiled modes: a program on a pseudo-terminal, as a
terminal emulator runs a shell. The C platform layer opens the pty and
starts the program (`pat_pty_start`: fork, a new session whose
controlling terminal is the pty, its stdin, stdout and stderr on it,
then exec), and sets its size (`ioctl`, which a program cannot call
through `extern`: it is variadic). Reads and writes go through the event
loop as a socket's do: an operation that would block suspends the
running coroutine until the pty is ready."""

extern "C":
    fn __c_pat_pty_start(args: str, cols: int, rows: int, cwd: str, env: str, out: ptr[int]) -> int
    fn __c_pat_pty_resize(fd: int, cols: int, rows: int) -> int
    fn __c_pat_pty_read(fd: int, buf: ptr[uint8], n: int) -> int
    fn __c_pat_pty_write(fd: int, buf: ptr[uint8], n: int) -> int
    fn __c_pat_pty_wait(fd: int, write: int, stop: int) -> int
    fn __c_write(fd: int32, buf: ptr[uint8], n: int) -> int
    fn __c_pat_pty_reap(pid: int, fd: int, stop: int) -> int
    fn __c_pat_proc_poll(pid: int) -> int
    fn __c_pat_proc_kill(pid: int) -> int
    fn __c_pat_proc_interrupt(pid: int) -> int
    fn __c_close(fd: int32) -> int32
    fn __c_kill(pid: int32, sig: int32) -> int32
    fn __c_strerror(e: int32) -> ptr[uint8]
    fn __c_strlen(s: ptr[uint8]) -> int

# EAGAIN: 35 on macOS and the BSDs, 11 on Linux; EINTR: 4 on both
EAGAIN_MAC = 35
EAGAIN_LINUX = 11
EINTR = 4
EIO = 5

class Pty:
    """A program running on a pseudo-terminal. Its methods take a shared
    pty (an `Arc[Pty]` serves a reading task and the program's loop),
    `close` excepted.

    pid: its process id.
    __fd: the pty's controller side (-1 once closed).
    __status: its exit status once known (-2 before), shared by the
        holders.
    __stop: its stop pipe's read end: once `hangup` writes a byte
        there, a read that would wait ends and a write that would wait
        fails.
    __stop_w: the stop pipe's write end.
    """
    pid: int
    __fd: int
    __status: Atomic
    __stop: int
    __stop_w: int

    def read(self, n: int) -> Future[str] throws IoError:
        """Up to `n` bytes of what the program wrote, as text ("" once it
        closed the terminal, at its end). A read may end inside a UTF-8
        character (`read_bytes` keeps the bytes as they are).

        n: the most to read.
        returns: the future text.
        throws IoError: never at the call (the future raises it).
        """
        return __pty_read(self.__fd, self.__stop, n)

    def read_bytes(self, n: int) -> Future[list[uint8]] throws IoError:
        """Up to `n` bytes of what the program wrote, as they are ([] once
        it closed the terminal, at its end).

        n: the most to read.
        returns: the future bytes.
        throws IoError: never at the call (the future raises it).
        """
        return __pty_read_bytes(self.__fd, self.__stop, n)

    def write(self, s: str) -> Future[none] throws IoError:
        """All of `s`, as typed on the terminal.

        s: the text.
        returns: the future of the write.
        throws IoError: never at the call (the future raises it).
        """
        return __pty_write(self.__fd, self.__stop, s)

    def write_bytes(self, b: list[uint8]) -> Future[none] throws IoError:
        """All of `b`, as typed on the terminal.

        b: the bytes.
        returns: the future of the write.
        throws IoError: never at the call (the future raises it).
        """
        return __pty_write_bytes(self.__fd, self.__stop, b)

    def resize(self, cols: int, rows: int) -> Result[none, IoError]:
        """Set the terminal's size; the program gets SIGWINCH.

        cols: its columns.
        rows: its rows.
        returns: Ok, or an IoError.
        """
        if self.__fd < 0:
            panic("RuntimeError: resize: the pty is closed")
        unsafe:
            var e = __c_pat_pty_resize(self.__fd, cols, rows)
            if e != 0:
                return Err(__pty_error("resize", e))
        return Ok(none)

    def hangup(self):
        """Send it and its process group SIGHUP, what closing the
        terminal does, without closing it (another holder may be
        reading): from then on a read returns what is left, then the end
        ("" or []), without waiting for every process holding the
        terminal (a shell's child in a process group of its own) to end."""
        unsafe:
            var b: ptr[uint8] = alloc(1)
            b[0] = uint8(1)
            __c_write(int32(self.__stop_w), b, 1)
            b.free()
            __c_kill(int32(self.pid), int32(1))
            __c_kill(int32(-self.pid), int32(1))

    def kill(self):
        """End it (SIGKILL)."""
        unsafe:
            __c_pat_proc_kill(self.pid)

    def interrupt(self):
        """Send it SIGINT."""
        unsafe:
            __c_pat_proc_interrupt(self.pid)

    def wait(self) -> int:
        """Wait for it to end (blocking the thread: read its output to
        the end first, a program whose output fills the terminal waits;
        after `hangup`, what it still writes is dropped meanwhile). A
        second call returns the status again.

        returns: its exit status, or 128 + the signal that ended it.
        """
        if self.__status.load() == -2:
            unsafe:
                var st = __c_pat_pty_reap(self.pid, self.__fd, self.__stop)
                if st != -1 or self.__status.load() == -2:
                    self.__status.store(st)
        return self.__status.load()

    def poll(self) -> Option[int]:
        """Whether it ended, without waiting.

        returns: its exit status (128 + the signal that ended it) once it
            ended, None while it runs.
        """
        if self.__status.load() == -2:
            unsafe:
                var st = __c_pat_proc_poll(self.pid)
                if st == -2:
                    return None
                if st != -1 or self.__status.load() == -2:
                    self.__status.store(st)
        return Some(self.__status.load())

    def close(var self):
        """Close the terminal (the program gets SIGHUP; a later read or
        write panics with RuntimeError)."""
        __pty_close(self.__fd)
        __pty_close(self.__stop)
        __pty_close(self.__stop_w)
        self.__fd = -1
        self.__stop = -1
        self.__stop_w = -1

    @trait(Display)
    def fmt(self) -> str:
        """A pty prints as the interpreter's native values do.

        returns: "<native>".
        """
        return "<native>"

    def drop(own self):
        """Close the terminal."""
        __pty_close(self.__fd)
        __pty_close(self.__stop)
        __pty_close(self.__stop_w)

def __pty_close(fd: int):
    """Close a descriptor (none when -1).

    fd: the descriptor.
    """
    if fd >= 0:
        unsafe:
            __c_close(int32(fd))

def __pty_error(what: str, e: int) -> IoError:
    """An IoError worded as std.net's.

    what: the operation.
    e: the errno.
    returns: "<what>: <strerror> (os error N)".
    """
    unsafe:
        var m = __c_strerror(int32(e))
        var text = __str_make(m, __c_strlen(m))
        return IoError(f"{what}: {text} (os error {e})")

def __pty_again(e: int) -> bool:
    """Whether an errno means "not now" (wait for the pty, then retry).

    e: the errno.
    returns: whether it does.
    """
    return e == EAGAIN_MAC or e == EAGAIN_LINUX or e == EINTR

def __pty_fill(fd: int, stop: int, buf: ptr[uint8], size: int) -> int:
    """Read what the pty has, waiting until it has something (or it is
    hung up).

    fd: the descriptor.
    stop: its stop pipe's read end.
    buf: where to put it.
    size: the most to read.
    returns: how many bytes (0 at the end), or -errno.
    """
    unsafe:
        while true:
            var r = __c_pat_pty_read(fd, buf, size)
            if r >= 0 or not __pty_again(-r):
                return r
            if __c_pat_pty_wait(fd, 0, stop) == 1:
                return 0
    return 0

async def __pty_read(fd: int, stop: int, n: int) -> str throws IoError:
    """Up to `n` bytes of a pty, as text.

    fd: the descriptor.
    stop: its stop pipe's read end.
    n: the most to read.
    returns: the text ("" at the end).
    throws IoError: the read failed.
    """
    if fd < 0:
        panic("RuntimeError: read: the pty is closed")
    # at most 16 MiB a call (a read may return fewer bytes than asked)
    var size = (16777216 if n > 16777216 else n) if n > 0 else 1
    unsafe:
        var buf: ptr[uint8] = alloc(size)
        var r = __pty_fill(fd, stop, buf, size)
        if r < 0:
            buf.free()
            raise __pty_error("read", -r)
        var s = __str_make_lossy(buf, r)
        buf.free()
        return s
    return ""

async def __pty_read_bytes(fd: int, stop: int, n: int) -> list[uint8] throws IoError:
    """Up to `n` bytes of a pty, as they are.

    fd: the descriptor.
    stop: its stop pipe's read end.
    n: the most to read.
    returns: the bytes ([] at the end).
    throws IoError: the read failed.
    """
    if fd < 0:
        panic("RuntimeError: read: the pty is closed")
    # at most 16 MiB a call (a read may return fewer bytes than asked)
    var size = (16777216 if n > 16777216 else n) if n > 0 else 1
    unsafe:
        var buf: ptr[uint8] = alloc(size)
        var r = __pty_fill(fd, stop, buf, size)
        if r < 0:
            buf.free()
            raise __pty_error("read", -r)
        var out: list[uint8] = __list_new()
        __list_reserve(out, r)
        for i in range(r):
            __list_append(out, buf[i])
        buf.free()
        return out
    return []

def __pty_send(fd: int, stop: int, t: ptr[uint8], n: int) -> int:
    """Write all of a run of bytes, waiting while the pty is full (EIO
    once it is hung up).

    fd: the descriptor.
    stop: its stop pipe's read end.
    t: the bytes.
    n: how many.
    returns: 0, or the errno of a failed write.
    """
    var done = 0
    unsafe:
        while done < n:
            var w = __c_pat_pty_write(fd, t.offset(done), n - done)
            if w >= 0:
                done += w
            elif __pty_again(-w):
                if __c_pat_pty_wait(fd, 1, stop) == 1:
                    return EIO
            else:
                return -w
    return 0

async def __pty_write(fd: int, stop: int, s: str) -> none throws IoError:
    """All of a string to a pty.

    fd: the descriptor.
    stop: its stop pipe's read end.
    s: the text.
    throws IoError: the write failed.
    """
    if fd < 0:
        panic("RuntimeError: write: the pty is closed")
    var e = __pty_send(fd, stop, __str_text(s), __str_bytes(s))
    if e != 0:
        raise __pty_error("write", e)

async def __pty_write_bytes(fd: int, stop: int, b: list[uint8]) -> none throws IoError:
    """All of a list of bytes to a pty.

    fd: the descriptor.
    stop: its stop pipe's read end.
    b: the bytes.
    throws IoError: the write failed.
    """
    if fd < 0:
        panic("RuntimeError: write: the pty is closed")
    var n = len(b)
    unsafe:
        var buf: ptr[uint8] = alloc(n + 1)
        for i in range(n):
            buf[i] = b[i]
        var e = __pty_send(fd, stop, buf, n)
        buf.free()
        if e != 0:
            raise __pty_error("write", e)

def __pty_env_text(env: dict[str, str]) -> str:
    """The variables the program gets over this process's environment,
    as pat_pty_start reads them (`K=V` joined with \\x1f).

    env: the variables.
    returns: the text.
    """
    var parts: list[str] = []
    for k in env.keys():
        parts.append(k + "=" + env[k])
    return "\x1f".join(parts)

def start_pty(
    argv: list[str],
    cols: int = 80,
    rows: int = 24,
    cwd: str = "",
    env: dict[str, str] = {},
) -> Result[Pty, IoError]:
    """Start a program (found on PATH when its name has no slash) on a
    new pseudo-terminal: it leads its own session, the pty its
    controlling terminal and its stdin, stdout and stderr.

    argv: the program and its arguments.
    cols: the terminal's columns.
    rows: the terminal's rows.
    cwd: its working directory ("": this one).
    env: variables set for it over this process's environment (`TERM`
        among them: a program reads it to know what the terminal
        understands).
    returns: the pty, or an IoError (`start x: No such file or directory
        (os error 2)`).
    """
    if len(argv) == 0:
        return Err(IoError("start_pty: no program"))
    var joined = "\x1f".join(argv)
    unsafe:
        var out: ptr[int] = alloc(4)
        var rc = __c_pat_pty_start(joined, cols, rows, cwd, __pty_env_text(env), out)
        if rc != 0:
            out.free()
            return Err(__pty_error("start " + argv[0], rc))
        var p = Pty(out[0], out[1], Atomic(-2), out[2], out[3])
        out.free()
        return Ok(p)
