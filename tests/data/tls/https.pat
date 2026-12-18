"""std.http and std.net's TLS against local servers."""

from std.process import set_env

async def answer(c: TlsConn) throws IoError:
    """Answer one request by its path.

    c: the connection.
    throws IoError: a socket failed.
    """
    var req = ""
    while req.find("\r\n\r\n") < 0:
        var r = await c.read(4096)
        if r == "":
            return
        req += r
    var at = req.find("\r\n\r\n")
    var lines = req.byte_slice(0, at).split("\r\n")
    var body = req.byte_slice(at + 4, req.byte_len())
    var first = lines[0].split(" ")
    var length = 0
    var ctype = ""
    for l in lines:
        if l.lower().starts_with("content-length:"):
            length = l.byte_slice(15, l.byte_len()).trim().parse_int().unwrap_or(0)
        if l.lower().starts_with("content-type:"):
            ctype = l.byte_slice(13, l.byte_len()).trim()
    while body.byte_len() < length:
        body += await c.read(4096)
    var path = first[1]
    if path == "/cl":
        await c.write("HTTP/1.1 200 OK\r\nContent-Length: 8\r\nX-A: 1\r\nX-A: 2\r\n\r\nhello cl")
    elif path == "/chunked":
        await c.write("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nhel\r\n")
        await c.write("A;ext=1\r\nlo chunked\r\n0\r\nX-Trailer: t\r\n\r\n")
    elif path == "/redirect":
        await c.write("HTTP/1.1 302 Found\r\nLocation: /cl\r\nContent-Length: 0\r\n\r\n")
    elif path == "/loop":
        await c.write("HTTP/1.1 301 Moved\r\nLocation: /loop\r\nContent-Length: 0\r\n\r\n")
    elif path == "/post":
        var reply = f"{first[0]} {ctype} {body}"
        await c.write(f"HTTP/1.1 201 Created\r\nContent-Length: {reply.byte_len()}\r\n\r\n{reply}")
    elif path == "/eof":
        await c.write("HTTP/1.0 200 OK\r\n\r\nto the end")
    else:
        await c.write("HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\n\r\nno")

async def serve(l: TlsListener, count: int) -> int throws IoError:
    """Answer `count` connections.

    l: the listener.
    count: how many.
    returns: the handshakes that failed.
    throws IoError: accept failed.
    """
    var failed = 0
    for i in range(count):
        try:
            var c = await l.accept()
            await answer(c)
            c.close()
        except IoError as e:
            failed += 1
    return failed

async def serve_plain(l: Listener, count: int) -> int throws IoError:
    """Answer `count` plain HTTP/1.0 requests.

    l: the listener.
    count: how many.
    returns: how many it answered.
    throws IoError: a socket failed.
    """
    for i in range(count):
        var c = await l.accept()
        var req = await c.read(1024)
        if req.split(" ")[1] == "/missing":
            await c.write("HTTP/1.0 404 Not Found\r\n\r\nno")
        else:
            await c.write("HTTP/1.0 200 OK\r\n\r\nplain hello")
        c.close()
    return count

async def client(port: int, other: int, plain: int, silent: int) -> int throws IoError:
    """The requests, each result printed.

    port: the server's port (its certificate is of ca.pem).
    other: a server whose certificate is of another CA.
    plain: a plain HTTP server's port.
    silent: a TLS server that never accepts.
    returns: 0.
    throws IoError: a request that should not fail did.
    """
    var base = f"https://localhost:{port}"
    var r = await http_request("GET", base + "/cl", ca_file = "ca.pem")
    print(r, r.text(), r.header("X-A"), r.url == base + "/cl")
    r = await http_request("GET", base + "/chunked", ca_file = "ca.pem")
    print(r.status, r.text(), len(r.body))
    r = await http_request("GET", base + "/redirect", ca_file = "ca.pem")
    print(r.status, r.text(), r.url == base + "/cl")
    r = await http_request(
        "POST",
        base + "/post",
        headers = {"Content-Type": "application/json"},
        body = "{\"a\": [1, 2]}",
        ca_file = "ca.pem",
    )
    print(r.status, r.text())
    r = await http_request("GET", base + "/eof", ca_file = "ca.pem")
    print(r.status, r.text())
    r = await http_request("GET", base + "/missing", ca_file = "ca.pem")
    print(r.status, r.ok(), r.text())
    try:
        r = await http_request("GET", base + "/loop", ca_file = "ca.pem", max_redirects = 2)
    except IoError as e:
        print(str(e))
    try:
        r = await http_request("GET", f"https://127.0.0.1:{port}/cl", ca_file = "ca.pem")
    except IoError as e:
        print(str(e).replace(str(port), "PORT"))
    try:
        var c = await tls_connect("localhost", other, ca_file = "ca.pem")
    except IoError as e:
        print(str(e).replace(str(other), "OTHER"))
    try:
        r = await http_request(
            "GET",
            f"https://localhost:{silent}/",
            ca_file = "ca.pem",
            timeout = 0.3,
        )
    except IoError as e:
        print(str(e).replace(str(silent), "SILENT"))
    print(await http_get(f"http://127.0.0.1:{plain}/a"))
    try:
        print(await http_get(f"http://127.0.0.1:{plain}/missing"))
    except IoError as e:
        print(str(e))
    set_env("SSL_CERT_FILE", "ca.pem")
    print(await http_get(base + "/chunked"))
    var c = await tls_connect("localhost", port)
    await c.write("GET /cl HTTP/1.0\r\n\r\n")
    var got: list[uint8] = []
    while true:
        var b = await c.read_bytes(5)
        if len(b) == 0:
            break
        got.extend(move b)
    print(len(got), got[len(got) - 2], got[len(got) - 1])
    return 0

async def all(
    l: TlsListener,
    l2: TlsListener,
    p: Listener,
    silent: TlsListener,
) -> list[int] throws IoError:
    """Serve and request at once.

    l: the server of ca.pem's certificate.
    l2: the server of another CA's.
    p: the plain HTTP server.
    silent: the server that never accepts.
    returns: the results.
    throws IoError: a socket failed.
    """
    return await gather(
        [
            serve(l, 13),
            serve(l2, 1),
            serve_plain(p, 2),
            client(l.port(), l2.port(), p.port(), silent.port()),
        ],
    )

def main() throws IoError:
    """Run it.

    throws IoError: a socket failed.
    """
    var l = tls_listen("127.0.0.1", 0, "server.pem", "server.key")?
    var l2 = tls_listen("127.0.0.1", 0, "other.pem", "other.key")?
    var p = listen("127.0.0.1", 0)?
    var silent = tls_listen("127.0.0.1", 0, "server.pem", "server.key")?
    print(block_on(all(l, l2, p, silent)))
    print(tls_listen("127.0.0.1", 0, "missing.pem", "server.key").is_err())
