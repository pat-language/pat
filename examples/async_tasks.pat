"""Async: concurrent futures, real sockets, spawn, and parallel map."""

from std.task import par_map
from std.future import gather, sleep
from std.net import listen
# note: `spawn` is a keyword, not an import

async def nap(name: str, seconds: float) -> str:
    """Sleep without blocking the thread.

    name: what to report.
    seconds: how long to sleep.
    returns: the name, once awake.
    """
    await sleep(seconds)
    print("awake:", name)
    return name

async def serve_once(l: Listener) -> str throws IoError:
    """Answer one HTTP request.

    l: the listening socket.
    returns: the request's first line.
    throws IoError: a socket failed.
    """
    var c = await l.accept()
    var request = await c.read(1024)
    await c.write("HTTP/1.0 200 OK\r\n\r\nhello from pat")
    c.close()
    return request.split("\r\n")[0]

async def fetch(port: int) -> str throws IoError:
    """Fetch the local page.

    port: the server's port.
    returns: the page body.
    throws IoError: the request failed.
    """
    return await http_get("http://127.0.0.1:" + str(port) + "/")

async def demo(l: Listener) -> str throws IoError:
    """Sleep, serve and fetch at the same time.

    l: the listening socket.
    returns: the fetched page.
    throws IoError: a socket failed.
    """
    var names = await gather([nap("slow", 0.06), nap("fast", 0.02)])
    print(names)
    var results = await gather([serve_once(l), fetch(l.port())])
    print("served:", results[0])
    return results[1]

def work(x: int) -> int:
    """Double a number.

    x: the number to double.
    returns: twice x.
    """
    return x * 2

def late(n: Atomic):
    """A detached task that ends after main: the program's end waits for
    it.

    n: a counter it adds to.
    """
    block_on(sleep(0.05))
    n.add(1)

def main() throws IoError:
    """Run futures on an event loop, then tasks on the pool.

    throws IoError: the local server could not listen.
    """
    var l = listen("127.0.0.1", 0)?
    print(block_on(demo(l)))

    var xs = [1, 2, 3, 4]
    var ys = par_map(xs, work)
    print(ys)

    var zs = par_map(xs, lambda x: x ** 2)
    print(zs)
    # detached tasks still running when main returns: the end drains them
    var n = Atomic(0)
    for k in range(4):
        (spawn late(n.clone())).detach()
