#![allow(dead_code)]

/// The git commit of the pat repository this binary was built from
/// (build.rs, `git rev-parse HEAD`; "unknown" outside a checkout), so a
/// project's `[pat] commit` pin can be compared against it.
pub const BUILD_COMMIT: &str = env!("PAT_BUILD_COMMIT");

/// What `--version` prints for `tool`: its name, pat's version and the
/// commit it was built from, `pat 0.8.0 (1a2b3c4)`.
pub fn version_line(tool: &str) -> String {
    let version = env!("CARGO_PKG_VERSION");
    match BUILD_COMMIT {
        "unknown" => format!("{} {}", tool, version),
        commit => format!("{} {} ({})", tool, version, &commit[..commit.len().min(7)]),
    }
}

/// The byte order mark (U+FEFF) that some editors and Windows PowerShell
/// write before a UTF-8 text. It is no part of the text.
pub const MARK: char = '\u{feff}';

/// A text without the byte order mark it may start with.
pub fn without_mark(text: &str) -> &str {
    text.strip_prefix(MARK).unwrap_or(text)
}

pub mod ast;
pub mod audit;
pub mod c_layout;
pub mod check;
pub mod codegen;
pub mod deps;
pub mod docstr;
pub mod fmt;
pub mod fmtspec;
pub mod discard;
pub mod hir;
pub mod interp;
pub mod lexer;
pub mod lint;
pub mod lsp;
pub mod mir;
pub mod lir;
pub mod mir_copy;
pub mod mir_expr;
pub mod mir_gen;
pub mod mir_typer;
pub mod mir_lib;
pub mod mir_wgsl;
pub mod notebook;
pub mod num;
pub mod module_vars;
pub mod modules;
pub mod parser;
pub mod paths;
pub mod project;
pub mod repl;
pub mod stdlib;
pub mod type_desc;

/// Whether `PAT_TIME` is set: the compiler prints its phases' times on
/// stderr (spec/tooling.md, Environment).
pub fn timing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAT_TIME").is_some())
}

/// A phase's time since `t0`, `[time] <what> <duration>`, under `PAT_TIME`.
pub fn phase_time(what: &str, t0: std::time::Instant) {
    if timing() {
        eprintln!("[time] {} {:?}", what, t0.elapsed());
    }
}

/// A new directory in the temp dir, readable by its owner only (made
/// with `mkdir`, which refuses a name that exists: a file or link another
/// user placed there in advance is never written through): None when
/// none can be made.
pub fn private_temp_dir(prefix: &str) -> Option<std::path::PathBuf> {
    #[cfg_attr(windows, allow(unused_mut))]
    let mut made = std::fs::DirBuilder::new();
    // (on Windows the temporary directory is the user's own)
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut made, 0o700);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    for _ in 0..100 {
        let d = std::env::temp_dir().join(format!("{}-{}-{}", prefix, unique_tag(), nanos));
        match made.create(&d) {
            Ok(()) => return Some(d),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// A tag no other call in any running process returns: the process id and
/// a count. Names a temporary file written beside its final path, so two
/// builds at once — in two processes or on two threads of one — never
/// write the same temporary.
pub fn unique_tag() -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!("{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}
