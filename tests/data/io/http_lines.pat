"""What std.http sends for URLs, headers and methods that hold characters
a request's lines cannot have, and for those they can."""

from std.http import http_get, http_request
from std.net import Listener, listen

def shown(text: str, port: int) -> str:
    """A text on one line, without the server's port.

    text: it.
    port: the port.
    returns: the line.
    """
    var out = text.replace(f"{port}", "PORT").replace("\r", "\\r").replace("\n", "\\n")
    return out.replace("\t", "\\t").replace("\0", "\\0")

async def serve(l: Listener, answers: list[str]) -> none throws IoError:
    """Print a request for each answer.

    l: the listener.
    answers: what is sent back, but its length.
    throws IoError: the exchange failed.
    """
    for a in answers:
        var c = await l.accept()
        print("  got", shown(await c.read(4096), l.port()))
        await c.write(a + "Content-Length: 0\r\n\r\n")
        c.close()

async def ask(
    port: int,
    path: str,
    headers: dict[str, str] = {},
    method: str = "GET",
) -> none throws IoError:
    """Send a request.

    port: the server's.
    path: what follows the port in the URL.
    headers: the header fields.
    method: the method.
    throws IoError: never: the error is printed.
    """
    try:
        var r = await http_request(
            method,
            f"http://127.0.0.1:{port}{path}",
            headers = headers,
            timeout = 5.0,
        )
        print(r.status)
    except IoError as e:
        print(shown(e.message(), port))

async def sent(l: Listener, path: str, headers: dict[str, str] = {}) -> none throws IoError:
    """A request that goes out.

    l: the server's listener.
    path: what follows the port in the URL.
    headers: the header fields.
    throws IoError: the exchange failed.
    """
    await gather([serve(l, ["HTTP/1.1 200 OK\r\n"]), ask(l.port(), path, headers)])

async def moved(
    l: Listener,
    location: str,
    answers: int = 0,
    path: str = "/first",
) -> none throws IoError:
    """A request that is redirected.

    l: the server's listener.
    location: where to.
    answers: how many requests follow the first.
    path: what follows the port in the first URL.
    throws IoError: the exchange failed.
    """
    var all = [f"HTTP/1.1 302 Found\r\nLocation: {location}\r\n"]
    for i in range(answers):
        all.append("HTTP/1.1 200 OK\r\n")
    await gather([serve(l, all), ask(l.port(), path)])

async def run(l: Listener) -> none throws IoError:
    """Every case.

    l: the server's listener.
    throws IoError: an exchange failed.
    """
    var port = l.port()
    print("URLs refused")
    for path in [
        "/a HTTP/1.1\r\nX-Added: yes\r\nX: ",
        "/a\nX-Added: yes",
        "/a b",
        "/a?b\0c",
        "/a\tb",
        "/a\x1b\x7f",
        "/a#b c",
        "/é\r",
        " /",
        "\r\nX: y/",
    ]:
        await ask(port, path)
    for url in [
        f"http://a b:{port}/",
        f" http://127.0.0.1:{port}/",
        "http://[::1\n]/",
        f"HTTP://127.0.0.1:{port}/",
    ]:
        try:
            await http_request("GET", url)
        except IoError as e:
            print(shown(e.message(), port))
    try:
        await http_get(f"http://127.0.0.1:{port}/a b")
    except IoError as e:
        print(shown(e.message(), port))

    print("headers and methods refused")
    for v in ["a\r\nX-Added: yes", "a\nb", "a\rb", "a\0b", "a\x1bb", "a\x7f", "\x01"]:
        await ask(port, "/", {"X-V": v})
    for name in ["Host", "Content-Length", "Connection", "User-Agent", "Accept"]:
        await ask(port, "/", {name: "1\0"})
    for name in ["X\r\nY", "X\0Y", "X Y", "X:", "", "É"]:
        await ask(port, "/", {name: "v"})
    for m in ["GET / HTTP/1.1\r\nX: y\r\n\r\nGET", "GE\0T", "G T", "", "GET\n"]:
        await ask(port, "/", method = m)

    print("sent")
    await sent(l, "/a%20b?q=%0D%0A&r=é+1#part")
    await sent(l, "?q=/x")
    await sent(l, "/", {"X-V": "a\tb c", "X-U": "é", "Host": "other"})

    print("redirects")
    await moved(l, "/x\rX-Added: yes")
    await moved(l, "http://a\0b/")
    for location in [
        "/x y\tz",
        "/x?y z\x7f",
        "http://a b/",
        "http://a b",
        "http://a b?c d",
        "//a b/c d",
    ]:
        await moved(l, location)
    await moved(l, f"http://127.0.0.1 :{port}/")
    for location in [
        "/x y",
        "/x  y z/?q=a b&r= c",
        "x y",
        "?q=a b",
        "/x%20y z#a b",
        f"http://127.0.0.1:{port}/c d?e f",
        f"http://127.0.0.1:{port}?e f",
        f"//127.0.0.1:{port}/c d",
        "  /x y  ",
    ]:
        await moved(l, location, 1)
    await moved(l, "/x%20y?é#z", 1)
    for path, location in [
        ("/a/b#c/d", "next"),
        ("/a/b#c?d/e", "next"),
        ("/a/b?q=/c#d/e", "next"),
        ("/a/b#c?d", "?q"),
        ("/a/b#c/d", "/next"),
        ("#c/d", "next"),
        ("?q=/c", "next"),
        ("?q", "?r"),
        ("", "next"),
        ("/a/b", f"HTTP://127.0.0.1:{port}/two"),
        ("/a/b", f"hTTp://127.0.0.1:{port}?é#c/d"),
        ("/a/b", f"Http://A b:{port}/two"),
    ]:
        await moved(l, location, 0 if " " in location else 1, path)

def main() throws IoError:
    """Run.

    throws IoError: no socket.
    """
    var l = listen("127.0.0.1", 0)?
    block_on(run(l))
