"""Timeouts on a plain connection: each read and write waits at most the
connection's `set_timeout`, a TLS upgrade and what follows it too."""

from std.net import connect, connect_unix, listen, listen_unix, tls_listen, tls_upgrade

def waited(start: float, least: float) -> str:
    """Whether a wait kept to its limit (with much room above it).

    start: when it began.
    least: the limit it had.
    returns: "in time", or the seconds it took.
    """
    var t = perf_counter() - start
    return "in time" if t >= least and t < least + 20.0 else f"after {t} s"

async def silence(c: var Conn) -> none:
    """Each operation against a peer that says and reads nothing.

    c: the connection.
    """
    c.set_timeout(0.2)
    var t = perf_counter()
    try:
        print(await c.read(10))
    except IoError as e:
        print(e, waited(t, 0.2))
    t = perf_counter()
    try:
        print(await c.read_bytes(10))
    except IoError as e:
        print(e, waited(t, 0.2))
    # no wait at all
    c.set_timeout(0.0)
    try:
        print(await c.read(10))
    except IoError as e:
        print(e)
    # the socket's buffers fill, then a write waits
    c.set_timeout(0.2)
    var text = "0123456789abcdef" * 4096
    try:
        while true:
            await c.write(text)
    except IoError as e:
        print(e)
    var bytes = [uint8(7) for i in range(4096)]
    try:
        while true:
            await c.write_bytes(bytes)
    except IoError as e:
        print(e)

async def late(c: own Conn) -> none throws IoError:
    """Answer after a while.

    c: the connection.
    throws IoError: the write failed.
    """
    await sleep(0.5)
    await c.write("late")

async def run(l: Listener, u: Listener) -> none throws IoError:
    """The plain connections' cases.

    l: a TCP listener.
    u: a Unix domain socket's.
    throws IoError: a connection failed.
    """
    var c = await connect("127.0.0.1", l.port())
    var peer = await l.accept()
    await silence(c)
    var c2 = await connect_unix("s.sock")
    var peer2 = await u.accept()
    await silence(c2)
    # a limit longer than the wait, then none: the answer comes
    for limit in [30.0, -1.0]:
        var a = await connect("127.0.0.1", l.port())
        a.set_timeout(0.0)
        a.set_timeout(limit)
        var h = spawn_local(late(await l.accept()))
        print(await a.read(10))
        await h
    # a connection made by accept has its own limit
    peer.set_timeout(30)
    print(len(await peer.read(4)))
    # the handshake of an upgrade, against a peer that does not answer
    var d = await connect("127.0.0.1", l.port())
    var quiet = await l.accept()
    d.set_timeout(0.2)
    var t = perf_counter()
    try:
        var s = await tls_upgrade(move d, "localhost", "ca.pem")
        print("upgraded")
    except IoError as e:
        print(e, waited(t, 0.2))
    peer2.close()
    quiet.close()

async def quiet_server(l: TlsListener) -> str throws IoError:
    """Take one line over TLS and answer nothing.

    l: the listener.
    returns: the line.
    throws IoError: a socket or the handshake failed.
    """
    var s = await l.accept()
    var line = await s.read(100)
    # the end of the stream: the client went
    await s.read(100)
    return line.trim()

async def upgraded(l: TlsListener) -> none throws IoError:
    """The limit of a connection stays after its upgrade.

    l: a TLS listener.
    throws IoError: a connection failed.
    """
    var server = spawn_local(quiet_server(l))
    var c = await connect("127.0.0.1", l.port())
    c.set_timeout(10.0)
    var s = await tls_upgrade(move c, "localhost", "ca.pem")
    await s.write("hello\n")
    var t = perf_counter()
    try:
        print(await s.read(10))
    except IoError as e:
        print(e, waited(t, 10.0))
    s.close()
    print(await server)

def main() throws IoError:
    """Run the cases.

    throws IoError: a socket failed.
    """
    block_on(run(listen("127.0.0.1", 0)?, listen_unix("s.sock")?))
    block_on(upgraded(tls_listen("127.0.0.1", 0, "server.pem", "server.key")?))
