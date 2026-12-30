"""What the interpreter refuses on Windows, one case a run (its name an argument)."""

from std.fs import chmod, file_mode, open, write_file
from std.future import block_on
from std.net import connect_unix, listen_unix, tls_connect, tls_listen
from std.process import getuid, pipe, run_process, start_process

async def get() -> str throws IoError:
    """A page.

    returns: it.
    throws IoError: the request failed.
    """
    return await http_get("http://127.0.0.1:1/")

async def tls() -> int throws IoError:
    """A TLS connection.

    returns: 0.
    throws IoError: it failed.
    """
    var c = await tls_connect("127.0.0.1", 1)
    c.close()
    return 0

async def unix() -> int throws IoError:
    """A Unix domain socket.

    returns: 0.
    throws IoError: it failed.
    """
    var c = await connect_unix("s.sock")
    c.close()
    return 0

def main() throws IoError:
    """The case asked for.

    throws IoError: a socket failed.
    """
    var what = argv()[0]
    print("before")
    if what == "run_process":
        print(run_process(["cmd", "/c", "echo hi"]).is_ok())
    elif what == "start_process":
        print(start_process(["cmd", "/c", "echo hi"]).is_ok())
    elif what == "pipe":
        print(pipe().is_ok())
    elif what == "getuid":
        print(getuid())
    elif what == "http":
        print(block_on(get()))
    elif what == "tls":
        print(block_on(tls()))
    elif what == "tls_listen":
        print(tls_listen("127.0.0.1", 0, "c", "k").is_ok())
    elif what == "unix":
        print(block_on(unix()))
    elif what == "listen_unix":
        print(listen_unix("s.sock"))
    elif what == "file_mode":
        write_file("m.txt", "x")?
        print(file_mode("m.txt"))
        print(chmod("m.txt", 0o600))
    elif what == "fileno":
        var f = open("m.txt", "w")?
        print(f.fileno())
    print("after")
