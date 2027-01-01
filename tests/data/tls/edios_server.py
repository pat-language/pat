"""The servers that the TLS client of aarch64-edios is tried against
(tests/freestanding_target.rs), by Python's ssl: each on a port of its own,
which the first line printed names, until standard input ends."""
import socket, ssl, struct, sys, threading, time


def context(name="server", least=ssl.TLSVersion.TLSv1_3, most=ssl.TLSVersion.TLSv1_3, curve=None):
    c = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    c.load_cert_chain(name + ".pem", name + ".key")
    c.minimum_version, c.maximum_version = least, most
    if curve:
        c.set_ecdh_curve(curve)
    return c


def head(c):
    """A request's first bytes, up to its empty line, and what follows."""
    got = b""
    while b"\r\n\r\n" not in got:
        more = c.recv(4096)
        if not more:
            return None, b""
        got += more
    return got.split(b"\r\n\r\n", 1)


def pattern(n):
    return bytes(range(251)) * (n // 251) + bytes(range(n % 251))


def end(c):
    """close_notify, then the connection."""
    try:
        c.unwrap().close()
    except (ssl.SSLError, OSError):
        c.close()


def reply(c, body, status=b"200 OK", more=b""):
    c.sendall(b"HTTP/1.1 " + status + b"\r\nContent-Length: %d\r\n" % len(body) + more + b"\r\n" + body)


def web(c):
    asked, rest = head(c)
    if asked is None:
        return c.close()
    method, path = asked.split(b" ")[:2]
    if path == b"/hello":
        reply(c, "héllo".encode())
    elif path == b"/chunked":
        c.sendall(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
        for piece in (b"3\r\nhel\r\n", b"A;ext=1\r\nlo chunked\r\n", b"0\r\n\r\n"):
            c.sendall(piece)
    elif path.startswith(b"/long/"):
        reply(c, pattern(int(path[6:])))
    elif path == b"/eof":
        c.sendall(b"HTTP/1.0 200 OK\r\n\r\nto the end")
    elif path == b"/away":
        reply(c, b"", b"302 Found", b"Location: /hello\r\n")
    elif path == b"/post":
        n = int(next(l for l in asked.split(b"\r\n") if l.lower().startswith(b"content-length:"))[15:])
        while len(rest) < n:
            rest += c.recv(65536)
        reply(c, b"%s %d %s" % (method, n, str(rest == pattern(n)).encode()))
    elif path == b"/cut":
        # all that there is, but not its end: an attacker may have cut it
        c.sendall(b"HTTP/1.0 200 OK\r\n\r\nonly a part")
        return c.close()
    elif path == b"/mute":
        time.sleep(60)
    else:
        reply(c, b"no", b"404 Not Found")
    end(c)


def plain(c):
    asked, _ = head(c)
    if asked:
        where = "https://localhost:%d%s" % (PORTS["tls"], asked.split(b" ")[1].decode())
        reply(c, b"", b"302 Found", b"Location: " + where.encode() + b"\r\n")
    c.close()


def echo(c):
    while more := c.recv(65536):
        c.sendall(more)
    end(c)


def deaf(c):
    time.sleep(60)
    c.close()


def start(c):
    c.sendall(b"220 ready\r\n")
    if c.recv(100) == b"STARTTLS\r\n":
        c.sendall(b"220 go ahead\r\n")
        t = context().wrap_socket(c, server_side=True)
        t.sendall(t.recv(1000).upper())
        end(t)


def hello(c):
    """Read the client's first record whole: a close that leaves bytes unread
    is a reset, not an end."""
    got = b""
    while len(got) < 5 or len(got) < 5 + int.from_bytes(got[3:5], "big"):
        more = c.recv(4096)
        if not more:
            break
        got += more


def other_words(c):
    hello(c)
    c.sendall(b"HTTP/1.1 400 Bad Request\r\n\r\n")
    c.close()


def reset(c):
    hello(c)
    c.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
    c.close()


def gone(c):
    hello(c)
    c.close()


OLD = ssl.TLSVersion.TLSv1_2
SERVERS = {
    "tls": (context(), web),
    "echo": (context(), echo),
    "deaf": (context(), deaf),
    "other": (context("other"), web),
    "old": (context(least=OLD, most=OLD), web),
    "curve": (context(curve="prime256v1"), web),
    "plain": (None, plain),
    "start": (None, start),
    "silent": (None, deaf),
    "words": (None, other_words),
    "reset": (None, reset),
    "gone": (None, gone),
}
PORTS = {}


def one(c, tls, talk):
    try:
        c.settimeout(30)
        talk(tls.wrap_socket(c, server_side=True) if tls else c)
    except (ssl.SSLError, OSError):
        c.close()


def serve(s, tls, talk):
    while True:
        c, _ = s.accept()
        threading.Thread(target=one, args=(c, tls, talk), daemon=True).start()


for name, (tls, talk) in SERVERS.items():
    s = socket.socket()
    if name == "deaf":
        s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)
    s.bind(("127.0.0.1", 0))
    s.listen(64)
    PORTS[name] = s.getsockname()[1]
    threading.Thread(target=serve, args=(s, tls, talk), daemon=True).start()
print(" ".join("%s=%d" % p for p in PORTS.items()), flush=True)
sys.stdin.read()
