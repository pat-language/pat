"""http_request(to_file=...): a response's body written to a file as it
arrives."""

from std.http import http_request

async def fetch(base: str, path: str, max_redirects: int = 5) -> none throws IoError:
    """Download a path to out.bin and describe the file.

    base: the server's URL.
    path: the path.
    max_redirects: the most redirects followed.
    throws IoError: the request failed.
    """
    var r = await http_request(
        "GET",
        base + path,
        max_redirects = max_redirects,
        to_file = "out.bin",
    )
    var data = read_bytes("out.bin")?
    var n = len(data)
    var tail = [data[n - 3], data[n - 2], data[n - 1]] if n >= 3 else []
    print(path, r.status, len(r.body), file_size("out.bin")?, data[0], tail)

async def run(base: str) -> none throws IoError:
    """The downloads.

    base: the server's URL.
    throws IoError: a request failed.
    """
    await fetch(base, "/big/3000000")
    await fetch(base, "/chunked/3000000")
    await fetch(base, "/redir")
    await fetch(base, "/redir", max_redirects = 0)
    await fetch(base, "/missing")
    try:
        await http_request("GET", base + "/big/10", to_file = "no/such/dir/out.bin")
    except IoError as e:
        print(e)
    try:
        await http_request("GET", base + "/big/10", to_file = "a\0b")
    except IoError as e:
        print(e.message())
    print(exists("a"))

def main() throws IoError:
    """Download from the server whose port is the argument.

    throws IoError: a request failed.
    """
    block_on(run(f"http://127.0.0.1:{argv()[0]}"))
