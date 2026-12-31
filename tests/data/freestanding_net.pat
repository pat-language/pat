"""TCP within one program: what a client and a server say to each other,
whichever order they run in. The numbers of the errors, which are the
system's, are left out, and a host that is not there has one text."""

from std.future import block_on, gather, sleep, spawn_local
from std.net import connect, listen
from std.sync import Arc

HOST = "127.0.0.1"
MEGABYTE = 1 << 20

def made(n: int) -> list[uint8]:
    """Bytes that no shift leaves the same.

    n: how many.
    returns: the bytes.
    """
    return [uint8((i ^ (i >> 7)) % 251) for i in range(n)]

def reason(e: IoError) -> str:
    """An error without its number.

    e: the error.
    returns: its text.
    """
    text = e.message().split(" (os error")[0]
    unknown = text.find("failed to lookup address")
    return text if unknown < 0 else text[0:unknown] + "No such file or directory"

async def send(c: Conn, all: list[uint8], piece: int) -> str throws IoError:
    """Send bytes.

    c: where.
    all: the bytes.
    piece: how many a call.
    returns: `sent`.
    throws IoError: a write failed.
    """
    for at in range(0, len(all), piece):
        await c.write_bytes(all[at:min(at + piece, len(all))])
    return "sent"

async def receive(c: Conn, all: list[uint8], piece: int, pause: float) -> str throws IoError:
    """Read what `send` sends.

    c: from where.
    all: the bytes to come.
    piece: the most a call.
    pause: the seconds before each of the first reads.
    returns: whether they are those.
    throws IoError: a read failed.
    """
    var at = 0
    var reads = 0
    while at < len(all):
        if reads < 8 and pause > 0.0:
            await sleep(pause)
        reads += 1
        got = await c.read_bytes(min(piece, len(all) - at))
        if len(got) == 0:
            return f"the end after {at}"
        if got != all[at:at + len(got)]:
            return f"other bytes after {at}"
        at += len(got)
    return "received"

async def pair(l: Listener) -> (Conn, Conn) throws IoError:
    """A connection of the program with itself.

    l: a listener.
    returns: its two ends, the client's first.
    throws IoError: there is none.
    """
    a = await connect(HOST, l.port())
    b = await l.accept()
    return (move a, move b)

async def double(l: Listener, n: int) -> int throws IoError:
    """Answer each connection with what it says, twice.

    l: the listener.
    n: how many connections.
    returns: how many were served.
    throws IoError: a socket failed.
    """
    for _ in range(n):
        var c = await l.accept()
        said = await c.read(100)
        await c.write(said + said)
        c.close()
    return n

async def ask(port: int, word: str) -> str throws IoError:
    """Say a word, and read until the end.

    port: whom to ask.
    word: the word.
    returns: the answer.
    throws IoError: a socket failed.
    """
    c = await connect(HOST, port)
    await c.write(word)
    var all = ""
    while true:
        got = await c.read(3)
        if got == "":
            return all
        all += got

async def ask_many(port: int, n: int) -> int throws IoError:
    """Ask n words at once.

    port: whom.
    n: how many.
    returns: how many answers were right.
    throws IoError: a socket failed.
    """
    answers = await gather([ask(port, f"w{i};") for i in range(n)])
    return len([i for i in range(n) if answers[i] == f"w{i};w{i};"])

async def futures(l: Listener) -> none throws IoError:
    """Futures of one event loop.

    l: a listener.
    throws IoError: a socket failed.
    """
    print("one:", await gather([double(l, 1), ask_many(l.port(), 1)]))
    print("many:", await gather([double(l, 60), ask_many(l.port(), 60)]))
    print(
        "two on one listener:",
        await gather([double(l, 15), double(l, 15), ask_many(l.port(), 30)]),
    )

async def amounts(l: Listener, all: list[uint8]) -> none throws IoError:
    """More bytes than the connection holds.

    l: a listener.
    all: a megabyte.
    throws IoError: a socket failed.
    """
    a, b = await pair(l)
    print(
        "each way:",
        await gather(
            [
                send(a, all, 70_001),
                receive(b, all, 33_333, 0.0),
                send(b, all, 9_999),
                receive(a, all, 200_000, 0.0),
            ],
        ),
    )
    print("a slow reader:", await gather([send(a, all, len(all)), receive(b, all, 60_000, 0.01)]))

async def last_ones(l: Listener) -> none throws IoError:
    """An end that leaves, before the other one is done.

    l: a listener.
    throws IoError: a socket failed.
    """
    var a, b = await pair(l)
    await a.write("é, then no more")
    a.close()
    print("left:", [await b.read(100)], [await b.read(100)], await b.read_bytes(5))
    var c, d = await pair(l)
    c.close()
    many = made(50_000)
    try:
        # (the news of it may take a while)
        for _ in range(200):
            await d.write_bytes(many)
        print("written to nobody")
    except IoError as e:
        print("write:", reason(e) in ["write: Broken pipe", "write: Connection reset by peer"])

async def times(l: Listener, all: list[uint8]) -> none throws IoError:
    """Reads and writes that have not all the time.

    l: a listener.
    all: a megabyte.
    throws IoError: a socket failed.
    """
    var a, b = await pair(l)
    for limit in [0.0, 0.05]:
        b.set_timeout(limit)
        begin = perf_counter()
        try:
            await b.read(1)
        except IoError as e:
            print(e.message(), perf_counter() - begin >= limit)
    await a.write("in time")
    b.set_timeout(5.0)
    print(await b.read(100))
    a.set_timeout(0.05)
    try:
        # (more than a system keeps for a reader)
        for _ in range(32):
            await a.write_bytes(all)
    except IoError as e:
        print(e.message())
    # what was taken before is there
    print(await receive(b, all[0:1000], 1000, 0.0))

async def failure(host: str, port: int) -> str:
    """Connect to what is not there.

    host: the host.
    port: the port.
    returns: the error.
    """
    try:
        await connect(host, port)
        return "connected"
    except IoError as e:
        return reason(e).replace(f":{port}:", ":PORT:") if port > 1000 and port < 65536 else reason(e)

async def errors() -> none throws IoError:
    """Connections and listeners that are refused.

    throws IoError: there is no port.
    """
    var l = listen(HOST, 0)?
    port = l.port()
    for host, at in [(HOST, port), ("no..name", 80), (HOST, 65536), (HOST, -1), ("a\0b", 80)]:
        match listen(host, at):
            case Ok(_):
                print("listens")
            case Err(e):
                print(reason(e).replace(f":{port}:", ":PORT:"))
    l.close()
    for host, at in [(HOST, port), ("no..name", 80), (HOST, 65536), (HOST, -1), ("a\0b", 80)]:
        print(await failure(host, at))
    print(
        "side by side:",
        await gather([failure(HOST, port) for _ in range(20)]) == [f"connect {HOST}:PORT: Connection refused" for _ in range(20)],
    )
    print("free again:", listen(HOST, port)?.port() == port)

async def ends(l: Listener) -> none throws IoError:
    """The addresses of the two ends.

    l: a listener.
    throws IoError: a socket failed.
    """
    a, b = await pair(l)
    mine, its = a.local_addr()?, a.peer_addr()?
    print(
        "ends:",
        mine[0],
        its == (HOST, l.port()),
        b.local_addr()? == its,
        b.peer_addr()? == mine,
        mine[1] != its[1],
    )
    c = await connect("localhost", l.port())
    d = await l.accept()
    print("by name:", c.peer_addr()? == its, d.peer_addr()? == c.local_addr()?)
    var all = listen("0.0.0.0", 0)?
    print(
        "of all addresses:",
        all.port() > 0,
        (await connect(HOST, all.port())).peer_addr()? == (HOST, all.port()),
    )

async def read_until(c: Conn) -> str throws IoError:
    """Read once.

    c: the connection.
    returns: what came.
    throws IoError: the read failed.
    """
    return f"read {[await c.read(10)]}"

async def closes(c: own Conn) -> str:
    """Close a connection whose other end a future reads.

    c: the connection.
    returns: `closed`.
    """
    await sleep(0.02)
    c.close()
    return "closed"

async def left_running(l: Listener) -> none throws IoError:
    """Futures let go, and connections that nobody closes by name.

    l: a listener.
    throws IoError: a socket failed.
    """
    a, b = await pair(l)
    # never awaited: it writes nothing
    unused = b.write("never")
    spawn_local(double(l, 1)).detach()
    print("beside:", await ask(l.port(), "x"))
    print("closed by the other:", await gather([read_until(a), closes(move b)]))

async def double_shared(l: Arc[Listener], n: int) -> int throws IoError:
    """The same as `double`, of a listener that several tasks have.

    l: the listener.
    n: how many connections.
    returns: how many were served.
    throws IoError: a socket failed.
    """
    for _ in range(n):
        var c = await l.accept()
        said = await c.read(100)
        await c.write(said + said)
    return n

def serve(l: Arc[Listener], n: int) -> int throws IoError:
    """A task that serves.

    l: the listener, which another task has too.
    n: how many connections.
    returns: how many.
    throws IoError: a socket failed.
    """
    return block_on(double_shared(l, n))

def asks(port: int, n: int) -> int throws IoError:
    """A task of clients.

    port: whom they ask.
    n: how many.
    returns: how many answers were right.
    throws IoError: a socket failed.
    """
    return block_on(ask_many(port, n))

def echo(c: own Conn) -> int throws IoError:
    """A task that has a connection for itself.

    c: the connection.
    returns: how many bytes came.
    throws IoError: a socket failed.
    """
    var n = 0
    while true:
        got = block_on(c.read_bytes(10_000))
        if len(got) == 0:
            return n
        n += len(got)
        block_on(c.write_bytes(got))

async def through(c: Conn, all: list[uint8]) -> list[str] throws IoError:
    """Send bytes and read them again.

    c: a connection to `echo`.
    all: the bytes.
    returns: both parts' words.
    throws IoError: a socket failed.
    """
    return await gather([send(c, all, 20_000), receive(c, all, 20_000, 0.0)])

def tasks(all: list[uint8]) throws IoError:
    """The same between tasks.

    all: a megabyte.
    throws IoError: a socket failed.
    """
    l = Arc(listen(HOST, 0)?)
    port = l.port()
    var servers = [spawn serve(l.clone(), 10) for _ in range(2)]
    var clients = [spawn asks(port, 5) for _ in range(4)]
    print("tasks:", [t.join() for t in servers], [t.join() for t in clients])
    a = block_on(connect(HOST, port))
    var e = spawn echo(block_on(l.accept()))
    print("through a task:", block_on(through(a, all)))
    del a
    print("in all:", e.join())
    var one = spawn ask(port, "async")
    print("an async def:", serve(l, 1), one.join())

def main() throws IoError:
    """Run all of it.

    throws IoError: a socket failed where it should not.
    """
    l = listen(HOST, 0)?
    all = made(MEGABYTE)
    block_on(futures(l))
    block_on(amounts(l, all))
    block_on(last_ones(l))
    block_on(times(l, all))
    block_on(errors())
    block_on(ends(l))
    block_on(left_running(l))
    tasks(all)
