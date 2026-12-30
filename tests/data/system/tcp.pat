"""A TCP server and its client in one event loop."""

from std.future import block_on, gather
from std.net import connect, listen

async def serve(l: Listener) -> str throws IoError:
    """One connection: a line read, a long answer.

    l: the listener.
    returns: the line.
    throws IoError: the socket failed.
    """
    var c = await l.accept()
    var got = await c.read(100)
    await c.write("pong " + "x" * 300000)
    c.close()
    return got

async def ask(port: int) -> str throws IoError:
    """The client's side.

    port: the server's.
    returns: the answer.
    throws IoError: the socket failed.
    """
    var c = await connect("127.0.0.1", port)
    await c.write("ping é")
    var all = ""
    while true:
        var part = await c.read(65536)
        if part == "":
            break
        all += part
    c.close()
    return all

async def both(l: Listener) -> list[str] throws IoError:
    """The two at once.

    l: the listener.
    returns: what each read.
    throws IoError: a socket failed.
    """
    return await gather([serve(l), ask(l.port())])

async def refused(port: int) -> bool:
    """Nobody listens there any more.

    port: the port.
    returns: whether the connection failed.
    """
    try:
        var c = await connect("127.0.0.1", port)
        c.close()
        return false
    except IoError:
        return true

def main() throws IoError:
    """Talk, then find the door closed.

    throws IoError: a socket failed.
    """
    var l = listen("127.0.0.1", 0)?
    var port = l.port()
    var r = block_on(both(l))
    print("server", r[0])
    print("client", r[1][:4], r[1].len() - 5)
    l.close()
    print("refused", block_on(refused(port)))
