# names: http_request http_get HttpResponse
# calls: tls crypto fmt fs names
"""std.http: an HTTP/1.1 client, in every mode but wasm, over std.net's
connections (runtime/std/tls.pat): TLS for https://, plain TCP for
http://. One request per connection (`Connection: close`); a response's
body is read whole, framed by Content-Length, chunked transfer coding,
or the end of the connection. Redirects are followed up to a bound.
Written in pat over the C functions of runtime/c/tls.c, the same module
in the interpreter and the compiled modes."""

extern "C":
    fn __c_pat_fs_fopen(path: str, n: int, mode: str) -> int
    fn __c_pat_stream_write(f: ptr[uint8], bytes: ptr[uint8], n: int) -> int
    fn __c_pat_stream_close(f: ptr[uint8]) -> int

class HttpResponse:
    """A response (`http_request`).

    status: the status code (200, 404, ...).
    reason: the status line's reason phrase ("OK").
    headers: the header fields, by name in lower case; a field sent
        more than once has its values joined by ", ".
    body: the body's bytes, as the server sent them (a gzip body stays
        compressed: no Accept-Encoding is sent unless the caller sends
        one); empty when `http_request` wrote it to `to_file`.
    url: the URL that answered (the last of the redirects).
    """
    status: int
    reason: str
    headers: dict[str, str]
    body: list[uint8]
    url: str

    def text(self) -> str:
        """The body as text, each ill-formed UTF-8 sequence replaced by
        U+FFFD.

        returns: the text.
        """
        return decode_utf8_lossy(self.body)

    def header(self, name: str) -> Option[str]:
        """A header field's value, its name in any case.

        name: the field's name.
        returns: its value, or None.
        """
        return self.headers.get(name.lower())

    def ok(self) -> bool:
        """Is the status a success (2xx)?

        returns: true for 200 to 299.
        """
        return self.status >= 200 and self.status <= 299

    @trait(Display)
    def fmt(self) -> str:
        """The status line.

        returns: "HttpResponse(200 OK)".
        """
        return f"HttpResponse({self.status} {self.reason})"

class __HttpUrl:
    """A URL taken apart.

    tls: https.
    host: the host (an IPv6 address without its brackets).
    port: the port.
    authority: the Host header's value.
    target: the path and query ("/" at least).
    """
    tls: bool
    host: str
    port: int
    authority: str
    target: str

def __http_control(b: int) -> bool:
    """Is a byte a control character? One ends a line of a request, or is
    read in different ways by different servers.

    b: the byte.
    returns: true for 0 to 31 and 127 (DEL).
    """
    return b < 32 or b == 127

def __http_shown(text: str) -> str:
    """A text for an error's message: on one line, and whole where a NUL
    ends one.

    text: it.
    returns: its control characters written `\\r`, `\\n`, `\\t`, `\\0`,
        `\\x1b`.
    """
    var out = ""
    var done = 0
    for i in range(text.byte_len()):
        var b = int(text.byte(i))
        if not __http_control(b):
            continue
        out += text.byte_slice(done, i)
        done = i + 1
        if b == 0:
            out += "\\0"
        elif b == 9:
            out += "\\t"
        elif b == 10:
            out += "\\n"
        elif b == 13:
            out += "\\r"
        else:
            var digits = "0123456789abcdef"
            out += "\\x" + digits.byte_slice(b // 16, b // 16 + 1) + digits.byte_slice(b % 16, b % 16 + 1)
    return out + text.byte_slice(done, text.byte_len())

def __http_url(url: str) -> __HttpUrl throws IoError:
    """Take a URL apart. One that holds a space or a control character is
    refused whole: the request line and `Host` are made of it, and such a
    character would end them early.

    url: an http:// or https:// URL.
    returns: its parts.
    throws IoError: a character that a URL does not have, another scheme,
        or no host.
    """
    for i in range(url.byte_len()):
        var b = int(url.byte(i))
        if b == 32 or __http_control(b):
            raise IoError(f"http: a space or a control character in the URL: {__http_shown(url)}")
    var tls = url.starts_with("https://")
    if not tls and not url.starts_with("http://"):
        raise IoError(f"http: not an http:// or https:// URL: {url}")
    var rest = url.byte_slice(8 if tls else 7, url.byte_len())
    var cut = rest.byte_len()
    for sep in ["/", "?", "#"]:
        var i = rest.find(sep)
        if i >= 0 and i < cut:
            cut = i
    var authority = rest.byte_slice(0, cut)
    var target = rest.byte_slice(cut, rest.byte_len())
    var hash = target.find("#")
    if hash >= 0:
        target = target.byte_slice(0, hash)
    if target == "" or target.starts_with("?"):
        target = "/" + target
    var at = authority.find("@")
    if at >= 0:
        raise IoError(
            f"http: credentials in the URL are not read (send an Authorization header): {url}",
        )
    var host = authority
    var port = 443 if tls else 80
    if authority.starts_with("["):
        var close = authority.find("]")
        if close < 0:
            raise IoError(f"http: bad host in URL: {url}")
        host = authority.byte_slice(1, close)
        var after = authority.byte_slice(close + 1, authority.byte_len())
        if after.starts_with(":"):
            port = __http_port(after.byte_slice(1, after.byte_len()), url)
    else:
        var colon = authority.find(":")
        if colon >= 0:
            host = authority.byte_slice(0, colon)
            port = __http_port(authority.byte_slice(colon + 1, authority.byte_len()), url)
    if host == "":
        raise IoError(f"http: bad host in URL: {url}")
    return __HttpUrl(tls, host, port, authority, target)

def __http_port(text: str, url: str) -> int throws IoError:
    """A URL's port.

    text: the digits after the colon.
    url: the URL (for the message).
    returns: the port.
    throws IoError: not a port.
    """
    if text == "":
        raise IoError(f"http: bad port in URL: {url}")
    for i in range(text.byte_len()):
        var b = int(text.byte(i))
        if b < 48 or b > 57:
            raise IoError(f"http: bad port in URL: {url}")
    var p = text.parse_int()
    match p:
        case Some(v):
            if v > 0 and v < 65536:
                return v
        case None:
            pass
    raise IoError(f"http: bad port in URL: {url}")

def __http_same_place(first: __HttpUrl, u: __HttpUrl) -> bool:
    """Whether a redirect stays where the program sent its request: the
    scheme, the host and the port are the same. A host that goes from http
    to https, each on its default port, is one place; from https to http,
    where all is sent in clear, never.

    first: the program's URL.
    u: the redirect's.
    returns: whether the headers of the first are for the second too.
    """
    if u.host.lower() != first.host.lower():
        return false
    if u.tls == first.tls:
        return u.port == first.port
    return u.tls and u.port == 443 and first.port == 80

def __http_join(url: str, location: str) -> str:
    """A redirect's Location resolved against the URL that sent it.

    url: the URL answered; its fragment has no part in it.
    location: the Location header (absolute, its scheme in any case,
        scheme-relative, host-relative or path-relative).
    returns: the absolute URL, its scheme in lower case.
    """
    for scheme in ["http://", "https://"]:
        if location.lower().starts_with(scheme):
            return scheme + location.byte_slice(scheme.byte_len(), location.byte_len())
    var hash = url.find("#")
    var base = url if hash < 0 else url.byte_slice(0, hash)
    var scheme_end = base.find("://")
    if location.starts_with("//"):
        return base.byte_slice(0, scheme_end + 1) + location
    var host_start = scheme_end + 3
    var path_start = base.find_from("/", host_start)
    var q = base.find_from("?", host_start)
    if q >= 0 and (path_start < 0 or q < path_start):
        path_start = q
    var origin = base if path_start < 0 else base.byte_slice(0, path_start)
    if location.starts_with("/"):
        return origin + location
    var path = "/" if path_start < 0 else base.byte_slice(path_start, base.byte_len())
    var qi = path.find("?")
    if qi >= 0:
        path = path.byte_slice(0, qi)
    if location.starts_with("?"):
        return origin + path + location
    if path == "":
        path = "/"
    var last = 0
    for i in range(path.byte_len()):
        if path.byte(i) == uint8(47):
            last = i
    return origin + path.byte_slice(0, last + 1) + location

def __http_spaces(url: str) -> str:
    """A redirect's URL with each space after its host written `%20`, as
    servers send such a Location and browsers follow it. A space in the
    host stays, for `__http_url` to refuse.

    url: an absolute URL.
    returns: the URL to follow.
    """
    var i = url.find("://") + 3
    while i < url.byte_len():
        var b = url.byte(i)
        if b == uint8(47) or b == uint8(63) or b == uint8(35):
            break
        i += 1
    return url.byte_slice(0, i) + url.byte_slice(i, url.byte_len()).replace(" ", "%20")

def __http_token(s: str) -> bool:
    """Is `s` an HTTP token (a method's or a header name's characters)?

    s: the text.
    returns: true when it is one, non-empty.
    """
    if s == "":
        return false
    for i in range(s.byte_len()):
        var b = int(s.byte(i))
        # digits, letters and !#$%&'*+-.^_`|~
        var ok = (
            (b >= 48 and b <= 57)
            or (b >= 65 and b <= 90)
            or (b >= 97 and b <= 122)
            or b in [33, 35, 36, 37, 38, 39, 42, 43, 45, 46, 94, 95, 96, 124, 126]
        )
        if not ok:
            return false
    return true

def __http_head(
    method: str,
    u: __HttpUrl,
    headers: dict[str, str],
    length: int,
    sends: bool,
) -> str throws IoError:
    """A request's head: the request line and the header fields. It says
    where the body ends once, with one Content-Length, so that every
    server on the way reads the same request.

    method: the method.
    u: the URL's parts.
    headers: the caller's fields (they replace the defaults of the same
        name).
    length: the body's length.
    sends: a Content-Length is sent, whether the caller gives one or not.
    returns: the text, through the blank line.
    throws IoError: a header name that is not a token, or given twice, a
        value with a control character other than a tab (RFC 9110,
        section 5.5), a Content-Length that is not the body's, a
        Transfer-Encoding.
    """
    var mine: set[str] = set()
    for name in headers.keys():
        if not __http_token(name):
            raise IoError(f"http: bad header name: {__http_shown(name)}")
        var v = headers[name]
        if v.contains("\r") or v.contains("\n"):
            raise IoError(f"http: a line break in the header {name}")
        for i in range(v.byte_len()):
            var b = int(v.byte(i))
            if b != 9 and __http_control(b):
                raise IoError(f"http: a control character in the header {name}")
        var lower = name.lower()
        if lower in mine:
            raise IoError(f"http: the header {name} is given twice")
        if lower == "transfer-encoding":
            raise IoError(
                f"http: the header {name} is refused: the body is sent whole, with its length",
            )
        if lower == "content-length" and v != f"{length}":
            raise IoError(f"http: the header {name} is not the body's length, {length}")
        mine.add(lower)
    var out = f"{method} {u.target} HTTP/1.1\r\n"
    if "host" not in mine:
        out += f"Host: {u.authority}\r\n"
    if "user-agent" not in mine:
        out += "User-Agent: pat\r\n"
    if "accept" not in mine:
        out += "Accept: */*\r\n"
    if sends and "content-length" not in mine:
        out += f"Content-Length: {length}\r\n"
    for name in headers.keys():
        var v = headers[name]
        out += f"{name}: {v}\r\n"
    if "connection" not in mine:
        out += "Connection: close\r\n"
    return out + "\r\n"

class __HttpIn:
    """A response's bytes, read from its connection into a buffer.

    conn: the connection.
    buf: the buffer (`cap` bytes).
    start: the first byte not consumed.
    end: the end of the bytes read.
    cap: the buffer's size.
    eof: the connection's end was read.
    """
    conn: TlsConn
    buf: ptr[uint8]
    start: int
    end: int
    cap: int
    eof: bool

    def fill(var self) -> bool throws IoError:
        """Read more from the connection.

        returns: false at the end of the connection.
        throws IoError: the read failed, or timed out.
        """
        if self.eof:
            return false
        unsafe:
            if self.start > 0 and self.start == self.end:
                self.start = 0
                self.end = 0
            if self.end + 16384 > self.cap:
                if self.start > 0:
                    for i in range(self.end - self.start):
                        self.buf[i] = self.buf[self.start + i]
                    self.end -= self.start
                    self.start = 0
                if self.end + 16384 > self.cap:
                    self.cap = self.cap * 2 if self.cap * 2 >= self.end + 16384 else self.end + 16384
                    self.buf = self.buf.resize(self.cap)
            var r = __tls_read(
                self.conn,
                self.buf.offset(self.end),
                self.cap - self.end,
                __tls_deadline(__tls_timeout(self.conn)),
            )
            if r == 0:
                self.eof = true
                return false
            self.end += r
        return true

    def line(var self) -> str throws IoError:
        """The next line, without its line break (CRLF or LF).

        returns: the line.
        throws IoError: the connection ended first, or a line is
            longer than 64 KiB.
        """
        # the bytes already looked at, past `start` (a fill may move them)
        var seen = 0
        while true:
            unsafe:
                for i in range(self.start + seen, self.end):
                    if int(self.buf[i]) == 10:
                        var stop = i
                        if stop > self.start and int(self.buf[stop - 1]) == 13:
                            stop -= 1
                        var s = __str_make_lossy(self.buf.offset(self.start), stop - self.start)
                        self.start = i + 1
                        return s
            seen = self.end - self.start
            if self.end - self.start > 65536:
                raise IoError("http: a header line longer than 64 KiB")
            if not self.fill():
                raise IoError("http: the connection closed in the response's head")
        return ""

    def give(var self, k: int, out: var list[uint8], f: ptr[uint8]) throws IoError:
        """Hand on the next `k` bytes of the buffer: to a file, else to a
        list.

        k: how many (at most those buffered).
        out: the list.
        f: the file (null: the list).
        throws IoError: the file's write failed.
        """
        unsafe:
            if not f.is_null():
                var e = __c_pat_stream_write(f, self.buf.offset(self.start), k)
                if e != 0:
                    raise __tls_os_error("http: write", e)
            else:
                for i in range(k):
                    out.append(self.buf[self.start + i])
        self.start += k

    def take(var self, n: int, out: var list[uint8], f: ptr[uint8]) throws IoError:
        """Hand on the next `n` bytes (`give`).

        n: how many.
        out: the list.
        f: the file (null: the list).
        throws IoError: the connection ended first, or a write failed.
        """
        var left = n
        while left > 0:
            if self.start == self.end and not self.fill():
                raise IoError("http: the connection closed in the response's body")
            var k = self.end - self.start
            if k > left:
                k = left
            self.give(k, out, f)
            left -= k

    def rest(var self, out: var list[uint8], f: ptr[uint8]) throws IoError:
        """Hand on every byte up to the connection's end (`give`).

        out: the list.
        f: the file (null: the list).
        throws IoError: a read or a write failed.
        """
        while true:
            self.give(self.end - self.start, out, f)
            if not self.fill():
                return

    def drop(own self):
        """Free the buffer (the connection closes as it drops)."""
        unsafe:
            self.buf.free()

def __http_hex(text: str) -> int throws IoError:
    """A chunk's size: hexadecimal digits, before any extension.

    text: the chunk's size line.
    returns: the size.
    throws IoError: not one.
    """
    var t = text
    var semi = t.find(";")
    if semi >= 0:
        t = t.byte_slice(0, semi)
    t = t.trim()
    if t == "" or t.byte_len() > 15:
        raise IoError(f"http: bad chunk size: {text}")
    var v = 0
    for i in range(t.byte_len()):
        var b = int(t.byte(i))
        var d = -1
        if b >= 48 and b <= 57:
            d = b - 48
        elif b >= 97 and b <= 102:
            d = b - 87
        elif b >= 65 and b <= 70:
            d = b - 55
        if d < 0:
            raise IoError(f"http: bad chunk size: {text}")
        v = v * 16 + d
    return v

def __http_exchange(
    method: str,
    url: str,
    headers: dict[str, str],
    body: list[uint8],
    timeout: float,
    ca_file: str,
    to_file: str,
) -> HttpResponse throws IoError:
    """One request and its response, on a connection of its own.

    method: the method.
    url: the URL.
    headers: the caller's header fields.
    body: the body ([] and a method that sends none: no Content-Length).
    timeout: the longest wait at any one point (negative: no limit).
    ca_file: a PEM file of CAs trusted besides the system's ("": none).
    to_file: the file the body is written to as it arrives ("": none);
        a redirect's body (a 3xx with a Location) stays in the response.
    returns: the response (any status).
    throws IoError: the URL, the connection, the response, or the
        file.
    """
    var u = __http_url(url)
    var sends = len(body) > 0 or method == "POST" or method == "PUT" or method == "PATCH"
    var head = __http_head(method, u, headers, len(body), sends)
    var conn = __tls_open(u.host, u.port, u.tls, ca_file, __tls_deadline(timeout))
    conn.set_timeout(timeout)
    __tls_send_str(conn, head, __tls_deadline(timeout))
    if len(body) > 0:
        __tls_send_list(conn, body, __tls_deadline(timeout))
    var inp = __HttpIn(move conn, null(), 0, 0, 0, false)
    unsafe:
        inp.buf = alloc(16384)
    inp.cap = 16384
    # the status line; an interim response (1xx but 101) is passed over
    var status = 0
    var reason = ""
    var fields: dict[str, str] = {}
    while true:
        var line = inp.line()
        if not line.starts_with("HTTP/"):
            raise IoError("http: not an HTTP response")
        var parts = line.split(" ")
        if len(parts) < 2:
            raise IoError("http: not an HTTP response")
        match parts[1].parse_int():
            case Some(v):
                status = v
            case None:
                raise IoError("http: not an HTTP response")
        reason = " ".join(parts[2:]) if len(parts) > 2 else ""
        fields = {}
        while true:
            var f = inp.line()
            if f == "":
                break
            var colon = f.find(":")
            if colon <= 0:
                raise IoError(f"http: bad header line: {f}")
            var name = f.byte_slice(0, colon).lower()
            var value = f.byte_slice(colon + 1, f.byte_len()).trim()
            match fields.get(name):
                case Some(old):
                    fields[name] = old + ", " + value
                case None:
                    fields[name] = value
        if status < 100 or status > 199 or status == 101:
            break
    var out: list[uint8] = []
    var f: ptr[uint8] = null()
    if to_file != "" and not (__http_moved(status) and fields.contains("location")):
        if __name_holds_nul(to_file):
            raise __nul_error("http:", to_file)
        unsafe:
            var opened = __c_pat_fs_fopen(to_file, to_file.byte_len(), "wb")
            if opened < 0:
                raise __tls_os_error(f"http: {to_file}", -opened)
            f = ptr_at(opened)
    try:
        __http_body(inp, method, status, fields, out, f)
    except IoError as e:
        if not f.is_null():
            unsafe:
                __c_pat_stream_close(f)
        raise e
    if not f.is_null():
        unsafe:
            var e = __c_pat_stream_close(f)
            if e != 0:
                raise __tls_os_error(f"http: {to_file}", e if e > 0 else -e)
    return HttpResponse(status, reason, move fields, move out, url)

def __http_moved(status: int) -> bool:
    """Is the status a redirect that `http_request` follows?

    status: the status code.
    returns: true for 301, 302, 303, 307 and 308.
    """
    return status == 301 or status == 302 or status == 303 or status == 307 or status == 308

def __http_body(
    inp: var __HttpIn,
    method: str,
    status: int,
    fields: dict[str, str],
    out: var list[uint8],
    f: ptr[uint8],
) throws IoError:
    """Read a response's body, as its head frames it.

    inp: the response, past its head.
    method: the request's method.
    status: the status code.
    fields: the header fields.
    out: the list the body goes to (when `f` is null).
    f: the file the body goes to (null: `out`).
    throws IoError: the body is ill-framed, or a read or write failed.
    """
    var bodyless = (
        method == "HEAD"
        or status == 204
        or status == 304
        or (status >= 100 and status <= 199)
    )
    if not bodyless:
        var te = fields.get("transfer-encoding").unwrap_or("").lower()
        if te.contains("chunked"):
            while true:
                var size = __http_hex(inp.line())
                if size == 0:
                    # the trailer fields, then the blank line
                    while inp.line() != "":
                        pass
                    break
                inp.take(size, out, f)
                if inp.line() != "":
                    raise IoError("http: bad chunk end")
        else:
            match fields.get("content-length"):
                case Some(cl):
                    var first = cl.split(",")[0].trim()
                    match first.parse_int():
                        case Some(n):
                            if n < 0:
                                raise IoError(f"http: bad Content-Length: {cl}")
                            inp.take(n, out, f)
                        case None:
                            raise IoError(f"http: bad Content-Length: {cl}")
                case None:
                    inp.rest(out, f)

async def http_request(
    method: str,
    url: str,
    headers: dict[str, str] = {},
    body: str = "",
    body_bytes: list[uint8] = [],
    timeout: float = 30.0,
    max_redirects: int = 5,
    ca_file: str = "",
    to_file: str = "",
) -> HttpResponse throws IoError:
    """An HTTP/1.1 request to an http:// or https:// URL, and its
    response, of any status. Redirects (301, 302, 303, 307, 308) are
    followed, at most `max_redirects` of them: a 303, or a 301 or 302
    answering a POST, is followed by a GET without a body; a 307 or 308
    repeats the request. Authorization, Cookie, Proxy-Authorization and
    Host are sent no more once a redirect leaves the scheme, the host or
    the port of `url`; http to https on the default ports is no leaving.

    method: GET, POST, PUT, DELETE, HEAD, PATCH, ... (a token).
    url: the URL (`http://host[:port]/path?query`, or https).
    headers: header fields to send (Authorization, Content-Type, ...);
        each replaces the default of its name (Host, User-Agent: pat,
        Accept: */*, Content-Length, Connection: close). A name is given
        once, in any case; a Content-Length is the body's length ("0"
        without a body); Transfer-Encoding is refused.
    body: the body, as text (sent first).
    body_bytes: the body, as bytes (sent after `body`'s).
    timeout: the longest wait, in seconds, at any one point: the
        connection, the handshake, each read and each write (a negative
        value: no limit). A server that sends slowly but steadily is not
        cut off.
    max_redirects: the most redirects followed (0: none: the redirect is
        the response).
    ca_file: a PEM file of CAs to trust besides the system's, for
        https ("": none).
    to_file: a file the response's body is written to as it arrives,
        whatever its status (created, or emptied first), leaving `body`
        empty: a download of any size in little memory ("": the body is
        read into `body`).
    returns: the response.
    throws IoError: a bad URL (one with a space or a control character,
        a redirect's too) or header, a connection, TLS or HTTP failure, a
        timeout, or more than `max_redirects` redirects.
    """
    if not __http_token(method):
        raise IoError(f"http: bad method: {__http_shown(method)}")
    var all: list[uint8] = encode_utf8(body)
    for b in body_bytes:
        all.append(b)
    var m = method
    var target = url
    var hdrs = headers.clone()
    var first = __http_url(url)
    var hops = 0
    while true:
        var r = __http_exchange(m, target, hdrs, all, timeout, ca_file, to_file)
        var moved = __http_moved(r.status)
        match r.header("location"):
            case Some(loc):
                if not moved or hops >= max_redirects:
                    if moved and max_redirects > 0:
                        raise IoError(f"http: more than {max_redirects} redirects")
                    if moved and to_file != "":
                        # a redirect returned as the response: its body
                        # was kept, and goes to the file now
                        write_bytes(to_file, r.body)?
                        r.body = []
                    return r
                hops += 1
                target = __http_spaces(__http_join(target, loc))
                if r.status == 303 or (m == "POST" and (r.status == 301 or r.status == 302)):
                    if m != "HEAD":
                        m = "GET"
                    all = []
                    var kept: dict[str, str] = {}
                    for k in hdrs.keys():
                        var lk = k.lower()
                        if lk != "content-type" and lk != "content-length":
                            kept[k] = hdrs[k]
                    hdrs = kept
                if not __http_same_place(first, __http_url(target)):
                    var stay = ["authorization", "cookie", "proxy-authorization", "host"]
                    var kept2: dict[str, str] = {}
                    for k in hdrs.keys():
                        if k.lower() not in stay:
                            kept2[k] = hdrs[k]
                    hdrs = kept2
            case None:
                return r
    raise IoError("http: unreachable")

async def http_get(url: str) -> str throws IoError:
    """A GET of an http:// or https:// URL: the body of a 2xx response,
    as text (redirects followed, at most 5; each wait at most 30 s).

    url: the URL.
    returns: the body.
    throws IoError: a bad URL, a socket or TLS error, not HTTP, or a
        status outside 2xx (`HTTP 404`).
    """
    if not url.starts_with("http://") and not url.starts_with("https://"):
        raise IoError("http_get: the URL must start with http:// or https://")
    var r = await http_request("GET", url)
    if not r.ok():
        raise IoError(f"HTTP {r.status}")
    return r.text()
