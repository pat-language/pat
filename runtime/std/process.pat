# names: start_process run_process env_var set_env unset_env interrupt_process getuid pipe fdopen close_fd Process ProcessOutput
# names: poll_fds read_fd read_fd_bytes write_fd write_fd_bytes set_blocking socketpair open_fd read_at write_at
# names: listen_unix_fd connect_unix_fd accept_fd exe_path getpid setsid signal_process process_exists
# calls: fs fmt names
"""std.process for the compiled modes: child processes on pipes, and the
environment. A child's stdin, stdout and stderr are `File`s (std.fs):
`Process.send` writes to its stdin and flushes (a `write` alone stays
in the buffer), so a request sent then its answer read is one exchange. The C platform
layer starts the child (`pat_proc_spawn_fds`: posix_spawnp, the pipes,
close-on-exec in this process); a program that starts one ignores
SIGPIPE (a write to a child that ended is an IoError), and the child has
its default. A child gets its
three standard streams and the descriptors of `pass_fds`, nothing else
(Python's `close_fds`): `pipe`, `fdopen` and `close_fd` hand it one, a
single-use secret that the programs it starts in turn do not get.

A start with files does, in this order: each file is checked, and an input
file goes back to where this process stopped reading it (`__proc_files`);
the arguments are checked, what this process wrote is sent, and the child
starts (`__proc_spawn`; on pipes alone it is the same). When it does not
start, the pipes made for it are closed and this process goes on with its
files: nothing is lost, and the input is read again from the file.
"""

extern "C":
    fn __c_pat_proc_spawn_fds(args: ptr[uint8], cwd: str, env: ptr[uint8], keep: ptr[int], nkeep: int, out: ptr[int]) -> int
    fn __c_pat_proc_spawn_group(args: ptr[uint8], cwd: str, env: ptr[uint8], keep: ptr[int], nkeep: int, out: ptr[int]) -> int
    fn __c_pat_proc_start(args: ptr[uint8], count: int, io: ptr[int]) -> int
    fn __c_pat_proc_start_piped(args: ptr[uint8], count: int, io: ptr[int]) -> int
    fn __c_pat_proc_open(args: ptr[uint8], count: int, io: ptr[int]) -> int
    fn __c_pat_proc_communicate(pid: int, io: ptr[int], out: ptr[int]) -> int
    fn __c_pat_proc_wait_for(pid: int, ms: int) -> int
    fn __c_free(p: ptr[uint8])
    fn __c_pat_proc_wait(pid: int) -> int
    fn __c_pat_proc_poll(pid: int) -> int
    fn __c_pat_proc_kill(pid: int) -> int
    fn __c_pat_proc_interrupt(pid: int) -> int
    fn __c_pat_fdopen(fd: int, mode: str) -> ptr[uint8]
    fn __c_getenv(name: str) -> ptr[uint8]
    fn __c_setenv(name: str, value: str, overwrite: int32) -> int32
    fn __c_unsetenv(name: str) -> int32
    fn __c_strerror(e: int32) -> ptr[uint8]
    fn __c_strlen(s: ptr[uint8]) -> int
    fn __c_pat_getuid() -> int
    fn __c_pat_pipe(out: ptr[int]) -> int
    fn __c_pat_close_fd(fd: int) -> int
    fn __c_pat_fd_check(fd: int) -> int
    fn __c_pat_fd_poll(fds: ptr[int], want: ptr[int], n: int, timeout_ms: int) -> int
    fn __c_pat_fd_read(fd: int, buf: ptr[uint8], n: int) -> int
    fn __c_pat_fd_write(fd: int, p: ptr[uint8], n: int) -> int
    fn __c_pat_fd_set_blocking(fd: int, blocking: int) -> int
    fn __c_pat_fd_socketpair(out: ptr[int]) -> int
    fn __c_pat_fd_open(path: str, how: int, perm: int, follow: int) -> int
    fn __c_pat_fd_pread(fd: int, buf: ptr[uint8], n: int, off: int) -> int
    fn __c_pat_fd_pwrite(fd: int, p: ptr[uint8], n: int, off: int) -> int
    fn __c_pat_fd_listen_unix(path: str) -> int
    fn __c_pat_fd_connect_unix(path: str) -> int
    fn __c_pat_fd_accept(fd: int) -> int
    fn __c_pat_proc_exe_path(buf: ptr[uint8], n: int) -> int
    fn __c_pat_proc_getpid() -> int
    fn __c_pat_proc_setsid() -> int
    fn __c_pat_proc_signal(pid: int, sig: int) -> int

class Process:
    """A child process. A stream that is this process's own (`pipes =
    false`) or a file given to `start_process` has no pipe: `send`, or an
    operation on `stdin`, `stdout` or `stderr` other than `close`, panics
    there (RuntimeError). `wait`, `poll`, `kill` and the others are the
    same.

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
                return self.stdin.__flushed()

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

def __proc_texts(parts: list[str]) -> str:
    """Strings one after the other, each ended by a NUL: a child's
    arguments, or its variables, as the C platform layer reads them
    (std.process, std.pty).

    parts: the strings (none holds a NUL).
    returns: the text.
    """
    var text = ""
    for p in parts:
        text += p
        text += "\0"
    return text

def __proc_refused(argv: list[str], cwd: str, env: dict[str, str]) -> Option[str]:
    """Why a child cannot be given what it is started with, which C's
    strings carry: a NUL ends one, and a variable's name ends at its `=`.

    argv: the program and its arguments.
    cwd: its working directory.
    env: its variables.
    returns: the reason, or None.
    """
    for i, a in enumerate(argv):
        if a.contains("\0"):
            return Some("the program's name holds a NUL" if i == 0 else f"argument {i} holds a NUL")
    if cwd.contains("\0"):
        return Some("cwd holds a NUL")
    for k, v in env.items():
        if k.contains("\0"):
            return Some("a variable's name in env holds a NUL")
        if k == "" or k.contains("="):
            return Some(f"bad name for a variable of env: `{k}`")
        if v.contains("\0"):
            return Some(f"the value of `{k}` in env holds a NUL")
    return None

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
    streams: list[int],
    group: bool,
) -> Result[list[int], IoError]:
    """Start a program (`start_process`, `run_process`).

    argv: the program and its arguments.
    cwd: its working directory ("": this one).
    env: variables set for it.
    pass_fds: descriptors it gets open.
    streams: what its stdin, stdout and stderr are: -1 a pipe, -4096
        this process's own, else a file's descriptor.
    group: it leads a process group of its own.
    returns: its pid and the descriptors of its stdin, stdout and
        stderr (-1 for one without a pipe), or an IoError.
    """
    if len(argv) == 0:
        return Err(IoError("start_process: no program"))
    for fd in pass_fds:
        if fd < 3:
            return Err(IoError(f"start {argv[0]}: pass_fds holds {fd}, a standard stream"))
    match __proc_refused(argv, cwd, env):
        case Some(why):
            return Err(IoError("start_process: " + why))
        case None:
            pass
    var args = __proc_texts(argv)
    var vars = __proc_texts([f"{k}={v}" for k, v in env.items()])
    __files_settle()
    unsafe:
        var out: ptr[int] = alloc(5)
        out[0] = len(argv)
        out[1] = len(env)
        for i in range(3):
            out[2 + i] = streams[i]
        var keep: ptr[int] = alloc(len(pass_fds) + 1)
        for i in range(len(pass_fds)):
            keep[i] = pass_fds[i]
        var rc = 0
        if group:
            rc = __c_pat_proc_spawn_group(
                args.text_ptr(),
                cwd,
                vars.text_ptr(),
                keep,
                len(pass_fds),
                out,
            )
        else:
            rc = __c_pat_proc_spawn_fds(
                args.text_ptr(),
                cwd,
                vars.text_ptr(),
                keep,
                len(pass_fds),
                out,
            )
        keep.free()
        if rc != 0:
            out.free()
            return Err(__os_error(f"start {argv[0]}", rc))
        var r = [out[0], out[1], out[2], out[3]]
        out.free()
        return Ok(r)

def __proc_files(stdin: File, stdout: File, stderr: File, other: int) -> Result[list[int], IoError]:
    """The files given to a child, checked, and its input put back to where
    this process stopped reading it. (What this process wrote is sent
    where the child starts; a write that fails is an error of its own
    file, reported there.)

    stdin: the file it reads.
    stdout: the file it writes.
    stderr: the file its errors go to.
    other: what a stream without a file is: -1 a pipe, -4096 this
        process's own.
    returns: `__proc_spawn`'s `streams`, or an IoError: a file that it
        cannot have, or one that does not go back.
    """
    var streams: list[int] = []
    var names = ["stdin", "stdout", "stderr"]
    for no in [
        __file_number(stdin, false),
        __file_number(stdout, true),
        __file_number(stderr, true),
    ]:
        var name = names[len(streams)]
        if no == -1:
            streams.append(other)
        elif no >= 0 or no == -4096:
            streams.append(no)
        else:
            var why = "is a closed file"
            if no == -3:
                why = "is not open for " + ("reading" if name == "stdin" else "writing")
            elif no == -5:
                why = "is a process's stream that has no pipe"
            return Err(IoError(f"start_process: {name} {why}"))
    if streams != [-1, -1, -1]:
        var e = __file_back(stdin)
        if e != 0:
            return Err(__os_error("start_process: stdin", e))
    return Ok(streams)

def __proc_unpiped(f: File) -> File:
    """A `Process`'s stream that has no pipe.

    f: the file given for it, or `__proc_not_given()`.
    returns: the stream, which can only be closed.
    """
    return __file_none(2 if __file_number(f, false) == -1 else 3)

def __proc_without_pipes(pid: int, stdin: File, stdout: File, stderr: File) -> Process:
    """A child without pipes that runs.

    pid: its process id.
    stdin: the file it reads, or `__proc_not_given()`.
    stdout: the file it writes, or that.
    stderr: the file its errors go to, or that.
    returns: it.
    """
    return Process(__proc_unpiped(stdin), __proc_unpiped(stdout), __proc_unpiped(stderr), pid)

def __proc_not_given() -> File:
    """What a file parameter of `start_process` is without an argument.

    returns: it.
    """
    return __file_none(4)

def __proc_piped(fd: int, mode: str, f: File) -> File:
    """A stream of a `Process`: this process's end of its pipe, or what
    stands for it.

    fd: the end's descriptor, -1 without a pipe.
    mode: "r" to read it, "w" to write it.
    f: the file given for the stream, or `__proc_not_given()`.
    returns: the stream.
    """
    if fd < 0:
        return __proc_unpiped(f)
    unsafe:
        return __file_of(__c_pat_fdopen(fd, mode))

def __start_process_shared(
    argv: list[str],
    cwd: str,
    env: dict[str, str],
    pass_fds: list[int],
    stdin: File,
    stdout: File,
    stderr: File,
) -> Result[Process, IoError]:
    """`start_process(..., pipes = false)`: a program on the files given
    and, for the others, this process's stdin, stdout and stderr.

    argv: the program and its arguments.
    cwd: its working directory ("": this one).
    env: variables set for it.
    pass_fds: descriptors it gets open.
    stdin: the file it reads, or `__proc_not_given()`.
    stdout: the file it writes, or that.
    stderr: the file its errors go to, or that.
    returns: the child, or an IoError.
    """
    match __proc_files(stdin, stdout, stderr, -4096):
        case Err(e):
            return Err(e)
        case Ok(streams):
            match __proc_spawn(argv, cwd, env, pass_fds, streams, false):
                case Err(e):
                    return Err(e)
                case Ok(w):
                    return Ok(__proc_without_pipes(w[0], stdin, stdout, stderr))

def __start_process_alone(
    argv: list[str],
    stdin: File,
    stdout: File,
    stderr: File,
) -> Result[Process, IoError]:
    """`start_process(argv, pipes = false)`, with files or not
    (src/mir_lib.rs).

    argv: the program and its arguments.
    stdin: the file it reads, or `__proc_not_given()`.
    stdout: the file it writes, or that.
    stderr: the file its errors go to, or that.
    returns: the child, or an IoError.
    """
    if len(argv) == 0:
        return Err(IoError("start_process: no program"))
    match __proc_refused(argv, "", {}):
        case Some(why):
            return Err(IoError("start_process: " + why))
        case None:
            pass
    var streams: list[int] = []
    match __proc_files(stdin, stdout, stderr, -4096):
        case Err(e):
            return Err(e)
        case Ok(s):
            streams = s
    var args = __proc_texts(argv)
    __files_settle()
    unsafe:
        var io: ptr[int] = alloc(3)
        for i in range(3):
            io[i] = streams[i]
        var rc = __c_pat_proc_start(args.text_ptr(), len(argv), io)
        var pid = io[0]
        io.free()
        if rc != 0:
            return Err(__os_error(f"start {argv[0]}", rc))
        return Ok(__proc_without_pipes(pid, stdin, stdout, stderr))

def __proc_open(argv: list[str], streams: list[int], open: bool) -> Result[list[int], IoError]:
    """Start a program that is given its arguments and its streams alone.

    argv: the program and its arguments.
    streams: what its stdin, stdout and stderr are, as for
        `__proc_spawn`.
    open: this process's ends of the pipes as C streams (0 without a
        pipe), not descriptors (-1).
    returns: its pid and those ends, or an IoError.
    """
    if len(argv) == 0:
        return Err(IoError("start_process: no program"))
    match __proc_refused(argv, "", {}):
        case Some(why):
            return Err(IoError("start_process: " + why))
        case None:
            pass
    var args = __proc_texts(argv)
    __files_settle()
    unsafe:
        var io: ptr[int] = alloc(4)
        for i in range(3):
            io[i] = streams[i]
        var rc = 0
        if open:
            rc = __c_pat_proc_open(args.text_ptr(), len(argv), io)
        else:
            rc = __c_pat_proc_start_piped(args.text_ptr(), len(argv), io)
        var r = [io[0], io[1], io[2], io[3]]
        io.free()
        if rc != 0:
            return Err(__os_error(f"start {argv[0]}", rc))
        return Ok(r)

def __proc_stream(stream: int, f: File) -> File:
    """A stream of a `Process` that `__proc_open` started.

    stream: the C stream, 0 without a pipe.
    f: the file given for it, or `__proc_not_given()`.
    returns: the stream.
    """
    if stream == 0:
        return __proc_unpiped(f)
    unsafe:
        return __file_of(ptr_at(stream))

def __start_process_plain(
    argv: list[str],
    pipes: bool,
    stdin: File,
    stdout: File,
    stderr: File,
) -> Result[Process, IoError]:
    """`start_process` without a directory, variables or descriptors
    (src/mir_lib.rs).

    argv: the program and its arguments.
    pipes: a stream without a file is a pipe, not this process's own.
    stdin: the file it reads, or `__proc_not_given()`.
    stdout: the file it writes, or that.
    stderr: the file its errors go to, or that.
    returns: the child, or an IoError.
    """
    match __proc_files(stdin, stdout, stderr, -1 if pipes else -4096):
        case Err(e):
            return Err(e)
        case Ok(streams):
            match __proc_open(argv, streams, true):
                case Err(e):
                    return Err(e)
                case Ok(w):
                    return Ok(
                        Process(
                            __proc_stream(w[1], stdin),
                            __proc_stream(w[2], stdout),
                            __proc_stream(w[3], stderr),
                            w[0],
                        ),
                    )

def start_process(
    argv: list[str],
    cwd: str = "",
    env: dict[str, str] = {},
    pass_fds: list[int] = [],
    pipes: bool = true,
    stdin: File = __proc_not_given(),
    stdout: File = __proc_not_given(),
    stderr: File = __proc_not_given(),
) -> Result[Process, IoError]:
    """Start a program (found on PATH when its name has no slash), its
    stdin, stdout and stderr on pipes, this process's own, or files.

    argv: the program and its arguments.
    cwd: its working directory ("": this one).
    env: variables set for it, over this process's environment (which
        it gets as a whole; the program is found on this process's PATH).
    pass_fds: descriptors of this process the child gets open, under
        the same numbers (Python's `pass_fds`); it gets no other besides
        its stdin, stdout and stderr.
    pipes: with false the child reads and writes where this process does
        (a terminal, a file): what was printed before is written first,
        and the `Process` has no `stdin`, `stdout` or `stderr` to use.
    stdin: an open file the child reads, whatever `pipes` says, from
        where this process stopped reading it; the `Process` has no
        `stdin` to use.
    stdout: an open file the child writes, after what this process wrote
        there; it stays this process's, whose next write comes after the
        child's.
    stderr: the same for its errors; the same file as `stdout` holds
        both in the order they were written.
    returns: the child, or an IoError (`start x: No such file or
        directory (os error 2)`; `start x: Bad file descriptor (os error
        9)` for a descriptor of pass_fds that is not open; a descriptor
        under 3, a standard stream, is refused; `start_process: stdout is
        not open for writing`; `start_process: stdin is a closed file`).
    """
    if not pipes:
        return __start_process_shared(argv, cwd, env, pass_fds, stdin, stdout, stderr)
    match __proc_files(stdin, stdout, stderr, -1):
        case Err(e):
            return Err(e)
        case Ok(streams):
            match __proc_spawn(argv, cwd, env, pass_fds, streams, false):
                case Err(e):
                    return Err(e)
                case Ok(w):
                    return Ok(
                        Process(
                            __proc_piped(w[1], "w", stdin),
                            __proc_piped(w[2], "r", stdout),
                            __proc_piped(w[3], "r", stderr),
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

def __proc_exchange(
    name: str,
    w: list[int],
    input: str,
    timeout: float,
) -> Result[ProcessOutput, IoError]:
    """`run_process` once the child runs, on three pipes.

    name: the program.
    w: its pid and the descriptors of its stdin, stdout and stderr,
        closed here.
    input: its standard input.
    timeout: the seconds it may run (0: no limit), a child that leads its
        process group.
    returns: its status and outputs, or an IoError.
    """
    var ms = __proc_ms(timeout)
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
            return Err(IoError(f"run {name}: timed out after {timeout} s"))
        if rc != 0:
            return Err(__os_error(f"run {name}", rc))
        return Ok(ProcessOutput(status, stdout, stderr))

def __run_process_plain(argv: list[str], input: str) -> Result[ProcessOutput, IoError]:
    """`run_process` without a directory, variables, descriptors or a time
    limit (src/mir_lib.rs).

    argv: the program and its arguments.
    input: its standard input.
    returns: its status and outputs, or an IoError.
    """
    match __proc_open(argv, [-1, -1, -1], false):
        case Err(e):
            return Err(e)
        case Ok(w):
            return __proc_exchange(argv[0], w, input, 0.0)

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
    match __proc_spawn(argv, cwd, env, pass_fds, [-1, -1, -1], __proc_ms(timeout) > 0):
        case Err(e):
            return Err(e)
        case Ok(w):
            return __proc_exchange(argv[0], w, input, timeout)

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
        var f = __c_pat_fdopen(fd, mode)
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
    returns: its value, or None when it is not set (a name that holds a
        NUL is no variable's).
    """
    if __name_holds_nul(name):
        return None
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

def __fd_again(e: int) -> bool:
    """Whether an errno means "not now": nothing to read yet, no room to
    write yet, or a signal arrived (EAGAIN: 35 on macOS and the BSDs, 11
    on Linux, 10035 on Windows; EINTR: 4 on all but Windows).

    e: the errno.
    returns: whether it does.
    """
    return e == 35 or e == 11 or e == 4 or e == 10035

def poll_fds(
    read: list[int],
    write: list[int],
    timeout: float = -1.0,
) -> Result[(list[int], list[int]), IoError]:
    """Wait until some descriptors are ready (Python's `select.select`, by
    `poll`: any descriptor number): those of `read` to be read, those of
    `write` to be written. A descriptor with an error, whose other end
    hung up, or that is not open counts as ready: the read or write then
    reports it. A negative descriptor is left out.

    read: the descriptors to read.
    write: the descriptors to write.
    timeout: the most seconds to wait (0: none, a look; negative: no
        limit). Empty lists make it a sleep.
    returns: the ready descriptors of `read` and of `write`, in their
        order (both empty at the timeout, or when a signal ended the
        wait), or an IoError.
    """
    var n = len(read) + len(write)
    var ms = -1
    if timeout >= 0.0:
        ms = __proc_ms(timeout)
    unsafe:
        var fds: ptr[int] = alloc(n + 1)
        var want: ptr[int] = alloc(n + 1)
        for i in range(len(read)):
            fds[i] = read[i]
            want[i] = 1
        for i in range(len(write)):
            fds[len(read) + i] = write[i]
            want[len(read) + i] = 2
        var r = __c_pat_fd_poll(fds, want, n, ms)
        var ready_r: list[int] = []
        var ready_w: list[int] = []
        for i in range(len(read)):
            if want[i] != 0:
                ready_r.append(read[i])
        for i in range(len(write)):
            if want[len(read) + i] != 0:
                ready_w.append(write[i])
        fds.free()
        want.free()
        if r < 0:
            return Err(__os_error("poll", -r))
        return Ok((ready_r, ready_w))

def read_fd(fd: int, n: int) -> Result[Option[str], IoError]:
    """Read at most `n` bytes from a descriptor (Python's `os.read`), as
    text: ill-formed UTF-8 replaced by U+FFFD, a character cut at the
    end of the read included (`read_fd_bytes` keeps the bytes as they
    are).

    fd: the descriptor.
    n: the most bytes to read (at most 16 MiB a call).
    returns: Some(the text), "" at the end of the stream; None when a
        non-blocking descriptor has nothing yet (or a signal arrived);
        or an IoError.
    """
    var size = (16777216 if n > 16777216 else n) if n > 0 else 1
    unsafe:
        var buf: ptr[uint8] = alloc(size)
        var r = __c_pat_fd_read(fd, buf, size)
        if r < 0:
            buf.free()
            if __fd_again(-r):
                return Ok(None)
            return Err(__os_error(f"read_fd {fd}", -r))
        var s = __str_make_lossy(buf, r)
        buf.free()
        return Ok(Some(s))

def read_fd_bytes(fd: int, n: int) -> Result[Option[list[uint8]], IoError]:
    """Read at most `n` bytes from a descriptor (Python's `os.read`), as
    they are.

    fd: the descriptor.
    n: the most bytes to read (at most 16 MiB a call).
    returns: Some(the bytes), [] at the end of the stream; None when a
        non-blocking descriptor has nothing yet (or a signal arrived);
        or an IoError.
    """
    var size = (16777216 if n > 16777216 else n) if n > 0 else 1
    unsafe:
        var buf: ptr[uint8] = alloc(size)
        var r = __c_pat_fd_read(fd, buf, size)
        if r < 0:
            buf.free()
            if __fd_again(-r):
                return Ok(None)
            return Err(__os_error(f"read_fd {fd}", -r))
        var out: list[uint8] = []
        for i in range(r):
            out.append(buf[i])
        buf.free()
        return Ok(Some(out))

def write_fd(fd: int, s: str, start: int = 0) -> Result[Option[int], IoError]:
    """Write the bytes of a text from a byte offset, as many as the
    descriptor takes now (Python's `os.write`): a later call goes on
    from `start` + the count. A write to a pipe or socket whose reader
    is gone is an IoError (EPIPE): the program ignores SIGPIPE from its
    first call.

    fd: the descriptor.
    s: the text.
    start: the first byte to write.
    returns: Some(how many bytes were written); None when a
        non-blocking descriptor is full (or a signal arrived); or an
        IoError.
    A `start` outside the text is a fault (a panic).
    """
    var n = s.byte_len()
    if start < 0 or start > n:
        panic(f"IndexError: write_fd: start {start} outside a text of {n} bytes")
    unsafe:
        var r = __c_pat_fd_write(fd, s.text_ptr().offset(start), n - start)
        if r < 0:
            if __fd_again(-r):
                return Ok(None)
            return Err(__os_error(f"write_fd {fd}", -r))
        return Ok(Some(r))

def write_fd_bytes(fd: int, b: list[uint8], start: int = 0) -> Result[Option[int], IoError]:
    """Write bytes from an offset, as many as the descriptor takes now
    (Python's `os.write`), as `write_fd`.

    fd: the descriptor.
    b: the bytes.
    start: the first byte to write.
    returns: Some(how many bytes were written); None when a
        non-blocking descriptor is full (or a signal arrived); or an
        IoError.
    A `start` outside the bytes is a fault (a panic).
    """
    var n = len(b)
    if start < 0 or start > n:
        panic(f"IndexError: write_fd_bytes: start {start} outside {n} bytes")
    unsafe:
        var buf: ptr[uint8] = alloc(n - start + 1)
        for i in range(n - start):
            buf[i] = b[start + i]
        var r = __c_pat_fd_write(fd, buf, n - start)
        buf.free()
        if r < 0:
            if __fd_again(-r):
                return Ok(None)
            return Err(__os_error(f"write_fd {fd}", -r))
        return Ok(Some(r))

def set_blocking(fd: int, blocking: bool) -> Result[none, IoError]:
    """Make a descriptor blocking or not (Python's `os.set_blocking`): a
    read or write of a non-blocking one answers at once.

    fd: the descriptor.
    blocking: false for non-blocking.
    returns: Ok, or an IoError (`set_blocking 9: Bad file descriptor (os
        error 9)`).
    """
    unsafe:
        var rc = __c_pat_fd_set_blocking(fd, 1 if blocking else 0)
        if rc != 0:
            return Err(__os_error(f"set_blocking {fd}", rc))
        return Ok(none)

def socketpair() -> Result[(int, int), IoError]:
    """Two connected Unix domain stream sockets (Python's
    `socket.socketpair`): what is written to either is read from the
    other. Both are close-on-exec and blocking.

    returns: the two descriptors, or an IoError (too many open files).
    """
    unsafe:
        var out: ptr[int] = alloc(2)
        var rc = __c_pat_fd_socketpair(out)
        var a = out[0]
        var b = out[1]
        out.free()
        if rc != 0:
            return Err(__os_error("socketpair", rc))
        return Ok((a, b))

def open_fd(
    path: str,
    mode: str = "r",
    perm: int = 0o600,
    follow: bool = true,
) -> Result[int, IoError]:
    """Open a file as a descriptor (Python's `os.open`), for `read_at`
    and `write_at`. Close-on-exec; `close_fd` closes it.

    path: the file.
    mode: "r" to read; "r+" to read and write an existing file (never
        truncated); "x" to create a new file and write it (an existing
        path, a link included, is an IoError).
    perm: the permission bits of a file "x" creates (the umask applies).
    follow: false refuses a symbolic link as the path's last component
        (an IoError, ELOOP).
    returns: the descriptor, or an IoError (`open_fd x: No such file or
        directory (os error 2)`).
    Another mode is a fault (a panic).
    """
    var how = 0
    if mode == "r+":
        how = 1
    elif mode == "x":
        how = 2
    elif mode != "r":
        panic("TypeError: unknown open_fd mode `" + mode + "`")
    if __name_holds_nul(path):
        return Err(__nul_error("open_fd", path))
    unsafe:
        var fd = __c_pat_fd_open(path, how, perm, 1 if follow else 0)
        if fd < 0:
            return Err(__os_error(f"open_fd {path}", -fd))
        return Ok(fd)

def read_at(fd: int, offset: int, n: int) -> Result[list[uint8], IoError]:
    """Read at most `n` bytes of a file at an offset (Python's
    `os.pread`), the descriptor's own position left alone.

    fd: the descriptor.
    offset: where to read.
    n: the most bytes to read (at most 16 MiB a call).
    returns: the bytes ([] at the end of the file), or an IoError.
    """
    var size = (16777216 if n > 16777216 else n) if n > 0 else 1
    unsafe:
        var buf: ptr[uint8] = alloc(size)
        var r = __c_pat_fd_pread(fd, buf, size, offset)
        if r < 0:
            buf.free()
            return Err(__os_error(f"read_at {fd}", -r))
        var out: list[uint8] = []
        for i in range(r):
            out.append(buf[i])
        buf.free()
        return Ok(out)

def write_at(fd: int, b: list[uint8], offset: int) -> Result[none, IoError]:
    """Write all of the bytes at an offset of a file (Python's
    `os.pwrite`, repeated until all are written), the descriptor's own
    position left alone.

    fd: the descriptor.
    b: the bytes.
    offset: where to write them.
    returns: Ok, or an IoError (the disk is full).
    """
    var n = len(b)
    unsafe:
        var buf: ptr[uint8] = alloc(n + 1)
        for i in range(n):
            buf[i] = b[i]
        var rc = __c_pat_fd_pwrite(fd, buf, n, offset)
        buf.free()
        if rc != 0:
            return Err(__os_error(f"write_at {fd}", rc))
        return Ok(none)

def listen_unix_fd(path: str) -> Result[int, IoError]:
    """A Unix domain stream socket bound at a path and listening, as a
    descriptor (std.net's `listen_unix` gives a `Listener` for async
    code): non-blocking, so `accept_fd` answers at once; close-on-exec.

    path: the socket's path (an existing one is an IoError: remove a
        stale one first).
    returns: the descriptor, or an IoError (`listen_unix_fd p: Address
        already in use (os error 48)`).
    """
    if __name_holds_nul(path):
        return Err(__nul_error("listen_unix_fd", path))
    unsafe:
        var fd = __c_pat_fd_listen_unix(path)
        if fd < 0:
            return Err(__os_error(f"listen_unix_fd {path}", -fd))
        return Ok(fd)

def connect_unix_fd(path: str) -> Result[int, IoError]:
    """A Unix domain stream socket connected to a path, as a descriptor:
    blocking, close-on-exec.

    path: the listening socket's path.
    returns: the descriptor, or an IoError (no such file, or connection
        refused: nothing listens there).
    """
    if __name_holds_nul(path):
        return Err(__nul_error("connect_unix_fd", path))
    unsafe:
        var fd = __c_pat_fd_connect_unix(path)
        if fd < 0:
            return Err(__os_error(f"connect_unix_fd {path}", -fd))
        return Ok(fd)

def accept_fd(fd: int) -> Result[Option[int], IoError]:
    """The next connection of a listening socket (`listen_unix_fd`), as a
    descriptor: blocking, close-on-exec.

    fd: the listening socket.
    returns: Some(the connection); None when none waits (a
        non-blocking listener), or a connection was aborted before it
        was taken; or an IoError.
    """
    unsafe:
        var c = __c_pat_fd_accept(fd)
        if c < 0:
            # ECONNABORTED: 53 on macOS and the BSDs, 103 on Linux
            if __fd_again(-c) or -c == 53 or -c == 103:
                return Ok(None)
            return Err(__os_error(f"accept_fd {fd}", -c))
        return Ok(Some(c))

def exe_path() -> Result[str, IoError]:
    """The running executable's absolute path, links resolved: the
    program's own under `pat build`, the `pat` executable under `pat
    run` (`argv()` holds the arguments alone).

    returns: the path, or an IoError.
    """
    unsafe:
        var buf: ptr[uint8] = alloc(4096)
        var n = __c_pat_proc_exe_path(buf, 4096)
        if n < 0:
            buf.free()
            return Err(__os_error("exe_path", -n))
        var s = __str_make_lossy(buf, n)
        buf.free()
        return Ok(s)

def getpid() -> int:
    """This process's id (Python's `os.getpid`).

    returns: the pid.
    """
    unsafe:
        return __c_pat_proc_getpid()

def setsid() -> Result[int, IoError]:
    """Start a new session (Python's `os.setsid`): this process leads it
    and a new process group, with no controlling terminal, so the
    terminal or connection that started it no longer reaches it (its
    hangup sends no SIGHUP here).

    returns: the session's id (this process's), or an IoError (`setsid:
        Operation not permitted (os error 1)` for a process that already
        leads a process group).
    """
    unsafe:
        var r = __c_pat_proc_setsid()
        if r < 0:
            return Err(__os_error("setsid", -r))
        return Ok(r)

def signal_process(pid: int, sig: int) -> Result[none, IoError]:
    """Send a signal to a process by its id (Python's `os.kill`).

    pid: its process id (0 or negative: a process group, as `kill`).
    sig: the signal's number (15 SIGTERM, 9 SIGKILL, 1 SIGHUP).
    returns: Ok, or an IoError (`signal_process 123: No such process (os
        error 3)`).
    """
    unsafe:
        var rc = __c_pat_proc_signal(pid, sig)
        if rc != 0:
            return Err(__os_error(f"signal_process {pid}", rc))
        return Ok(none)

def process_exists(pid: int) -> bool:
    """Whether a process exists (`kill(pid, 0)`): running, or ended and
    not collected yet by its parent. A process of another user counts.

    pid: its process id (0 or negative: false).
    returns: whether it exists.
    """
    if pid <= 0:
        return false
    unsafe:
        # EPERM (1): it exists, another user's
        var rc = __c_pat_proc_signal(pid, 0)
        return rc == 0 or rc == 1
