# names: tls_connect tls_upgrade tls_listen TlsConn TlsListener
# calls: net fmt names
"""std.net's TLS connections, in every mode but wasm: mbedTLS
(runtime/vendor/mbedtls) over a non-blocking socket, through the C
functions of runtime/c/tls.c. The interpreter runs this same module over
the same functions, which `pat` itself links. On `--target aarch64-edios`
the functions of runtime/std/tls13.pat take their place.

Each operation calls mbedTLS, which does what it can without blocking
and says what it waits for (to read or to write the socket); the
running future then waits for the socket (`__sock_wait_for`: the
runtime's event loop in the compiled modes, the interpreter's own),
and calls again. A connection may carry a timeout: an operation that
waits longer raises an IoError.

The API follows `connect`'s: `tls_connect(host, port)` is a future of a
connection with `Conn`'s reads and writes, so code written for a `Conn`
takes a `TlsConn` by changing the call that opens it. It is a class of
its own, not a mode of `Conn`: the interpreter's `Conn` is a native
socket, where a `TlsConn` is this module's class in every mode.

std.http's connections are made here too: a TlsConn is plain TCP for an
http:// URL, behind the same calls.
"""

extern "C":
    fn __c_pat_tls_client(fd: int, host: str, ca_file: str) -> int
    fn __c_pat_tls_plain(fd: int) -> int
    fn __c_pat_tls_server_config(cert_file: str, key_file: str) -> int
    fn __c_pat_tls_server_config_free(cfg: int)
    fn __c_pat_tls_server(cfg: int, fd: int) -> int
    fn __c_pat_tls_handshake(h: int) -> int
    fn __c_pat_tls_read(h: int, buf: ptr[uint8], n: int) -> int
    fn __c_pat_tls_write(h: int, buf: ptr[uint8], n: int) -> int
    fn __c_pat_tls_fd(h: int) -> int
    fn __c_pat_tls_error(h: int) -> ptr[uint8]
    fn __c_pat_tls_last_error() -> ptr[uint8]
    fn __c_pat_tls_close(h: int)
    fn __c_pat_sock_connect_for(host: str, port: int, seconds: float) -> int
    fn __c_pat_sock_open(host: str, port: int, listener: int) -> int
    fn __c_pat_sock_accept(fd: int) -> int
    fn __c_pat_sock_prepare(fd: int) -> int
    fn __c_pat_sock_addr(fd: int, peer: int, buf: ptr[uint8]) -> int
    fn __c_pat_sock_port(fd: int) -> int
    fn __c_close(fd: int32) -> int32
    fn __c_strerror(e: int32) -> ptr[uint8]
    fn __c_strlen(s: ptr[uint8]) -> int

class TlsConn:
    """A TLS connection (`tls_connect`, `TlsListener.accept`): the same
    reads and writes as a `Conn`, encrypted. Closed when its last holder
    drops it.

    __h: the connection's handle (0 once closed).
    __timeout: the seconds an operation may wait for the socket (-1.0:
        no limit).
    """
    __h: int
    __timeout: float = -1.0

    def read(self, n: int) -> Future[str] throws IoError:
        """Up to `n` bytes ("" at the end of the stream).

        n: the most to read.
        returns: the future text.
        throws IoError: never at the call (the future raises it).
        """
        return __tls_read_str(self, n)

    def read_bytes(self, n: int) -> Future[list[uint8]] throws IoError:
        """Up to `n` bytes, as they are ([] at the end of the stream).

        n: the most to read.
        returns: the future bytes.
        throws IoError: never at the call (the future raises it).
        """
        return __tls_read_list(self, n)

    def write(self, s: str) -> Future[none] throws IoError:
        """All of `s`.

        s: the text.
        returns: the future of the write.
        throws IoError: never at the call (the future raises it).
        """
        return __tls_write_str(self, s)

    def write_bytes(self, b: list[uint8]) -> Future[none] throws IoError:
        """All of `b`.

        b: the bytes.
        returns: the future of the write.
        throws IoError: never at the call (the future raises it).
        """
        return __tls_write_list(self, b)

    def set_timeout(var self, seconds: float):
        """Give each later read and write at most `seconds` of waiting
        for the socket (a negative value: no limit, the default); one
        that waits longer raises `IoError("read: timed out")`.

        seconds: the limit.
        """
        self.__timeout = seconds

    def peer_addr(self) -> Result[(str, int), IoError]:
        """The address of the other end, as `Conn.peer_addr` gives it.

        returns: (host, port), or an IoError.
        """
        return __tls_addr(self.__h, 1, "peer_addr")

    def local_addr(self) -> Result[(str, int), IoError]:
        """The address of this end, as `Conn.local_addr` gives it.

        returns: (host, port), or an IoError.
        """
        return __tls_addr(self.__h, 0, "local_addr")

    def close(var self):
        """Close the connection: the TLS close_notify alert (as far as
        the socket takes it without waiting), then the socket. A later
        operation panics with RuntimeError."""
        __tls_close(self.__h)
        self.__h = 0

    @trait(Display)
    def fmt(self) -> str:
        """A connection prints as the interpreter's native values do.

        returns: "<native>".
        """
        return "<native>"

    def drop(own self):
        """Close the connection."""
        __tls_close(self.__h)

class TlsListener:
    """A listening socket whose connections speak TLS with one
    certificate (`tls_listen`).

    __fd: the socket (-1 once closed).
    __cfg: the certificate's configuration (0 once closed).
    """
    __fd: int
    __cfg: int

    def accept(self) -> Future[TlsConn] throws IoError:
        """The next connection. Its TLS handshake runs with its first
        read or write (within that operation's timeout), in the future
        that uses it: a client that stays silent holds only itself, and
        a failed handshake raises its IoError there (`tls accept: ...`).

        returns: the future TlsConn.
        throws IoError: never at the call (the future raises it: accept
            failed).
        """
        return __tls_accept(self)

    def port(self) -> int:
        """The port it listens on (the one picked for port 0).

        returns: the port.
        """
        if self.__fd < 0:
            return 0
        unsafe:
            return __c_pat_sock_port(self.__fd)

    def close(var self):
        """Close the socket (a later accept panics with RuntimeError);
        the connections it made stay open."""
        __tls_listener_close(self.__fd, self.__cfg)
        self.__fd = -1
        self.__cfg = 0

    @trait(Display)
    def fmt(self) -> str:
        """A listener prints as the interpreter's native values do.

        returns: "<native>".
        """
        return "<native>"

    def drop(own self):
        """Close the socket."""
        __tls_listener_close(self.__fd, self.__cfg)

def __tls_text(p: ptr[uint8]) -> str:
    """A C string's text.

    p: the string.
    returns: its text.
    """
    unsafe:
        return __str_make_lossy(p, __c_strlen(p))

def __tls_addr(h: int, peer: int, what: str) -> Result[(str, int), IoError]:
    """A connection's address (`TlsConn.peer_addr`, `local_addr`).

    h: the connection's handle.
    peer: 1 for the other end's, 0 for its own.
    what: the operation, for the error.
    returns: (host, port), or an IoError.
    """
    if h == 0:
        panic(f"RuntimeError: {what}: the connection is closed")
    unsafe:
        var buf: ptr[uint8] = alloc(128)
        var r = __c_pat_sock_addr(__c_pat_tls_fd(h), peer, buf)
        var host = __tls_text(buf)
        buf.free()
        if r < 0:
            return Err(__tls_os_error(what, -r))
        return Ok((host, r))

def __tls_os_error(what: str, e: int) -> IoError:
    """An IoError worded as std.net's.

    what: the operation.
    e: the errno.
    returns: "<what>: <strerror> (os error N)".
    """
    var text = ""
    unsafe:
        text = __tls_text(__c_strerror(int32(e)))
    return IoError(f"{what}: {text} (os error {e})")

def __tls_close(h: int):
    """Close a connection (none when 0).

    h: its handle.
    """
    if h != 0:
        unsafe:
            __c_pat_tls_close(h)

def __tls_listener_close(fd: int, cfg: int):
    """Close a listener's socket and let its configuration go.

    fd: the socket (-1: closed).
    cfg: the configuration (0: none).
    """
    unsafe:
        if fd >= 0:
            __c_close(int32(fd))
        if cfg != 0:
            __c_pat_tls_server_config_free(cfg)

def __tls_timeout(c: TlsConn) -> float:
    """A connection's timeout (std.http's reads).

    c: the connection.
    returns: its seconds (-1.0: no limit).
    """
    return c.__timeout

def __tls_left(deadline: float) -> float:
    """The seconds left before a deadline.

    deadline: a perf_counter() time (negative: none).
    returns: the seconds left (at least 0.0), or -1.0 for no deadline.
    """
    if deadline < 0.0:
        return -1.0
    var left = deadline - perf_counter()
    return left if left > 0.0 else 0.0

def __tls_wait(h: int, want: int, deadline: float) -> bool:
    """Wait for a connection's socket, as mbedTLS asked.

    h: the connection's handle.
    want: 1 to read, 2 to write (what mbedTLS waits for).
    deadline: a perf_counter() time to give up at (negative: none).
    returns: true when the socket is ready (or may be), false when the
        deadline passed.
    """
    var left = __tls_left(deadline)
    if left == 0.0:
        return false
    var fd = 0
    unsafe:
        fd = __c_pat_tls_fd(h)
    return __sock_wait_for(fd, 1 if want == 2 else 0, left) == 0

def __tls_deadline(seconds: float) -> float:
    """The deadline `seconds` from now.

    seconds: the time allowed (negative: none).
    returns: a perf_counter() time, or -1.0.
    """
    return -1.0 if seconds < 0.0 else perf_counter() + seconds

def __tls_handshake(h: int, deadline: float) -> str:
    """Run a connection's handshake to its end.

    h: the connection's handle.
    deadline: a perf_counter() time to give up at (negative: none).
    returns: "" when it is done, else the failure's message.
    """
    while true:
        var r = 0
        unsafe:
            r = __c_pat_tls_handshake(h)
        if r == 0:
            return ""
        if r < 0:
            unsafe:
                return __tls_text(__c_pat_tls_error(h))
        if not __tls_wait(h, r, deadline):
            return "handshake timed out"
    return ""

def __tls_settle(c: TlsConn, deadline: float) -> str:
    """Wait until the bytes that a connection took have left. mbedTLS takes
    them once they have; another client may not (src/codegen/freestanding.rs,
    TlsClient), and has its own function here.

    c: the connection.
    deadline: a perf_counter() time to give up at (negative: none).
    returns: "" when they have, else the failure's message.
    """
    return ""

def __tls_open(
    host: str,
    port: int,
    tls: bool,
    ca_file: str,
    deadline: float,
) -> TlsConn throws IoError:
    """A connection to host:port, TLS or plain, its handshake done.

    host: the server's name (the one its certificate must carry).
    port: the port.
    tls: false for plain TCP.
    ca_file: a PEM file of CAs trusted besides the system's ("": none).
    deadline: a perf_counter() time to give up at (negative: none).
    returns: the connection.
    throws IoError: the connection or its handshake failed, or the host
        holds a NUL (it is refused, not looked up).
    """
    if __name_holds_nul(host):
        raise __nul_host_error(f"connect {host}:{port}")
    if tls and __name_holds_nul(ca_file):
        raise __nul_error(f"tls {host}:{port}: cannot read the CA file", ca_file)
    var fd = 0
    unsafe:
        fd = __c_pat_sock_connect_for(host, port, __tls_left(deadline))
    if fd < 0:
        raise __tls_os_error(f"connect {host}:{port}", -fd)
    var h = 0
    unsafe:
        h = __c_pat_tls_client(fd, host, ca_file) if tls else __c_pat_tls_plain(fd)
        if h == 0:
            __c_close(int32(fd))
            raise IoError(f"tls {host}:{port}: {__tls_text(__c_pat_tls_last_error())}")
    var c = TlsConn(h)
    var e = __tls_handshake(h, deadline)
    if e != "":
        raise IoError(f"tls {host}:{port}: {e}")
    return c

async def __tls_connect(host: str, port: int, ca_file: str) -> TlsConn throws IoError:
    """`tls_connect(host, port, ca_file)`.

    host: the server's name.
    port: the port.
    ca_file: a PEM file of CAs trusted besides the system's ("": none).
    returns: the connection.
    throws IoError: the connection or its handshake failed.
    """
    return __tls_open(host, port, true, ca_file, -1.0)

def tls_connect(host: str, port: int, ca_file: str = "") -> Future[TlsConn] throws IoError:
    """A TLS connection to host:port: TLS 1.3 or 1.2, the server's name
    sent (SNI), its certificate chain verified against the system's CAs
    (and those of `ca_file`), and its name against `host`.

    host: the server's name, as its certificate carries it (or its IP
        address, when the certificate names that).
    port: the port (443 for HTTPS).
    ca_file: a PEM file of CAs to trust besides the system's (a private
        CA); "" for none.
    returns: the future connection.
    throws IoError: never at the call (the future raises it: the
        connection, or its handshake, failed — `tls example.org:443:
        certificate verify failed: ...`; or the host holds a NUL).
    """
    return __tls_connect(host, port, ca_file)

async def __tls_upgrade(fd: int, host: str, ca_file: str, timeout: float) -> TlsConn throws IoError:
    """`tls_upgrade(conn, host, ca_file)` once the descriptor is taken.

    fd: the connection's socket (closed on a failure).
    host: the server's name.
    ca_file: a PEM file of CAs trusted besides the system's ("": none).
    timeout: the connection's timeout, the handshake's too (negative: no
        limit).
    returns: the connection.
    throws IoError: the handshake failed, or timed out.
    """
    if __name_holds_nul(host) or __name_holds_nul(ca_file):
        unsafe:
            __c_close(int32(fd))
        if __name_holds_nul(host):
            raise __nul_host_error(f"tls {host}")
        raise __nul_error(f"tls {host}: cannot read the CA file", ca_file)
    var h = 0
    unsafe:
        __c_pat_sock_prepare(fd)
        h = __c_pat_tls_client(fd, host, ca_file)
        if h == 0:
            __c_close(int32(fd))
            raise IoError(f"tls {host}: {__tls_text(__c_pat_tls_last_error())}")
    var c = TlsConn(h, timeout)
    var e = __tls_handshake(h, __tls_deadline(timeout))
    if e != "":
        raise IoError(f"tls {host}: {e}")
    return c

def tls_upgrade(conn: own Conn, host: str, ca_file: str = "") -> Future[TlsConn] throws IoError:
    """A connection switched to TLS on its own socket (STARTTLS: SMTP on
    port 587, IMAP, POP3, LDAP), its handshake done as `tls_connect`'s:
    TLS 1.3 or 1.2, SNI, the certificate chain verified against the
    system's CAs (and those of `ca_file`) and its name against `host`.
    The clear-text exchange before it is the caller's; the bytes after
    the server's go-ahead belong to TLS. A `conn.set_timeout(seconds)`
    limits the handshake's wait too (`tls smtp.example.org: handshake
    timed out`) and stays the TlsConn's.

    conn: the connection (it is the TlsConn's from now on).
    host: the server's name, as its certificate carries it.
    ca_file: a PEM file of CAs to trust besides the system's; "" for
        none.
    returns: the future connection.
    throws IoError: never at the call (the future raises it: the
        handshake failed, `tls smtp.example.org: certificate verify
        failed: ...`).
    """
    var timeout = __net_timeout(conn)
    var fd = __net_take_fd(move conn)
    if fd < 0:
        panic("RuntimeError: tls_upgrade: the connection is closed")
    return __tls_upgrade(fd, host, ca_file, timeout)

def tls_listen(host: str, port: int, cert_file: str, key_file: str) -> Result[TlsListener, IoError]:
    """A listening socket whose connections speak TLS (1.3 or 1.2) with
    one certificate; clients are not asked for one.

    host: the address.
    port: the port (0: any free port).
    cert_file: the certificate chain, PEM (the server's first).
    key_file: its private key, PEM.
    returns: the listener, or an IoError (a socket's, a file that does
        not read, or a host that holds a NUL).
    """
    if __name_holds_nul(host):
        return Err(__nul_host_error(f"listen {host}:{port}"))
    if __name_holds_nul(cert_file):
        return Err(__nul_error("tls_listen: cannot read the certificate", cert_file))
    if __name_holds_nul(key_file):
        return Err(__nul_error("tls_listen: cannot read the key", key_file))
    var cfg = 0
    unsafe:
        cfg = __c_pat_tls_server_config(cert_file, key_file)
        if cfg == 0:
            return Err(IoError(f"tls_listen: {__tls_text(__c_pat_tls_last_error())}"))
    var fd = 0
    unsafe:
        fd = __c_pat_sock_open(host, port, 1)
    if fd < 0:
        unsafe:
            __c_pat_tls_server_config_free(cfg)
        return Err(__tls_os_error(f"listen {host}:{port}", -fd))
    return Ok(TlsListener(fd, cfg))

async def __tls_accept(l: TlsListener) -> TlsConn throws IoError:
    """A listener's next connection, its handshake done.

    l: the listener.
    returns: the connection.
    throws IoError: accept, or the handshake, failed.
    """
    if l.__fd < 0:
        panic("RuntimeError: accept: the listener is closed")
    var fd = 0
    while true:
        unsafe:
            fd = __c_pat_sock_accept(l.__fd)
        if fd >= 0:
            break
        if fd != -1:
            raise __tls_os_error("accept", -fd - 1000)
        __sock_wait_for(l.__fd, 0, -1.0)
    var h = 0
    unsafe:
        h = __c_pat_tls_server(l.__cfg, fd)
        if h == 0:
            __c_close(int32(fd))
            raise IoError(f"tls accept: {__tls_text(__c_pat_tls_last_error())}")
    # the handshake runs with the connection's first read or write, in
    # the future that uses it: a client that stays silent holds only its
    # own connection, not the listener's next accept
    return TlsConn(h)

def __tls_finish(c: TlsConn, deadline: float) throws IoError:
    """Finish an accepted connection's handshake (nothing once it is
    done: a client's is done at tls_connect).

    c: the connection.
    deadline: a perf_counter() time to give up at (negative: none).
    throws IoError: the client's handshake failed, or timed out.
    """
    var e = __tls_handshake(c.__h, deadline)
    if e != "":
        raise IoError(f"tls accept: {e}")

def __tls_read(c: TlsConn, buf: ptr[uint8], n: int, deadline: float) -> int throws IoError:
    """Read up to `n` bytes of a connection into a buffer.

    c: the connection.
    buf: room for `n` bytes.
    n: the most to read (at least 1).
    deadline: a perf_counter() time to give up at (negative: none).
    returns: the bytes read (0: the end of the stream).
    throws IoError: the read failed, or timed out.
    """
    if c.__h == 0:
        panic("RuntimeError: read: the connection is closed")
    __tls_finish(c, deadline)
    while true:
        var r = 0
        unsafe:
            r = __c_pat_tls_read(c.__h, buf, n)
        if r >= 0:
            return r
        if r == -3:
            unsafe:
                raise IoError(f"read: {__tls_text(__c_pat_tls_error(c.__h))}")
        if not __tls_wait(c.__h, -r, deadline):
            raise IoError("read: timed out")
    return 0

def __tls_write(c: TlsConn, buf: ptr[uint8], n: int, deadline: float) throws IoError:
    """Write all `n` bytes of a buffer to a connection.

    c: the connection.
    buf: the bytes.
    n: how many.
    deadline: a perf_counter() time to give up at (negative: none).
    throws IoError: the write failed, or timed out.
    """
    if c.__h == 0:
        panic("RuntimeError: write: the connection is closed")
    __tls_finish(c, deadline)
    var done = 0
    while done < n:
        var r = 0
        unsafe:
            r = __c_pat_tls_write(c.__h, buf.offset(done), n - done)
        if r >= 0:
            done += r
        elif r == -3:
            unsafe:
                raise IoError(f"write: {__tls_text(__c_pat_tls_error(c.__h))}")
        elif not __tls_wait(c.__h, -r, deadline):
            raise IoError("write: timed out")
    var e = __tls_settle(c, deadline)
    if e != "":
        raise IoError(f"write: {e}")

async def __tls_read_str(c: TlsConn, n: int) -> str throws IoError:
    """`TlsConn.read(n)`.

    c: the connection.
    n: the most to read.
    returns: the text ("" at the end of the stream).
    throws IoError: the read failed.
    """
    # at most 16 MiB a call (a read may return fewer bytes than asked)
    var size = (16777216 if n > 16777216 else n) if n > 0 else 1
    var out = ""
    unsafe:
        var buf: ptr[uint8] = alloc(size)
        try:
            var r = __tls_read(c, buf, size, __tls_deadline(c.__timeout))
            out = __str_make_lossy(buf, r)
        except IoError as e:
            buf.free()
            raise e
        buf.free()
    return out

async def __tls_read_list(c: TlsConn, n: int) -> list[uint8] throws IoError:
    """`TlsConn.read_bytes(n)`.

    c: the connection.
    n: the most to read.
    returns: the bytes ([] at the end of the stream).
    throws IoError: the read failed.
    """
    # at most 16 MiB a call (a read may return fewer bytes than asked)
    var size = (16777216 if n > 16777216 else n) if n > 0 else 1
    var out: list[uint8] = []
    unsafe:
        var buf: ptr[uint8] = alloc(size)
        try:
            var r = __tls_read(c, buf, size, __tls_deadline(c.__timeout))
            out = buf.to_bytes(r)
        except IoError as e:
            buf.free()
            raise e
        buf.free()
    return out

def __tls_send_str(c: TlsConn, s: str, deadline: float) throws IoError:
    """Write a string's bytes to a connection.

    c: the connection.
    s: the text.
    deadline: a perf_counter() time to give up at (negative: none).
    throws IoError: the write failed.
    """
    var n = s.byte_len()
    unsafe:
        var buf: ptr[uint8] = alloc(n + 1)
        for i in range(n):
            buf[i] = s.byte(i)
        try:
            __tls_write(c, buf, n, deadline)
        except IoError as e:
            buf.free()
            raise e
        buf.free()

def __tls_send_list(c: TlsConn, b: list[uint8], deadline: float) throws IoError:
    """Write bytes to a connection.

    c: the connection.
    b: the bytes.
    deadline: a perf_counter() time to give up at (negative: none).
    throws IoError: the write failed.
    """
    var n = len(b)
    unsafe:
        var buf: ptr[uint8] = alloc(n + 1)
        for i in range(n):
            buf[i] = b[i]
        try:
            __tls_write(c, buf, n, deadline)
        except IoError as e:
            buf.free()
            raise e
        buf.free()

async def __tls_write_str(c: TlsConn, s: str) -> none throws IoError:
    """`TlsConn.write(s)`.

    c: the connection.
    s: the text.
    throws IoError: the write failed.
    """
    __tls_send_str(c, s, __tls_deadline(c.__timeout))

async def __tls_write_list(c: TlsConn, b: list[uint8]) -> none throws IoError:
    """`TlsConn.write_bytes(b)`.

    c: the connection.
    b: the bytes.
    throws IoError: the write failed.
    """
    __tls_send_list(c, b, __tls_deadline(c.__timeout))
