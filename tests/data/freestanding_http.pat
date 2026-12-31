"""std.http within one program: a server written over std.net, and the client
that asks it. The numbers of the errors and the ports, which are the
system's, are left out."""

from std.fs import exists, read_bytes, read_file, remove
from std.future import block_on, gather, sleep
from std.http import http_get, http_request
from std.net import connect, listen
from std.sync import Arc

HOST = "127.0.0.1"
MANY = 100_000

def made(n: int) -> list[uint8]:
    """Bytes that no shift leaves the same.

    n: how many.
    returns: the bytes.
    """
    block = [uint8((i ^ (i >> 7)) % 251) for i in range(997)]
    var all: list[uint8] = []
    var k = 0
    while len(all) < n:
        all.append(uint8(k % 251))
        all.extend(block.clone())
        k += 1
    return all[0:n]

def reason(e: IoError, port: int = 0) -> str:
    """An error without its number, nor the server's port.

    e: the error.
    port: the port.
    returns: its text.
    """
    return e.message().split(" (os error")[0].replace(f":{port}", ":PORT")

async def request(c: Conn) -> (str, str, list[uint8]) throws IoError:
    """Read a request whole.

    c: the connection.
    returns: its method, its path, its body.
    throws IoError: a read failed.
    """
    var all: list[uint8] = []
    var start = -1
    var length = 0
    while start < 0 or len(all) < start + length:
        got = await c.read_bytes(5000)
        if len(got) == 0:
            raise IoError("the client left")
        all.extend(got)
        if start < 0:
            text = decode_utf8_lossy(all[0:min(len(all), 4000)])
            start = text.find("\r\n\r\n")
            if start >= 0:
                start += 4
                for line in text.split("\r\n"):
                    if line.starts_with("Content-Length: "):
                        length = line.byte_slice(16, line.byte_len()).parse_int().unwrap()
    words = decode_utf8_lossy(all[0:start]).split(" ")
    return (words[0], words[1], all[start:start + length])

def head(status: str, fields: list[str]) -> str:
    """A response's head.

    status: its status.
    fields: its header fields.
    returns: the text.
    """
    return f"HTTP/1.1 {status}\r\n" + "".join([f + "\r\n" for f in fields]) + "\r\n"

async def answer(c: Conn, port: int) -> none throws IoError:
    """Answer one request.

    c: the connection.
    port: the server's.
    throws IoError: a read or a write failed.
    """
    method, path, body = await request(c)
    n = len(body)
    if path.starts_with("/echo"):
        await c.write(head("201 Created", ["X-Method: " + method, f"Content-Length: {n}"]))
        await c.write_bytes(body)
    elif path == "/chunked":
        # pieces of many sizes, an extension, a trailer
        await c.write(head("200 OK", ["Transfer-Encoding: chunked"]))
        all = made(MANY)
        var at = 0
        var size = 1
        while at < MANY:
            some = all[at:min(at + size, MANY)]
            await c.write(f"{len(some):x};note=1\r\n")
            await c.write_bytes(some)
            await c.write("\r\n")
            at += len(some)
            size = size * 3 + 1
        await c.write("0\r\nX-Last: 1\r\n\r\n")
    elif path == "/long":
        await c.write(head("200 OK", [f"Content-Length: {MANY}"]))
        await c.write_bytes(made(MANY))
    elif path == "/to-the-end":
        await c.write(head("200 OK", []))
        await c.write_bytes(made(MANY))
    elif path == "/moved":
        await c.write(head("302 Found", ["Location: /hello?again", "Content-Length: 5"]) + "moved")
    elif path == "/see-other":
        await c.write(head("303 See Other", [f"Location: http://{HOST}:{port}/echo"]))
    elif path == "/repeat":
        await c.write(head("307 Temporary Redirect", ["Location: echo?twice"]))
    elif path == "/round":
        await c.write(head("301 Moved Permanently", ["Location: /round"]))
    elif path == "/late":
        await sleep(0.3)
        await c.write(head("200 OK", []) + "late")
    elif path == "/stops":
        await c.write(head("200 OK", ["Content-Length: 100"]) + "not a hundred")
    elif path == "/stops-early":
        await c.write("HTTP/1.1 200 OK\r\nContent-Le")
    elif path == "/junk":
        await c.write("something else\r\n\r\n")
    elif path == "/early":
        await c.write(
            "HTTP/1.1 100 Continue\r\n\r\n" + head("204 No Content", ["Set-Cookie: a", "set-cookie: b"]),
        )
    elif path.starts_with("/hello"):
        await c.write(head("200 OK", ["Content-Length: 7"]) + "héllo!")
    else:
        await c.write(head("404 Not Found", []) + path + " is not here")

async def serve(l: Listener, n: int) -> int throws IoError:
    """Answer the next connections, one after the other.

    l: the listener.
    n: how many.
    returns: how many.
    throws IoError: there is no connection.
    """
    for _ in range(n):
        c = await l.accept()
        try:
            await answer(c, l.port())
        except IoError:
            pass
    return n

async def asks(what: own Future[int], l: Listener, n: int) -> none throws IoError:
    """Run a client beside the server.

    what: the client.
    l: the listener.
    n: how many connections it makes.
    throws IoError: a socket failed.
    """
    await gather([move what, serve(l, n)])

async def bodies(url: str) -> int throws IoError:
    """The methods and the ways a body ends.

    url: the server's.
    returns: how many requests.
    throws IoError: a request failed.
    """
    print("get:", await http_get(url + "/hello"))
    all = made(MANY)
    post = await http_request(
        "POST",
        url + "/echo",
        {"Content-Type": "x/y"},
        body = "é",
        body_bytes = all,
    )
    print("post:", post, post.header("x-method"))
    print(post.body[0:2] == encode_utf8("é"), post.body[2:] == all)
    put = await http_request("PUT", url + "/echo")
    print("put:", put.status, len(put.body), put.header("X-METHOD"))
    for path in ["/chunked", "/long", "/to-the-end"]:
        r = await http_request("GET", url + path)
        print(path, r.status, len(r.body), r.body == all)
    early = await http_request("GET", url + "/early")
    print("early:", early.status, early.reason, early.headers, early.body)
    missing = await http_request("DELETE", url + "/a%20b?c#d")
    print("missing:", missing.ok(), missing.text())
    without = await http_request("HEAD", url + "/long")
    print("head:", without.header("content-length"), len(without.body))
    return 9

async def redirects(url: str) -> int throws IoError:
    """Redirects, followed and not.

    url: the server's.
    returns: how many requests.
    throws IoError: a request failed.
    """
    moved = await http_request("GET", url + "/moved")
    print("moved:", moved.status, moved.text(), moved.url == url + "/hello?again")
    still = await http_request("GET", url + "/moved", max_redirects = 0)
    print("not followed:", still.status, still.text(), still.header("location"))
    other = await http_request("POST", url + "/see-other", body = "gone")
    print("see other:", other.status, other.header("x-method"), len(other.body))
    again = await http_request("POST", url + "/repeat", body = "kept")
    print("again:", again.status, again.header("x-method"), again.text())
    try:
        await http_request("GET", url + "/round", max_redirects = 3)
    except IoError as e:
        print(e.message())
    return 11

async def failure(url: str, port: int, method: str = "GET", timeout: float = 5.0) -> str:
    """What a request that fails says.

    url: the URL.
    port: the server's port.
    method: the method.
    timeout: the longest wait.
    returns: the error.
    """
    try:
        r = await http_request(method, url, timeout = timeout)
        return f"{r.status}"
    except IoError as e:
        return reason(e, port)

async def errors(url: str, port: int) -> int throws IoError:
    """Requests that fail.

    url: the server's.
    port: the server's.
    returns: how many come to it.
    throws IoError: there is no port.
    """
    for path in ["/stops", "/stops-early", "/junk"]:
        print(path, await failure(url + path, port))
    try:
        await http_get(url + "/nothing")
    except IoError as e:
        print(e.message())
    for bad in [
        "ftp://a/",
        "http://",
        "http://a:b/",
        "http://a:65536/",
        "http://a b/",
        "http://x@a/",
    ]:
        print(await failure(bad, 0))
    print(await failure(url, port, "G T"))
    var l = listen(HOST, 0)?
    closed = l.port()
    l.close()
    print(await failure(f"http://{HOST}:{closed}/", closed))
    print(await failure("http://no..name/", 0))
    return 4

async def limits(url: str, port: int) -> int throws IoError:
    """Requests that have not all the time.

    url: the server's.
    port: the server's.
    returns: how many come to it.
    throws IoError: a request failed.
    """
    print("late:", await failure(url + "/late", port, timeout = 0.05))
    print("in time:", await http_get(url + "/late"))
    r = await http_request("GET", url + "/late", timeout = -1.0)
    print("no limit:", r.text())
    # a listener that takes no connection reads nothing
    l = listen(HOST, 0)?
    try:
        await http_request(
            "POST",
            f"http://{HOST}:{l.port()}/",
            body_bytes = [uint8(1)] * 5_000_000,
            timeout = 0.05,
        )
    except IoError as e:
        print("nobody reads:", e.message())
    return 3

async def files(url: str) -> int throws IoError:
    """Bodies written to a file.

    url: the server's.
    returns: how many requests.
    throws IoError: a request failed.
    """
    all = made(MANY)
    for path in ["/chunked", "/long", "/to-the-end"]:
        r = await http_request("GET", url + path, to_file = "out.bin")
        print(path, r.status, len(r.body), read_bytes("out.bin")? == all)
    for most in [5, 0]:
        r = await http_request("GET", url + "/moved", to_file = "out.bin", max_redirects = most)
        print("moved:", r.status, len(r.body), read_file("out.bin")?)
    try:
        await http_request("GET", url + "/stops", to_file = "out.bin")
    except IoError as e:
        print(e.message(), [read_file("out.bin")?])
    remove("out.bin")?
    for name in ["no/such/out.bin", ".", "new\0b"]:
        try:
            await http_request("GET", url + "/hello", to_file = name)
        except IoError as e:
            print(reason(e))
    print(exists("new"))
    return 10

async def one(url: str, i: int) -> bool throws IoError:
    """One request among several.

    url: the server's.
    i: which.
    returns: whether its answer is its own.
    throws IoError: the request failed.
    """
    if i % 10 == 9:
        return (await http_request("GET", url + "/chunked")).body == made(MANY)
    body = f"{i};" * (i * 50)
    r = await http_request("POST", url + "/echo", body = body)
    return r.status == 201 and r.text() == body

async def several(url: str, n: int) -> int throws IoError:
    """Requests side by side.

    url: the server's.
    n: how many.
    returns: how many had their own answer.
    throws IoError: a request failed.
    """
    return len([ok for ok in await gather([one(url, i) for i in range(n)]) if ok])

async def together(l: Listener, url: str) -> none throws IoError:
    """Several clients of a server that answers several.

    l: the listener.
    url: its.
    throws IoError: a socket failed.
    """
    print(
        "side by side:",
        await gather([several(url, 40), serve(l, 10), serve(l, 10), serve(l, 10), serve(l, 10)]),
    )

async def serve_shared(l: Arc[Listener], n: int) -> int throws IoError:
    """The same as `serve`, of a listener that several tasks have.

    l: the listener.
    n: how many connections.
    returns: how many.
    throws IoError: a socket failed.
    """
    for _ in range(n):
        c = await l.accept()
        await answer(c, l.port())
    return n

def server(l: Arc[Listener], n: int) -> int throws IoError:
    """A task that serves.

    l: the listener.
    n: how many connections.
    returns: how many.
    throws IoError: a socket failed.
    """
    return block_on(serve_shared(l, n))

def client(url: str, n: int) -> int throws IoError:
    """A task that asks.

    url: the server's.
    n: how many requests.
    returns: how many had their own answer.
    throws IoError: a request failed.
    """
    return block_on(several(url, n))

def main() throws IoError:
    """Run all of it.

    throws IoError: a socket failed where it should not.
    """
    l = listen(HOST, 0)?
    port = l.port()
    url = f"http://{HOST}:{port}"
    block_on(asks(bodies(url), l, 9))
    block_on(asks(redirects(url), l, 11))
    block_on(asks(errors(url, port), l, 4))
    block_on(asks(limits(url, port), l, 3))
    block_on(asks(files(url), l, 10))
    block_on(together(l, url))
    shared = Arc(move l)
    var servers = [spawn server(shared.clone(), 15) for _ in range(2)]
    var clients = [spawn client(url, 10) for _ in range(3)]
    print("tasks:", [t.join() for t in servers], [t.join() for t in clients])
