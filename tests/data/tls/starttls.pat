"""STARTTLS: a connection that starts in clear and goes on in TLS."""

from std.net import connect, tls_upgrade

async def session(port: int, host: str) -> str throws IoError:
    """Read the greeting, ask for TLS, upgrade, then exchange a line.

    port: the server's port.
    host: the name to verify the certificate against.
    returns: what the server answered over TLS.
    throws IoError: a socket or the handshake failed.
    """
    var c = await connect("127.0.0.1", port)
    var greeting = await c.read(100)
    print(greeting.trim())
    await c.write("STARTTLS\r\n")
    print((await c.read(100)).trim())
    var t = await tls_upgrade(move c, host, "ca.pem")
    await t.write("hello over tls\n")
    var reply = ""
    while not reply.ends_with("\n"):
        var r = await t.read(100)
        if r == "":
            break
        reply += r
    t.close()
    return reply.trim()

def main() throws IoError:
    """Upgrade with the right host name, then with a wrong one.

    throws IoError: TODO
    """
    var port = argv()[0].parse_int().unwrap()
    print(block_on(session(port, "localhost")))
    try:
        print(block_on(session(port, "wrong.example")))
    except IoError as e:
        print(e)
