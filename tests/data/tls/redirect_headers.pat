"""The caller's headers std.http sends after a redirect, to the same place
and to others."""

from std.http import http_request
from std.net import Listener, TlsListener, listen, tls_listen

class Servers:
    """The servers a request may be sent to, by a letter: `a` and `b` in
    plain HTTP, `s` and `t` with TLS.

    plain: a and b.
    tls: s and t.
    """
    plain: list[Listener]
    tls: list[TlsListener]

    def url(self, text: str) -> str:
        """A URL with the servers' ports.

        text: the URL, with a letter in capitals for a port.
        returns: it.
        """
        var out = text.replace(":A", f":{self.plain[0].port()}").replace(
            ":B",
            f":{self.plain[1].port()}",
        )
        return out.replace(":S", f":{self.tls[0].port()}").replace(":T", f":{self.tls[1].port()}")

    def shown(self, text: str) -> str:
        """A text without the servers' ports.

        text: it.
        returns: it, with their letters.
        """
        var out = text.replace(f"{self.plain[0].port()}", "A").replace(
            f"{self.plain[1].port()}",
            "B",
        )
        return out.replace(f"{self.tls[0].port()}", "S").replace(f"{self.tls[1].port()}", "T")

async def serve(all: Servers, steps: list[tuple[str, str]]) -> none throws IoError:
    """Print a request for each step.

    all: the servers.
    steps: the server that is asked, and where it sends the request (""
        for an answer).
    throws IoError: an exchange failed.
    """
    for which, location in steps:
        var answer = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"
        if location != "":
            answer = f"HTTP/1.1 302 Found\r\nLocation: {all.url(location)}\r\nContent-Length: 0\r\n\r\n"
        var got = ""
        if which == "a" or which == "b":
            var c = await all.plain[0 if which == "a" else 1].accept()
            got = await c.read(4096)
            await c.write(answer)
            c.close()
        else:
            var c = await all.tls[0 if which == "s" else 1].accept()
            got = await c.read(4096)
            await c.write(answer)
            c.close()
        var lines = got.split("\r\n")
        var kept: list[str] = []
        for l in lines[1:]:
            if (
                l != ""
                and not l.starts_with("User-Agent")
                and not l.starts_with("Accept")
                and not l.starts_with("Connection")
            ):
                kept.append(l)
        print("  ", which, all.shown(" | ".join(kept)))

async def ask(
    all: Servers,
    url: str,
    headers: dict[str, str],
    max_redirects: int = 5,
) -> none throws IoError:
    """Send a request.

    all: the servers.
    url: where to.
    headers: the header fields.
    max_redirects: the redirects followed.
    throws IoError: the request failed.
    """
    var r = await http_request(
        "GET",
        all.url(url),
        headers = headers,
        timeout = 10.0,
        max_redirects = max_redirects,
        ca_file = "ca.pem",
    )
    print(r.status, all.shown(r.header("location").unwrap_or("")))

async def run(all: Servers) -> none throws IoError:
    """Every case.

    all: the servers.
    throws IoError: a request failed.
    """
    var secrets = {
        "Authorization": "a",
        "Cookie": "c",
        "Proxy-Authorization": "p",
        "Host": "mine",
        "X-Api-Key": "k",
    }
    var spelled = {
        "AUTHORIZATION": "a",
        "cookie": "c",
        "proxy-Authorization": "p",
        "hOST": "mine",
        "x-api-key": "k",
    }
    for title, url, steps in [
        (
            "the same place",
            "http://localhost:A/",
            [("a", "/two"), ("a", "http://LOCALHOST:A/three"), ("a", "")],
        ),
        (
            "the same place, TLS",
            "https://localhost:S/",
            [("s", "HTTPS://LocalHost:S/two"), ("s", "")],
        ),
        ("another host", "http://localhost:A/", [("a", "http://127.0.0.1:A/two"), ("a", "")]),
        ("another port", "http://localhost:A/", [("a", "http://localhost:B/two"), ("b", "")]),
        (
            "another port, TLS",
            "https://localhost:S/",
            [("s", "https://localhost:T/two"), ("t", "")],
        ),
        ("https to http", "https://localhost:S/", [("s", "http://localhost:A/two"), ("a", "")]),
        ("http to https", "http://localhost:A/", [("a", "https://localhost:S/two"), ("s", "")]),
        (
            "there and back",
            "http://localhost:A/",
            [("a", "//127.0.0.1:A/two"), ("a", "http://localhost:A/three"), ("a", "")],
        ),
        (
            "there and back, TLS",
            "https://localhost:S/",
            [
                ("s", "http://localhost:A/two"),
                ("a", "https://localhost:S/three"),
                ("s", "/four"),
                ("s", ""),
            ],
        ),
    ]:
        print(title)
        await gather([serve(all, steps), ask(all, url, secrets)])
        if title == "another host":
            await gather([serve(all, steps), ask(all, url, spelled)])
            await gather([serve(all, steps[:1]), ask(all, url, secrets, 0)])

async def in_clear(first: own TlsListener) -> none throws IoError:
    """The first server sends the request to its own port, where a server
    in plain HTTP takes its place.

    first: the server.
    throws IoError: an exchange failed.
    """
    var port = first.port()
    var c = await first.accept()
    await c.read(4096)
    first.close()
    var l = listen("127.0.0.1", port)?
    await c.write(
        f"HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/\r\nContent-Length: 0\r\n\r\n",
    )
    c.close()
    var plain = await l.accept()
    print("  ", (await plain.read(4096)).replace(f"{port}", "S").replace("\r\n", " | "))
    await plain.write("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
    plain.close()

def places() throws IoError:
    """Which URLs are the same place, their ports written or not.

    throws IoError: a URL that is not one.
    """
    for a, b in [
        ("http://h/", "http://H:80/x"),
        ("https://h:443/", "https://h"),
        ("http://h/", "https://h/"),
        ("http://h:80/", "https://h:443/"),
        ("http://[::1]/", "https://[::1]:443"),
        ("https://h/", "http://h/"),
        ("https://h:443/", "http://h:443/"),
        ("https://h:80/", "http://h:80/"),
        ("http://h:443/", "https://h:443/"),
        ("http://h:80/", "https://h:80/"),
        ("http://h:8080/", "https://h/"),
        ("http://h/", "https://h:8443/"),
        ("http://h/", "http://h:8080/"),
        ("http://h/", "http://h.example/"),
        ("http://h/", "http://www.h/"),
    ]:
        print(a, b, __http_same_place(__http_url(a), __http_url(b)))

def main() throws IoError:
    """Run.

    throws IoError: no socket.
    """
    var all = Servers(
        [listen("127.0.0.1", 0)?, listen("127.0.0.1", 0)?],
        [
            tls_listen("127.0.0.1", 0, "server.pem", "server.key")?,
            tls_listen("127.0.0.1", 0, "server.pem", "server.key")?,
        ],
    )
    block_on(run(all))
    print("https to http, the same port")
    var l = tls_listen("127.0.0.1", 0, "server.pem", "server.key")?
    var url = f"https://localhost:{l.port()}/"
    block_on(
        gather(
            [
                in_clear(move l),
                ask(all, url, {"Authorization": "a", "Cookie": "c", "Host": "mine"}),
            ],
        ),
    )
    print("places")
    places()
