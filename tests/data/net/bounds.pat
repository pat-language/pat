"""A port out of 0..65535 is an IoError (EINVAL), and a read of more
bytes than can be allocated reads what has arrived."""

from std.future import gather
from std.net import listen, connect

async def serve(l: Listener) -> str throws IoError:
    """Answer one connection with a line.

    l: the listening socket.
    returns: what the client sent.
    throws IoError: a socket failed.
    """
    var c = await l.accept()
    var got = await c.read(4611686018427387904)
    await c.write("pong")
    c.close()
    return got

async def ask(port: int) -> str throws IoError:
    """Send a line and read the answer with a huge size.

    port: the server's port.
    returns: the answer.
    throws IoError: a socket failed.
    """
    var c = await connect("127.0.0.1", port)
    await c.write("ping")
    var b = await c.read_bytes(4611686018427387904)
    c.close()
    return str(len(b))

async def bad_connect(port: int) -> str:
    """Connect to a port out of range.

    port: the port.
    returns: the error's text.
    """
    try:
        var c = await connect("127.0.0.1", port)
        c.close()
        return "connected"
    except IoError as e:
        return e.message()

def main() throws IoError:
    """Run the checks.

    throws IoError: the local server could not listen.
    """
    for p in [65536, -1]:
        match listen("127.0.0.1", p):
            case Ok(l):
                print("listening")
            case Err(e):
                print(e.message())
        print(block_on(bad_connect(p)))
    var l = listen("127.0.0.1", 0)?
    print(block_on(gather([serve(l), ask(l.port())])))
