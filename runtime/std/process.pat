# names: start_process run_process env_var set_env unset_env interrupt_process getuid pipe fdopen close_fd Process ProcessOutput
# calls: fs fmt
"""std.process for the compiled modes: child processes on pipes, and the
environment. A child's stdin, stdout and stderr are `File`s (std.fs):
`Process.send` writes to its stdin and flushes (a `write` alone stays
in the buffer), so a request sent then its answer read is one exchange. The C platform
layer starts the child (`pat_proc_spawn_fds`: posix_spawnp, the pipes,
close-on-exec in this process); a program that starts one ignores
SIGPIPE (a write to a child that ended is an IoError). A child gets its
three standard streams and the descriptors of `pass_fds`, nothing else
(Python's `close_fds`): `pipe`, `fdopen` and `close_fd` hand it one, a
single-use secret that the programs it starts in turn do not get."""

extern "C":
    fn __c_pat_proc_spawn_fds(args: str, cwd: str, env: str, keep: ptr[int], nkeep: int, out: ptr[int]) -> int
    fn __c_pat_proc_spawn_group(args: str, cwd: str, env: str, keep: ptr[int], nkeep: int, out: ptr[int]) -> int
    fn __c_pat_proc_communicate(pid: int, io: ptr[int], out: ptr[int]) -> int
    fn __c_pat_proc_wait_for(pid: int, ms: int) -> int
    fn __c_free(p: ptr[uint8])
    fn __c_pat_proc_wait(pid: int) -> int
    fn __c_pat_proc_poll(pid: int) -> int
    fn __c_pat_proc_kill(pid: int) -> int
    fn __c_pat_proc_interrupt(pid: int) -> int
    fn __c_fdopen(fd: int32, mode: str) -> ptr[uint8]
    fn __c_getenv(name: str) -> ptr[uint8]
    fn __c_setenv(name: str, value: str, overwrite: int32) -> int32
    fn __c_unsetenv(name: str) -> int32
    fn __c_strerror(e: int32) -> ptr[uint8]
    fn __c_strlen(s: ptr[uint8]) -> int
    fn __c_pat_getuid() -> int
    fn __c_pat_pipe(out: ptr[int]) -> int
    fn __c_pat_close_fd(fd: int) -> int
    fn __c_pat_fd_check(fd: int) -> int

class Process:
    """A child process.

    stdin: its standard input (write to it; `close` it to end its input).
    stdout: its standard output (read from it).
    stderr: its standard error.
    pid: its process id.
    status: its exit status once it ended (-2 before).
    """
    stdin: File
    stdout: File
    stderr: File
    pid: int
    private status: int = -2

    def send(self, text: str) -> Result[none, IoError]:
        """Write to its stdin and flush: the child reads it now (a plain
        `stdin.write` stays in the buffer until a flush).

        text: the text.
        returns: Ok, or the IoError of a failed write (the child ended).
        """
        match self.stdin.write(text):
            case Err(e):
                return Err(e)
            case Ok(_):
                __files_settle()
                return Ok(none)

    def kill(self):
        """End it (SIGKILL)."""
        unsafe:
            __c_pat_proc_kill(self.pid)

    def interrupt(self):
        """Send it SIGINT (`pat kernel` stops the cell it runs)."""
        interrupt_process(self.pid)

    def wait(var self) -> int:
        """Wait for it to end (its input closed first).

        returns: its exit status, or 128 + the signal that ended it.
        """
        self.stdin.close()
        if self.status == -2:
            unsafe:
                self.status = __c_pat_proc_wait(self.pid)
        return self.status

    def wait_timeout(var self, timeout: float) -> Option[int]:
        """Wait for it to end (its input closed first), at most `timeout`
        seconds (Python's `Popen.wait(timeout)`); it is not killed when
        the time runs out (`kill`, then `wait`).

        timeout: the seconds.
        returns: its exit status (128 + the signal that ended it), or
            None when it still runs.
        """
        self.stdin.close()
        if self.status == -2:
            unsafe:
                var st = __c_pat_proc_wait_for(self.pid, __proc_ms(timeout))
                if st == -2:
                    return None
                self.status = st
        return Some(self.status)

    def poll(var self) -> Option[int]:
        """Whether it ended, without waiting (Python's `Popen.poll`). A
        child that writes much must have its output read meanwhile (in a
        spawned task): a full pipe holds it until then.

        returns: its exit status (128 + the signal that ended it) once it
            ended, None while it runs.
        """
        if self.status == -2:
            unsafe:
                var st = __c_pat_proc_poll(self.pid)
                if st == -2:
                    return None
                self.status = st
        return Some(self.status)

def interrupt_process(pid: int):
    """Send a process SIGINT (by its id: a thread that does not own its
    `Process` interrupts it).

    pid: its process id.
    """
    unsafe:
        __c_pat_proc_interrupt(pid)

@clone
class ProcessOutput:
    """What a finished child gave.

    status: its exit status (128 + a signal's number when one ended it).
    out: its standard output.
    err: its standard error.
    """
    status: int
    out: str
    err: str

def __env_text(env: dict[str, str]) -> str:
    """The variables a child gets over this process's environment, as
    pat_proc_spawn reads them (`K=V` joined with \\x1f).

    env: the variables.
    returns: the text.
    """
    var parts: list[str] = []
    for k in env.keys():
        parts.append(k + "=" + env[k])
    return "\x1f".join(parts)

def __os_error(what: str, rc: int) -> IoError:
    """An IoError of an errno, as Rust's io::Error words it.

    what: what failed.
    rc: the errno.
    returns: `what: <strerror> (os error <rc>)`.
    """
    unsafe:
        var m = __c_strerror(int32(rc))
        var text = __str_make(m, __c_strlen(m))
        return IoError(f"{what}: {text} (os error {rc})")

def __proc_ms(timeout: float) -> int:
    """A time limit in whole milliseconds, rounded up.

    timeout: the seconds (0 or less: none).
    returns: the milliseconds (0: none).
    """
    if timeout <= 0.0:
        return 0
    var ms = int(timeout * 1000.0)
    if float(ms) < timeout * 1000.0:
        ms += 1
    return ms

def __proc_spawn(
    argv: list[str],
    cwd: str,
    env: dict[str, str],
    pass_fds: list[int],
    group: bool,
) -> Result[list[int], IoError]:
    """Start a program on three pipes (`start_process`, `run_process`).

    argv: the program and its arguments.
    cwd: its working directory ("": this one).
    env: variables set for it.
    pass_fds: descriptors it gets open.
    group: it leads a process group of its own.
    returns: its pid and the descriptors of its stdin, stdout and
        stderr, or an IoError.
    """
    if len(argv) == 0:
        return Err(IoError("start_process: no program"))
    for fd in pass_fds:
        if fd < 3:
            return Err(IoError(f"start {argv[0]}: pass_fds holds {fd}, a standard stream"))
    var joined = "\x1f".join(argv)
    unsafe:
        var out: ptr[int] = alloc(4)
        var keep: ptr[int] = alloc(len(pass_fds) + 1)
        for i in range(len(pass_fds)):
            keep[i] = pass_fds[i]
        var rc = 0
        if group:
            rc = __c_pat_proc_spawn_group(joined, cwd, __env_text(env), keep, len(pass_fds), out)
        else:
            rc = __c_pat_proc_spawn_fds(joined, cwd, __env_text(env), keep, len(pass_fds), out)
        keep.free()
        if rc != 0:
            out.free()
            return Err(__os_error(f"start {argv[0]}", rc))
        var r = [out[0], out[1], out[2], out[3]]
        out.free()
        return Ok(r)

def start_process(
    argv: list[str],
    cwd: str = "",
    env: dict[str, str] = {},
    pass_fds: list[int] = [],
) -> Result[Process, IoError]:
    """Start a program (found on PATH when its name has no slash), its
    stdin, stdout and stderr on pipes.

    argv: the program and its arguments.
    cwd: its working directory ("": this one).
    env: variables set for it, over this process's environment (which
        it gets as a whole; the program is found on this process's PATH).
    pass_fds: descriptors of this process the child gets open, under
        the same numbers (Python's `pass_fds`); it gets no other besides
        its stdin, stdout and stderr.
    returns: the child, or an IoError (`start x: No such file or
        directory (os error 2)`; `start x: Bad file descriptor (os error
        9)` for a descriptor of pass_fds that is not open; a descriptor
        under 3, a standard stream, is refused).
    """
    match __proc_spawn(argv, cwd, env, pass_fds, false):
        case Err(e):
            return Err(e)
        case Ok(w):
            unsafe:
                return Ok(
                    Process(
                        __file_of(__c_fdopen(int32(w[1]), "w")),
                        __file_of(__c_fdopen(int32(w[2]), "r")),
                        __file_of(__c_fdopen(int32(w[3]), "r")),
                        w[0],
                    ),
                )

def __proc_text(addr: int, n: int) -> str:
    """A child's output pat_proc_communicate gathered, its buffer freed.

    addr: the buffer's address (0 for none).
    n: its length.
    returns: the text (ill-formed UTF-8 replaced).
    """
    if addr == 0:
        return ""
    unsafe:
        var p: ptr[uint8] = ptr_at(addr)
        var t = __str_make_lossy(p, n)
        __c_free(p)
        return t

def run_process(
    argv: list[str],
    input: str = "",
    cwd: str = "",
    env: dict[str, str] = {},
    pass_fds: list[int] = [],
    timeout: float = 0.0,
) -> Result[ProcessOutput, IoError]:
    """Run a program to its end: `input` on its stdin, its stdout and
    stderr read as they come (Python's `subprocess.run` with
    `capture_output`).

    argv: the program and its arguments.
    input: its standard input (what it leaves unread is dropped).
    cwd: its working directory ("": this one).
    env: variables set for it, over this process's environment.
    pass_fds: descriptors the child gets open, under the same numbers
        (as `start_process`).
    timeout: the seconds it may run (0: no limit). The child then leads
        a process group of its own, killed whole (SIGKILL) when the time
        runs out: what it started ends with it.
    returns: its status and outputs, or an IoError (`run x: timed out
        after 2.5 s`; the child is reaped, its pipes closed).
    """
    var ms = __proc_ms(timeout)
    match __proc_spawn(argv, cwd, env, pass_fds, ms > 0):
        case Err(e):
            return Err(e)
        case Ok(w):
            var n = input.byte_len()
            unsafe:
                var text: ptr[uint8] = alloc(n + 1)
                for i in range(n):
                    text[i] = input.byte(i)
                var io: ptr[int] = alloc(7)
                io[0] = w[1]
                io[1] = w[2]
                io[2] = w[3]
                io[3] = text.addr()
                io[4] = n
                io[5] = ms
                io[6] = 1 if ms > 0 else 0
                var out: ptr[int] = alloc(5)
                var rc = __c_pat_proc_communicate(w[0], io, out)
                text.free()
                io.free()
                var status = out[0]
                var stdout = __proc_text(out[1], out[2])
                var stderr = __proc_text(out[3], out[4])
                out.free()
                if rc == -1:
                    return Err(IoError(f"run {argv[0]}: timed out after {timeout} s"))
                if rc != 0:
                    return Err(__os_error(f"run {argv[0]}", rc))
                return Ok(ProcessOutput(status, stdout, stderr))

def getuid() -> int:
    """This process's real user id (Python's `os.getuid`).

    returns: the uid.
    """
    unsafe:
        return __c_pat_getuid()

def pipe() -> Result[(int, int), IoError]:
    """A pipe (Python's `os.pipe`): what is written to its write end is
    read from its read end. Both descriptors are close-on-exec: a child
    gets one only through `pass_fds`.

    returns: the read end and the write end, or an IoError (too many
        open files).
    """
    unsafe:
        var out: ptr[int] = alloc(2)
        var rc = __c_pat_pipe(out)
        var r = out[0]
        var w = out[1]
        out.free()
        if rc != 0:
            return Err(__os_error("pipe", rc))
        return Ok((r, w))

def fdopen(fd: int, mode: str = "r") -> Result[File, IoError]:
    """A File over an open descriptor (Python's `os.fdopen`): a pipe's
    end, or a descriptor this process was given by its parent's
    `pass_fds`. The File owns it from then on: closing the File closes
    it.

    fd: the descriptor.
    mode: "r" to read, "w" to write.
    returns: the File, or an IoError (`fdopen 5: Bad file descriptor
        (os error 9)` for one that is not open).
    Another mode is a fault (a panic).
    """
    if mode != "r" and mode != "w":
        panic("TypeError: unknown fdopen mode `" + mode + "`")
    if fd < 0:
        return Err(__os_error(f"fdopen {fd}", 9))
    unsafe:
        var rc = __c_pat_fd_check(fd)
        if rc != 0:
            return Err(__os_error(f"fdopen {fd}", rc))
        var f = __c_fdopen(int32(fd), mode)
        if f.is_null():
            return Err(IoError(f"fdopen {fd}: cannot open it with mode {mode}"))
        return Ok(__file_of(f))

def close_fd(fd: int) -> Result[none, IoError]:
    """Close a descriptor (Python's `os.close`): the parent's copy of a
    pipe's end it passed to a child, so that the child alone holds it.

    fd: the descriptor.
    returns: Ok, or an IoError (`close_fd 5: Bad file descriptor (os
        error 9)` for one that is not open).
    """
    unsafe:
        var rc = __c_pat_close_fd(fd)
        if rc != 0:
            return Err(__os_error(f"close_fd {fd}", rc))
        return Ok(none)

def env_var(name: str) -> Option[str]:
    """An environment variable.

    name: its name.
    returns: its value, or None when it is not set.
    """
    unsafe:
        var v = __c_getenv(name)
        if v.is_null():
            return None
        return Some(__str_make_lossy(v, __c_strlen(v)))

def set_env(name: str, value: str):
    """Set an environment variable of this process (the children it starts
    from then on get it too; `start_process`'s `env` sets one for a single
    child). Set it before starting threads that read the environment: the
    C library's environment is not guarded against a concurrent change.

    name: its name.
    value: its value.
    An empty name, or one holding `=` or a NUL, is a fault (a panic).
    """
    if name == "" or name.contains("=") or name.contains("\0") or value.contains("\0"):
        panic("set_env: bad name or value for `" + name + "`")
    unsafe:
        __c_setenv(name, value, int32(1))

def unset_env(name: str):
    """Remove an environment variable of this process (nothing when it is
    not set).

    name: its name.
    An empty name, or one holding `=` or a NUL, is a fault (a panic).
    """
    if name == "" or name.contains("=") or name.contains("\0"):
        panic("unset_env: bad name `" + name + "`")
    unsafe:
        __c_unsetenv(name)
