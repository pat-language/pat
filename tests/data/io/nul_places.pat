"""A path that holds a NUL, given to the functions of std over sockets,
descriptors and certificates."""

from std.http import http_request
from std.net import connect_unix, listen_unix, tls_connect, tls_listen, tls_upgrade
from std.process import connect_unix_fd, listen_unix_fd, open_fd

NAME = "ab\0cd"

def refused[T](r: Result[T, IoError]):
    """Print a result's IoError.

    r: the result.
    """
    match r:
        case Ok(_):
            print("no error")
        case Err(e):
            print(e.message())

async def connections() throws IoError:
    """The connections.

    throws IoError: the socket of the last one cannot be made.
    """
    try:
        await connect_unix(NAME)
        print("no error")
    except IoError as e:
        print(e.message())
    # refused before the connection: nothing listens there
    try:
        await tls_connect("localhost", 1, ca_file = NAME)
        print("no error")
    except IoError as e:
        print(e.message())
    try:
        await http_request("GET", "https://localhost:1/", ca_file = NAME)
        print("no error")
    except IoError as e:
        print(e.message())
    var l = listen_unix("s")?
    var conn = await connect_unix("s")
    var other = await l.accept()
    try:
        await tls_upgrade(move conn, "localhost", ca_file = NAME)
        print("no error")
    except IoError as e:
        print(e.message())
    # the upgrade gave the connection back
    print((await other.read(10)).byte_len())
    remove("s")?

def main() throws IoError:
    """Each of them.

    throws IoError: a socket of the test cannot be made.
    """
    refused(open_fd(NAME))
    refused(open_fd(NAME, "x"))
    refused(listen_unix_fd(NAME))
    refused(connect_unix_fd(NAME))
    refused(listen_unix(NAME))
    refused(listen_unix(NAME, 0o600))
    refused(tls_listen("127.0.0.1", 0, NAME, "key.pem"))
    refused(tls_listen("127.0.0.1", 0, "cert.pem", NAME))
    block_on(connections())
    print(exists("ab"))
