//! What the interpreter takes from the system on Windows: the lookup of C
//! functions (`dlsym`'s part), and stand-ins in Rust for the functions of
//! the C runtime that the std modules it runs call. `pat` holds the C
//! runtime, and the interpreter there calls it; another program of this
//! crate has the stand-ins, and a function without one is `unsupported`, an
//! error where it is called.

use super::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_long, c_void, CStr, CString};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::FileExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle, RawHandle};

/// The error of a feature Windows has no support for yet.
pub fn unsupported_text(what: &str) -> String {
    format!("{} is not supported on Windows yet", what)
}

/// The same as an `io::Error`, for an operation that gives an IoError.
pub(crate) fn unsupported_io(what: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Unsupported, unsupported_text(what))
}

/// The same as a panic of the program.
pub(crate) fn unsupported(what: &str) -> Signal {
    Signal::Panic(exception("RuntimeError", &unsupported_text(what)))
}

/// The error, at its place, of a program's import of a module that Windows
/// has no part of yet: std.pty; and compiled, std.python, std.gpu and
/// std.parquet.
pub fn refused_import(program: &crate::modules::Program, interp_mode: bool) -> Option<String> {
    use crate::ast::StmtKind::{Import, ImportFrom};
    program.modules.iter().flat_map(|m| m.ast.stmts.iter().map(move |s| (m, s))).find_map(|(m, s)| {
        let (Import { path, .. } | ImportFrom { path, .. }) = &s.kind else { return None };
        let [std, name] = &path[..] else { return None };
        let refused = std == "std" && (name == "pty" || (!interp_mode && matches!(name.as_str(), "python" | "gpu" | "parquet")));
        refused.then(|| format!("{}:{}:{}: error: {}", m.path.display(), s.span.line, s.span.col, unsupported_text(&format!("std.{}", name))))
    })
}

/// The feature a function of the C runtime serves, by the std module that
/// declares it (`std.process`).
pub(crate) fn feature_of(symbol: &str) -> String {
    let declared = format!("fn __c_{}(", symbol);
    let stem = crate::codegen::RUNTIME_LIBRARY
        .iter()
        .find(|(_, src)| src.contains(&declared))
        .and_then(|(path, _)| path.rsplit('/').next()?.strip_suffix(".pat"));
    match stem {
        Some("tls") => "std.net's TLS (and std.http, which runs over it)".to_string(),
        Some("fspath") => "this function of std.fs".to_string(),
        Some("gz" | "gzmem") => "this function of std.gzip".to_string(),
        Some(stem) => format!("this function of std.{}", stem),
        None => format!("the runtime's `{}`", symbol),
    }
}

// ----- libraries and their functions -----

#[link(name = "kernel32")]
extern "system" {
    fn SetErrorMode(mode: u32) -> u32;
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn FileTimeToSystemTime(t: *const u64, out: *mut [u16; 8]) -> c_int;
    fn SystemTimeToFileTime(t: *const [u16; 8], out: *mut u64) -> c_int;
    fn SystemTimeToTzSpecificLocalTime(zone: *const c_void, utc: *const [u16; 8], local: *mut [u16; 8]) -> c_int;
}

/// A crash (a program's endless recursion overflows the stack) ends the
/// process at once, its reason on stderr: Windows's error report would
/// first write out the stack, minutes for the interpreter's.
pub fn no_error_report() {
    const SEM_FAILCRITICALERRORS: u32 = 1;
    const SEM_NOGPFAULTERRORBOX: u32 = 2;
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
}

/// The libraries loaded for the program (`--link`), in order.
static LOADED: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain([0]).collect()
}

/// The C library this program is linked with: its functions share its
/// allocator and its streams (the C compiler that built pat says which of
/// Windows's two it is: build.rs).
const C_LIBRARY: &str = if cfg!(pat_msvcrt) { "msvcrt.dll" } else { "ucrtbase.dll" };

fn library(name: &str) -> usize {
    unsafe { LoadLibraryW(wide(name).as_ptr()) as usize }
}

/// Load a library whose functions `extern "C"` declarations name.
pub(crate) fn load_library(path: &str) -> Option<usize> {
    // LoadLibraryW takes `/` in a path for a plain character
    let h = library(&path.replace('/', "\\"));
    if h == 0 {
        return None;
    }
    LOADED.lock().unwrap_or_else(|e| e.into_inner()).push(h);
    Some(h)
}

pub(crate) fn symbol_in(handle: usize, name: &str) -> Option<usize> {
    let c = CString::new(name).ok()?;
    let p = unsafe { GetProcAddress(handle as *mut c_void, c.as_ptr()) } as usize;
    (p != 0).then_some(p)
}

/// A C function's address: of the libraries loaded for the program, then
/// of the C library (WINDOWS_LONG's by their other names), then of what is
/// linked into `pat` (the UCRT's DLL has no `printf`). 0: none.
pub(crate) fn symbol(name: &str) -> usize {
    static C: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner()).iter().find_map(|&h| symbol_in(h, name));
    let of_64_bits = crate::codegen::WINDOWS_LONG.iter().find(|(n, _)| *n == name).map_or(name, |(_, at)| at);
    loaded.or_else(|| symbol_in(*C.get_or_init(|| library(C_LIBRARY)), of_64_bits)).unwrap_or_else(|| of_runtime(name))
}

/// Where the C runtime linked into `pat` has a function (build.rs,
/// `windows_symbols`); none in the other programs.
static RUNTIME: std::sync::OnceLock<fn(&CStr) -> usize> = std::sync::OnceLock::new();

/// The JIT's code runs against the C runtime whose functions `find` gives.
pub fn use_runtime(find: fn(&CStr) -> usize) {
    let _ = RUNTIME.set(find);
}

/// A function's address in the C runtime; 0 for another name, and where the
/// program has no C runtime.
pub(crate) fn of_runtime(name: &str) -> usize {
    RUNTIME.get().and_then(|find| CString::new(name).ok().map(|n| find(&n))).unwrap_or(0)
}

/// Whether the C runtime has a function only to refuse it
/// (runtime/c/win_refused.c).
pub(crate) fn is_refused(symbol: &str) -> bool {
    symbol == "pat_getuid" || symbol.starts_with("pat_pty_")
}

/// A C function's address for a declaration of the program's own: the
/// runtime's for the names that compiled code finds there, else `symbol`'s.
pub(crate) fn symbol_of_program(name: &str) -> usize {
    let own = if crate::codegen::WINDOWS_NAMES.iter().any(|(n, _)| *n == name) { of_runtime(name) } else { 0 };
    if own != 0 { own } else { symbol(name) }
}

/// A C function's address for the JIT's code: the runtime's, else
/// `symbol`'s.
pub(crate) fn symbol_of_runtime(name: &str) -> usize {
    let own = of_runtime(name);
    if own != 0 {
        return own;
    }
    // (std.math's functions are in every program of the crate)
    crate::num::core_math_address(name).map_or_else(|| symbol(name), |at| at as usize)
}

/// Call a C function of the Windows x64 convention: an argument's place
/// gives its register, an integer one or a floating-point one for each of
/// the first four, then the stack. `slots`: each argument's 64 bits, and
/// whether it is a floating-point one; at most 10 (a callee reads the
/// arguments it has, and the caller takes the stack back).
pub(crate) fn dispatch(addr: usize, slots: &[(u64, bool)], float_ret: bool) -> (u64, f64) {
    let mut s = [0u64; 10];
    let mut shape = 0;
    for (k, (bits, float)) in slots.iter().enumerate() {
        s[k] = *bits;
        if k < 4 && *float {
            shape |= 1 << k;
        }
    }
    macro_rules! call {
        ($a:ty, $b:ty, $c:ty, $d:ty) => {{
            let args = (<$a>::from_ne_bytes(s[0].to_ne_bytes()), <$b>::from_ne_bytes(s[1].to_ne_bytes()), <$c>::from_ne_bytes(s[2].to_ne_bytes()), <$d>::from_ne_bytes(s[3].to_ne_bytes()));
            // SAFETY: the address of a C function of the declared
            // signature, whose registers this shape fills
            unsafe {
                if float_ret {
                    let f: extern "C" fn($a, $b, $c, $d, u64, u64, u64, u64, u64, u64) -> f64 = std::mem::transmute(addr);
                    (0, f(args.0, args.1, args.2, args.3, s[4], s[5], s[6], s[7], s[8], s[9]))
                } else {
                    let f: extern "C" fn($a, $b, $c, $d, u64, u64, u64, u64, u64, u64) -> u64 = std::mem::transmute(addr);
                    (f(args.0, args.1, args.2, args.3, s[4], s[5], s[6], s[7], s[8], s[9]), 0.0)
                }
            }
        }};
    }
    match shape {
        0 => call!(u64, u64, u64, u64),
        1 => call!(f64, u64, u64, u64),
        2 => call!(u64, f64, u64, u64),
        3 => call!(f64, f64, u64, u64),
        4 => call!(u64, u64, f64, u64),
        5 => call!(f64, u64, f64, u64),
        6 => call!(u64, f64, f64, u64),
        7 => call!(f64, f64, f64, u64),
        8 => call!(u64, u64, u64, f64),
        9 => call!(f64, u64, u64, f64),
        10 => call!(u64, f64, u64, f64),
        11 => call!(f64, f64, u64, f64),
        12 => call!(u64, u64, f64, f64),
        13 => call!(f64, u64, f64, f64),
        14 => call!(u64, f64, f64, f64),
        _ => call!(f64, f64, f64, f64),
    }
}

// ----- the time zone -----

/// The local time zone's UTC offset in seconds east at the POSIX time `t`,
/// by the rules Windows has for the zone in that year; a time outside
/// Windows's calendar (years 1601 to 30827) is taken as the nearest in it.
pub(crate) fn local_utc_offset(t: i64) -> i64 {
    const SECOND: i64 = 10_000_000;
    const EPOCH: i64 = 11_644_473_600; // 1970 in Windows's seconds, from 1601
    let (mut utc, mut local, mut back) = ([0u16; 8], [0u16; 8], 0u64);
    // a day inside the calendar's ends: the local time is in it too
    let from_1601 = t.saturating_add(EPOCH).clamp(86_400, 910_670_515_200 - 86_400);
    let ft = (from_1601 * SECOND) as u64;
    let done = unsafe {
        FileTimeToSystemTime(&ft, &mut utc) != 0 && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0 && SystemTimeToFileTime(&local, &mut back) != 0
    };
    if done { back as i64 / SECOND - from_1601 } else { 0 }
}

// ----- the C runtime's functions -----

/// C's `exit`, which runs what `atexit` was given.
pub(super) fn c_exit(code: i32) -> ! {
    let _ = std::io::Write::flush(&mut std::io::stdout());
    unsafe { exit(code) }
}

extern "C" {
    fn exit(code: c_int) -> !;
    fn malloc(n: usize) -> *mut c_void;
    fn fclose(f: *mut c_void) -> c_int;
    fn fflush(f: *mut c_void) -> c_int;
    fn fwrite(p: *const u8, size: usize, n: usize, f: *mut c_void) -> usize;
    fn _fileno(f: *mut c_void) -> c_int;
    fn _fdopen(fd: c_int, mode: *const c_char) -> *mut c_void;
    fn _close(fd: c_int) -> c_int;
    fn _open_osfhandle(handle: isize, flags: c_int) -> c_int;
    fn _get_osfhandle(fd: c_int) -> isize;
}

thread_local! {
    /// the error the last of these functions met, a number of Windows's
    /// (`pat_errno`)
    static LAST: Cell<i64> = const { Cell::new(0) };
}

/// EIO's place: ERROR_GEN_FAILURE.
const FAILURE: i64 = 31;

/// An error's number, kept for `pat_errno`.
fn number(e: &std::io::Error) -> i64 {
    let n = e.raw_os_error().map_or(FAILURE, i64::from);
    LAST.with(|l| l.set(n));
    n
}

/// A C string as text (a path, a mode).
unsafe fn text(p: *const c_char) -> String {
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

extern "C" fn errno() -> i64 {
    match LAST.with(|l| l.get()) {
        0 => FAILURE,
        n => n,
    }
}

/// `strerror` of a number of Windows's.
extern "C" fn strerror(e: c_int) -> *const c_char {
    thread_local!(static TEXT: RefCell<CString> = RefCell::new(CString::default()));
    let full = std::io::Error::from_raw_os_error(e).to_string();
    let reason = full.rsplit_once(" (os error").map_or(full.as_str(), |(r, _)| r);
    TEXT.with(|t| {
        *t.borrow_mut() = CString::new(reason).unwrap_or_default();
        t.borrow().as_ptr()
    })
}

/// A descriptor of the C library over an open file, read and written as
/// bytes; -1, the error kept.
pub(crate) fn descriptor(f: std::io::Result<std::fs::File>) -> c_int {
    match f {
        Ok(f) => {
            let fd = descriptor_over(f.as_raw_handle());
            if fd >= 0 {
                // the descriptor owns the handle
                let _ = f.into_raw_handle();
            }
            fd
        }
        Err(e) => {
            number(&e);
            -1
        }
    }
}

/// `fopen` (modes r, w, a, with +, b and x), its path UTF-8 text, the bytes
/// as they are.
extern "C" fn fopen(path: *const c_char, mode: *const c_char) -> *mut c_void {
    let (path, mode) = unsafe { (text(path), text(mode)) };
    let plus = mode.contains('+');
    let mut o = std::fs::OpenOptions::new();
    match mode.chars().next() {
        Some('r') => o.read(true).write(plus),
        Some('w') if mode.contains('x') => o.write(true).read(plus).create_new(true),
        Some('w') => o.write(true).read(plus).create(true).truncate(true),
        Some('a') => o.append(true).read(plus).create(true),
        _ => return std::ptr::null_mut(),
    };
    let fd = descriptor(o.open(path));
    if fd < 0 {
        return std::ptr::null_mut();
    }
    let kept: String = mode.chars().take(1).chain(plus.then_some('+')).chain(['b']).collect();
    let kept = CString::new(kept).unwrap_or_default();
    unsafe { _fdopen(fd, kept.as_ptr()) }
}

/// `fopen`'s stream, or minus the error.
extern "C" fn fs_fopen(path: *const c_char, _n: i64, mode: *const c_char) -> i64 {
    let f = fopen(path, mode);
    if f.is_null() { -errno() } else { f as i64 }
}

/// 0, or an error.
extern "C" fn stream_write(f: *mut c_void, p: *const u8, n: i64) -> i64 {
    if unsafe { fwrite(p, 1, n as usize, f) } == n as usize { 0 } else { FAILURE }
}

extern "C" fn close_stream(f: *mut c_void) -> c_int {
    unsafe { fclose(f) }
}

extern "C" fn stream_number(f: *mut c_void) -> i64 {
    unsafe { _fileno(f) as i64 }
}

extern "C" fn files_settle() {
    unsafe {
        fflush(std::ptr::null_mut());
    }
}

extern "C" fn open_read(path: *const c_char) -> i64 {
    descriptor(std::fs::File::open(unsafe { text(path) })) as i64
}

/// A descriptor's bytes at an offset, until n are read or the file ends:
/// their count, or the error.
fn read_at(fd: i64, buf: &mut [u8], at: i64) -> std::io::Result<usize> {
    let handle = unsafe { _get_osfhandle(fd as c_int) };
    if handle < 0 {
        return Err(std::io::Error::from_raw_os_error(6)); // ERROR_INVALID_HANDLE
    }
    // SAFETY: the descriptor's open handle, which stays its own
    let f = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(handle as RawHandle) });
    let mut got = 0;
    while got < buf.len() {
        match f.seek_read(&mut buf[got..], at as u64 + got as u64)? {
            0 => break,
            n => got += n,
        }
    }
    Ok(got)
}

unsafe fn bytes_at<'a>(p: *mut u8, n: i64) -> &'a mut [u8] {
    if n <= 0 { &mut [] } else { std::slice::from_raw_parts_mut(p, n as usize) }
}

extern "C" fn pread_full(fd: i64, buf: *mut u8, n: i64, at: i64) -> i64 {
    read_at(fd, unsafe { bytes_at(buf, n) }, at).map_or_else(|e| {
        number(&e);
        -1
    }, |n| n as i64)
}

/// `n` random bytes (`getentropy`): 0, or -1.
extern "C" fn getentropy(buf: *mut u8, n: usize) -> c_int {
    const SYSTEM_PREFERRED: u32 = 2;
    type Gen = unsafe extern "system" fn(*mut c_void, *mut u8, u32, u32) -> i32;
    let Some(at) = symbol_in(library("bcrypt.dll"), "BCryptGenRandom") else { return -1 };
    // SAFETY: bcrypt.dll's function, given a buffer of n bytes
    let made = unsafe { std::mem::transmute::<usize, Gen>(at)(std::ptr::null_mut(), buf, n as u32, SYSTEM_PREFERRED) };
    if made == 0 { 0 } else { -1 }
}

/// `getenv`, UTF-8: the text of each variable stays until it is asked again.
extern "C" fn getenv(name: *const c_char) -> *const c_char {
    static TEXTS: std::sync::Mutex<Option<HashMap<String, CString>>> = std::sync::Mutex::new(None);
    let name = unsafe { text(name) };
    // (a name std::env refuses is no variable's)
    let valid = !name.is_empty() && !name.contains(['=', '\0']);
    let Some(value) = valid.then(|| std::env::var_os(&name)).flatten().and_then(|v| CString::new(v.to_string_lossy().as_bytes()).ok()) else { return std::ptr::null() };
    let mut texts = TEXTS.lock().unwrap_or_else(|e| e.into_inner());
    let kept = texts.get_or_insert_with(HashMap::new).entry(name).insert_entry(value);
    kept.get().as_ptr()
}

extern "C" fn setenv(name: *const c_char, value: *const c_char, _overwrite: c_int) -> c_int {
    let (name, value) = unsafe { (text(name), text(value)) };
    if name.is_empty() || name.contains('=') {
        return -1;
    }
    std::env::set_var(name, value);
    0
}

extern "C" fn unsetenv(name: *const c_char) -> c_int {
    let name = unsafe { text(name) };
    if name.is_empty() || name.contains('=') {
        return -1;
    }
    std::env::remove_var(name);
    0
}

extern "C" fn getpid() -> i64 {
    std::process::id() as i64
}

extern "C" fn exe_path(buf: *mut u8, n: i64) -> i64 {
    match std::env::current_exe() {
        Ok(p) => {
            let p = crate::paths::canonical_or_same(&p);
            let p = p.to_string_lossy();
            if p.len() as i64 > n {
                // ERROR_FILENAME_EXCED_RANGE
                return -number(&std::io::Error::from_raw_os_error(206));
            }
            unsafe { std::ptr::copy_nonoverlapping(p.as_ptr(), buf, p.len()) };
            p.len() as i64
        }
        Err(e) => -number(&e),
    }
}

extern "C" fn utf8_valid(p: *mut u8, n: i64) -> i64 {
    std::str::from_utf8(unsafe { bytes_at(p, n) }).is_ok() as i64
}

/// `n` bytes in a buffer of C's allocator, their address in `out`.
unsafe fn give(bytes: &[u8], out: *mut i64) -> i64 {
    let p = malloc(bytes.len().max(1)) as *mut u8;
    if p.is_null() {
        return -FAILURE;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
    *out = p as i64;
    bytes.len() as i64
}

extern "C" fn fs_readlink(path: *const c_char, out: *mut i64) -> i64 {
    match std::fs::read_link(unsafe { text(path) }) {
        Ok(p) => unsafe { give(crate::paths::plain_windows_path(&p.to_string_lossy()).as_bytes(), out) },
        Err(e) => -number(&e),
    }
}

extern "C" fn fs_lstat(path: *const c_char, _n: i64, out: *mut i64) -> i64 {
    let m = match std::fs::symlink_metadata(unsafe { text(path) }) {
        Ok(m) => m,
        Err(e) => return number(&e),
    };
    let t = m.file_type();
    let kind = if t.is_symlink() { 4 } else if t.is_file() { 1 } else if t.is_dir() { 2 } else { 3 };
    let ns = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as i64);
    unsafe {
        *out = kind;
        *out.add(1) = m.len() as i64;
        *out.add(2) = ns;
    }
    0
}

extern "C" fn fs_list(path: *const c_char, _n: i64, out: *mut i64) -> i64 {
    let names = std::fs::read_dir(unsafe { text(path) }).and_then(|d| {
        let mut all = Vec::new();
        for e in d {
            all.extend_from_slice(e?.file_name().to_string_lossy().as_bytes());
            all.push(0);
        }
        Ok(all)
    });
    match names {
        Ok(all) => unsafe { give(&all, out) },
        Err(e) => -number(&e),
    }
}

/// `remove`: a file, an empty directory, or a link to either, not followed.
extern "C" fn fs_remove(path: *const c_char, _n: i64) -> i64 {
    use std::os::windows::fs::FileTypeExt;
    let path = unsafe { text(path) };
    let done = std::fs::symlink_metadata(&path).and_then(|m| {
        if m.is_dir() || m.file_type().is_symlink_dir() { std::fs::remove_dir(&path) } else { std::fs::remove_file(&path) }
    });
    done.map_or_else(|e| number(&e), |()| 0)
}

// ----- zlib, linked into this program (build.rs) -----

/// zlib's z_stream (its `uLong` has 32 bits on Windows).
#[repr(C)]
struct Stream {
    next_in: *const u8,
    avail_in: u32,
    total_in: c_long,
    next_out: *mut u8,
    avail_out: u32,
    total_out: c_long,
    msg: *const c_char,
    state: *mut c_void,
    zalloc: *mut c_void,
    zfree: *mut c_void,
    opaque: *mut c_void,
    data_type: c_int,
    adler: c_long,
    reserved: c_long,
}

extern "C" {
    fn inflateInit2_(z: *mut Stream, window: c_int, version: *const c_char, size: c_int) -> c_int;
    fn inflateReset(z: *mut Stream) -> c_int;
    fn inflate(z: *mut Stream, flush: c_int) -> c_int;
    fn inflateEnd(z: *mut Stream) -> c_int;
    fn deflateInit2_(z: *mut Stream, level: c_int, method: c_int, window: c_int, memory: c_int, strategy: c_int, version: *const c_char, size: c_int) -> c_int;
    fn deflate(z: *mut Stream, flush: c_int) -> c_int;
    fn deflateEnd(z: *mut Stream) -> c_int;
    #[link_name = "crc32"]
    fn zlib_crc32(crc: u32, p: *const u8, n: u32) -> u32;
    #[link_name = "compress2"]
    fn zlib_compress2(dest: *mut u8, dest_len: *mut u32, src: *const u8, n: u32, level: c_int) -> c_int;
}

const Z_OK: c_int = 0;
const Z_STREAM_END: c_int = 1;
const Z_BUF_ERROR: c_int = -5;
/// the bytes given to zlib at a time: it counts in 32 bits
const CHUNK: usize = 1 << 30;

/// An inflater: `window` 31 reads gzip, -15 a raw deflate stream.
fn inflater(window: c_int) -> Box<Stream> {
    // SAFETY: zlib's own initial state, every field zero
    let mut z: Box<Stream> = Box::new(unsafe { std::mem::zeroed() });
    let made = unsafe { inflateInit2_(&mut *z, window, c"1.3.1".as_ptr(), std::mem::size_of::<Stream>() as c_int) };
    assert!(made == Z_OK, "zlib's inflater");
    z
}

extern "C" fn crc32(crc: i64, p: *mut u8, n: i64) -> i64 {
    unsafe { bytes_at(p, n) }.chunks(CHUNK).fold(crc as u32, |c, b| unsafe { zlib_crc32(c, b.as_ptr(), b.len() as u32) }) as i64
}

extern "C" fn compress2(dest: *mut u8, dest_len: *mut i64, src: *const u8, n: i64, level: c_int) -> c_int {
    let room = unsafe { *dest_len };
    let (Ok(n), mut len) = (u32::try_from(n), room.clamp(0, u32::MAX as i64) as u32) else { return Z_BUF_ERROR };
    let r = unsafe { zlib_compress2(dest, &mut len, src, n, level) };
    unsafe { *dest_len = len as i64 };
    r
}

/// The BGZF block at byte `at` (runtime/c/platform.c's `pat_bgzf_block`):
/// its inflated length, its size in the file in `csize`; -1 at the end of
/// the file, -2 when the bytes there are not a block.
extern "C" fn bgzf_block(fd: i64, at: i64, out: *mut u8, scratch: *mut u8, csize: *mut i64) -> i64 {
    const MAX: usize = 65536;
    let (out, b) = unsafe { (bytes_at(out, MAX as i64), bytes_at(scratch, MAX as i64)) };
    let whole = |b: &mut [u8], at: i64| read_at(fd, b, at).is_ok_and(|n| n == b.len());
    if matches!(read_at(fd, &mut b[..12], at), Ok(0)) {
        return -1;
    }
    let le = |b: &[u8]| b.iter().rev().fold(0usize, |n, &x| n << 8 | x as usize);
    if !whole(&mut b[..12], at) || b[..3] != [31, 139, 8] || b[3] & 4 == 0 {
        return -2;
    }
    let head = 12 + le(&b[10..12]);
    if head > MAX || !whole(&mut b[12..head], at + 12) {
        return -2;
    }
    let (mut size, mut p) = (0, 12);
    while p + 4 <= head {
        let n = le(&b[p + 2..p + 4]);
        if b[p..p + 2] == *b"BC" && n == 2 && p + 6 <= head {
            size = le(&b[p + 4..p + 6]) + 1;
        }
        p += 4 + n;
    }
    if size < head + 8 || size > MAX || !whole(&mut b[..size], at) {
        return -2;
    }
    let (crc, length) = (le(&b[size - 8..size - 4]), le(&b[size - 4..size]));
    if length > MAX {
        return -2;
    }
    let mut z = inflater(-15);
    (z.next_in, z.avail_in) = (b[head..].as_ptr(), (size - head - 8) as u32);
    (z.next_out, z.avail_out) = (out.as_mut_ptr(), MAX as u32);
    let r = unsafe { inflate(&mut *z, 4) };
    let n = MAX - z.avail_out as usize;
    unsafe { inflateEnd(&mut *z) };
    if r != Z_STREAM_END || n != length || unsafe { zlib_crc32(0, out.as_ptr(), n as u32) } as usize != crc {
        return -2;
    }
    unsafe { *csize = size as i64 };
    n as i64
}

/// `pat_gz_inflate`: gzip members one after the other, zero bytes between
/// them skipped. The length, or -1, -2, -3 (not gzip, truncated, corrupt).
extern "C" fn gz_inflate(src: *mut u8, n: i64, out: *mut i64) -> i64 {
    let src = unsafe { bytes_at(src, n) };
    let mut made: Vec<u8> = Vec::new();
    let mut room = vec![0u8; 1 << 16];
    let mut z = inflater(31);
    let (mut at, mut rc) = (0, 0);
    unsafe { *out = 0 };
    while at < src.len() && rc == 0 {
        if src[at] == 0 {
            at += 1;
            continue;
        }
        if !src[at..].starts_with(&[0x1f, 0x8b]) {
            rc = -1;
            break;
        }
        unsafe { inflateReset(&mut *z) };
        loop {
            let give = (src.len() - at).min(CHUNK);
            (z.next_in, z.avail_in) = (src[at..].as_ptr(), give as u32);
            (z.next_out, z.avail_out) = (room.as_mut_ptr(), room.len() as u32);
            let r = unsafe { inflate(&mut *z, 0) };
            let (took, gave) = (give - z.avail_in as usize, room.len() - z.avail_out as usize);
            made.extend_from_slice(&room[..gave]);
            at += took;
            match r {
                Z_STREAM_END => break,
                Z_OK | Z_BUF_ERROR if took > 0 || gave > 0 => {}
                Z_OK | Z_BUF_ERROR => rc = -2,
                _ => rc = -3,
            }
            if rc != 0 {
                break;
            }
        }
    }
    unsafe { inflateEnd(&mut *z) };
    if rc != 0 || made.is_empty() {
        return rc;
    }
    unsafe { give(&made, out) }
}

/// `pat_gz_deflate`: one gzip member, its time 0 and its OS byte 255.
extern "C" fn gz_deflate(src: *mut u8, n: i64, level: i64, out: *mut i64) -> i64 {
    let src = unsafe { bytes_at(src, n) };
    // SAFETY: zlib's own initial state, every field zero
    let mut z: Box<Stream> = Box::new(unsafe { std::mem::zeroed() });
    if unsafe { deflateInit2_(&mut *z, level as c_int, 8, 31, 8, 0, c"1.3.1".as_ptr(), std::mem::size_of::<Stream>() as c_int) } != Z_OK {
        return -FAILURE;
    }
    let mut made = Vec::new();
    let mut room = vec![0u8; 1 << 16];
    let mut at = 0;
    loop {
        let give = (src.len() - at).min(CHUNK);
        (z.next_in, z.avail_in) = (src[at..].as_ptr(), give as u32);
        (z.next_out, z.avail_out) = (room.as_mut_ptr(), room.len() as u32);
        let r = unsafe { deflate(&mut *z, if at + give == src.len() { 4 } else { 0 }) };
        at += give - z.avail_in as usize;
        made.extend_from_slice(&room[..room.len() - z.avail_out as usize]);
        if r != Z_OK && r != Z_BUF_ERROR {
            break;
        }
    }
    unsafe { deflateEnd(&mut *z) };
    made[9] = 255;
    unsafe { give(&made, out) }
}

extern "C" fn zip_open(path: *const c_char, out: *mut i64) -> i64 {
    let opened = std::fs::File::open(unsafe { text(path) }).and_then(|f| f.metadata().map(|m| (m.len(), f)));
    match opened {
        Ok((size, f)) => {
            unsafe { *out = size as i64 };
            match descriptor(Ok(f)) {
                fd if fd >= 0 => fd as i64,
                _ => -FAILURE,
            }
        }
        Err(e) => -number(&e),
    }
}

extern "C" fn zip_close(fd: i64) {
    if fd >= 0 {
        unsafe { _close(fd as c_int) };
    }
}

extern "C" fn zip_pread(fd: i64, buf: *mut u8, n: i64, at: i64) -> i64 {
    read_at(fd, unsafe { bytes_at(buf, n) }, at).map_or_else(|e| -number(&e), |n| n as i64)
}

extern "C" fn zip_inflate_new() -> i64 {
    Box::into_raw(inflater(-15)) as i64
}

extern "C" fn zip_inflate(z: i64, src: *const u8, n: i64, dst: *mut u8, cap: i64, io: *mut i64) -> i64 {
    // SAFETY: `zip_inflate_new`'s stream, not freed yet
    let z = unsafe { &mut *(z as *mut Stream) };
    let (give, room) = (n.clamp(0, CHUNK as i64) as u32, cap.clamp(0, CHUNK as i64) as u32);
    (z.next_in, z.avail_in, z.next_out, z.avail_out) = (src, give, dst, room);
    let r = unsafe { inflate(z, 0) };
    unsafe {
        *io = (give - z.avail_in) as i64;
        *io.add(1) = (room - z.avail_out) as i64;
    }
    match r {
        Z_STREAM_END => 1,
        Z_OK | Z_BUF_ERROR => 0,
        _ => -1,
    }
}

extern "C" fn zip_inflate_free(z: i64) {
    if z != 0 {
        // SAFETY: `zip_inflate_new`'s stream, which ends here
        let mut z = unsafe { Box::from_raw(z as *mut Stream) };
        unsafe { inflateEnd(&mut *z) };
    }
}

/// The stand-in of a function of the C runtime, or of the C library where
/// Windows's has no such function or reads names in another encoding: its
/// address, 0 for any other name.
pub(crate) fn stand_in(symbol: &str) -> usize {
    let f = match symbol {
        "pat_files_settle" => files_settle as *const (),
        "pat_fopen" => fopen as *const (),
        "pat_fclose" => close_stream as *const (),
        "pat_fs_fopen" => fs_fopen as *const (),
        "pat_stream_write" => stream_write as *const (),
        "pat_stream_number" => stream_number as *const (),
        "close" => _close as *const (),
        "getentropy" => getentropy as *const (),
        "getenv" => getenv as *const (),
        "setenv" => setenv as *const (),
        "unsetenv" => unsetenv as *const (),
        "strerror" => strerror as *const (),
        "crc32" => crc32 as *const (),
        "compress2" => compress2 as *const (),
        "pat_errno" => errno as *const (),
        "pat_proc_getpid" => getpid as *const (),
        "pat_proc_exe_path" => exe_path as *const (),
        "pat_utf8_valid" => utf8_valid as *const (),
        "pat_open_read" => open_read as *const (),
        "pat_pread_full" => pread_full as *const (),
        "pat_fs_readlink" => fs_readlink as *const (),
        "pat_fs_lstat" => fs_lstat as *const (),
        "pat_fs_list" => fs_list as *const (),
        "pat_fs_remove" => fs_remove as *const (),
        "pat_bgzf_block" => bgzf_block as *const (),
        "pat_gz_inflate" => gz_inflate as *const (),
        "pat_gz_deflate" => gz_deflate as *const (),
        "pat_zip_open" => zip_open as *const (),
        "pat_zip_close" => zip_close as *const (),
        "pat_zip_pread" => zip_pread as *const (),
        "pat_zip_inflate_new" => zip_inflate_new as *const (),
        "pat_zip_inflate" => zip_inflate as *const (),
        "pat_zip_inflate_free" => zip_inflate_free as *const (),
        "pat_zip_crc32" => crc32 as *const (),
        _ => std::ptr::null(),
    };
    f as usize
}

// ----- files and their descriptors -----

#[link(name = "kernel32")]
extern "system" {
    fn GetFileType(h: RawHandle) -> u32;
    fn SetHandleInformation(h: RawHandle, mask: u32, flags: u32) -> c_int;
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryObject(h: RawHandle, what: c_int, out: *mut c_void, size: u32, used: *mut u32) -> i32;
}

extern "C" {
    fn _dup(fd: c_int) -> c_int;
    fn _dup2(from: c_int, to: c_int) -> c_int;
}

const O_BINARY: c_int = 0x8000;

/// A descriptor of the C library over a handle that it owns from then on;
/// -1 when there are no more.
pub(crate) fn descriptor_over(h: RawHandle) -> c_int {
    unsafe { _open_osfhandle(h as isize, O_BINARY) }
}

/// Close a descriptor of the C library, and the handle under it.
pub(crate) fn close_descriptor(fd: c_int) -> std::io::Result<()> {
    const EBADF: i32 = 6; // ERROR_INVALID_HANDLE
    if unsafe { _close(fd) } == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(EBADF)) }
}

/// A read of a descriptor by the C runtime, which knows one whose reads
/// answer at once (`set_blocking`); None without a descriptor or a runtime.
pub(crate) fn read_number(fd: c_int, to: &mut [u8]) -> Option<std::io::Result<usize>> {
    let at = if fd < 0 { 0 } else { of_runtime("pat_win_read") };
    (at != 0).then(|| {
        // SAFETY: the runtime's function (runtime/c/win.h), given a buffer
        let f: extern "C" fn(c_int, *mut u8, usize) -> i64 = unsafe { std::mem::transmute(at) };
        moved(f(fd, to.as_mut_ptr(), to.len()))
    })
}

/// The same for a write.
pub(crate) fn write_number(fd: c_int, from: &[u8]) -> Option<std::io::Result<usize>> {
    let at = if fd < 0 { 0 } else { of_runtime("pat_win_write") };
    (at != 0).then(|| {
        // SAFETY: as above
        let f: extern "C" fn(c_int, *const u8, usize) -> i64 = unsafe { std::mem::transmute(at) };
        moved(f(fd, from.as_ptr(), from.len()))
    })
}

/// The count that such a function gives, or its error.
fn moved(n: i64) -> std::io::Result<usize> {
    usize::try_from(n).map_err(|_| {
        // SAFETY: the runtime's function, which gives its error's place
        let error: extern "C" fn() -> *const c_int = unsafe { std::mem::transmute(of_runtime("pat_win_errno")) };
        std::io::Error::from_raw_os_error(unsafe { *error() })
    })
}

/// The file under a descriptor, which stays the handle's owner.
pub(crate) fn file_under(fd: c_int) -> std::fs::File {
    unsafe { std::fs::File::from_raw_handle(_get_osfhandle(fd) as RawHandle) }
}

/// The descriptor of a C stream, under the same number, and the stream
/// closed; -1 when it cannot be had.
pub(crate) fn out_of_stream(f: *mut c_void) -> c_int {
    unsafe {
        let own = _fileno(f);
        let kept = _dup(own);
        fclose(f);
        if kept < 0 {
            return -1;
        }
        let done = _dup2(kept, own);
        _close(kept);
        if done != 0 {
            return -1;
        }
        // (the C library's copies could go to a child)
        SetHandleInformation(_get_osfhandle(own) as RawHandle, 1, 0);
        own
    }
}

/// Whether a file's position can be moved: a disk's, neither a pipe nor a
/// console.
pub(crate) fn handle_seeks(h: RawHandle) -> std::io::Result<bool> {
    const DISK: u32 = 1;
    Ok(unsafe { GetFileType(h) } == DISK)
}

/// How a handle is open: 0 to read, 1 to write, 2 both; -1 for none.
pub(crate) fn handle_open_to(h: RawHandle) -> i32 {
    const READ_DATA: u32 = 1;
    const WRITE_OR_APPEND: u32 = 2 | 4;
    // PUBLIC_OBJECT_BASIC_INFORMATION: its second word is the access
    let mut basic = [0u32; 14];
    let size = std::mem::size_of_val(&basic) as u32;
    if unsafe { NtQueryObject(h, 0, basic.as_mut_ptr() as *mut c_void, size, std::ptr::null_mut()) } != 0 {
        return -1;
    }
    match (basic[1] & READ_DATA != 0, basic[1] & WRITE_OR_APPEND != 0) {
        (true, true) => 2,
        (_, writes) => writes as i32,
    }
}

// ----- Unix domain sockets -----

/// A socket's descriptor is its handle's number from here up
/// (runtime/c/win.h, PAT_WIN_SOCKET).
pub(crate) const SOCKETS: i64 = 0x4000_0000;

/// std.net's Unix domain sockets, which Rust's library has not on Windows:
/// Winsock's AF_UNIX, made and accepted here; a connection reads and writes
/// as a TCP one does.
pub mod unix_net {
    use std::ffi::c_int;
    use std::io::{Error, Read, Result, Write};
    use std::net::{TcpListener, TcpStream};
    use std::os::windows::io::{AsRawSocket, FromRawSocket, IntoRawSocket, RawSocket};
    use std::path::{Path, PathBuf};

    const AF_UNIX: u16 = 1;
    const SOCK_STREAM: c_int = 1;
    /// WSA_FLAG_OVERLAPPED and WSA_FLAG_NO_HANDLE_INHERIT
    const FLAGS: u32 = 1 | 0x80;
    const NONE: RawSocket = RawSocket::MAX;

    /// sockaddr_un
    #[repr(C)]
    struct Name {
        family: u16,
        path: [u8; 108],
    }

    #[link(name = "ws2_32")]
    extern "system" {
        fn WSAStartup(version: u16, data: *mut [u64; 64]) -> c_int;
        fn WSAGetLastError() -> c_int;
        fn WSASocketW(family: c_int, kind: c_int, protocol: c_int, info: *const u8, group: u32, flags: u32) -> RawSocket;
        fn connect(s: RawSocket, to: *const Name, n: c_int) -> c_int;
        fn bind(s: RawSocket, to: *const Name, n: c_int) -> c_int;
        fn listen(s: RawSocket, backlog: c_int) -> c_int;
        fn accept(s: RawSocket, from: *mut Name, n: *mut c_int) -> RawSocket;
        fn getsockname(s: RawSocket, out: *mut Name, n: *mut c_int) -> c_int;
        fn getpeername(s: RawSocket, out: *mut Name, n: *mut c_int) -> c_int;
    }

    const SIZE: c_int = std::mem::size_of::<Name>() as c_int;

    fn last() -> Error {
        Error::from_raw_os_error(unsafe { WSAGetLastError() })
    }

    /// A new socket, and the name of `path`.
    fn named(path: &str) -> Result<(RawSocket, Name)> {
        static START: std::sync::Once = std::sync::Once::new();
        START.call_once(|| {
            unsafe { WSAStartup(0x0202, &mut [0; 64]) };
        });
        let mut name = Name { family: AF_UNIX, path: [0; 108] };
        if path.len() >= name.path.len() {
            return Err(Error::from_raw_os_error(206)); // ERROR_FILENAME_EXCED_RANGE
        }
        name.path[..path.len()].copy_from_slice(path.as_bytes());
        match unsafe { WSASocketW(AF_UNIX as c_int, SOCK_STREAM, 0, std::ptr::null(), 0, FLAGS) } {
            NONE => Err(last()),
            s => Ok((s, name)),
        }
    }

    pub struct UnixStream(TcpStream);
    pub struct UnixListener(TcpListener);
    pub struct SocketAddr(PathBuf);

    impl SocketAddr {
        fn of(s: RawSocket, ask: unsafe extern "system" fn(RawSocket, *mut Name, *mut c_int) -> c_int) -> Result<SocketAddr> {
            let (mut name, mut n) = (Name { family: 0, path: [0; 108] }, SIZE);
            if unsafe { ask(s, &mut name, &mut n) } != 0 {
                return Err(last());
            }
            let end = name.path.iter().position(|&b| b == 0).unwrap_or(name.path.len());
            Ok(SocketAddr(PathBuf::from(String::from_utf8_lossy(&name.path[..end]).into_owned())))
        }

        pub fn as_pathname(&self) -> Option<&Path> {
            (!self.0.as_os_str().is_empty()).then_some(&self.0)
        }
    }

    impl UnixStream {
        pub fn connect(path: &str) -> Result<UnixStream> {
            let (s, name) = named(path)?;
            // SAFETY: a socket of our own, which the stream closes
            let stream = UnixStream(unsafe { TcpStream::from_raw_socket(s) });
            if unsafe { connect(s, &name, SIZE) } == 0 { Ok(stream) } else { Err(last()) }
        }
        pub fn set_nonblocking(&self, on: bool) -> Result<()> {
            self.0.set_nonblocking(on)
        }
        pub fn peer_addr(&self) -> Result<SocketAddr> {
            SocketAddr::of(self.0.as_raw_socket(), getpeername)
        }
        pub fn local_addr(&self) -> Result<SocketAddr> {
            SocketAddr::of(self.0.as_raw_socket(), getsockname)
        }
    }

    impl IntoRawSocket for UnixStream {
        fn into_raw_socket(self) -> RawSocket {
            self.0.into_raw_socket()
        }
    }

    impl UnixListener {
        pub fn bind(path: &str) -> Result<UnixListener> {
            let (s, name) = named(path)?;
            // SAFETY: as above
            let listener = UnixListener(unsafe { TcpListener::from_raw_socket(s) });
            if unsafe { bind(s, &name, SIZE) == 0 && listen(s, 128) == 0 } { Ok(listener) } else { Err(last()) }
        }
        pub fn set_nonblocking(&self, on: bool) -> Result<()> {
            self.0.set_nonblocking(on)
        }
        pub fn accept(&self) -> Result<(UnixStream, SocketAddr)> {
            match unsafe { accept(self.0.as_raw_socket(), std::ptr::null_mut(), std::ptr::null_mut()) } {
                NONE => Err(last()),
                // SAFETY: as above
                s => {
                    let c = UnixStream(unsafe { TcpStream::from_raw_socket(s) });
                    let from = c.peer_addr()?;
                    Ok((c, from))
                }
            }
        }
    }

    impl Read for UnixStream {
        fn read(&mut self, to: &mut [u8]) -> Result<usize> {
            self.0.read(to)
        }
    }

    impl Write for UnixStream {
        fn write(&mut self, from: &[u8]) -> Result<usize> {
            self.0.write(from)
        }
        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn mixed(a: i64, x: f64, b: i64, y: f64, c: i64, z: f64) -> f64 {
        a as f64 + 10.0 * x + 100.0 * b as f64 + 1000.0 * y + 10000.0 * c as f64 + 100000.0 * z
    }

    extern "C" fn count(x: f64, y: f64, z: f64, w: f64, n: i64) -> i64 {
        (x + y + z + w) as i64 * n
    }

    #[test]
    fn each_argument_is_in_its_place() {
        let f = |x: f64| (x.to_bits(), true);
        assert_eq!(dispatch(mixed as *const () as usize, &[(1, false), f(2.0), (3, false), f(4.0), (5, false), f(6.0)], true).1, 654321.0);
        assert_eq!(dispatch(count as *const () as usize, &[f(1.0), f(2.0), f(3.0), f(4.0), ((-7i64) as u64, false)], false).0 as i64, -70);
    }

    #[test]
    fn c_functions_of_long_take_64_bits() {
        let labs = symbol("labs");
        assert_eq!(dispatch(labs, &[((-5_000_000_000i64) as u64, false)], false).0, 5_000_000_000);
        assert_eq!(symbol("pat_no_such_function"), 0);
    }

    #[test]
    fn a_feature_is_its_std_module() {
        assert_eq!(feature_of("pat_proc_kill"), "this function of std.process");
        assert_eq!(feature_of("pat_pty_start"), "this function of std.pty");
        assert!(feature_of("pat_tls_client").starts_with("std.net's TLS"));
    }

    #[test]
    fn gzip_comes_back() {
        let mut data: Vec<u8> = (0..300_000u32).flat_map(|i| i.wrapping_mul(i).to_le_bytes()).collect();
        let (mut packed, mut plain) = (0i64, 0i64);
        let n = gz_deflate(data.as_mut_ptr(), data.len() as i64, 6, &mut packed);
        assert_eq!(gz_inflate(packed as *mut u8, n, &mut plain), data.len() as i64);
        assert_eq!(unsafe { bytes_at(plain as *mut u8, data.len() as i64) }, &data[..]);
        assert_eq!(gz_inflate(packed as *mut u8, n - 9, &mut plain), -2);
        assert_eq!(gz_inflate(data.as_mut_ptr().wrapping_add(4), 8, &mut plain), -1);
    }
}
