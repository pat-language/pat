"""The platform module of the system of freestanding_sections.c."""

extern "C":
    fn system_call(call: int, a: int, b: int, c: int, d: int, e: int) -> int

# this program's own standard stream
OWN = -4096
# the system's calls
ARGS = 0
READ = 1
OPEN = 2
WRITE = 3
CLOSE = 4
ABOUT = 5
MKDIR = 6
REMOVE = 7
RENAME = 8
CLOCK = 9
START = 10
WAIT = 11
BACK = 12
POLL = 13
STACK = 14
UNSTACK = 15
READY = 16
PIPE = 17
CONNECT = 18
LISTEN = 19
ACCEPT = 20
ADDRESSES = 21
DATE = 22
RANDOM = 23

def ask(call: int, a: int = 0, b: int = 0, c: int = 0, d: int = 0, e: int = 0) -> int:
    """Ask the system.

    call: the call's number.
    a: its first argument.
    b: the second.
    c: the third.
    d: the fourth.
    e: the last.
    returns: its answer.
    """
    unsafe:
        return system_call(call, a, b, c, d, e)

def args(to: ptr[uint8], n: int) -> int:
    """The arguments.

    to: where they go.
    n: the room.
    returns: how many bytes there are.
    """
    unsafe:
        return ask(ARGS, to.addr(), n)

def read(file: int, to: ptr[uint8], n: int) -> int:
    """The next bytes.

    file: the file.
    to: where they go.
    n: the room.
    returns: how many, 0 at the end, or an error.
    """
    unsafe:
        return ask(READ, file, to.addr(), n)

def open(name: ptr[uint8], n: int, mode: int) -> int:
    """Open a file.

    name: its name.
    n: the name's bytes.
    mode: what for.
    returns: its number, or an error.
    """
    unsafe:
        return ask(OPEN, name.addr(), n, mode)

def write(file: int, bytes: ptr[uint8], n: int) -> int:
    """Write the next bytes.

    file: the file.
    bytes: the bytes.
    n: how many.
    returns: how many were, or an error.
    """
    unsafe:
        return ask(WRITE, file, bytes.addr(), n)

def close(file: int) -> int:
    """Close a file.

    file: the file.
    returns: 0, or an error.
    """
    unsafe:
        return ask(CLOSE, file)

def pipe(ends: ptr[int]) -> int:
    """Make a pipe.

    ends: where its end to read goes, then its end to write.
    returns: 0, or an error.
    """
    unsafe:
        return ask(PIPE, ends.addr())

def about(name: ptr[uint8], n: int, out: ptr[int]) -> int:
    """What a name stands for.

    name: the name.
    n: its bytes.
    out: its kind, size and time.
    returns: 0, or an error.
    """
    unsafe:
        return ask(ABOUT, name.addr(), n, out.addr())

def mkdir(name: ptr[uint8], n: int) -> int:
    """Make a directory.

    name: its name.
    n: the name's bytes.
    returns: 0, or an error.
    """
    unsafe:
        return ask(MKDIR, name.addr(), n)

def remove(name: ptr[uint8], n: int) -> int:
    """Remove a file or an empty directory.

    name: its name.
    n: the name's bytes.
    returns: 0, or an error.
    """
    unsafe:
        return ask(REMOVE, name.addr(), n)

def rename(name: ptr[uint8], n: int, to: ptr[uint8], m: int) -> int:
    """Give another name.

    name: the name.
    n: its bytes.
    to: the new one.
    m: its bytes.
    returns: 0, or an error.
    """
    unsafe:
        return ask(RENAME, name.addr(), n, to.addr(), m)

def clock() -> int:
    """The time.

    returns: nanoseconds.
    """
    unsafe:
        return ask(CLOCK)

def date() -> int:
    """The date.

    returns: nanoseconds since 1970.
    """
    unsafe:
        return ask(DATE)

def random(to: ptr[uint8], n: int) -> int:
    """Random bytes.

    to: where they go.
    n: how many.
    returns: 0, or an error.
    """
    unsafe:
        return ask(RANDOM, to.addr(), n)

def start(texts: ptr[uint8], n: int, input: int = OWN, output: int = OWN, errors: int = OWN) -> int:
    """Start a program.

    texts: its name and its arguments.
    n: their bytes.
    input: its input.
    output: its output.
    errors: its errors.
    returns: its number, or an error.
    """
    unsafe:
        return ask(START, texts.addr(), n, input, output, errors)

def wait(child: int) -> int:
    """Wait for a program.

    child: its number.
    returns: its status, or an error.
    """
    unsafe:
        return ask(WAIT, child)

def poll(child: int) -> int:
    """Ask whether a program ended.

    child: its number.
    returns: its status, -4096 while it runs, or an error.
    """
    unsafe:
        return ask(POLL, child)

def back(file: int, n: int) -> int:
    """Move a file back.

    file: the file.
    n: by how many bytes.
    returns: 0, or an error.
    """
    unsafe:
        return ask(BACK, file, n)

def stack(bytes: int) -> int:
    """A stack.

    bytes: its size.
    returns: its lowest address, or an error.
    """
    unsafe:
        return ask(STACK, bytes)

def unstack(address: int) -> int:
    """Take a stack back.

    address: its lowest address.
    returns: 0, or an error.
    """
    unsafe:
        return ask(UNSTACK, address)

def ready(things: ptr[int], n: int, until: int) -> int:
    """Wait until something is there.

    things: what for, three words each.
    n: how many.
    until: the time the wait ends at, -1 for none.
    returns: how many are there, or an error.
    """
    unsafe:
        return ask(READY, things.addr(), n, until)

def connect(host: ptr[uint8], n: int, port: int) -> int:
    """Start a connection.

    host: where to.
    n: the host's bytes.
    port: the port there.
    returns: its number, or an error.
    """
    unsafe:
        return ask(CONNECT, host.addr(), n, port)

def listen(host: ptr[uint8], n: int, port: int) -> int:
    """Take the connections to a port.

    host: this machine's address.
    n: its bytes.
    port: the port, 0 for a free one.
    returns: the listener's number, or an error.
    """
    unsafe:
        return ask(LISTEN, host.addr(), n, port)

def accept(file: int) -> int:
    """The next connection.

    file: the listener.
    returns: its number, -11 when none waits, or an error.
    """
    unsafe:
        return ask(ACCEPT, file)

def addresses(file: int, out: ptr[int]) -> int:
    """The two ends of a connection.

    file: the connection, or a listener.
    out: this end's address and port, then the other's.
    returns: 0, or why it was not made.
    """
    unsafe:
        return ask(ADDRESSES, file, out.addr())
