# names: connect listen connect_unix listen_unix http_get Conn Listener
# calls: fs fmt
"""std.net and std.http in Pat (typed MIR, milestone 17) for the compiled
modes (the interpreter keeps its own, the reference): TCP over the async
executor. A socket is non-blocking; an operation that would block waits
for it through `pat_sock_wait`, which suspends the running coroutine
(see runtime.c's executor). The C platform layer keeps what differs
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
    fn __c_accept(fd: int32, addr: ptr[uint8], len: ptr[uint8]) -> int32
    fn __c_recv(fd: int32, buf: ptr[uint8], n: int, flags: int32) -> int
    fn __c_send(fd: int32, buf: ptr[uint8], n: int, flags: int32) -> int
    fn __c_close(fd: int32) -> int32
    fn __c_getsockname(fd: int32, addr: ptr[uint8], len: ptr[int]) -> int32
    fn __c_strerror(e: int32) -> ptr[uint8]
    fn __c_pat_sock_is_unix(fd: int) -> int
    fn __c_pat_sock_listen_unix_mode(path: str, mode: int) -> int
    fn __c_pat_sock_peer_uid(fd: int) -> int

class Conn:
    """A connected socket (TCP or Unix domain).

    __fd: the descriptor (-1 once closed).
    __flags: the flags `send` takes (no SIGPIPE where the socket cannot
        say so itself).
    """
    __fd: int
    __flags: int

    def read(self, n: int) -> Future[str] throws IoError:
        """Up to `n` bytes ("" at the end of the stream).

        n: the most to read.
        returns: the future text.
        throws IoError: never at the call (the future raises it).
        """
        return __net_read(self.__fd, n)

    def write(self, s: str) -> Future[none] throws IoError:
        """All of `s`.

        s: the text.
        returns: the future of the write.
        throws IoError: never at the call (the future raises it).
        """
        return __net_write(self.__fd, self.__flags, s)

    def read_bytes(self, n: int) -> Future[list[uint8]] throws IoError:
        """Up to `n` bytes, as they are ([] at the end of the stream).

        n: the most to read.
        returns: the future bytes.
        throws IoError: never at the call (the future raises it).
        """
        return __net_read_bytes(self.__fd, n)

    def write_bytes(self, b: list[uint8]) -> Future[none] throws IoError:
        """All of `b`.

        b: the bytes.
        returns: the future of the write.
        throws IoError: never at the call (the future raises it).
        """
        return __net_write_bytes(self.__fd, self.__flags, b)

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

def __net_error(what: str, e: int) -> IoError:
    """An IoError worded like the interpreter's.

    what: the operation.
    e: the errno.
    returns: "<what>: <strerror> (os error N)".
    """
    unsafe:
        var m = __c_strerror(int32(e))
        var text = __str_make(m, __c_strlen(m))
        return IoError(f"{what}: {text} (os error {e})")

def __net_listen(host: str, port: int) -> Result[Listener, IoError]:
    """`listen(host, port)`: bound and listening (port 0: any free port).

    host: the address.
    port: the port.
    returns: the Listener, or an IoError.
    """
    var fd = __net_open(host, port, 1)
    if fd < 0:
        return Err(__net_error(f"listen {host}:{port}", -fd))
    return Ok(Listener(fd))

def __net_listen_unix(path: str) -> Result[Listener, IoError]:
    """`listen_unix(path)`: bound at a path and listening.

    path: the socket's path (an existing one is an error: remove it).
    returns: the Listener, or an IoError.
    """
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
    throws IoError: the connection failed.
    """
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

async def __net_read(fd: int, n: int) -> str throws IoError:
    """Up to `n` bytes of a socket.

    fd: the descriptor.
    n: the most to read.
    returns: the text ("" at the end of the stream).
    throws IoError: recv failed.
    """
    if fd < 0:
        panic("RuntimeError: read: the connection is closed")
    var size = n if n > 0 else 1
    unsafe:
        var buf: ptr[uint8] = alloc(size)
        while true:
            var r = __c_recv(int32(fd), buf, size, int32(0))
            if r >= 0:
                var s = __str_make_lossy(buf, r)
                buf.free()
                return s
            var e = __c_pat_sock_wait(fd, 0)
            if e != 0:
                buf.free()
                raise __net_error("read", e)
    return ""

async def __net_read_bytes(fd: int, n: int) -> list[uint8] throws IoError:
    """Up to `n` bytes of a socket, as they are.

    fd: the descriptor.
    n: the most to read.
    returns: the bytes ([] at the end of the stream).
    throws IoError: recv failed.
    """
    if fd < 0:
        panic("RuntimeError: read: the connection is closed")
    var size = n if n > 0 else 1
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
            var e = __c_pat_sock_wait(fd, 0)
            if e != 0:
                buf.free()
                raise __net_error("read", e)
    return []

def __net_send(fd: int, flags: int, t: ptr[uint8], n: int) -> int:
    """Send all of a run of bytes, waiting while the socket is full.

    fd: the descriptor.
    flags: send's flags.
    t: the bytes.
    n: how many.
    returns: 0, or the errno of a failed send.
    """
    var done = 0
    unsafe:
        while done < n:
            var w = __c_send(int32(fd), t.offset(done), n - done, int32(flags))
            if w >= 0:
                done += w
            else:
                var e = __c_pat_sock_wait(fd, 1)
                if e != 0:
                    return e
    return 0

async def __net_write(fd: int, flags: int, s: str) -> none throws IoError:
    """All of a string to a socket.

    fd: the descriptor.
    flags: send's flags.
    s: the text.
    throws IoError: send failed.
    """
    if fd < 0:
        panic("RuntimeError: write: the connection is closed")
    var e = __net_send(fd, flags, __str_text(s), __str_bytes(s))
    if e != 0:
        raise __net_error("write", e)

def __net_find(t: ptr[uint8], n: int, start: int, sub: str) -> int:
    """The first byte position at or after `start` where `sub` occurs.

    t: the bytes.
    n: how many.
    start: where to start.
    sub: the text to find.
    returns: the position, or -1.
    """
    var m = __str_bytes(sub)
    var u = __str_text(sub)
    var i = start
    unsafe:
        while i + m <= n:
            if __str_same(t.offset(i), u, m):
                return i
            i += 1
    return -1

def __net_int(t: ptr[uint8], n: int) -> int:
    """A run of bytes as a decimal integer (a sign, then digits).

    t: the bytes.
    n: how many.
    returns: the value, or -1 when it is not one.
    """
    var i = 0
    var neg = false
    unsafe:
        if n > 0 and (int(t[0]) == 45 or int(t[0]) == 43):
            neg = int(t[0]) == 45
            i = 1
        if i == n:
            return -1
        var v = 0
        while i < n:
            var d = int(t[i]) - 48
            if d < 0 or d > 9:
                return -1
            v = v * 10 + d
            i += 1
        return -v if neg else v

async def __net_http_get(url: str) -> str throws IoError:
    """`http_get(url)`: an HTTP/1.0 GET of an http:// URL.

    url: the URL.
    returns: the body of a 2xx response.
    throws IoError: https, a bad URL, a socket error, not HTTP, or a
        status outside 2xx.
    """
    if url.starts_with("https://"):
        raise IoError("https is not supported (no TLS): use http://")
    if not url.starts_with("http://"):
        raise IoError("http_get: the URL must start with http://")
    unsafe:
        var t = __str_text(url)
        var n = __str_bytes(url)
        var slash = __net_find(t, n, 7, "/")
        var end = n if slash < 0 else slash
        if end == 7:
            raise IoError("http_get: bad host in URL")
        var colon = -1
        for i in range(7, end):
            if int(t[i]) == 58:
                colon = i
        var host = __str_make(t.offset(7), (end if colon < 0 else colon) - 7)
        var port = 80
        if colon >= 0:
            port = __net_int(t.offset(colon + 1), end - colon - 1)
            if port < 0:
                port = 0
        var path = "/" if slash < 0 else __str_make(t.offset(slash), n - slash)
        var fd = __net_open(host, port, 0)
        if fd < 0:
            raise __net_error(f"connect {host}:{port}", -fd)
        var flags = __net_prepare(fd)
        var req = f"GET {path} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n"
        var e = __net_send(fd, flags, __str_text(req), __str_bytes(req))
        if e != 0:
            __net_close(fd)
            raise __net_error("write", e)
        var cap = 8192
        var len = 0
        var buf: ptr[uint8] = alloc(cap)
        while true:
            if len + 4096 > cap:
                var bigger: ptr[uint8] = alloc(cap * 2)
                __c_memcpy(bigger, buf, len)
                buf.free()
                buf = bigger
                cap *= 2
            var r = __c_recv(int32(fd), buf.offset(len), 4096, int32(0))
            if r > 0:
                len += r
            elif r == 0:
                break
            else:
                var w = __c_pat_sock_wait(fd, 0)
                if w != 0:
                    __net_close(fd)
                    buf.free()
                    raise __net_error("read", w)
        __net_close(fd)
        # the status: "HTTP/<version> <status> ..."
        var status = -1
        if len >= 5 and __str_same(buf, __str_text("HTTP/"), 5):
            var i = 5
            while i < len and int(buf[i]) > 32:
                i += 1
            while i < len and int(buf[i]) <= 32:
                i += 1
            var j = i
            while j < len and int(buf[j]) > 32:
                j += 1
            if j > i:
                status = __net_int(buf.offset(i), j - i)
        if status < 0:
            buf.free()
            raise IoError("http_get: not an HTTP response")
        if status < 200 or status > 299:
            buf.free()
            raise IoError(f"HTTP {status}")
        var at = __net_find(buf, len, 0, "\r\n\r\n")
        var body = "" if at < 0 else __str_make_lossy(buf.offset(at + 4), len - at - 4)
        buf.free()
        return body

async def __net_write_bytes(fd: int, flags: int, b: list[uint8]) -> none throws IoError:
    """All of a list of bytes to a socket.

    fd: the descriptor.
    flags: send's flags.
    b: the bytes.
    throws IoError: send failed.
    """
    if fd < 0:
        panic("RuntimeError: write: the connection is closed")
    var n = len(b)
    unsafe:
        var buf: ptr[uint8] = alloc(n + 1)
        for i in range(n):
            buf[i] = b[i]
        var e = __net_send(fd, flags, buf, n)
        buf.free()
        if e != 0:
            raise __net_error("write", e)
