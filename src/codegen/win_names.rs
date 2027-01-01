// The C library's functions as pat's code finds them on Windows; build.rs
// includes this file too.

/// A function by a name of its own (runtime/c/win.c, win_refused.c, or
/// Windows's C library): its text is UTF-8, a file's bytes are as they are,
/// its error Windows's number.
pub const WINDOWS_NAMES: &[(&str, &str)] = &[
    ("accept", "pat_win_accept"),
    ("close", "pat_win_close"),
    ("compress2", "pat_win_compress2"),
    ("compressBound", "pat_win_compress_bound"),
    ("crc32", "pat_win_crc32"),
    ("dup", "_dup"),
    ("fileno", "pat_win_fileno"),
    ("fwrite", "pat_win_fwrite"),
    ("getentropy", "pat_win_getentropy"),
    ("getenv", "pat_win_getenv"),
    ("getsockname", "pat_win_getsockname"),
    ("gzopen", "pat_win_gzopen"),
    ("kill", "pat_win_kill"),
    ("lseek", "pat_win_seek"),
    ("recv", "pat_win_recv"),
    ("send", "pat_win_send"),
    ("setenv", "pat_win_setenv"),
    ("strerror", "pat_win_strerror"),
    ("unsetenv", "pat_win_unsetenv"),
    ("write", "pat_win_write"),
];

/// The libraries (`--link`, pat.toml's `link`) whose functions the runtime
/// and Windows's C library have.
#[allow(dead_code)] // (not read by build.rs)
pub const WINDOWS_WITHIN: &[&str] = &["m", "z"];

/// A function of C's `long` is the one of 64 bits: pat's `int` is
/// `int64_t`, and `long` has 32 bits on Windows.
#[allow(dead_code)] // (not read by build.rs)
pub const WINDOWS_LONG: &[(&str, &str)] = &[
    ("labs", "_abs64"),
    ("llabs", "_abs64"),
    ("atol", "_atoi64"),
    ("atoll", "_atoi64"),
    ("strtol", "_strtoi64"),
    ("strtoll", "_strtoi64"),
    ("strtoul", "_strtoui64"),
    ("strtoull", "_strtoui64"),
];
