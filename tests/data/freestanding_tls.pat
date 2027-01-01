"""std.net's TLS and std.http's https:// as a client, against the servers of
tests/data/tls/edios_server.py: the first argument says what to do, the others
name the servers' ports."""

from std.http import http_get, http_request
from std.net import connect, tls_connect, tls_upgrade
from std.time import perf_counter

# names that the TLS client's own files had for themselves
class Client:
    """A server's place.

    port: its port.
    """
    port: int

def take(n: int) -> int:
    """One more.

    n: a number.
    returns: the next.
    """
    return n + 1

def write(n: int) -> int:
    """One less.

    n: a number.
    returns: the one before.
    """
    return n - 1

def pattern(n: int) -> str:
    """A text that a place missed shows in.

    n: its length.
    returns: the text.
    """
    return ("0123456789abcdefghijklmnopqrstuvwxyz\n" * (n / 37 + 1)).byte_slice(0, n)

async def says(
    ports: dict[str, int],
    what: str,
    url: str,
    ca: str = "",
    wait: float = 20.0,
) -> str throws IoError:
    """Ask for a URL.

    ports: the servers'.
    what: the server.
    url: the URL after its port, or all of it.
    ca: a file of authorities.
    wait: the time it may take.
    returns: what came, or the error.
    throws IoError: never.
    """
    port = ports[what]
    try:
        r = await http_request(
            "GET",
            f"https://localhost:{port}{url}",
            ca_file = ca,
            timeout = wait,
        )
        return f"{r.status} {r.text()}"
    except IoError as e:
        return e.message().replace(str(port), what)

async def echoes(port: int, n: int, by: int, ca: str) -> str throws IoError:
    """Send bytes and have them back, both at once.

    port: the server's.
    n: how many.
    by: how many are read at a time.
    ca: a file of authorities.
    returns: what came of it.
    throws IoError: the connection failed.
    """
    c = await tls_connect("localhost", port, ca_file = ca)
    text = pattern(n)
    var got: list[str] = []
    var there = 0
    var sent = 0
    while there < n:
        if sent < n:
            await c.write(text.byte_slice(sent, min(n, sent + 50_000)))
            sent = min(n, sent + 50_000)
        while there < sent:
            s = await c.read(by)
            there += s.byte_len()
            got.append(s)
    return f"{"".join(got) == text}"

def side_by_side(port: int, ca: str) -> str throws IoError:
    """A task's own connection.

    port: the server's.
    ca: a file of authorities.
    returns: what came of it.
    throws IoError: the connection failed.
    """
    return block_on(echoes(port, 20_000, 3000, ca))

async def good(ports: dict[str, int], ca: str) -> none throws IoError:
    """What works, as it does with mbedTLS.

    ports: the servers'.
    ca: a file of authorities.
    throws IoError: something did not.
    """
    for path in ["/hello", "/chunked", "/eof", "/away", "/missing"]:
        print(await says(ports, "tls", path, ca))
    var r = await http_request("GET", f"http://127.0.0.1:{ports["plain"]}/hello", ca_file = ca)
    print(r.status, r.text(), r.url == f"https://localhost:{ports["tls"]}/hello")
    r = await http_request("GET", f"https://localhost:{ports["tls"]}/long/1000000", ca_file = ca)
    print(len(r.body), all([int(r.body[i]) == i % 251 for i in range(len(r.body))]))
    r = await http_request(
        "GET",
        f"https://localhost:{ports["tls"]}/long/300000",
        to_file = "out",
        ca_file = ca,
    )
    print(len(read_bytes("out")?), len(r.body))
    body = [uint8(i % 251) for i in range(200_000)]
    r = await http_request(
        "POST",
        f"https://localhost:{ports["tls"]}/post",
        body_bytes = body,
        ca_file = ca,
    )
    print(r.text())
    for by in [1, 7, 4096, 100_000]:
        print(await echoes(ports["echo"], 2000 if by < 10 else 300_000, by, ca))
    print(await gather([echoes(ports["echo"], 60_000, 5000, ca) for _ in range(6)]))
    var t = [spawn side_by_side(ports["echo"], ca) for _ in range(6)]
    print([x.join() for x in t])

    var c = await tls_connect("localhost", ports["echo"], ca_file = ca)
    print(c.peer_addr() == Ok(("127.0.0.1", ports["echo"])), c.local_addr()?[0])
    c.set_timeout(0.2)
    began = perf_counter()
    try:
        print(await c.read(10))
    except IoError as e:
        print(e.message(), perf_counter() - began >= 0.2)
    c.set_timeout(20.0)
    await c.write("after")
    print(await c.read(10))
    await c.write("")
    c.close()

    var p = await connect("127.0.0.1", ports["start"])
    print((await p.read(100)).trim())
    await p.write("STARTTLS\r\n")
    print((await p.read(100)).trim())
    u = await tls_upgrade(p, "localhost", ca_file = ca)
    await u.write("over tls")
    print(await u.read(100), (await u.read(100)) == "")

async def bad(ports: dict[str, int], ca: str) -> none throws IoError:
    """What is refused, and what fails.

    ports: the servers'.
    ca: a file of authorities.
    throws IoError: something did not.
    """
    for what in ["other", "old", "curve", "words", "reset", "gone"]:
        print(await says(ports, what, "/hello", ca))
    print(await says(ports, "silent", "/hello", ca, wait = 3.0))
    print(await says(ports, "tls", "/mute", ca, wait = 3.0))
    print(await says(ports, "tls", "/cut", ca))
    port = ports["tls"]
    try:
        print(await http_request("GET", f"https://127.0.0.1:{port}/hello", ca_file = ca))
    except IoError as e:
        print(e.message().replace(str(port), "tls"))
    var p = await connect("127.0.0.1", ports["start"])
    await p.read(100)
    await p.write("STARTTLS\r\n")
    await p.read(100)
    try:
        await tls_upgrade(p, "wrong.example", ca_file = ca)
    except IoError as e:
        print(e.message())
    # a server that reads nothing
    var d = await tls_connect("localhost", ports["deaf"], ca_file = ca)
    d.set_timeout(0.3)
    try:
        for _ in range(100):
            await d.write(pattern(100_000))
        print("all gone")
    except IoError as e:
        print(e.message())

async def ask(ports: dict[str, int], ca: str) -> none throws IoError:
    """One request.

    ports: the servers'.
    ca: a file of authorities.
    throws IoError: never.
    """
    print(await says(ports, "tls", "/hello", ca))

async def twice(ports: dict[str, int], ca: str) -> none throws IoError:
    """Requests at once, then one more.

    ports: the servers'.
    ca: a file of authorities.
    throws IoError: never.
    """
    print(await gather([says(ports, "tls", "/hello", ca) for _ in range(4)]))
    var t = [spawn alone(ports["tls"], ca) for _ in range(4)]
    print([x.join() for x in t])
    print(await says(ports, "tls", "/hello", ca))

def alone(port: int, ca: str) -> str throws IoError:
    """A task's request.

    port: the server's.
    ca: a file of authorities.
    returns: what came.
    throws IoError: never.
    """
    return block_on(says({"tls": port}, "tls", "/hello", ca))

async def download(ports: dict[str, int], ca: str) -> none throws IoError:
    """Bytes read in pieces of 4096, and the time they took.

    ports: the servers'.
    ca: a file of authorities.
    throws IoError: something failed.
    """
    n = 5_000_000
    c = await tls_connect("localhost", ports["tls"], ca_file = ca)
    await c.write(f"GET /long/{n} HTTP/1.0\r\n\r\n")
    began = perf_counter()
    var got = 0
    while true:
        b = await c.read_bytes(4096)
        if len(b) == 0:
            break
        got += len(b)
    print(got > n, "in", f"{perf_counter() - began:.3f}", "s")

def main() throws IoError:
    """Do what the arguments say.

    throws IoError: something failed.
    """
    var ports: dict[str, int] = {}
    for a in argv()[2:]:
        ports[a.split("=")[0]] = int(a.split("=")[1])
    assert Client(take(1)).port == 2 and write(2) == 1
    what = argv()[0]
    ca = argv()[1]
    if what == "good":
        block_on(good(ports, ca))
    elif what == "bad":
        block_on(bad(ports, ca))
    elif what == "twice":
        block_on(twice(ports, ca))
    elif what == "download":
        block_on(download(ports, ca))
    else:
        block_on(ask(ports, ca))
