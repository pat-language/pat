//! std.csv, std.re and std.gzip in the interpreter: the same algorithms
//! as the runtime's (runtime/c/platform.c), over the same system libraries
//! (the C library's POSIX regex, zlib; on Windows, which has neither,
//! musl's TRE and zlib as vendored, linked by build.rs).

use super::builtins::{bi_read_file, bi_write_file};
use super::*;
use std::os::raw::{c_char, c_int, c_uint, c_ulong, c_void};

fn str_of(v: &Value, what: &str) -> InterpResult<Rc<String>> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        other => Err(type_error(format!("{} must be str, got {}", what, type_name(other)))),
    }
}

fn str_val(b: &[u8]) -> Value {
    Value::Str(Rc::new(String::from_utf8_lossy(b).into_owned()))
}

fn list_val(items: Vec<Value>) -> Value {
    Value::List(Rc::new(RefCell::new(items)))
}

fn ok(v: Value) -> Value {
    enum_val("Result", "Ok", vec![v])
}

fn err(type_name: &str, msg: &str) -> Value {
    enum_val("Result", "Err", vec![exception(type_name, msg)])
}

fn args_n(args: Vec<Value>, n: usize, name: &str) -> InterpResult<Vec<Value>> {
    arity(&args, n, name)?;
    Ok(args)
}

// ----- std.csv -----

/// A field separator: one ASCII character.
fn csv_sep(v: &Value) -> InterpResult<u8> {
    match v {
        Value::Char(c) if (*c as u32) > 0 && (*c as u32) < 128 && !matches!(c, '"' | '\n' | '\r') => Ok(*c as u8),
        _ => Err(Signal::Panic(exception(
            "RuntimeError",
            "a CSV separator is one ASCII character other than a quote or a line break",
        ))),
    }
}

/// One record from s[*pos..]: fields split at sep; a field that starts
/// with a quote runs to the closing quote ("" is a quote), what follows
/// it up to the separator is kept; with `lines`, an unquoted line break
/// ends the record (a CR before it is dropped).
fn csv_record(s: &[u8], pos: &mut usize, sep: u8, lines: bool) -> Vec<Value> {
    let n = s.len();
    let mut i = *pos;
    let mut row = Vec::new();
    loop {
        let mut f = Vec::new();
        if i < n && s[i] == b'"' {
            i += 1;
            while i < n {
                if s[i] == b'"' {
                    if i + 1 < n && s[i + 1] == b'"' {
                        f.push(b'"');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                f.push(s[i]);
                i += 1;
            }
        }
        while i < n && s[i] != sep && !(lines && s[i] == b'\n') {
            if lines && s[i] == b'\r' && (i + 1 == n || s[i + 1] == b'\n') {
                i += 1;
                continue;
            }
            f.push(s[i]);
            i += 1;
        }
        row.push(str_val(&f));
        if i < n && s[i] == sep {
            i += 1;
            continue;
        }
        break;
    }
    if i < n && s[i] == b'\n' {
        i += 1;
    }
    *pos = i;
    row
}

pub(crate) fn bi_csv_split(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let a = args_n(args, 2, "csv_split")?;
    let line = str_of(&a[0], "line")?;
    let sep = csv_sep(&a[1])?;
    let mut s = line.as_bytes();
    if s.last() == Some(&b'\n') {
        s = &s[..s.len() - 1];
    }
    if s.last() == Some(&b'\r') {
        s = &s[..s.len() - 1];
    }
    let mut pos = 0;
    Ok(list_val(csv_record(s, &mut pos, sep, false)))
}

/// A field as written: quoted when it holds the separator, a quote or a
/// line break.
fn csv_put_field(out: &mut String, f: &str, sep: u8) {
    if !f.bytes().any(|b| b == sep || matches!(b, b'"' | b'\n' | b'\r')) {
        out.push_str(f);
        return;
    }
    out.push('"');
    out.push_str(&f.replace('"', "\"\""));
    out.push('"');
}

fn csv_put_row(out: &mut String, fields: &Value, sep: u8) -> InterpResult<()> {
    let Value::List(l) = fields else { return Err(type_error("a CSV row must be a list[str]".to_string())) };
    for (i, f) in l.borrow().iter().enumerate() {
        if i > 0 {
            out.push(sep as char);
        }
        csv_put_field(out, &str_of(f, "a field")?, sep);
    }
    Ok(())
}

pub(crate) fn bi_csv_join(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let a = args_n(args, 2, "csv_join")?;
    let sep = csv_sep(&a[1])?;
    let mut out = String::new();
    csv_put_row(&mut out, &a[0], sep)?;
    Ok(Value::Str(Rc::new(out)))
}

pub(crate) fn bi_read_csv(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let a = args_n(args, 2, "read_csv")?;
    let sep = csv_sep(&a[1])?;
    let text = bi_read_file(interp, vec![a[0].clone()])?;
    let s = match &text {
        Value::Enum(e) if e.variant == "Ok" => match &e.payload[0] {
            Value::Str(s) => s.clone(),
            _ => unreachable!(),
        },
        _ => return Ok(text),
    };
    let s = s.as_bytes();
    let mut pos = 0;
    let mut rows = Vec::new();
    while pos < s.len() {
        if s[pos] == b'\n' || (s[pos] == b'\r' && pos + 1 < s.len() && s[pos + 1] == b'\n') {
            pos += if s[pos] == b'\n' { 1 } else { 2 };
            continue;
        }
        rows.push(list_val(csv_record(s, &mut pos, sep, true)));
    }
    Ok(ok(list_val(rows)))
}

pub(crate) fn bi_write_csv(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let a = args_n(args, 3, "write_csv")?;
    let sep = csv_sep(&a[2])?;
    let Value::List(rows) = &a[1] else { return Err(type_error("write_csv() rows must be a list".to_string())) };
    let mut out = String::new();
    for row in rows.borrow().iter() {
        csv_put_row(&mut out, row, sep)?;
        out.push('\n');
    }
    bi_write_file(interp, vec![a[0].clone(), Value::Str(Rc::new(out))])
}

// ----- std.re: POSIX extended regular expressions -----

#[cfg(target_os = "macos")]
type RegOff = i64;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
type RegOff = i32;
#[cfg(not(any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
type RegOff = isize;

const REG_EXTENDED: c_int = 1;
const REG_NOTBOL: c_int = 1;
/// the C library matches pmatch[0]'s range of the text, NULs included
/// (macOS and glibc have it, musl does not)
#[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
const REG_STARTEND: c_int = 4;

#[repr(C)]
#[derive(Clone, Copy)]
struct RegMatch {
    so: RegOff,
    eo: RegOff,
}

#[cfg(target_os = "macos")]
const LC_CTYPE: c_int = 2;
#[cfg(all(unix, not(target_os = "macos")))]
const LC_CTYPE: c_int = 0;

extern "C" {
    #[cfg(unix)]
    fn setlocale(category: c_int, locale: *const c_char) -> *mut c_char;
    fn regcomp(re: *mut c_void, pattern: *const c_char, flags: c_int) -> c_int;
    fn regexec(re: *const c_void, s: *const c_char, nmatch: usize, m: *mut RegMatch, eflags: c_int) -> c_int;
    fn regerror(code: c_int, re: *const c_void, buf: *mut c_char, size: usize) -> usize;
    fn regfree(re: *mut c_void);
    // runtime/c/regex_layout.c: the layout as the C compiler sees it
    fn pat_interp_regex_size() -> usize;
    fn pat_interp_regex_nsub(re: *const c_void) -> usize;
    fn pat_interp_regmatch_size() -> usize;
}

/// A compiled pattern: the C library's `regex_t` (in storage of its
/// size, runtime/c/regex_layout.c), freed on drop.
pub struct Regex {
    re: Box<[u64]>,
    /// the pattern holds a `$` anchor (see `check`)
    dollar: bool,
}

impl Drop for Regex {
    fn drop(&mut self) {
        unsafe { regfree(self.re.as_mut_ptr() as *mut c_void) }
    }
}

impl Regex {
    fn nsub(&self) -> usize {
        unsafe { pat_interp_regex_nsub(self.re.as_ptr() as *const c_void) }
    }

    /// A text the C library can match: a ValueError panic for one
    /// holding a NUL where regexec cannot match past it: without
    /// REG_STARTEND (musl), and on macOS for a pattern with `$`, which
    /// its regexec matches before any NUL (the runtime's
    /// pat_re_check_text).
    fn check(&self, s: &Subject) -> InterpResult<()> {
        let nul = s.bytes().contains(&0);
        #[cfg(not(any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
        if nul {
            return Err(Signal::Panic(exception(
                "ValueError",
                "the text holds a NUL byte, which this C library's regexec cannot match past (it has no REG_STARTEND): remove the NULs first",
            )));
        }
        #[cfg(target_os = "macos")]
        if nul && self.dollar {
            return Err(Signal::Panic(exception(
                "ValueError",
                "the text holds a NUL byte and the pattern a `$`, which macOS's regexec matches before any NUL: remove the NULs first",
            )));
        }
        let _ = (nul, self.dollar);
        Ok(())
    }

    /// The next match at or after *pos (the groups, offsets into s);
    /// *pos moves past it, one character further after an empty match.
    /// The text is matched over all its bytes, a NUL included, with
    /// REG_STARTEND where the C library has it (`check` passed it first).
    fn next(&self, s: &Subject, pos: &mut usize, nm: usize) -> InterpResult<Option<Vec<(isize, isize)>>> {
        let bytes = s.bytes();
        let n = bytes.len();
        if *pos > n {
            return Ok(None);
        }
        let mut m = vec![RegMatch { so: -1, eo: -1 }; nm];
        let flags = if *pos > 0 { REG_NOTBOL } else { 0 };
        #[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
        let (base, rc) = {
            m[0] = RegMatch { so: *pos as RegOff, eo: n as RegOff };
            let rc = unsafe { regexec(self.re.as_ptr() as *const c_void, s.0.as_ptr() as *const c_char, nm, m.as_mut_ptr(), flags | REG_STARTEND) };
            (0isize, rc)
        };
        #[cfg(not(any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
        let (base, rc) = {
            let rc = unsafe { regexec(self.re.as_ptr() as *const c_void, (s.0.as_ptr() as *const c_char).add(*pos), nm, m.as_mut_ptr(), flags) };
            (*pos as isize, rc)
        };
        if rc != 0 {
            return Ok(None);
        }
        let groups: Vec<(isize, isize)> =
            m.iter().map(|g| if g.so < 0 { (-1, -1) } else { (g.so as isize + base, g.eo as isize + base) }).collect();
        let (so, eo) = (groups[0].0 as usize, groups[0].1 as usize);
        *pos = if eo > so {
            eo
        } else if eo < n {
            eo + utf8_len(bytes[eo])
        } else {
            n + 1
        };
        Ok(Some(groups))
    }
}

/// The bytes of the UTF-8 character that starts with `b`.
fn utf8_len(b: u8) -> usize {
    if b >= 0xf0 {
        4
    } else if b >= 0xe0 {
        3
    } else if b >= 0xc0 {
        2
    } else {
        1
    }
}

fn cstring(s: &str) -> InterpResult<std::ffi::CString> {
    std::ffi::CString::new(s).map_err(|_| type_error("a string holds a NUL byte".to_string()))
}

/// regcomp reads the pattern and the text by LC_CTYPE: a UTF-8 locale
/// makes a character, not a byte, the unit (as the runtime does).
#[cfg(unix)]
fn utf8_locale() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for name in [&b"C.UTF-8\0"[..], b"C.utf8\0", b"en_US.UTF-8\0", b"UTF-8\0"] {
            if !unsafe { setlocale(LC_CTYPE, name.as_ptr() as *const c_char) }.is_null() {
                return;
            }
        }
    });
}

/// TRE's characters on Windows are UTF-8 text's already, with classes of
/// its own (runtime/c/tre/chars.c).
#[cfg(windows)]
fn utf8_locale() {}

/// The first character class name of a pattern (`[:alpha:]` inside a
/// bracket expression) that is not ASCII letters, at most 16: the C
/// library is not given one (Apple's overflows its stack on a long name
/// of multibyte characters). As runtime/std/re.pat's `__re_class_names`.
fn bad_class_name(p: &[u8]) -> Option<String> {
    let n = p.len();
    let (mut i, mut inb) = (0, false);
    while i < n {
        let c = p[i];
        if !inb {
            if c == b'\\' {
                i += 2;
                continue;
            }
            i += 1;
            if c == b'[' {
                inb = true;
                if i < n && p[i] == b'^' {
                    i += 1;
                }
                // a `]` first in the brackets is itself
                if i < n && p[i] == b']' {
                    i += 1;
                }
            }
            continue;
        }
        if c == b'[' && i + 1 < n && matches!(p[i + 1], b':' | b'.' | b'=') {
            let d = p[i + 1];
            let mut j = i + 2;
            while j + 1 < n && !(p[j] == d && p[j + 1] == b']') {
                j += 1;
            }
            if j + 1 >= n {
                return None;
            }
            let name = &p[i + 2..j];
            if d == b':' && (name.len() > 16 || !name.iter().all(|b| b.is_ascii_alphabetic())) {
                return Some(String::from_utf8_lossy(name).into_owned());
            }
            i = j + 2;
            continue;
        }
        if c == b']' {
            inb = false;
        }
        i += 1;
    }
    None
}

/// Whether an extended pattern holds a `$` anchor (an unescaped `$`
/// outside brackets), as the runtime's re_has_dollar.
fn has_dollar(p: &[u8]) -> bool {
    let n = p.len();
    let (mut i, mut inb) = (0, false);
    while i < n {
        let c = p[i];
        if !inb {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == b'$' {
                return true;
            }
            i += 1;
            if c == b'[' {
                inb = true;
                if i < n && p[i] == b'^' {
                    i += 1;
                }
                if i < n && p[i] == b']' {
                    i += 1;
                }
            }
            continue;
        }
        if c == b'[' && i + 1 < n && matches!(p[i + 1], b':' | b'.' | b'=') {
            let d = p[i + 1];
            let mut j = i + 2;
            while j + 1 < n && !(p[j] == d && p[j + 1] == b']') {
                j += 1;
            }
            if j + 1 >= n {
                return false;
            }
            i = j + 2;
            continue;
        }
        if c == b']' {
            inb = false;
        }
        i += 1;
    }
    false
}

pub(crate) fn bi_regex(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    utf8_locale();
    let a = args_n(args, 1, "regex")?;
    let pat = str_of(&a[0], "pattern")?;
    if let Some(i) = pat.bytes().position(|b| b == 0) {
        return Ok(err(
            "ValueError",
            &format!(
                "invalid regex: the pattern holds a NUL byte (byte {}), and the C library reads a pattern only up to its first NUL: remove it",
                i
            ),
        ));
    }
    if let Some(bad) = bad_class_name(pat.as_bytes()) {
        return Ok(err(
            "ValueError",
            &format!(
                "invalid regex `{}`: the character class name `{}` is not ASCII letters, at most 16 ([:alpha:], [:digit:], [:space:], ...)",
                pat, bad
            ),
        ));
    }
    let c = cstring(&pat)?;
    // the regex_t in storage of the C library's size (and alignment)
    if unsafe { pat_interp_regmatch_size() } != std::mem::size_of::<RegMatch>() {
        return Err(Signal::Panic(exception("RuntimeError", "std.re: this C library's regmatch_t has another layout than the interpreter's")));
    }
    let mut store = vec![0u64; unsafe { pat_interp_regex_size() }.div_ceil(8)].into_boxed_slice();
    let rc = unsafe { regcomp(store.as_mut_ptr() as *mut c_void, c.as_ptr(), REG_EXTENDED) };
    if rc != 0 {
        // a failed compile holds nothing to free
        let mut buf = [0 as c_char; 256];
        unsafe { regerror(rc, store.as_ptr() as *const c_void, buf.as_mut_ptr(), buf.len()) };
        let msg = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned();
        return Ok(err("ValueError", &format!("invalid regex `{}`: {}", pat, msg)));
    }
    let dollar = has_dollar(pat.as_bytes());
    Ok(ok(Value::Native(Rc::new(NativeVal::Regex(Regex { re: store, dollar })))))
}

fn regex_of(recv: &Value) -> &Regex {
    match recv {
        Value::Native(n) => match n.as_ref() {
            NativeVal::Regex(r) => r,
            _ => unreachable!(),
        },
        _ => unreachable!(),
    }
}

/// A text as the C library reads it: its bytes, then a NUL (one inside
/// it is matched as any other byte).
struct Subject(Vec<u8>);

impl Subject {
    fn of(s: &str) -> Subject {
        let mut b = Vec::with_capacity(s.len() + 1);
        b.extend_from_slice(s.as_bytes());
        b.push(0);
        Subject(b)
    }

    /// the text's bytes, without the NUL after them
    fn bytes(&self) -> &[u8] {
        &self.0[..self.0.len() - 1]
    }
}

fn subject(args: &[Value], n: usize, name: &str) -> InterpResult<Subject> {
    arity(args, n, name)?;
    Ok(Subject::of(&str_of(&args[0], "s")?))
}

fn span(b: &[u8], g: (isize, isize)) -> &[u8] {
    if g.0 < 0 {
        &[]
    } else {
        &b[g.0 as usize..g.1 as usize]
    }
}

pub(crate) fn m_re_matches(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let s = subject(&args, 1, "matches")?;
    regex_of(&recv).check(&s)?;
    let mut pos = 0;
    Ok(Value::Bool(regex_of(&recv).next(&s, &mut pos, 1)?.is_some()))
}

pub(crate) fn m_re_find(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let s = subject(&args, 1, "find")?;
    regex_of(&recv).check(&s)?;
    let mut pos = 0;
    Ok(match regex_of(&recv).next(&s, &mut pos, 1)? {
        Some(g) => enum_val("Option", "Some", vec![str_val(span(s.bytes(), g[0]))]),
        None => enum_val("Option", "None", vec![]),
    })
}

pub(crate) fn m_re_groups(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let s = subject(&args, 1, "groups")?;
    let r = regex_of(&recv);
    r.check(&s)?;
    let mut pos = 0;
    Ok(match r.next(&s, &mut pos, r.nsub() + 1)? {
        Some(gs) => {
            let items = gs.iter().map(|g| str_val(span(s.bytes(), *g))).collect();
            enum_val("Option", "Some", vec![list_val(items)])
        }
        None => enum_val("Option", "None", vec![]),
    })
}

pub(crate) fn m_re_find_all(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let s = subject(&args, 1, "find_all")?;
    let r = regex_of(&recv);
    r.check(&s)?;
    let mut pos = 0;
    let mut out = Vec::new();
    while let Some(g) = r.next(&s, &mut pos, 1)? {
        out.push(str_val(span(s.bytes(), g[0])));
    }
    Ok(list_val(out))
}

pub(crate) fn m_re_replace(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    if args.len() != 2 {
        return Err(type_error("replace() takes 2 arguments".to_string()));
    }
    let s = Subject::of(&str_of(&args[0], "s")?);
    let repl = str_of(&args[1], "repl")?;
    let r = regex_of(&recv);
    r.check(&s)?;
    let nm = (r.nsub() + 1).min(10);
    let b = s.bytes();
    let rb = repl.as_bytes();
    let (mut pos, mut last) = (0, 0);
    let mut out: Vec<u8> = Vec::new();
    while let Some(gs) = r.next(&s, &mut pos, nm)? {
        out.extend_from_slice(&b[last..gs[0].0 as usize]);
        let mut k = 0;
        while k < rb.len() {
            if rb[k] == b'\\' && k + 1 < rb.len() && rb[k + 1].is_ascii_digit() {
                let g = (rb[k + 1] - b'0') as usize;
                if g < nm {
                    out.extend_from_slice(span(b, gs[g]));
                }
                k += 2;
            } else if rb[k] == b'\\' && k + 1 < rb.len() && rb[k + 1] == b'\\' {
                out.push(b'\\');
                k += 2;
            } else {
                out.push(rb[k]);
                k += 1;
            }
        }
        last = gs[0].1 as usize;
    }
    out.extend_from_slice(&b[last..]);
    Ok(str_val(&out))
}

pub(crate) fn m_re_split(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let s = subject(&args, 1, "split")?;
    let r = regex_of(&recv);
    r.check(&s)?;
    let b = s.bytes();
    let (mut pos, mut last) = (0, 0);
    let mut out = Vec::new();
    while let Some(g) = r.next(&s, &mut pos, 1)? {
        out.push(str_val(&b[last..g[0].0 as usize]));
        last = g[0].1 as usize;
    }
    out.push(str_val(&b[last..]));
    Ok(list_val(out))
}

pub(crate) fn regex_method(name: &str) -> Option<NativeMethod> {
    Some(match name {
        "matches" => m_re_matches,
        "find" => m_re_find,
        "groups" => m_re_groups,
        "find_all" => m_re_find_all,
        "replace" => m_re_replace,
        "split" => m_re_split,
        _ => return None,
    })
}

// ----- std.gzip: gzip and BGZF over zlib -----

extern "C" {
    #[cfg(unix)]
    fn gzopen(path: *const c_char, mode: *const c_char) -> *mut c_void;
    #[cfg(windows)]
    fn gzdopen(fd: c_int, mode: *const c_char) -> *mut c_void;
    fn gzread(f: *mut c_void, buf: *mut c_void, len: c_uint) -> c_int;
    fn gzwrite(f: *mut c_void, buf: *const c_void, len: c_uint) -> c_int;
    fn gzclose(f: *mut c_void) -> c_int;
    fn gzerror(f: *mut c_void, number: *mut c_int) -> *const c_char;
    fn compressBound(len: c_ulong) -> c_ulong;
    fn compress2(dest: *mut u8, dest_len: *mut c_ulong, src: *const u8, src_len: c_ulong, level: c_int) -> c_int;
    fn crc32(crc: c_ulong, buf: *const u8, len: c_uint) -> c_ulong;
}

const BGZF_BLOCK: usize = 0xff00;

/// An open GzFile (closed on drop).
pub struct Gz {
    state: GzState,
    /// the line last read (`line_byte`, `line_text`); None when none
    last: Option<Vec<u8>>,
    /// a write that failed was reported: `close` does not say it again
    failed: bool,
}

/// Reading (gzip, BGZF or plain text) or writing gzip through zlib's gz
/// functions, or writing BGZF blocks.
enum GzState {
    Read(GzReader),
    Write(*mut c_void),
    Bgzf(std::fs::File, Vec<u8>),
    Closed,
}

/// zlib's stream, and what was read of it but not given yet: `buf` from
/// `at`.
struct GzReader {
    g: *mut c_void,
    buf: Vec<u8>,
    at: usize,
}

impl GzReader {
    /// Read more into the buffer: the bytes read, 0 at the end; or what the
    /// read failed with, worded as runtime/std/gz.pat's `__gz_failed`.
    fn fill(&mut self) -> Result<usize, String> {
        let mut chunk = [0u8; 65536];
        let n = unsafe { gzread(self.g, chunk.as_mut_ptr() as *mut c_void, chunk.len() as c_uint) };
        if n > 0 {
            self.buf.drain(..std::mem::take(&mut self.at));
            self.buf.extend_from_slice(&chunk[..n as usize]);
            return Ok(n as usize);
        }
        let system = std::io::Error::last_os_error();
        let mut number: c_int = 0;
        unsafe { gzerror(self.g, &mut number) };
        match number {
            -1 => Err(system.to_string()),
            -5 => Err("truncated compressed data".to_string()),
            _ if n < 0 => Err("corrupt compressed data".to_string()),
            _ => Ok(0),
        }
    }

    /// The next line (without its newline, `\n` or `\r\n`); None at the
    /// end. When a read fails, the bytes before it stay in the buffer.
    fn line(&mut self) -> Result<Option<Vec<u8>>, String> {
        let mut scanned = self.at;
        loop {
            if let Some(i) = self.buf[scanned..].iter().position(|b| *b == b'\n') {
                let line = &self.buf[self.at..scanned + i];
                // a CRLF line ends at its `\r` too
                let line = line.strip_suffix(b"\r").unwrap_or(line).to_vec();
                self.at = scanned + i + 1;
                return Ok(Some(line));
            }
            let left = self.buf.len() - self.at;
            if self.fill()? == 0 {
                let rest = self.buf.split_off(self.at);
                return Ok(if rest.is_empty() { None } else { Some(rest) });
            }
            scanned = self.at + left;
        }
    }
}

/// One BGZF block (a gzip member whose BC extra field holds its size);
/// the empty block is the end-of-file marker.
fn bgzf_block(f: &mut std::fs::File, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let empty = [0u8; 1];
    let src = if data.is_empty() { &empty[..] } else { data };
    let mut zl = unsafe { compressBound(data.len() as c_ulong) };
    let mut z = vec![0u8; zl as usize];
    if unsafe { compress2(z.as_mut_ptr(), &mut zl, src.as_ptr(), data.len() as c_ulong, -1) } != 0 {
        return Err(std::io::Error::from_raw_os_error(12)); // ENOMEM
    }
    // a zlib stream is a 2-byte header, raw deflate, a 4-byte adler32
    let deflate = &z[2..zl as usize - 4];
    let bsize = 18 + deflate.len() + 8;
    let mut h = vec![31u8, 139, 8, 4, 0, 0, 0, 0, 0, 255, 6, 0, b'B', b'C', 2, 0];
    h.extend_from_slice(&((bsize - 1) as u16).to_le_bytes());
    let crc = unsafe { crc32(0, src.as_ptr(), data.len() as c_uint) } as u32;
    let mut t = crc.to_le_bytes().to_vec();
    t.extend_from_slice(&(data.len() as u32).to_le_bytes());
    f.write_all(&h)?;
    f.write_all(deflate)?;
    f.write_all(&t)
}

impl Gz {
    /// Flush and close (a BGZF stream gets its last block and the end
    /// marker), or what a write failed with.
    pub(crate) fn finish(&mut self) -> Result<(), String> {
        let done = match std::mem::replace(&mut self.state, GzState::Closed) {
            GzState::Read(GzReader { g, .. }) => {
                unsafe { gzclose(g) };
                Ok(())
            }
            GzState::Write(g) if unsafe { gzclose(g) } != 0 => Err(std::io::Error::last_os_error()),
            GzState::Bgzf(mut f, block) if !self.failed => {
                let last = if block.is_empty() { Ok(()) } else { bgzf_block(&mut f, &block) };
                last.and_then(|()| bgzf_block(&mut f, &[]))
            }
            _ => Ok(()),
        };
        if self.failed { Ok(()) } else { done.map_err(|e| format!("write: {}", e)) }
    }
}

impl Drop for Gz {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

pub(crate) fn bi_gz_open(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let a = args_n(args, 2, "gz_open")?;
    let path = str_of(&a[0], "path")?;
    let mode = str_of(&a[1], "mode")?;
    if !matches!(mode.as_str(), "r" | "w" | "bgzf") {
        return Err(type_error("unknown gz_open mode (\"r\", \"w\" or \"bgzf\")".to_string()));
    }
    if let Some(text) = super::builtins::nul_err("cannot open", &path) {
        return Ok(err("IoError", &text));
    }
    let gz = match mode.as_str() {
        "r" | "w" => {
            let m = cstring(if mode.as_str() == "r" { "rb" } else { "wb" })?;
            #[cfg(unix)]
            let g = unsafe { gzopen(cstring(&path)?.as_ptr(), m.as_ptr()) };
            // zlib's own opening there would keep an open file from being
            // removed, which every other file of the interpreter allows
            #[cfg(windows)]
            let g = {
                let f = if mode.as_str() == "r" { std::fs::File::open(path.as_str()) } else { std::fs::File::create(path.as_str()) };
                match win::descriptor(f) {
                    fd if fd < 0 => std::ptr::null_mut(),
                    fd => unsafe { gzdopen(fd, m.as_ptr()) },
                }
            };
            if g.is_null() {
                None
            } else if mode.as_str() == "r" {
                Some(GzState::Read(GzReader { g, buf: Vec::new(), at: 0 }))
            } else {
                Some(GzState::Write(g))
            }
        }
        _ => std::fs::File::create(path.as_str()).ok().map(|f| GzState::Bgzf(f, Vec::with_capacity(BGZF_BLOCK))),
    };
    Ok(match gz {
        Some(state) => ok(Value::Native(Rc::new(NativeVal::Gz(RefCell::new(Gz { state, last: None, failed: false }))))),
        None => err("IoError", &format!("cannot open {}", path)),
    })
}

fn gz_of(recv: &Value) -> &RefCell<Gz> {
    match recv {
        Value::Native(n) => match n.as_ref() {
            NativeVal::Gz(g) => g,
            _ => unreachable!(),
        },
        _ => unreachable!(),
    }
}

/// What `f` does with a GzFile's reader and the line it last gave (None
/// again after a failed read); a GzFile not open for reading is a fault (a
/// bug, not bad input).
fn gz_reading<T>(recv: &Value, f: impl FnOnce(&mut GzReader, &mut Option<Vec<u8>>) -> T) -> InterpResult<T> {
    let gz = &mut *gz_of(recv).borrow_mut();
    match &mut gz.state {
        GzState::Read(r) => {
            gz.last = None;
            Ok(f(r, &mut gz.last))
        }
        _ => Err(Signal::Panic(exception("RuntimeError", "the file is not open for reading"))),
    }
}

/// The next line, kept as the last one.
fn gz_next_line(recv: &Value) -> InterpResult<Result<Option<Vec<u8>>, String>> {
    gz_reading(recv, |r, last| {
        let l = r.line();
        *last = l.clone().unwrap_or(None);
        l
    })
}

/// A failed read where there is no Result to give it in.
fn gz_fault(why: String) -> Signal {
    Signal::Panic(exception("RuntimeError", &why))
}

pub(crate) fn m_gz_read_line(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(match gz_next_line(&recv)? {
        Ok(l) => ok(str_val(&l.unwrap_or_default())),
        Err(why) => err("IoError", &why),
    })
}

/// `g.skip_line()`: the next line's byte length, -1 at the end.
pub(crate) fn m_gz_skip_line(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let l = gz_next_line(&recv)?.map_err(gz_fault)?;
    Ok(Value::Int(l.map(|l| l.len() as i64).unwrap_or(-1)))
}

/// `g.line_byte(i)`: a byte of the line last read.
pub(crate) fn m_gz_line_byte(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let i = match args.first() {
        Some(Value::Int(i)) => *i,
        _ => return Err(type_error("line_byte takes an int".to_string())),
    };
    let gz = gz_of(&recv).borrow();
    let n = gz.last.as_ref().map(|l| l.len() as i64).unwrap_or(0);
    let j = if i < 0 { i + n } else { i };
    if j < 0 || j >= n {
        return Err(Signal::Panic(exception("IndexError", "line byte offset out of bounds")));
    }
    Ok(Value::IntN(crate::num::Num::U8, gz.last.as_ref().unwrap()[j as usize] as i64))
}

/// `g.line_slice(i, j)`: bytes i..j of the line last read.
pub(crate) fn m_gz_line_slice(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let (i, j) = match (args.first(), args.get(1)) {
        (Some(Value::Int(i)), Some(Value::Int(j))) => (*i, *j),
        _ => return Err(type_error("line_slice takes two ints".to_string())),
    };
    let gz = gz_of(&recv).borrow();
    let n = gz.last.as_ref().map(|l| l.len() as i64).unwrap_or(-1);
    if i < 0 || j < i || j > n {
        return Err(Signal::Panic(exception("IndexError", "line byte offsets out of bounds")));
    }
    let line = gz.last.as_ref().unwrap();
    // an offset at a continuation byte cuts a character: refused, as the
    // compiled modes do
    if [i, j].iter().any(|&k| k < n && line[k as usize] & 0xC0 == 0x80) {
        return Err(Signal::Panic(exception(
            "IndexError",
            "line byte offset inside a UTF-8 character (slice at a character's first byte)",
        )));
    }
    Ok(str_val(&line[i as usize..j as usize]))
}

/// `g.line_text()`: the line last read, "" when none.
pub(crate) fn m_gz_line_text(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(str_val(&gz_of(&recv).borrow().last.clone().unwrap_or_default()))
}

/// `g.next()`: the next line, None at the end (`for line in g`).
pub(crate) fn m_gz_next(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(match gz_next_line(&recv)?.map_err(gz_fault)? {
        Some(l) => super::enum_val("Option", "Some", vec![str_val(&l)]),
        None => super::enum_val("Option", "None", vec![]),
    })
}

pub(crate) fn m_gz_lines(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let lines = gz_reading(&recv, |r, _| {
        let mut out = Vec::new();
        while let Some(l) = r.line()? {
            out.push(str_val(&l));
        }
        Ok::<_, String>(out)
    })?;
    Ok(match lines {
        Ok(out) => ok(list_val(out)),
        Err(why) => err("IoError", &why),
    })
}

pub(crate) fn m_gz_read(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let rest = gz_reading(&recv, |r, _| {
        while r.fill()? > 0 {}
        Ok::<_, String>(r.buf.split_off(r.at))
    })?;
    Ok(match rest {
        Ok(b) => ok(str_val(&b)),
        Err(why) => err("IoError", &why),
    })
}

pub(crate) fn m_gz_write(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let s = str_of(&one_arg(args, "write")?, "s")?;
    let mut gz = gz_of(&recv).borrow_mut();
    let written = match &mut gz.state {
        GzState::Write(g) => {
            if s.is_empty() || unsafe { gzwrite(*g, s.as_ptr() as *const c_void, s.len() as c_uint) } == s.len() as c_int {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        }
        GzState::Bgzf(f, block) => {
            let mut done = Ok(());
            let mut rest = s.as_bytes();
            while !rest.is_empty() && done.is_ok() {
                let k = (BGZF_BLOCK - block.len()).min(rest.len());
                block.extend_from_slice(&rest[..k]);
                rest = &rest[k..];
                if block.len() == BGZF_BLOCK {
                    done = bgzf_block(f, block);
                    block.clear();
                }
            }
            done
        }
        _ => return Err(Signal::Panic(exception("RuntimeError", "the file is not open for writing"))),
    };
    gz.failed |= written.is_err();
    Ok(match written {
        Ok(()) => ok(Value::None),
        Err(e) => err("IoError", &format!("write: {}", e)),
    })
}

pub(crate) fn m_gz_close(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(match gz_of(&recv).borrow_mut().finish() {
        Ok(()) => ok(Value::None),
        Err(why) => err("IoError", &why),
    })
}

pub(crate) fn gz_method(name: &str) -> Option<NativeMethod> {
    Some(match name {
        "read_line" => m_gz_read_line,
        "next" => m_gz_next,
        "lines" => m_gz_lines,
        "skip_line" => m_gz_skip_line,
        "line_byte" => m_gz_line_byte,
        "line_text" => m_gz_line_text,
        "line_slice" => m_gz_line_slice,
        "read" => m_gz_read,
        "write" => m_gz_write,
        "close" => m_gz_close,
        _ => return None,
    })
}

/// The interpreter's implementation of each stdlib table function
/// (src/stdlib.rs).
pub(crate) fn table_builtin(name: &str) -> Option<NativeFn> {
    Some(match name {
        "csv_split" => bi_csv_split,
        "csv_join" => bi_csv_join,
        "read_csv" => bi_read_csv,
        "write_csv" => bi_write_csv,
        "regex" => bi_regex,
        "gz_open" => bi_gz_open,
        _ => return None,
    })
}

#[cfg(test)]
mod tre_tables {
    /// The characters where a set starts, and those after its last: of
    /// two neighbours of this list, the first is the start of a run.
    fn edges(is: impl Fn(char) -> bool) -> Vec<u32> {
        let mut out = Vec::new();
        let mut inside = false;
        for c in 0..=0x110000 {
            let now = char::from_u32(c).is_some_and(&is);
            if now != inside {
                out.push(c);
                inside = now;
            }
        }
        out
    }

    /// The characters whose other case is one other character, as runs
    /// (first, last, the step between two, what to add).
    fn case_runs(other: impl Fn(char) -> Vec<char>) -> Vec<(u32, u32, u32, i64)> {
        let mut out: Vec<(u32, u32, u32, i64)> = Vec::new();
        for c in ('\0'..=char::MAX).filter(|&c| other(c).len() == 1 && other(c) != [c]) {
            let (at, by) = (c as u32, other(c)[0] as i64 - c as i64);
            match out.last_mut() {
                Some(r) if r.3 == by && r.0 == r.1 && at - r.1 <= 2 => (r.1, r.2) = (at, at - r.1),
                Some(r) if r.3 == by && at - r.1 == r.2 => r.1 = at,
                _ => out.push((at, at, 1, by)),
            }
        }
        out
    }

    /// runtime/c/tre/classes.h holds the classes of characters std.re has on
    /// Windows, those a UTF-8 locale of macOS or Linux has: Rust's Unicode
    /// tables written out for C. `PAT_WRITE_TABLES=1 cargo test tre_tables`
    /// writes the file anew (after a Rust with a newer Unicode).
    #[test]
    fn the_classes_of_tre_are_the_unicode_tables() {
        let space = |c: char| c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}'); // (a no-break space is a graphic character to C)
        let control = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
        let mut text = String::from("/* Classes of characters, written by the test of src/interp/sci.rs that reads\n * them (tre_tables): each a list of the places where the class begins and\n * ends, in order. */\n");
        let sets = [("alnum", edges(char::is_alphanumeric)), ("alpha", edges(char::is_alphabetic)), ("cntrl", edges(control)), ("lower", edges(char::is_lowercase)), ("space", edges(space)), ("upper", edges(char::is_uppercase))];
        for (name, edges) in &sets {
            text.push_str(&format!("static const uint32_t {}[] = {{\n", name));
            for line in edges.chunks(16) {
                text.push_str(&format!("    {},\n", line.iter().map(|e| format!("0x{:x}", e)).collect::<Vec<_>>().join(", ")));
            }
            text.push_str("};\n");
        }
        text.push_str("\n/* The other case of a character: from the first of a run to its last, one in\n * `step`, by adding `by`. */\ntypedef struct {\n    uint32_t first, last, step;\n    int32_t by;\n} CaseRun;\n");
        for (name, runs) in [("to_lower", case_runs(|c| c.to_lowercase().collect())), ("to_upper", case_runs(|c| c.to_uppercase().collect()))] {
            text.push_str(&format!("static const CaseRun {}[] = {{\n", name));
            for line in runs.chunks(4) {
                text.push_str(&format!("    {},\n", line.iter().map(|(a, b, s, by)| format!("{{ 0x{:x}, 0x{:x}, {}, {} }}", a, b, s, by)).collect::<Vec<_>>().join(", ")));
            }
            text.push_str("};\n");
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/c/tre/classes.h");
        if std::env::var_os("PAT_WRITE_TABLES").is_some() {
            std::fs::write(&path, &text).unwrap();
        }
        let there = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        assert!(there == text, "{} is not what Rust's Unicode tables give", path.display());
    }
}
