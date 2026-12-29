"""Reads that go on: after a signal, and to the end of a terminal whose
program has gone."""

from std.process import close_fd, fdopen, open_fd, start_process, write_fd
from std.ptr import ptr_at

extern "C":
    fn dlopen(path: ptr[uint8], how: int32) -> ptr[uint8]
    fn dlsym(library: ptr[uint8], name: str) -> ptr[uint8]
    fn signal(number: int32, handler: ptr[uint8]) -> ptr[uint8]
    fn siginterrupt(number: int32, how: int32) -> int32
    fn alarm(seconds: uint32) -> uint32
    fn posix_openpt(how: int32) -> int32
    fn grantpt(fd: int32) -> int32
    fn unlockpt(fd: int32) -> int32
    fn ptsname(fd: int32) -> ptr[uint8]
    fn strlen(s: ptr[uint8]) -> int

def interrupted() throws IoError:
    """A signal comes while a read waits. (`abs` is the handler: a C
    function that takes the number and does nothing.)

    throws IoError: a program that does not start.
    """
    unsafe:
        signal(int32(14), dlsym(dlopen(ptr_at(0), int32(1)), "abs"))
        siginterrupt(int32(14), int32(1))
        alarm(uint32(1))
    var p = start_process(["sh", "-c", "sleep 2; echo late"])?
    print(p.stdout.read_line())
    print(p.wait())

def hung_up() throws IoError:
    """A terminal's text, then its end, through a File.

    throws IoError: a terminal that does not open.
    """
    unsafe:
        master = posix_openpt(int32(2))
        grantpt(master)
        unlockpt(master)
        name = ptsname(master)
        side = open_fd(name.to_str(strlen(name)), "r+")?
        var f = fdopen(int(master))?
        write_fd(side, "typed\n")?
        print(f.read_line())
        close_fd(side)?
        print(f.lines())

def main() throws IoError:
    """Both.

    throws IoError: what does not start or open.
    """
    interrupted()
    hung_up()
