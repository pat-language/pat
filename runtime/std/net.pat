# names: connect listen connect_unix listen_unix Conn Listener
# calls: fs fmt names
"""std.net in Pat (typed MIR, milestone 17) for the compiled modes (the
interpreter keeps its own, the reference; TLS and std.http, the same
modules in every mode, are runtime/std/tls.pat and http.pat): TCP over
the async executor. A socket is non-blocking; an operation that would block waits
for it through `pat_sock_wait`, which suspends the running coroutine
(see platform.c's executor). The C platform layer keeps what differs
between C libraries: resolving and opening a socket (`getaddrinfo`, the
socket addresses), making one non-blocking without SIGPIPE, and errno.
An error is an IoError worded like the interpreter's: "<what>: <strerror>
(os error N)". `Conn` and `Listener` replace the checker's opaque types
of the names when the library is compiled with the program."""

extern "C":
    fn __c_pat_sock_open(host: str, port: int, listener: int) -> int
    fn __c_pat_sock_open_unix(path: str, listener: int) -> int
    fn __c_pat_sock_prepare(fd: int) -> int
    fn __c_pat_sock_wait(fd: int, write: int) -> int
    fn __c_pat_sock_wait_until(fd: int, write: int, deadline: float) -> int
    fn __c_pat_sock_wait_for(fd: int, write: int, seconds: float) -> int
    fn __c_accept(fd: int32, addr: ptr[uint8], len: ptr[uint8]) -> int32
    fn __c_recv(fd: int32, buf: ptr[uint8], n: int, flags: int32) -> int
    fn __c_send(fd: int32, buf: ptr[uint8], n: int, flags: int32) -> int
    fn __c_close(fd: int32) -> int32
    fn __c_getsockname(fd: int32, addr: ptr[uint8], len: ptr[int]) -> int32
    fn __c_strerror(e: int32) -> ptr[uint8]
    fn __c_pat_sock_is_unix(fd: int) -> int
    fn __c_pat_sock_listen_unix_mode(path: str, mode: int) -> int
    fn __c_pat_sock_peer_uid(fd: int) -> int
    fn __c_pat_sock_addr(fd: int, peer: int, buf: ptr[uint8]) -> int
    fn __c_strlen(s: ptr[uint8]) -> int

class Conn:
    """A connected socket (TCP or Unix domain).

    __fd: the descriptor (-1 once closed).
    __flags: the flags `send` takes (no SIGPIPE where the socket cannot
        say so itself).
    __timeout: the seconds an operation may wait for the socket (-1.0:
        no limit).
    """
    __fd: int
    __flags: int
    __timeout: float = -1.0

    def read(self, n: int) -> Future[str] throws IoError:
        """Up to `n` bytes ("" at the end of the stream).

        n: the most to read.
        returns: the future text.
        throws IoError: never at the call (the future raises it).
        """
        return __net_read(self.__fd, n, self.__timeout)

    def write(self, s: str) -> Future[none] throws IoError:
        """All of `s`.

        s: the text.
        returns: the future of the write.
        throws IoError: never at the call (the future raises it).
        """
        return __net_write(self.__fd, self.__flags, s, self.__timeout)

    def read_bytes(self, n: int) -> Future[list[uint8]] throws IoError:
        """Up to `n` bytes, as they are ([] at the end of the stream).

        n: the most to read.
        returns: the future bytes.
        throws IoError: never at the call (the future raises it).
        """
        return __net_read_bytes(self.__fd, n, self.__timeout)

    def write_bytes(self, b: list[uint8]) -> Future[none] throws IoError:
        """All of `b`.

        b: the bytes.
        returns: the future of the write.
        throws IoError: never at the call (the future raises it).
        """
        return __net_write_bytes(self.__fd, self.__flags, b, self.__timeout)

    def set_timeout(var self, seconds: float):
        """Give each later read and write (`read`, `read_bytes`,
        `write`, `write_bytes`) at most `seconds` of waiting for the
        socket (a negative value: no limit, the default); one that waits
        longer raises `IoError("read: timed out")` or `IoError("write:
        timed out")` where its future is awaited. The time runs from the
        moment the future runs, and a write's covers all of its bytes.
        `tls_upgrade` keeps the limit.

        seconds: the limit.
        """
        self.__timeout = seconds

    def peer_uid(self) -> Result[int, IoError]:
        """The user id of the process at the other end of a Unix domain
        socket (getpeereid, SO_PEERCRED): who connected, as the kernel
        saw it when the connection was made.

        returns: the uid, or an IoError (a TCP connection has none).
        """
        if self.__fd < 0:
            panic("RuntimeError: peer_uid: the connection is closed")
        var r = 0
        unsafe:
            r = __c_pat_sock_is_unix(self.__fd)
            if r == 1:
                r = __c_pat_sock_peer_uid(self.__fd)
                if r >= 0:
                    return Ok(r)
        if r == 0:
            return Err(IoError("peer_uid: not a Unix domain socket"))
        return Err(__net_error("peer_uid", -r))

    def peer_addr(self) -> Result[(str, int), IoError]:
        """The address of the other end: its host as a numeric IP
        address (or a Unix domain socket's path) and its port (0 for a
        Unix domain socket).

        returns: (host, port), or an IoError.
        """
        if self.__fd < 0:
            panic("RuntimeError: peer_addr: the connection is closed")
        return __net_addr(self.__fd, 1, "peer_addr")

    def local_addr(self) -> Result[(str, int), IoError]:
        """The address of this end, as `peer_addr` gives the other's.

        returns: (host, port), or an IoError.
        """
        if self.__fd < 0:
            panic("RuntimeError: local_addr: the connection is closed")
        return __net_addr(self.__fd, 0, "local_addr")

    def close(var self):
        """Close the socket (a later operation panics with RuntimeError)."""
        __net_close(self.__fd)
        self.__fd = -1

    @trait(Display)
    def fmt(self) -> str:
        """A socket prints as the interpreter's native values do.

        returns: "<native>".
        """
        return "<native>"

    def drop(own self):
        """Close the socket."""
        __net_close(self.__fd)

class Listener:
    """A listening socket (TCP or Unix domain).

    __fd: the descriptor (-1 once closed).
    """
    __fd: int

    def accept(self) -> Future[Conn] throws IoError:
        """The next connection.

        returns: the future Conn.
        throws IoError: never at the call (the future raises it).
        """
        return __net_accept(self.__fd)

    def port(self) -> int:
        """The port it listens on (the one picked for port 0; 0 for a Unix
        domain socket).

        returns: the port.
        """
        unsafe:
            # a sockaddr_in or sockaddr_in6: the port in network order
            # at bytes 2 and 3 in both, on every C library; AF_UNIX (1)
            # is the family byte after the length (BSD) or the low byte
            # of the 16-bit family (Linux)
            var a: ptr[uint8] = alloc(128)
            var len: ptr[int] = alloc(1)
            len[0] = 128
            __c_getsockname(int32(self.__fd), a, len)
            var unix = int(a[1]) == 1 or (int(a[0]) == 1 and int(a[1]) == 0)
            var p = 0 if unix else int(a[2]) * 256 + int(a[3])
            a.free()
            len.free()
            return p

    def close(var self):
        """Close the socket (a later operation panics with RuntimeError)."""
        __net_close(self.__fd)
        self.__fd = -1

    @trait(Display)
    def fmt(self) -> str:
        """A socket prints as the interpreter's native values do.

        returns: "<native>".
        """
        return "<native>"

    def drop(own self):
        """Close the socket."""
        __net_close(self.__fd)

def __net_close(fd: int):
    """Close a descriptor (none when -1).

    fd: the descriptor.
    """
    if fd >= 0:
        unsafe:
            __c_close(int32(fd))

def __net_open(host: str, port: int, listener: int) -> int:
    """A non-blocking socket to host:port, connected or listening.

    host: the address.
    port: the port.
    listener: 1 to bind and listen, 0 to connect.
    returns: the descriptor, or -errno.
    """
    unsafe:
        return __c_pat_sock_open(host, port, listener)

def __net_prepare(fd: int) -> int:
    """Make a socket non-blocking, without SIGPIPE.

    fd: the descriptor.
    returns: the flags `send` takes on it.
    """
    unsafe:
        return __c_pat_sock_prepare(fd)

def __net_addr(fd: int, peer: int, what: str) -> Result[(str, int), IoError]:
    """A socket's address (`Conn.peer_addr`, `local_addr`).

    fd: the descriptor.
    peer: 1 for the other end's, 0 for its own.
    what: the operation, for the error.
    returns: (host, port), or an IoError.
    """
    unsafe:
        var buf: ptr[uint8] = alloc(128)
        var r = __c_pat_sock_addr(fd, peer, buf)
        var host = __str_make_lossy(buf, __c_strlen(buf))
        buf.free()
        if r < 0:
            return Err(__net_error(what, -r))
        return Ok((host, r))

def __net_take_fd(c: own Conn) -> int:
    """A connection's descriptor, taken from it (`tls_upgrade`): the Conn
    no longer closes it (the interpreter has a builtin of this name).

    c: the connection.
    returns: the descriptor (-1 when the connection is closed).
    """
    var fd = c.__fd
    c.__fd = -1
    return fd

def __net_timeout(c: Conn) -> float:
    """A connection's timeout (`tls_upgrade` gives it to the TlsConn;
    the interpreter has a builtin of this name).

    c: the connection.
    returns: its seconds (negative: no limit).
    """
    return c.__timeout

def __net_deadline(seconds: float) -> float:
    """The deadline `seconds` from now.

    seconds: the time allowed (negative: no limit).
    returns: a perf_counter() time, or -1.0.
    """
    return -1.0 if seconds < 0.0 else perf_counter() + seconds

def __sock_wait_for(fd: int, write: int, seconds: float) -> int:
    """Wait until a socket can be read (write 0) or written (1), for at
    most `seconds` (no limit when negative), suspending the running
    future (std.net's TLS, runtime/std/tls.pat; the interpreter has a
    builtin of this name).

    fd: the descriptor.
    write: 1 to wait for room to write.
    seconds: the limit.
    returns: 0 when it is ready, 1 when the time ran out.
    """
    unsafe:
        return __c_pat_sock_wait_for(fd, write, seconds)

def __net_error(what: str, e: int) -> IoError:
    """An IoError worded like the interpreter's.

    what: the operation.
    e: the errno, or -1 for a wait that ran out of time.
    returns: "<what>: <strerror> (os error N)" or "<what>: timed out".
    """
    if e == -1:
        return IoError(f"{what}: timed out")
    unsafe:
        var m = __c_strerror(int32(e))
        var text = __str_make(m, __c_strlen(m))
        return IoError(f"{what}: {text} (os error {e})")

def __net_listen(host: str, port: int) -> Result[Listener, IoError]:
    """`listen(host, port)`: bound and listening (port 0: any free port).

    host: the address.
    port: the port.
    returns: the Listener, or an IoError (a host that holds a NUL is
        refused, not looked up).
    """
    if __name_holds_nul(host):
        return Err(__nul_host_error(f"listen {host}:{port}"))
    var fd = __net_open(host, port, 1)
    if fd < 0:
        return Err(__net_error(f"listen {host}:{port}", -fd))
    return Ok(Listener(fd))

def __net_listen_unix(path: str) -> Result[Listener, IoError]:
    """`listen_unix(path)`: bound at a path and listening.

    path: the socket's path (an existing one is an error: remove it).
    returns: the Listener, or an IoError.
    """
    if __name_holds_nul(path):
        return Err(__nul_error("listen", path))
    var fd = 0
    unsafe:
        fd = __c_pat_sock_open_unix(path, 1)
    if fd < 0:
        return Err(__net_error(f"listen {path}", -fd))
    return Ok(Listener(fd))

def __net_listen_unix_mode(path: str, mode: int) -> Result[Listener, IoError]:
    """`listen_unix(path, mode)`: bound at a path with the permission bits
    `mode` from its creation (bound in a private directory, given the
    mode, then linked into place), and listening.

    path: the socket's path (an existing one is an error: remove it).
    mode: its permission bits (0o600: its owner alone connects).
    returns: the Listener, or an IoError.
    """
    if __name_holds_nul(path):
        return Err(__nul_error("listen", path))
    var fd = 0
    unsafe:
        fd = __c_pat_sock_listen_unix_mode(path, mode)
    if fd < 0:
        return Err(__net_error(f"listen {path}", -fd))
    return Ok(Listener(fd))

async def __net_connect_unix(path: str) -> Conn throws IoError:
    """`connect_unix(path)`: a socket connected to a path.

    path: the listening socket's path.
    returns: the Conn.
    throws IoError: the connection failed.
    """
    if __name_holds_nul(path):
        raise __nul_error("connect", path)
    var fd = 0
    unsafe:
        fd = __c_pat_sock_open_unix(path, 0)
    if fd < 0:
        raise __net_error(f"connect {path}", -fd)
    return Conn(fd, __net_prepare(fd))

async def __net_connect(host: str, port: int) -> Conn throws IoError:
    """`connect(host, port)`: a connected socket.

    host: the address.
    port: the port.
    returns: the Conn.
    throws IoError: the connection failed, or the host holds a NUL (it is
        refused, not looked up).
    """
    if __name_holds_nul(host):
        raise __nul_host_error(f"connect {host}:{port}")
    var fd = __net_open(host, port, 0)
    if fd < 0:
        raise __net_error(f"connect {host}:{port}", -fd)
    return Conn(fd, __net_prepare(fd))

async def __net_accept(fd: int) -> Conn throws IoError:
    """A listener's next connection.

    fd: the listener's descriptor.
    returns: the Conn.
    throws IoError: accept failed.
    """
    if fd < 0:
        panic("RuntimeError: accept: the listener is closed")
    unsafe:
        while true:
            var c = int(__c_accept(int32(fd), null(), null()))
            if c >= 0:
                return Conn(c, __net_prepare(c))
            var e = __c_pat_sock_wait(fd, 0)
            if e != 0:
                raise __net_error("accept", e)
    return Conn(-1, 0)

async def __net_read(fd: int, n: int, timeout: float) -> str throws IoError:
    """Up to `n` bytes of a socket.

    fd: the descriptor.
    n: the most to read.
    timeout: the seconds it may wait (negative: no limit).
    returns: the text ("" at the end of the stream).
    throws IoError: recv failed, or timed out.
    """
    if fd < 0:
        panic("RuntimeError: read: the connection is closed")
    var deadline = __net_deadline(timeout)
    # at most 16 MiB a call (a read may return fewer bytes than asked)
    var size = (16777216 if n > 16777216 else n) if n > 0 else 1
    unsafe:
        var buf: ptr[uint8] = alloc(size)
        while true:
            var r = __c_recv(int32(fd), buf, size, int32(0))
            if r >= 0:
                var s = __str_make_lossy(buf, r)
                buf.free()
                return s
            var e = __c_pat_sock_wait_until(fd, 0, deadline)
            if e != 0:
                buf.free()
                raise __net_error("read", e)
    return ""

async def __net_read_bytes(fd: int, n: int, timeout: float) -> list[uint8] throws IoError:
    """Up to `n` bytes of a socket, as they are.

    fd: the descriptor.
    n: the most to read.
    timeout: the seconds it may wait (negative: no limit).
    returns: the bytes ([] at the end of the stream).
    throws IoError: recv failed, or timed out.
    """
    if fd < 0:
        panic("RuntimeError: read: the connection is closed")
    var deadline = __net_deadline(timeout)
    # at most 16 MiB a call (a read may return fewer bytes than asked)
    var size = (16777216 if n > 16777216 else n) if n > 0 else 1
    unsafe:
        var buf: ptr[uint8] = alloc(size)
        while true:
            var r = __c_recv(int32(fd), buf, size, int32(0))
            if r >= 0:
                var out: list[uint8] = __list_new()
                __list_reserve(out, r)
                for i in range(r):
                    __list_append(out, buf[i])
                buf.free()
                return out
            var e = __c_pat_sock_wait_until(fd, 0, deadline)
            if e != 0:
                buf.free()
                raise __net_error("read", e)
    return []

def __net_send(fd: int, flags: int, t: ptr[uint8], n: int, timeout: float) -> int:
    """Send all of a run of bytes, waiting while the socket is full.

    fd: the descriptor.
    flags: send's flags.
    t: the bytes.
    n: how many.
    timeout: the seconds it may wait (negative: no limit).
    returns: 0, the errno of a failed send, or -1 when the time ran out.
    """
    var deadline = __net_deadline(timeout)
    var done = 0
    unsafe:
        while done < n:
            var w = __c_send(int32(fd), t.offset(done), n - done, int32(flags))
            if w >= 0:
                done += w
            else:
                var e = __c_pat_sock_wait_until(fd, 1, deadline)
                if e != 0:
                    return e
    return 0

async def __net_write(fd: int, flags: int, s: str, timeout: float) -> none throws IoError:
    """All of a string to a socket.

    fd: the descriptor.
    flags: send's flags.
    s: the text.
    timeout: the seconds it may wait (negative: no limit).
    throws IoError: send failed, or timed out.
    """
    if fd < 0:
        panic("RuntimeError: write: the connection is closed")
    var e = __net_send(fd, flags, __str_text(s), __str_bytes(s), timeout)
    if e != 0:
        raise __net_error("write", e)

async def __net_write_bytes(
    fd: int,
    flags: int,
    b: list[uint8],
    timeout: float,
) -> none throws IoError:
    """All of a list of bytes to a socket.

    fd: the descriptor.
    flags: send's flags.
    b: the bytes.
    timeout: the seconds it may wait (negative: no limit).
    throws IoError: send failed, or timed out.
    """
    if fd < 0:
        panic("RuntimeError: write: the connection is closed")
    var n = len(b)
    unsafe:
        var buf: ptr[uint8] = alloc(n + 1)
        for i in range(n):
            buf[i] = b[i]
        var e = __net_send(fd, flags, buf, n, timeout)
        buf.free()
        if e != 0:
            raise __net_error("write", e)
