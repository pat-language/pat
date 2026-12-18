"""A TLS listener with a silent client: it holds only its own
connection, whose handshake times out, while the next client is served."""

from std.net import connect, tls_connect, tls_listen

async def handle(c: own TlsConn) -> str:
    """Echo one line in upper case, within a second a step.

    c: the accepted connection.
    returns: what happened.
    """
    c.set_timeout(1.0)
    try:
        var line = await c.read(100)
        await c.write(line.upper())
        return f"served {line.trim()}"
    except IoError as e:
        return f"{e}"

async def serve(l: TlsListener) -> list[str] throws IoError:
    """Accept two connections, each handled in its own future.

    l: the listener.
    returns: what each handler said, in accept order.
    throws IoError: accept failed.
    """
    var hs: list[Future[str]] = []
    for i in range(2):
        var c = await l.accept()
        hs.append(spawn_local(handle(move c)))
    return await gather(hs)

async def client(port: int) -> str throws IoError:
    """Connect silently, then as a TLS client, which must be served.

    port: the listener's port.
    returns: the server's answer.
    throws IoError: a connection failed.
    """
    var silent = await connect("127.0.0.1", port)
    var t = await tls_connect("localhost", port, "ca.pem")
    await t.write("hello\n")
    var r = await t.read(100)
    t.close()
    # the silent client stays until its handshake has timed out
    await sleep(1.5)
    silent.close()
    return r.trim()

async def run(l: TlsListener) -> none throws IoError:
    """Serve and be a client at once.

    l: the listener.
    throws IoError: a socket failed.
    """
    var port = l.port()
    var s = spawn_local(serve(l))
    print(await client(port))
    print(await s)


def main() throws IoError:
    """Listen on a free port and run both sides.

    throws IoError: TODO
    """
    var l = tls_listen("127.0.0.1", 0, "server.pem", "server.key")?
    block_on(run(l))
