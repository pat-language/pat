"""A host's name that holds a NUL, given to every function of std that
takes one, and a variable's: refused, where the name before the NUL has a
listener and a value."""

from std.http import http_get, http_request
from std.net import (
    Listener,
    connect,
    connect_unix,
    listen,
    listen_unix,
    tls_connect,
    tls_listen,
    tls_upgrade,
)
from std.process import env_var, set_env

HOST = "127.0.0.1\0.example"

async def redirect(l: Listener) -> none throws IoError:
    """Answer one request with a redirect to a host that holds a NUL.

    l: the server's listener.
    throws IoError: the exchange failed.
    """
    var c = await l.accept()
    await c.read(4096)
    await c.write(f"HTTP/1.1 302 Found\r\nLocation: http://{HOST}:9/\r\nContent-Length: 0\r\n\r\n")
    c.close()

async def follow(url: str) -> none throws IoError:
    """Get a URL that redirects.

    url: the URL.
    throws IoError: never: the error is printed.
    """
    try:
        await http_request("GET", url)
        print("no error")
    except IoError as e:
        print(e.message())

async def hosts(port: int) throws IoError:
    """The functions that connect.

    port: a port with a listener.
    throws IoError: the socket of the upgrade cannot be made.
    """
    try:
        await connect(HOST, port)
        print("no error")
    except IoError as e:
        print(e.message().replace(f"{port}", "PORT"))
    try:
        await tls_connect(HOST, port)
        print("no error")
    except IoError as e:
        print(e.message().replace(f"{port}", "PORT"))
    for url in [f"http://{HOST}:{port}/", f"https://{HOST}:{port}/", f"http://[::1\0]:{port}/"]:
        try:
            await http_request("GET", url)
            print("no error")
        except IoError as e:
            print(e.message().replace(f"{port}", "PORT"))
    try:
        await http_get(f"http://{HOST}/")
        print("no error")
    except IoError as e:
        print(e.message())
    var l = listen_unix("s")?
    var conn = await connect_unix("s")
    var other = await l.accept()
    try:
        await tls_upgrade(move conn, HOST)
        print("no error")
    except IoError as e:
        print(e.message())
    # the upgrade closed the connection
    print((await other.read(10)).byte_len())
    remove("s")?

def main() throws IoError:
    """Each of them.

    throws IoError: a socket of the test cannot be made.
    """
    var l = listen("127.0.0.1", 0)?
    block_on(hosts(l.port()))
    match listen(HOST, 0):
        case Ok(_):
            print("no error")
        case Err(e):
            print(e.message())
    match tls_listen(HOST, 0, "cert.pem", "key.pem"):
        case Ok(_):
            print("no error")
        case Err(e):
            print(e.message())
    block_on(gather([redirect(l), follow(f"http://127.0.0.1:{l.port()}/")]))
    set_env("PAT_NUL", "set")
    print(env_var("PAT_NUL"), env_var("PAT_NUL\0X"), env_var("\0PAT_NUL"))
