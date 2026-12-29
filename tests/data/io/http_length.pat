"""What std.http sends for the headers that say where a request ends, and
for a header given twice."""

from std.http import http_request
from std.net import Conn, Listener, listen

def length_of(head: str) -> int:
    """The body's length by a request's head.

    head: the head.
    returns: its Content-Length, 0 without one.
    """
    for line in head.split("\r\n"):
        if line.lower().starts_with("content-length: "):
            return line.split(": ")[1].parse_int().unwrap_or(0)
    return 0

async def request(c: Conn) -> str throws IoError:
    """The next request of a connection, whole.

    c: the connection.
    returns: its bytes.
    throws IoError: the read failed.
    """
    var got = ""
    while true:
        var end = got.find("\r\n\r\n")
        if end >= 0 and got.byte_len() >= end + 4 + length_of(got.byte_slice(0, end)):
            return got
        var more = await c.read(4096)
        if more == "":
            return got
        got += more
    return got

async def serve(l: Listener, answers: list[str]) -> none throws IoError:
    """Print a request for each answer.

    l: the listener.
    answers: what is sent back, but its length.
    throws IoError: the exchange failed.
    """
    for a in answers:
        var c = await l.accept()
        var got = await request(c)
        print("  got", got.replace(f"{l.port()}", "PORT").replace("\r\n", "|"))
        await c.write(a + "Content-Length: 0\r\n\r\n")
        c.close()

async def ask(
    port: int,
    headers: dict[str, str],
    method: str = "GET",
    body: str = "",
    body_bytes: list[uint8] = [],
) -> none throws IoError:
    """Send a request.

    port: the server's.
    headers: the header fields.
    method: the method.
    body: the body.
    body_bytes: the bytes after it.
    throws IoError: never: the error is printed.
    """
    try:
        var r = await http_request(
            method,
            f"http://127.0.0.1:{port}/",
            headers = headers,
            body = body,
            body_bytes = body_bytes,
            timeout = 10.0,
        )
        print(r.status)
    except IoError as e:
        print(e.message())

OK = "HTTP/1.1 200 OK\r\n"

async def run(l: Listener) -> none throws IoError:
    """Every case.

    l: the server's listener.
    throws IoError: an exchange failed.
    """
    var port = l.port()
    print("refused")
    await ask(port, {"Host": "a", "host": "b"})
    await ask(port, {"X-Key": "secret", "Accept": "x", "x-kEY": "secret"})
    await ask(port, {"Content-Length": "2", "content-length": "2"}, "POST", "ab")
    var second = "GET /second HTTP/1.1\r\n\r\n"
    for v in [
        "0",
        "23",
        "25",
        "024",
        "+24",
        "24 ",
        "24, 24",
        "24.0",
        "0x18",
        "-1",
        "",
        "\t24",
        "٢٤",
        "18446744073709551640",
    ]:
        await ask(port, {"Content-Length": v}, "POST", second)
    await ask(port, {"content-length": "1"}, "POST", "é")
    await ask(port, {"CONTENT-LENGTH": "2"}, "PUT", "é", [uint8(1)])
    for m in ["GET", "HEAD", "POST", "DELETE"]:
        await ask(port, {"Content-Length": "5"}, m)
    for v in ["chunked", "identity", ""]:
        await ask(port, {"Transfer-Encoding": v}, "POST", "0\r\n\r\n" + second)
    await ask(port, {"transfer-encoding": "chunked"})
    await ask(
        port,
        {"X-Key": "secret", "Content-Length": "2", "TRANSFER-ENCODING": "gzip, chunked"},
        "POST",
        "ab",
    )

    print("sent")
    await gather(
        [serve(l, [OK]), ask(port, {"content-length": "3", "X-A": "1"}, "POST", "é", [uint8(33)])],
    )
    await gather([serve(l, [OK]), ask(port, {}, "POST", "é!")])
    for m in ["GET", "POST"]:
        await gather([serve(l, [OK]), ask(port, {"Content-Length": "0"}, m)])
        await gather([serve(l, [OK]), ask(port, {}, m)])
    await gather([serve(l, [OK]), ask(port, {}, "DELETE", "x")])

    print("redirects")
    for m, status in [
        ("POST", 301),
        ("POST", 302),
        ("POST", 303),
        ("PUT", 303),
        ("PUT", 301),
        ("POST", 307),
        ("PUT", 308),
    ]:
        var moved = f"HTTP/1.1 {status} Moved\r\nLocation: /next\r\n"
        await gather([serve(l, [moved, OK]), ask(port, {"Content-Length": "2"}, m, "ab")])

def main() throws IoError:
    """Run.

    throws IoError: no socket.
    """
    var l = listen("127.0.0.1", 0)?
    block_on(run(l))
