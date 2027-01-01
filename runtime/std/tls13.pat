# names: __sealed_client __sealed_handshake __sealed_read __sealed_write __sealed_settle __sealed_error __sealed_last_error __sealed_fd __sealed_close
# calls: tls fs crypto fmt builtins tls13_client tls13_certificates
"""std.net's TLS on `--target aarch64-edios`, where mbedTLS is not: the
functions that runtime/std/tls.pat calls there in place of those of
runtime/c/tls.c (src/codegen/freestanding.rs, TlsClient), over a TLS 1.3
client written in pat (runtime/std/tls13_client.pat, and the eight files it
stands on).

The client is experimental: no cryptographer has reviewed it. spec/stdlib.md
(std.net, "TLS on aarch64-edios") says what was checked and what was not.

A handle is C's (runtime/c/freestanding/http.c) for a connection of plain TCP,
above 0, and for one that is sealed the address of its `__Sealed`, below 0.
No other task runs while one of these functions has hold of a connection
(each lets them run before it begins or once it has ended), so tasks may
share one, as with mbedTLS.
"""

extern "C":
    fn __c_pat_tls_plain(fd: int) -> int
    fn __c_pat_tls_handshake(h: int) -> int
    fn __c_pat_tls_read(h: int, buf: ptr[uint8], n: int) -> int
    fn __c_pat_tls_write(h: int, buf: ptr[uint8], n: int) -> int
    fn __c_pat_tls_fd(h: int) -> int
    fn __c_pat_tls_error(h: int) -> ptr[uint8]
    fn __c_pat_tls_close(h: int)
    fn __c_pat_tls_turn()
    fn __c_pat_tls_shared() -> ptr[int]
    fn __c_pat_tls_get(h: int, buf: ptr[uint8], n: int) -> int
    fn __c_pat_tls_put(h: int, buf: ptr[uint8], n: int) -> int
    fn __c_pat_net_strerror(e: int32) -> ptr[uint8]
    fn __c_pat_yield_now()
    fn __c_strlen(s: ptr[uint8]) -> int
    fn __c_memcpy(dest: ptr[uint8], src: ptr[uint8], n: int) -> ptr[uint8]

# the authorities that every connection believes
__SEALED_AUTHORITIES = "/etc/ssl/cert.pem"
# what is asked of the socket before the client takes it: a whole record
__SEALED_PIECE = 5 * 4096
# the most bytes that one write seals: a record's
__SEALED_RECORD = 1 << 14
__SEALED_SECOND = 1_000_000_000
# there is something to wait for (EAGAIN)
__SEALED_WAITS = 11

class __Sealed:
    """A sealed connection.

    client: the TLS.
    plain: the connection under it, by its handle in C.
    believed: the authorities, until the server is believed.
    given: how many bytes of the client's `text` the program has had.
    sent: how many bytes of the client's `out` have left.
    gone: how many had left before those.
    is_done: the handshake has ended.
    has_all: the server's bytes have come to their end.
    fault: why nothing more can be read ("": it can).
    told: the last error's text, with a zero after it.
    """
    client: __Tls13Client
    plain: int
    believed: list[__CertAuthority]
    given: int = 0
    sent: int = 0
    gone: int = 0
    is_done: bool = false
    has_all: bool = false
    fault: str = ""
    told: list[uint8] = []

def __sealed_c_text(text: str) -> list[uint8]:
    """A text as C has it.

    text: the text.
    returns: its bytes, and a zero.
    """
    var bytes = encode_utf8(text)
    bytes.append(uint8(0))
    return bytes

def __sealed_os_error(e: int) -> str:
    """An error of the system.

    e: its number.
    returns: its text, as runtime/c/tls.c has it.
    """
    unsafe:
        return f"{__tls_text(__c_pat_net_strerror(int32(e)))} (os error {e})"

# ---------------------------------------------------------------- the authorities

def __sealed_read_file(path: str) -> list[__CertAuthority] throws IoError:
    """The authorities of a file.

    path: the file, in PEM.
    returns: those that can be used, one at least.
    throws IoError: the file cannot be read, or has none.
    """
    what = f"cannot read the CA file {path}: "
    match read_bytes(path):
        case Ok(pem):
            all = __cert_read_authorities(pem)
            if len(all) == 0:
                raise IoError(what + "it has no certificate of an authority that can be used")
            return all
        case Err(e):
            said = e.message()
            before = f"read {path}: "
            raise IoError(
                what + (said.byte_slice(before.byte_len(), said.byte_len()) if said.starts_with(before) else said),
            )

def __sealed_believed(ca_file: str) -> list[__CertAuthority] throws IoError:
    """Whom a connection believes: the system's authorities, which are read
    once, and those of the program's own file. As with mbedTLS, a program that
    names a file does without the system's where there are none.

    ca_file: the program's file ("": none).
    returns: the authorities.
    throws IoError: a file cannot be read, or has none.
    """
    var all: list[__CertAuthority] = []
    unsafe:
        var shared = __c_pat_tls_shared()
        # (the task that reads them waits for the file system, not for this one)
        while shared[0] != 0:
            __c_pat_yield_now()
        if shared[1] == 0 and (ca_file == "" or exists(__SEALED_AUTHORITIES)):
            shared[0] = 1
            try:
                read = __sealed_read_file(__SEALED_AUTHORITIES)
                var kept: ptr[list[__CertAuthority]] = alloc(1)
                kept[0] = move read
                shared[1] = kept.addr()
            finally:
                shared[0] = 0
        if shared[1] != 0:
            var kept: ptr[list[__CertAuthority]] = ptr_at(shared[1])
            all = kept[0].clone()
    if ca_file != "":
        all.extend(__sealed_read_file(ca_file))
    return all

# ---------------------------------------------------------------- a connection

def __sealed_client(fd: int, host: str, ca_file: str) -> int:
    """Begin a connection (pat_tls_client of runtime/c/tls.c).

    fd: the socket, which is connected.
    host: the server's name, which its certificate must have.
    ca_file: a PEM file of authorities believed besides the system's ("": none).
    returns: its handle, or 0 (`__sealed_last_error` says why).
    """
    try:
        believed = __sealed_believed(ca_file)
        now = time_ns() // __SEALED_SECOND
        unsafe:
            var p: ptr[__Sealed] = alloc(1)
            p[0] = __Sealed(
                __tls13_new_client(host, now, random_bytes(__TLS13_CHANCE_BYTES)),
                __c_pat_tls_plain(fd),
                move believed,
            )
            return -p.addr()
    except IoError as e:
        unsafe:
            var shared = __c_pat_tls_shared()
            var old: ptr[uint8] = ptr_at(shared[2])
            old.free()
            text = __sealed_c_text(e.message())
            var kept: ptr[uint8] = alloc(len(text))
            __c_memcpy(kept, __list_items(text), len(text))
            shared[2] = kept.addr()
    return 0

def __sealed_last_error() -> ptr[uint8]:
    """Why `__sealed_client` gave 0.

    returns: the text, as C has it.
    """
    unsafe:
        return ptr_at(__c_pat_tls_shared()[2])

def __sealed_of(h: int) -> __Sealed:
    """A handle's connection.

    h: the handle, below 0.
    returns: the connection.
    """
    if h == 0:
        # a task has closed it while this one waited
        panic("RuntimeError: the connection is closed")
    unsafe:
        var p: ptr[__Sealed] = ptr_at(-h)
        return p[0]

def __sealed_fd(h: int) -> int:
    """A connection's socket.

    h: the handle.
    returns: its number.
    """
    unsafe:
        return __c_pat_tls_fd(h if h > 0 else __sealed_of(h).plain)

def __sealed_error(h: int) -> ptr[uint8]:
    """The text of the operation that has just failed.

    h: the handle.
    returns: the text, as C has it.
    """
    unsafe:
        return __c_pat_tls_error(h) if h > 0 else __list_items(__sealed_of(h).told)

def __sealed_flush(c: var __Sealed) -> int:
    """Send what the client has to send, as far as the socket takes it
    without waiting.

    c: the connection.
    returns: 0 when all has left, __SEALED_WAITS when there is something to
        wait for, or the error's number, which `told` has the text of.
    """
    n = len(c.client.out)
    while c.sent < n:
        var r = 0
        unsafe:
            r = __c_pat_tls_put(c.plain, __list_items(c.client.out).offset(c.sent), n - c.sent)
        if r < 0:
            if r != -__SEALED_WAITS:
                c.told = __sealed_c_text(__sealed_os_error(-r))
            return -r
        c.sent += r
    c.gone += n
    c.sent = 0
    c.client.out = []
    return 0

def __sealed_take(c: var __Sealed) -> int:
    """Have the client take the bytes that the server has sent, without
    waiting for more.

    c: the connection.
    returns: 1 when it took some, 0 when there is none yet, -1 when nothing
        more can be read, which `fault` has the reason of.
    """
    var bytes: list[uint8] = []
    var e = 0
    unsafe:
        var page: ptr[uint8] = alloc(__SEALED_PIECE)
        var n = 0
        while n < __SEALED_PIECE and not c.has_all:
            r = __c_pat_tls_get(c.plain, page.offset(n), __SEALED_PIECE - n)
            if r < 0:
                e = -r
                break
            c.has_all = r == 0
            n += r
        bytes = page.to_bytes(n)
        page.free()
    if len(bytes) == 0 and e == __SEALED_WAITS:
        return 0
    try:
        if len(bytes) > 0:
            __tls13_take(c.client, bytes, c.believed)
        elif c.has_all:
            __tls13_cut(c.client)
        else:
            c.fault = __sealed_os_error(e)
            return -1
    except __Tls13Error as refused:
        c.fault = refused.message()
        # the server is told why, as far as the socket takes it
        __sealed_flush(c)
        return -1
    return 1

def __sealed_handshake(h: int) -> int:
    """Go on with a connection's handshake (pat_tls_handshake).

    h: the handle.
    returns: 0 when it is done, 1 or 2 to wait until the socket can be read or
        written, -1 when it failed.
    """
    if h > 0:
        unsafe:
            return __c_pat_tls_handshake(h)
    var c = __sealed_of(h)
    while not c.is_done:
        if c.fault == "":
            e = __sealed_flush(c)
            if e == __SEALED_WAITS:
                return 2
            if e != 0:
                return -1
            if c.client.state == __TLS13_IS_OPEN or c.client.state == __TLS13_HAS_ENDED:
                c.is_done = true
                c.believed = []
                return 0
            if __sealed_take(c) == 0:
                return 1
        if c.fault != "":
            c.told = __sealed_c_text(c.fault)
            return -1
    return 0

def __sealed_read(h: int, buf: ptr[uint8], n: int) -> int:
    """Read what there is of a connection (pat_tls_read).

    h: the handle.
    buf: where to.
    n: the most to read.
    returns: how many bytes, 0 at the end of the stream, -1 to wait until the
        socket can be read, -3 when it failed.
    """
    if h > 0:
        unsafe:
            return __c_pat_tls_read(h, buf, n)
    if n <= 0:
        return 0
    var c = __sealed_of(h)
    while true:
        there = len(c.client.text) - c.given
        if there > 0:
            k = min(n, there)
            unsafe:
                __c_memcpy(buf, __list_items(c.client.text).offset(c.given), k)
            c.given += k
            if k == there:
                c.client.text = []
                c.given = 0
            unsafe:
                __c_pat_tls_turn()
            return k
        if c.client.state == __TLS13_HAS_ENDED:
            return 0
        if c.fault != "":
            c.told = __sealed_c_text(c.fault)
            return -3
        took = __sealed_take(c)
        # (what the client answers, new keys, leaves now or with what is
        # written next)
        __sealed_flush(c)
        if took == 0:
            return -1
    return 0

def __sealed_write(h: int, buf: ptr[uint8], n: int) -> int:
    """Seal bytes, and send what the socket takes of them (pat_tls_write). The
    rest leaves with `__sealed_settle`.

    h: the handle.
    buf: the bytes.
    n: how many.
    returns: how many were sealed, -2 to wait until the socket can be written,
        -3 when it failed.
    """
    if h > 0:
        unsafe:
            return __c_pat_tls_write(h, buf, n)
    if n <= 0:
        return 0
    var c = __sealed_of(h)
    # no more than a record waits here
    before = __sealed_flush(c)
    if before != 0:
        return -2 if before == __SEALED_WAITS else -3
    k = min(n, __SEALED_RECORD)
    try:
        unsafe:
            __tls13_write(c.client, buf.to_bytes(k))
    except __Tls13Error as e:
        c.told = __sealed_c_text(c.fault if c.fault != "" else e.message())
        return -3
    after = __sealed_flush(c)
    if after != 0 and after != __SEALED_WAITS:
        return -3
    unsafe:
        __c_pat_tls_turn()
    return k

def __sealed_settle(c: TlsConn, deadline: float) -> str:
    """Wait until the bytes sealed so far have left.

    c: the connection.
    deadline: a perf_counter() time to give up at (negative: none).
    returns: "" when they have, else the failure's message.
    """
    if c.__h > 0:
        return ""
    mark = __sealed_of(c.__h).gone + len(__sealed_of(c.__h).client.out)
    while true:
        var s = __sealed_of(c.__h)
        if s.gone + s.sent >= mark:
            return ""
        e = __sealed_flush(s)
        if e == __SEALED_WAITS:
            if not __tls_wait(c.__h, 2, deadline):
                return "timed out"
        elif e != 0:
            return __sealed_os_error(e)
    return ""

def __sealed_close(h: int):
    """Close a connection (pat_tls_close): the server is told that nothing
    more comes, as far as the socket takes it without waiting.

    h: the handle.
    """
    if h > 0:
        unsafe:
            __c_pat_tls_close(h)
        return
    unsafe:
        var p: ptr[__Sealed] = ptr_at(-h)
        var c = p.take(0)
        p.free()
        __tls13_close(c.client)
        __sealed_flush(c)
        __c_pat_tls_close(c.plain)
