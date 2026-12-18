"""The addresses of a connection's two ends, plain and over TLS."""

from std.net import connect, listen, tls_connect, tls_listen

def show(what: str, r: Result[(str, int), IoError], port: int) -> none:
    """Print an address, its port as `port` when it is that one.

    what: the label.
    r: the address.
    port: the listener's port, printed as PORT.
    """
    match r:
        case Ok((host, p)):
            print(what, host, "PORT" if p == port else ("other" if p > 0 else "0"))
        case Err(e):
            print(what, e)

async def plain(l: Listener) -> none throws IoError:
    """Both ends of a TCP connection.

    l: the listener.
    throws IoError: a socket failed.
    """
    var port = l.port()
    var c = await connect("127.0.0.1", port)
    var s = await l.accept()
    show("client peer", c.peer_addr(), port)
    show("client local", c.local_addr(), port)
    show("server peer", s.peer_addr(), port)
    show("server local", s.local_addr(), port)
    var cl = c.local_addr().unwrap()
    var sp = s.peer_addr().unwrap()
    print("same port", cl[1] == sp[1])

async def tls_server(l: TlsListener) -> TlsConn throws IoError:
    """Accept one connection and finish its handshake.

    l: the listener.
    returns: the connection.
    throws IoError: accept or the handshake failed.
    """
    var s = await l.accept()
    await s.write("hi\n")
    return s

async def secure(l: TlsListener) -> none throws IoError:
    """Both ends of a TLS connection.

    l: the listener.
    throws IoError: a socket failed.
    """
    var port = l.port()
    var accepting = spawn_local(tls_server(l))
    var c = await tls_connect("localhost", port, "ca.pem")
    var s = await accepting
    print((await c.read(100)).trim())
    show("tls client peer", c.peer_addr(), port)
    show("tls server local", s.local_addr(), port)
    var cl = c.local_addr().unwrap()
    var sp = s.peer_addr().unwrap()
    print("tls same port", cl[1] == sp[1])

def main() throws IoError:
    """Run both.

    throws IoError: TODO
    """
    var l = listen("127.0.0.1", 0)?
    block_on(plain(l))
    var t = tls_listen("127.0.0.1", 0, "server.pem", "server.key")?
    block_on(secure(t))
